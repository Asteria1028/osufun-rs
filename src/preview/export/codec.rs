//! 离屏导出。录像帧以固定帧率喂给 FFmpeg，编码速度与显示器刷新率无关。
//! 同一时刻只有一张 RGBA 画布在渲染线程和写入线程之间转移所有权。

use anyhow::{Context, Result, anyhow, bail, ensure};
use resvg::tiny_skia::Pixmap;
use std::{
    fs::{self, File},
    io::{self, Read, Seek, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{RecvTimeoutError, sync_channel},
    },
    thread,
    time::{Duration, Instant},
};
use tempfile::TempPath;

const POLL: Duration = Duration::from_millis(25);
const PROBE: Duration = Duration::from_secs(12);
const WRITE: Duration = Duration::from_secs(30);
const FINALIZE: Duration = Duration::from_secs(90);

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(crate) enum Codec {
    #[default]
    H264,
    Hevc,
    Av1,
}

impl Codec {
    pub const ALL: [Self; 3] = [Self::H264, Self::Hevc, Self::Av1];

    pub fn label(self) -> &'static str {
        match self {
            Self::H264 => "H.264",
            Self::Hevc => "HEVC",
            Self::Av1 => "AV1",
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(crate) enum Encoder {
    #[default]
    Auto,
    Software,
    Nvenc,
    Qsv,
    Amf,
}

impl Encoder {
    pub const ALL: [Self; 5] = [
        Self::Auto,
        Self::Software,
        Self::Nvenc,
        Self::Qsv,
        Self::Amf,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "自动",
            Self::Software => "软件",
            Self::Nvenc => "NVENC",
            Self::Qsv => "QSV",
            Self::Amf => "AMF",
        }
    }
}

pub(super) struct Spec<'a> {
    pub target: &'a Path,
    pub wav: Option<&'a Path>,
    pub ffmpeg: &'a Path,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub frames: u64,
    pub codec: Codec,
    pub encoder: Encoder,
    pub cancel: &'a AtomicBool,
}

fn check(cancel: &AtomicBool) -> Result<()> {
    ensure!(!cancel.load(Ordering::Acquire), "已取消导出");
    Ok(())
}

fn local(path: &Path) -> Result<PathBuf> {
    let path = std::path::absolute(path)?;
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        ensure!(
            matches!(path.components().next(),Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_)|Prefix::VerbatimDisk(_))),
            "请选择本机磁盘中的文件"
        );
    }
    Ok(path)
}

fn vacant_target(target: &Path) -> Result<()> {
    ensure!(
        target
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("mp4")),
        "请选择 MP4 文件名"
    );
    // 断开的符号链接也占用文件名，不能按目标不存在处理。
    match fs::symlink_metadata(target) {
        Ok(_) => bail!("目标文件已存在，请更换文件名"),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e).context("无法检查导出路径"),
    }
}

/// 任务出队后在后台检查，尽早发现排队期间出现的同名文件。
/// 预检不会创建或预留目标，编码前和最终写入时仍需再次防止覆盖。
pub(crate) fn preflight_target(target: &Path) -> Result<()> {
    let target = local(target)?;
    vacant_target(&target)?;
    let parent = target.parent().context("请选择导出目录")?;
    let meta = fs::metadata(parent).context("无法访问导出目录")?;
    ensure!(meta.is_dir(), "请选择有效的导出目录");
    Ok(())
}

fn ffmpeg_command(path: &Path) -> Command {
    let mut cmd = Command::new(path);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    cmd.args([
        "-hide_banner",
        "-nostdin",
        "-nostats",
        "-loglevel",
        "error",
        "-xerror",
        "-n",
    ]);
    cmd
}

