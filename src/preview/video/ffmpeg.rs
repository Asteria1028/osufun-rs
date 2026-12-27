//! Linux 的视频解码后端，也是 Windows 系统解码器不支持某种格式时的后备。
//! 只将本地常规文件交给指定封装格式的解码器，不允许读取播放列表和网络协议。
use super::{FPS, MAX_PIXELS};
use anyhow::{Context, Result, bail, ensure};
use image::RgbaImage;
use std::{
    env,
    io::{BufRead, BufReader, Read},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, RecvTimeoutError, sync_channel},
    },
    time::{Duration, Instant},
};

pub(super) struct Decoder {
    bin: PathBuf,
    path: PathBuf,
    format: &'static str,
    stream: Option<Stream>,
}

struct Stream {
    child: Child,
    frames: Receiver<Result<Option<RgbaImage>>>,
    next: u32,
}

impl Drop for Stream {
    fn drop(&mut self) {
        // 这里在解码工作线程上，不在 GPUI 主线程等待进程。
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub(crate) fn find_program() -> Result<PathBuf> {
    let name = if cfg!(windows) {
        "ffmpeg.exe"
    } else {
        "ffmpeg"
    };
    let beside = env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(Path::to_owned));
    let path = env::var_os("PATH").unwrap_or_default();
    beside
        .into_iter()
        .chain(env::split_paths(&path))
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(name))
        .find(|p| p.is_file())
        .context("未找到 FFmpeg")
}

impl Decoder {
    pub(super) fn open(path: &Path, ext: &str) -> Result<Self> {
        Self::with_program(path, ext, find_program()?)
    }

    pub(super) fn with_program(path: &Path, ext: &str, bin: PathBuf) -> Result<Self> {
        let format = match ext {
            "mp4" | "mov" | "m4v" => "mov",
            "webm" | "mkv" => "matroska",
            "avi" => "avi",
            "flv" => "flv",
            "wmv" => "asf",
            "mpeg" | "mpg" => "mpeg",
            _ => bail!("不支持的视频封装"),
        };
        Ok(Self {
            bin,
            path: path.into(),
            format,
            stream: None,
        })
    }

    fn start(&self, slot: u32) -> Result<Stream> {
        let mut cmd = Command::new(&self.bin);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }
        let filter = format!(
            "fps={FPS},scale=w='min(960,iw)':h='min(540,ih)':force_original_aspect_ratio=decrease:flags=fast_bilinear"
        );
        let mut child = cmd
            .args([
                "-nostdin",
                "-hide_banner",
                "-loglevel",
                "error",
                "-max_alloc",
                "134217728",
                "-threads",
                "2",
                "-filter_threads",
                "1",
                "-protocol_whitelist",
                "file",
                "-f",
                self.format,
                "-ss",
                &format!("{:.6}", f64::from(slot) / f64::from(FPS)),
                "-i",
            ])
            .arg(&self.path)
            .args([
                "-map",
                "0:v:0",
                "-an",
                "-sn",
                "-dn",
                "-vf",
                &filter,
                "-threads",
                "1",
                "-c:v",
                "ppm",
                "-f",
                "image2pipe",
                "pipe:1",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .context("无法启动 FFmpeg")?;
        let (tx, frames) = sync_channel(1);
        let stdout = child.stdout.take().expect("piped stdout");
        let stream = Stream {
            child,
            frames,
            next: slot,
        };
        std::thread::Builder::new()
            .name("video-pipe".into())
            .spawn(move || {
                let mut reader = BufReader::new(stdout);
                loop {
                    let image = read_frame(&mut reader);
                    let done = !matches!(image, Ok(Some(_)));
                    if tx.send(image).is_err() || done {
                        break;
                    }
                }
            })?;
        Ok(stream)
    }

    pub(super) fn frame(&mut self, slot: u32, cancel: &AtomicBool) -> Result<Option<RgbaImage>> {
        if self
            .stream
            .as_ref()
            .is_none_or(|s| slot < s.next || slot - s.next > FPS / 2)
        {
            drop(self.stream.take());
            self.stream = Some(self.start(slot)?);
        }
        let stream = self.stream.as_mut().unwrap();
        let start = Instant::now();
        loop {
            ensure!(!cancel.load(Ordering::Acquire), "已停止视频");
            ensure!(start.elapsed() < Duration::from_secs(6), "视频解码超时");
            let image = match stream.frames.recv_timeout(Duration::from_millis(60)) {
                Ok(image) => image?,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => bail!("视频解码中断"),
            };
            let Some(image) = image else {
                // 正常 EOF 与解码进程出错应区分，特别是文件内容与扩展名不匹配的情况。
                while stream.child.try_wait()?.is_none() {
                    ensure!(
                        start.elapsed() < Duration::from_secs(6) && !cancel.load(Ordering::Acquire),
                        "视频解码超时"
                    );
                    std::thread::sleep(Duration::from_millis(5));
                }
                ensure!(stream.child.wait()?.success(), "无法解码该视频");
                return Ok(None);
            };
            stream.next += 1;
            if stream.next > slot {
                return Ok(Some(image));
            }
        }
    }
}

// PPM 逐帧自带尺寸，无需额外启动 ffprobe。解码后直接转成 GPUI 使用的 BGRA。
fn read_frame(reader: &mut impl BufRead) -> Result<Option<RgbaImage>> {
    if reader.fill_buf()?.is_empty() {
        return Ok(None);
    }
    let mut header = String::with_capacity(64);
    let mut limited = reader.by_ref().take(128);
    for _ in 0..3 {
        limited.read_line(&mut header)?;
    }
    let mut words = header.split_whitespace();
    ensure!(words.next() == Some("P6"), "视频帧格式错误");
    let w = words.next().context("无视频宽度")?.parse::<u32>()?;
    let h = words.next().context("无视频高度")?.parse::<u32>()?;
    ensure!(
        words.next() == Some("255")
            && words.next().is_none()
            && w > 0
            && h > 0
            && u64::from(w) * u64::from(h) <= MAX_PIXELS,
        "视频帧尺寸错误"
    );
    let count = (w * h) as usize;
    let mut raw = vec![0; count * 4];
    reader.read_exact(&mut raw[..count * 3])?;
    for i in (0..count).rev() {
        let [r, g, b] = [raw[i * 3], raw[i * 3 + 1], raw[i * 3 + 2]];
        raw[i * 4..i * 4 + 4].copy_from_slice(&[b, g, r, 255]);
    }
    Ok(RgbaImage::from_raw(w, h, raw))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pipe_preserves_colour_and_boundaries() {
        let mut bytes =
            b"P6\n2 1\n255\n\x01\x03\x02\x04\x05\x06P6\n1 1\n255\n\x11\x21\x31".as_slice();
        assert_eq!(
            read_frame(&mut bytes).unwrap().unwrap().as_raw(),
            &[2, 3, 1, 255, 6, 5, 4, 255]
        );
        assert_eq!(
            read_frame(&mut bytes).unwrap().unwrap().as_raw(),
            &[49, 33, 17, 255]
        );
        assert!(read_frame(&mut bytes).unwrap().is_none());
        assert!(read_frame(&mut b"P6\n4294967295 4000\n255\n".as_slice()).is_err());
    }
}
