//! 离屏导出。录像帧以固定帧率喂给 FFmpeg，编码速度与显示器刷新率无关。
//! CPU 路径复用一张 RGBA 画布，GPU 路径交替使用两块 NV12 数据，写入速度决定背压。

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

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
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

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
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

#[derive(Clone, Copy)]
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
    pub encoding: super::Encoding,
    pub cancel: &'a AtomicBool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Format {
    Rgba,
    Nv12,
}

impl Format {
    fn bytes(self, spec: &Spec<'_>) -> usize {
        let area = spec.width as usize * spec.height as usize;
        match self {
            Self::Rgba => area * 4,
            Self::Nv12 => area * 3 / 2,
        }
    }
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
        self.encoding.validate()?;
        ensure!(
            (2..=4096).contains(&self.width)
                && (2..=4096).contains(&self.height)
                && self.width.is_multiple_of(2)
                && self.height.is_multiple_of(2)
                && self.width * self.height <= 4096 * 2160,
            "请选择不超过 4K 的偶数宽高"
        );
        ensure!(
            (1..=360).contains(&self.fps)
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

    fn compression(&self, cmd: &mut Command, codec: &str) {
        use super::Speed;
        let tuning = self.encoding;
        let speed = match tuning.speed {
            Speed::Fast => 0,
            Speed::Balanced => 1,
            Speed::Quality => 2,
        };
        let mbps = u64::from(tuning.mbps) * 1_000_000;
        let quality = tuning.quality;
        let rate = |cmd: &mut Command, default: u8| {
            if mbps > 0 {
                cmd.arg("-b:v").arg(mbps.to_string());
            } else {
                cmd.arg("-crf")
                    .arg(if quality == 0 { default } else { quality }.to_string());
            }
        };
        match codec {
            "libx264" | "libx265" => {
                cmd.args(["-preset", ["ultrafast", "veryfast", "medium"][speed]]);
                if codec == "libx264" {
                    // 限制预读，尤其是同时持有多张 4K 参考帧时。
                    cmd.args(["-x264-params", "rc-lookahead=3:ref=1:bframes=1"]);
                    rate(cmd, 18);
                } else {
                    cmd.args([
                        "-x265-params",
                        "pools=2:frame-threads=1:rc-lookahead=8:bframes=3:log-level=error",
                    ]);
                    rate(cmd, 22);
                }
            }
            "libsvtav1" => {
                cmd.args([
                    "-preset",
                    ["12", "10", "6"][speed],
                    "-svtav1-params",
                    "lp=2",
                ]);
                rate(cmd, 29);
            }
            "libaom-av1" => {
                cmd.args([
                    "-cpu-used",
                    ["8", "8", "5"][speed],
                    "-row-mt",
                    "1",
                    "-lag-in-frames",
                    "4",
                ]);
                if mbps == 0 {
                    cmd.args(["-b:v", "0"]);
                }
                rate(cmd, 30);
            }
            _ => {
                let nv = codec.ends_with("_nvenc");
                let intel = codec.ends_with("_qsv");
                if nv {
                    cmd.args(["-preset", ["p1", "p4", "p7"][speed]]);
                } else if intel {
                    cmd.args(["-preset", ["veryfast", "medium", "veryslow"][speed]]);
                } else if codec.ends_with("_amf") {
                    cmd.args(["-quality", ["speed", "balanced", "quality"][speed]]);
                }
                if mbps > 0 {
                    cmd.arg("-b:v").arg(mbps.to_string());
                } else if quality > 0 && nv {
                    cmd.args(["-rc", "vbr", "-b:v", "0", "-cq"])
                        .arg(quality.to_string());
                } else if quality > 0 && intel {
                    cmd.arg("-global_quality").arg(quality.to_string());
                } else if quality > 0 && codec.ends_with("_amf") {
                    let level = quality.to_string();
                    cmd.args(["-rc", "cqp", "-qp_i", &level, "-qp_p", &level]);
                } else {
                    let pixels =
                        u64::from(self.width) * u64::from(self.height) * u64::from(self.fps);
                    let rate = pixels / if self.codec == Codec::H264 { 8 } else { 12 };
                    cmd.arg("-b:v")
                        .arg(rate.clamp(800_000, 125_000_000).to_string());
                }
            }
        }
    }

    fn command(&self, work: &Path, profile: Profile, probe: bool, format: Format) -> Command {
        let codec = profile.codec;
        let mut cmd = ffmpeg_command(self.ffmpeg);
        // 只传入固定格式的原始帧和本次生成的本机 WAV，不允许协议重定向、
        // 播放列表或从命令行解析用户提供的片段。输出名固定且位于私有临时目录。
        cmd.current_dir(work).args([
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
        ]);
        match format {
            Format::Rgba => cmd.arg("rgba"),
            // 着色器已执行 BT.709 的有限范围变换，不能让 FFmpeg 再压一次黑白电平。
            Format::Nv12 => cmd.args(["nv12", "-color_range", "tv", "-colorspace", "bt709"]),
        };
        cmd.args([
            "-color_primaries",
            "bt709",
            "-color_trc",
            "bt709",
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
            match format {
                Format::Rgba => "scale=out_color_matrix=bt709:out_range=tv,setsar=1",
                Format::Nv12 => "setsar=1",
            },
            "-color_range",
            "tv",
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
        self.compression(&mut cmd, codec);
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

fn select(spec: &Spec<'_>, work: &Path, format: Format) -> Result<Profile> {
    // 支持列表只能说明 FFmpeg 编译过某种后端。用相同参数实际编码一张空帧，
    // 才能发现本机缺少驱动、显卡或不支持目标尺寸。探测不消耗用户的渲染帧。
    let mut last = None;
    for profile in spec.profiles() {
        check(spec.cancel)?;
        let mut input = tempfile::tempfile_in(work)?;
        input.set_len(format.bytes(spec) as u64)?;
        input.rewind()?;
        let mut cmd = spec.command(work, profile, true, format);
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
    sink: impl Write + Send + 'static,
    mut fill: impl FnMut(u64, &mut Pixmap) -> Result<()>,
) -> Result<()> {
    let pixels = Pixmap::new(spec.width, spec.height).context("无法创建导出画布")?;
    pump(spec, sink, vec![pixels], Pixmap::data, |i, pixels| {
        fill(i, pixels)?;
        ensure!(
            pixels.width() == spec.width && pixels.height() == spec.height,
            "导出画布尺寸发生变化"
        );
        Ok(())
    })
}

/// 最多一帧正在写入。第二块缓冲允许渲染线程并行取回下一帧，永远不阻塞在 send 上。
fn pump<T: Send + 'static>(
    spec: &Spec<'_>,
    mut sink: impl Write + Send + 'static,
    mut free: Vec<T>,
    bytes: fn(&T) -> &[u8],
    mut fill: impl FnMut(u64, &mut T) -> Result<()>,
) -> Result<()> {
    let (tx, frames) = sync_channel::<T>(1);
    let (done, rx) = sync_channel(1);
    // FFmpeg 不再读取输入时，系统管道上的 write_all 可能永久阻塞。
    // 写线程独占管道，调用方仍可响应取消，退出时由 Process 关闭子进程。
    let worker = thread::Builder::new()
        .name("video-encode-pipe".into())
        .spawn(move || {
            for frame in frames {
                let result = sink.write_all(bytes(&frame)).map(|_| frame);
                let failed = result.is_err();
                if done.send(result).is_err() || failed {
                    break;
                }
            }
        })?;
    let receive = || -> Result<T> {
        let start = Instant::now();
        loop {
            check(spec.cancel)?;
            match rx.recv_timeout(POLL) {
                Ok(result) => return result.context("视频帧写入失败"),
                Err(RecvTimeoutError::Disconnected) => bail!("视频编码器已停止接收数据"),
                Err(RecvTimeoutError::Timeout) => {
                    ensure!(start.elapsed() < WRITE, "视频编码器长时间没有响应")
                }
            }
        }
    };
    let mut pending = false;
    for index in 0..spec.frames {
        check(spec.cancel)?;
        let mut pixels = match free.pop() {
            Some(next) => next,
            None => {
                pending = false;
                receive()?
            }
        };
        fill(index, &mut pixels)?;
        if pending {
            free.push(receive()?);
        }
        check(spec.cancel)?;
        tx.send(pixels).map_err(|_| anyhow!("编码器输入已经关闭"))?;
        pending = true;
    }
    if pending {
        receive()?;
    }
    drop(tx);
    worker.join().map_err(|_| anyhow!("视频帧写入异常"))?;
    Ok(())
}

pub(super) fn encode(
    spec: Spec<'_>,
    fill: impl FnMut(u64, &mut Pixmap) -> Result<()>,
) -> Result<()> {
    encode_with(spec, Format::Rgba, |spec, input| stream(spec, input, fill))
}

pub(super) fn encode_nv12(
    spec: Spec<'_>,
    mut fill: impl FnMut(u64, &mut [u8]) -> Result<()>,
) -> Result<()> {
    encode_with(spec, Format::Nv12, |spec, input| {
        let free = vec![vec![0; Format::Nv12.bytes(spec)]; 2];
        pump(spec, input, free, Vec::as_slice, |i, bytes| fill(i, bytes))
    })
}

fn encode_with(
    spec: Spec<'_>,
    format: Format,
    send: impl FnOnce(&Spec<'_>, std::process::ChildStdin) -> Result<()>,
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
    let profile = select(&spec, work.path(), format)?;
    let mut cmd = spec.command(work.path(), profile, false, format);
    let mut process = Process::spawn(cmd.stdin(Stdio::piped()), work.path())?;
    let input = process.child.stdin.take().context("无法连接视频编码器")?;
    if let Err(err) = send(&spec, input) {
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
            encoding: Default::default(),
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
                    let cmd = spec.command(here, *profile, probe, Format::Rgba);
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