impl Spec<'_> {
    fn validate(&self) -> Result<()> {
        check(self.cancel)?;
        ensure!(
            (2..=4096).contains(&self.width)
                && (2..=4096).contains(&self.height)
                && self.width.is_multiple_of(2)
                && self.height.is_multiple_of(2)
                && self.width * self.height <= 4096 * 2160,
            "请选择不超过 4K 的偶数宽高"
        );
        ensure!(
            (1..=240).contains(&self.fps)
                && (1..=u64::from(self.fps) * 86400).contains(&self.frames),
            "导出帧率或时长无效"
        );
        vacant_target(self.target)?;
        ensure!(self.ffmpeg.is_file(), "未找到 FFmpeg，请检查导出设置");
        #[cfg(windows)]
        ensure!(
            self.ffmpeg
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("exe")),
            "请选择本机 FFmpeg 程序"
        );
        if let Some(path) = self.wav {
            let meta = fs::symlink_metadata(path).context("无法访问导出音轨")?;
            ensure!(meta.is_file() && meta.len() > 0, "导出音轨不可用");
        }
        Ok(())
    }

    fn codecs(&self) -> &'static [&'static str] {
        let all: &'static [&'static str] = match self.codec {
            Codec::H264 => &["h264_nvenc", "h264_qsv", "h264_amf", "libx264"],
            Codec::Hevc => &["hevc_nvenc", "hevc_qsv", "hevc_amf", "libx265"],
            Codec::Av1 => &["av1_nvenc", "av1_qsv", "av1_amf", "libsvtav1", "libaom-av1"],
        };
        match self.encoder {
            Encoder::Auto => all,
            Encoder::Software => &all[3..],
            Encoder::Nvenc => &all[..1],
            Encoder::Qsv => &all[1..2],
            Encoder::Amf => &all[2..3],
        }
    }

    fn profiles(&self) -> impl Iterator<Item = Profile> {
        self.codecs().iter().flat_map(|&codec| {
            let default = Profile {
                codec,
                compact: false,
            };
            // 部分老显卡不支持 HEVC B 帧。先验证低占用参数，不支持时仍可试用
            // 同一编码器的默认参数，手动选择硬件时不偷偷切换到其他后端。
            codec
                .ends_with("_nvenc")
                .then_some(Profile {
                    codec,
                    compact: true,
                })
                .into_iter()
                .chain(std::iter::once(default))
        })
    }

    fn command(&self, work: &Path, profile: Profile, probe: bool) -> Command {
        let codec = profile.codec;
        let mut cmd = ffmpeg_command(self.ffmpeg);
        // 只传入固定格式的原始帧和本次生成的本机 WAV，不允许协议重定向、
        // 播放列表或从命令行解析用户提供的片段。输出名固定且位于私有临时目录。
        cmd.current_dir(work)
            .args([
                "-max_alloc",
                "268435456",
                "-filter_threads",
                "1",
                "-threads:v",
                "1",
                "-protocol_whitelist",
                "pipe",
                "-f",
                "rawvideo",
                "-pixel_format",
                "rgba",
                "-video_size",
            ])
            .arg(format!("{}x{}", self.width, self.height))
            .arg("-framerate")
            .arg(self.fps.to_string())
            .args(["-i", "pipe:0"]);
        if let Some(wav) = self.wav.filter(|_| !probe) {
            cmd.args([
                "-protocol_whitelist",
                "file",
                "-threads:a",
                "1",
                "-f",
                "wav",
                "-i",
            ])
            .arg(wav)
            .args([
                "-map",
                "0:v:0",
                "-map",
                "1:a:0",
                "-c:a",
                "aac",
                "-b:a",
                "192k",
                "-threads:a",
                "1",
                "-ac",
                "2",
                "-af",
                "apad",
                "-t",
            ])
            .arg(format!("{:.9}", self.frames as f64 / f64::from(self.fps)));
        } else {
            cmd.args(["-map", "0:v:0", "-an"]);
        }
        cmd.args([
            "-sn",
            "-dn",
            "-map_metadata",
            "-1",
            "-map_chapters",
            "-1",
            "-vf",
            "scale=out_color_matrix=bt709:out_range=tv,setsar=1",
            "-colorspace",
            "bt709",
            "-color_trc",
            "bt709",
            "-color_primaries",
            "bt709",
            "-c:v",
            codec,
            "-threads:v",
            "2",
            "-g",
        ])
        .arg((self.fps * 2).to_string())
        .args([
            "-pix_fmt",
            if codec.starts_with("lib") {
                "yuv420p"
            } else {
                "nv12"
            },
        ]);
        if profile.compact {
            // NVENC 会按连续 B 帧数提高内部最小缓冲数量，仅设置 surfaces 不足以降内存。
            cmd.args(["-bf", "1", "-surfaces", "8", "-delay", "4"]);
        }
        match codec {
            "libx264" => cmd.args([
                "-preset",
                "veryfast",
                "-crf",
                "18",
                "-x264-params",
                // 一张 1080p 图就需要多份引用帧。缩短预读，同时保留一个 B 帧以控制体积。
                "rc-lookahead=3:ref=1:bframes=1",
            ]),
            "libx265" => cmd.args([
                "-preset",
                "veryfast",
                "-crf",
                "22",
                "-x265-params",
                "pools=2:frame-threads=1:rc-lookahead=8:bframes=3:log-level=error",
            ]),
            "libsvtav1" => cmd.args(["-preset", "10", "-crf", "29", "-svtav1-params", "lp=2"]),
            "libaom-av1" => cmd.args([
                "-cpu-used",
                "8",
                "-row-mt",
                "1",
                "-crf",
                "30",
                "-b:v",
                "0",
                "-lag-in-frames",
                "4",
            ]),
            _ => {
                let pixels = u64::from(self.width) * u64::from(self.height) * u64::from(self.fps);
                let rate = pixels / if self.codec == Codec::H264 { 8 } else { 12 };
                cmd.arg("-b:v")
                    .arg(rate.clamp(800_000, 125_000_000).to_string())
            }
        };
        if self.codec == Codec::Hevc {
            cmd.args(["-tag:v", "hvc1"]);
        }
        cmd.args([
            "-movflags",
            "+faststart",
            "-f",
            "mp4",
            if probe { "probe.mp4" } else { "render.mp4" },
        ])
        .stdout(Stdio::null());
        cmd
    }
}

struct Process {
    child: Child,
    errors: File,
    finished: bool,
}

impl Process {
    fn spawn(cmd: &mut Command, work: &Path) -> Result<Self> {
        // 错误输出不能堵塞管道。只在失败后读取有限片段，路径不进入错误提示。
        let errors = tempfile::tempfile_in(work)?;
        let child = cmd
            .stderr(errors.try_clone()?)
            .spawn()
            .context("无法启动 FFmpeg")?;
        Ok(Self {
            child,
            errors,
            finished: false,
        })
    }

    fn error(&mut self) -> anyhow::Error {
        let mut bytes = [0; 4096];
        let _ = self.errors.rewind();
        let n = self.errors.read(&mut bytes).unwrap_or(0);
        let text = String::from_utf8_lossy(&bytes[..n]).to_ascii_lowercase();
        if text.contains("no space left") || text.contains("disk full") {
            anyhow!("导出磁盘空间不足")
        } else if text.contains("unknown encoder") || text.contains("encoder not found") {
            anyhow!("本机 FFmpeg 未包含所选编码器")
        } else if text.contains("permission denied") {
            anyhow!("没有权限写入视频，请更换导出目录")
        } else {
            anyhow!("编码失败，请检查驱动、编码格式与分辨率，或尝试软件 H.264")
        }
    }

    fn wait(&mut self, cancel: &AtomicBool, timeout: Duration) -> Result<()> {
        let start = Instant::now();
        loop {
            check(cancel)?;
            if let Some(status) = self.child.try_wait()? {
                self.finished = true;
                return if status.success() {
                    Ok(())
                } else {
                    Err(self.error())
                };
            }
            ensure!(start.elapsed() < timeout, "视频编码器长时间没有响应");
            thread::sleep(POLL);
        }
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        if !self.finished {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

#[derive(Clone, Copy)]
struct Profile {
    codec: &'static str,
    compact: bool,
}

fn select(spec: &Spec<'_>, work: &Path) -> Result<Profile> {
    // 支持列表只能说明 FFmpeg 编译过某种后端。用相同参数实际编码一张空帧，
    // 才能发现本机缺少驱动、显卡或不支持目标尺寸。探测不消耗用户的渲染帧。
    let mut last = None;
    for profile in spec.profiles() {
        check(spec.cancel)?;
        let mut input = tempfile::tempfile_in(work)?;
        input.set_len(u64::from(spec.width) * u64::from(spec.height) * 4)?;
        input.rewind()?;
        let mut cmd = spec.command(work, profile, true);
        let mut process = Process::spawn(cmd.stdin(input), work)?;
        let result = process.wait(spec.cancel, PROBE);
        drop(process);
        check(spec.cancel)?;
        let output = work.join("probe.mp4");
        let valid = output.metadata().is_ok_and(|m| m.is_file() && m.len() > 0);
        if output.try_exists()? {
            fs::remove_file(output)?;
        }
        if result.is_ok() && valid {
            return Ok(profile);
        }
        last = result.err();
    }
    Err(last.unwrap_or_else(|| anyhow!("当前设备没有可用的视频编码器")))
}

fn stream(
    spec: &Spec<'_>,
    mut sink: impl Write + Send + 'static,
    mut fill: impl FnMut(u64, &mut Pixmap) -> Result<()>,
) -> Result<()> {
    let mut pixels = Pixmap::new(spec.width, spec.height).context("无法创建导出画布")?;
    let (tx, frames) = sync_channel::<Pixmap>(1);
    let (done, rx) = sync_channel(1);
    // FFmpeg 不再读取输入时，系统管道上的 write_all 可能永久阻塞。
    // 写线程独占管道，调用方仍可响应取消，退出时由 Process 关闭子进程。
    let worker = thread::Builder::new()
        .name("video-encode-pipe".into())
        .spawn(move || {
            for frame in frames {
                let result = sink.write_all(frame.data()).map(|_| frame);
                let failed = result.is_err();
                if done.send(result).is_err() || failed {
                    break;
                }
            }
        })?;
    for index in 0..spec.frames {
        check(spec.cancel)?;
        fill(index, &mut pixels)?;
        check(spec.cancel)?;
        ensure!(
            pixels.width() == spec.width && pixels.height() == spec.height,
            "导出画布尺寸发生变化"
        );
        tx.send(pixels).map_err(|_| anyhow!("编码器输入已经关闭"))?;
        let start = Instant::now();
        pixels = loop {
            check(spec.cancel)?;
            match rx.recv_timeout(POLL) {
                Ok(result) => break result.context("视频帧写入失败")?,
                Err(RecvTimeoutError::Disconnected) => bail!("视频编码器已停止接收数据"),
                Err(RecvTimeoutError::Timeout) => {
                    ensure!(start.elapsed() < WRITE, "视频编码器长时间没有响应")
                }
            }
        };
    }
    drop(tx);
    worker.join().map_err(|_| anyhow!("视频帧写入异常"))?;
    Ok(())
}

pub(super) fn encode(
    spec: Spec<'_>,
    fill: impl FnMut(u64, &mut Pixmap) -> Result<()>,
) -> Result<()> {
    check(spec.cancel)?;
    let target = local(spec.target)?;
    let ffmpeg = local(spec.ffmpeg)?;
    let wav = spec.wav.map(local).transpose()?;
    let spec = Spec {
        target: &target,
        ffmpeg: &ffmpeg,
        wav: wav.as_deref(),
        ..spec
    };
    spec.validate()?;
    let parent = target.parent().context("请选择导出目录")?;
    let work = tempfile::Builder::new()
        .prefix(".osufun-export-")
        .tempdir_in(parent)
        .context("无法在导出目录创建临时文件")?;
    let profile = select(&spec, work.path())?;
    let mut cmd = spec.command(work.path(), profile, false);
    let mut process = Process::spawn(cmd.stdin(Stdio::piped()), work.path())?;
    let input = process.child.stdin.take().context("无法连接视频编码器")?;
    if let Err(err) = stream(&spec, input, fill) {
        check(spec.cancel)?;
        if err
            .downcast_ref::<io::Error>()
            .is_some_and(|e| e.kind() == io::ErrorKind::BrokenPipe)
        {
            return Err(process.error());
        }
        return Err(err);
    }
    process.wait(spec.cancel, FINALIZE)?;
    drop(process);
    publish(work.path().join("render.mp4"), &target, spec.cancel)
}

fn publish(path: PathBuf, target: &Path, cancel: &AtomicBool) -> Result<()> {
    let mut header = [0; 12];
    File::open(&path)?
        .read_exact(&mut header)
        .context("导出结果为空")?;
    ensure!(&header[4..8] == b"ftyp", "编码器未生成有效的 MP4");
    check(cancel)?;
    // 直到编码成功，用户指定的路径都保持原样。此处再次禁止覆盖，
    // 即使导出期间另一个任务刚好创建了同名文件，也只丢弃本次临时结果。
    TempPath::try_from_path(path)?
        .persist_noclobber(target)
        .map_err(|e| {
            if e.error.kind() == io::ErrorKind::AlreadyExists {
                anyhow!("导出期间已出现同名文件，请更换文件名")
            } else {
                anyhow!("无法保存视频，请检查导出目录权限与磁盘空间")
            }
        })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{env, sync::Arc};

    fn sample<'a>(ffmpeg: &'a Path, target: &'a Path, cancel: &'a AtomicBool) -> Spec<'a> {
        Spec {
            target,
            wav: None,
            ffmpeg,
            width: 320,
            height: 180,
            fps: 30,
            frames: 12,
            codec: Codec::H264,
            encoder: Encoder::Software,
            cancel,
        }
    }

    fn draw(n: u64, image: &mut Pixmap) -> Result<()> {
        image.fill(resvg::tiny_skia::Color::from_rgba8(n as u8, 128, 55, 255));
        Ok(())
    }

    #[test]
    fn silent_frames_are_in_order_and_reuse_the_canvas() -> Result<()> {
        let cancel = AtomicBool::new(false);
        let mut spec = sample(Path::new("unused"), Path::new("unused.mp4"), &cancel);
        spec.width = 16;
        spec.height = 8;
        let mut sink = tempfile::tempfile()?;
        let mut address = None;
        stream(&spec, sink.try_clone()?, |index, image| {
            let ptr = image.data().as_ptr();
            assert_eq!(ptr, *address.get_or_insert(ptr));
            draw(index, image)
        })?;
        sink.rewind()?;
        let mut bytes = Vec::new();
        sink.read_to_end(&mut bytes)?;
        assert_eq!(bytes.len(), 16 * 8 * 4 * spec.frames as usize);
        for (n, frame) in bytes.as_chunks::<{ 16 * 8 * 4 }>().0.iter().enumerate() {
            assert!(
                frame
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .all(|p| *p == [n as u8, 128, 55, 255])
            );
        }
        Ok(())
    }

    #[test]
    fn compact_nvenc_is_probed_as_rendered_and_has_a_driver_default_fallback() {
        let flag = AtomicBool::new(false);
        let here = Path::new(".");
        let mut spec = sample(here, here, &flag);
        for codec in Codec::ALL {
            spec.codec = codec;
            spec.encoder = Encoder::Nvenc;
            let profiles = spec.profiles().collect::<Vec<_>>();
            assert_eq!(profiles.len(), 2);
            assert_eq!(profiles[0].codec, profiles[1].codec);
            for probe in [true, false] {
                for profile in &profiles {
                    let cmd = spec.command(here, *profile, probe);
                    let args = cmd.get_args().collect::<Vec<_>>();
                    for key in ["-bf", "-surfaces", "-delay"] {
                        assert_eq!(args.iter().any(|a| *a == key), profile.compact);
                    }
                }
            }
            spec.encoder = Encoder::Software;
            assert!(spec.profiles().all(|p| !p.compact));
        }
    }

    #[test]
    fn cancellation_does_not_wait_for_a_blocked_pipe() {
        struct Stall(Arc<AtomicBool>, std::sync::mpsc::Receiver<()>);
        impl Write for Stall {
            fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
                self.0.store(true, Ordering::Release);
                let _ = self.1.recv_timeout(Duration::from_secs(3));
                Ok(buf.len())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let spec = sample(Path::new("unused"), Path::new("unused.mp4"), &cancel);
        let (release, wait) = sync_channel(1);
        let err = stream(&spec, Stall(cancel.clone(), wait), draw).unwrap_err();
        assert!(err.to_string().contains("取消"));
        release.send(()).expect("写线程应仍在等待读取端释放管道");
    }

    #[test]
    fn preflight_rechecks_a_queued_path_without_reserving_it() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let target = dir.path().join("clip.MP4");
        preflight_target(&target)?;
        assert_eq!(fs::read_dir(dir.path())?.count(), 0);
        assert!(preflight_target(&target.with_extension("txt")).is_err());
        assert!(preflight_target(&dir.path().join("missing/clip.mp4")).is_err());

        // 保存对话框完成后，另一项导出先写入了同名文件。
        fs::write(&target, b"existing")?;
        let err = preflight_target(&target).unwrap_err();
        assert!(err.to_string().contains("已存在"));
        assert_eq!(fs::read(&target)?, b"existing");
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn preflight_rejects_a_dangling_link() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let target = dir.path().join("clip.mp4");
        std::os::unix::fs::symlink("missing.mp4", &target)?;
        assert!(preflight_target(&target).is_err());
        assert!(target.is_symlink());
        Ok(())
    }

    #[test]
    fn size_limits_codec_choices_and_existing_target() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("video.mp4");
        let exe = env::current_exe()?;
        let cancel = AtomicBool::new(false);
        let mut spec = sample(&exe, &file, &cancel);
        spec.validate()?;
        spec.width = 319;
        assert!(spec.validate().is_err());
        spec.width = u32::MAX;
        assert!(spec.validate().is_err());
        spec.width = 320;
        spec.frames = 0;
        assert!(spec.validate().is_err());
        spec.frames = 1;
        for codec in Codec::ALL {
            spec.codec = codec;
            spec.encoder = Encoder::Auto;
            let auto = spec.codecs();
            spec.encoder = Encoder::Software;
            assert!(auto.ends_with(spec.codecs()));
            for encoder in [Encoder::Nvenc, Encoder::Qsv, Encoder::Amf] {
                spec.encoder = encoder;
                assert_eq!(spec.codecs().len(), 1);
                assert!(auto.contains(&spec.codecs()[0]));
            }
        }
        fs::write(&file, b"existing")?;
        assert!(spec.validate().is_err());
        let stage = dir.path().join("temp.mp4");
        fs::write(&stage, b"\0\0\0\x14ftypisom")?;
        assert!(publish(stage, &file, &cancel).is_err());
        assert_eq!(fs::read(&file)?, b"existing");
        Ok(())
    }

    // 比视频短的双声道静音，验证补静音并按帧数截断。测试不读取本机曲库。
    fn silent_wav(path: &Path) -> Result<()> {
        let len = 4410_u32 * 4;
        let mut file = File::create(path)?;
        file.write_all(b"RIFF")?;
        file.write_all(&(len + 36).to_le_bytes())?;
        file.write_all(b"WAVEfmt \x10\0\0\0\x01\0\x02\0")?;
        file.write_all(&44100_u32.to_le_bytes())?;
        file.write_all(&(44100_u32 * 4).to_le_bytes())?;
        file.write_all(b"\x04\0\x10\0data")?;
        file.write_all(&len.to_le_bytes())?;
        file.set_len(u64::from(len + 44))?;
        Ok(())
    }

    fn decode_size(ffmpeg: &Path, file: &Path, options: &[&str]) -> Result<u64> {
        let mut cmd = ffmpeg_command(ffmpeg);
        let dir = file.parent().unwrap();
        let output = tempfile::tempfile_in(dir)?;
        cmd.current_dir(dir)
            .args([
                "-protocol_whitelist",
                "file",
                "-threads",
                "1",
                "-f",
                "mov",
                "-i",
            ])
            .arg(file)
            .args(options)
            .arg("pipe:1")
            .stdout(output.try_clone()?);
        let mut process = Process::spawn(&mut cmd, dir)?;
        process.wait(&AtomicBool::new(false), PROBE)?;
        Ok(output.metadata()?.len())
    }

    #[test]
    #[ignore = "需要 PATH 中的 FFmpeg，使用合成画面与静音音轨"]
    fn local_export_codec() -> Result<()> {
        let exe = if cfg!(windows) {
            "ffmpeg.exe"
        } else {
            "ffmpeg"
        };
        let ffmpeg = env::split_paths(&env::var_os("PATH").unwrap_or_default())
            .filter(|p| p.is_absolute())
            .map(|p| p.join(exe))
            .find(|p| p.is_file())
            .context("未找到 FFmpeg")?;
        let dir = tempfile::tempdir()?;
        let audio = dir.path().join("静音 track.wav");
        silent_wav(&audio)?;
        let cancel = AtomicBool::new(false);
        for with_audio in [false, true] {
            let video = dir.path().join(format!("离屏 {with_audio}.mp4"));
            let mut spec = sample(&ffmpeg, &video, &cancel);
            if with_audio {
                spec.wav = Some(&audio);
            } else {
                spec.encoder = Encoder::Auto;
            }
            let mut calls = 0;
            encode(spec, |n, image| {
                assert_eq!(calls, n);
                calls += 1;
                draw(n, image)
            })?;
            assert_eq!(calls, 12);
            let frames = decode_size(
                &ffmpeg,
                &video,
                &[
                    "-map", "0:v:0", "-pix_fmt", "rgba", "-threads", "1", "-f", "rawvideo",
                ],
            )?;
            assert_eq!(frames, 320 * 180 * 4 * 12);
            if with_audio {
                let pcm = decode_size(
                    &ffmpeg,
                    &video,
                    &["-map", "0:a:0", "-ac", "2", "-ar", "44100", "-f", "s16le"],
                )?;
                assert!(pcm.abs_diff(17640 * 4) <= 1024 * 4);
            }
        }
        let cancelled = dir.path().join("cancelled.mp4");
        let result = encode(sample(&ffmpeg, &cancelled, &cancel), |n, image| {
            cancel.store(n == 2, Ordering::Release);
            draw(n, image)
        });
        assert!(result.unwrap_err().to_string().contains("取消"));
        assert!(!cancelled.exists());
        assert_eq!(fs::read_dir(dir.path())?.count(), 3);
        Ok(())
    }
}
