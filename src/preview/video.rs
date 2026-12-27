//! 录像背景视频。所有定位基于谱面毫秒，不使用视频播放器的独立时钟。
//! 请求与结果各保留一项，跳转可覆盖旧请求。窗口只保留当前纹理，解码器属于工作线程。
pub(super) mod ffmpeg;
#[cfg(windows)]
mod native;
pub(crate) mod offline;

use super::{Reader, Resources};
use crate::storyboard::Video as Spec;
use anyhow::{Context, Result, bail, ensure};
use async_channel::{Receiver, Sender, TryRecvError};
use gpui_kit::{
    App, Bounds, Corners, IntoElement, RenderImage, Styled, Window, canvas, point, px, size,
};
use image::{Frame, RgbaImage};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};
use tempfile::TempPath;

const FPS: u32 = 24;
const MAX_PIXELS: u64 = 960 * 540;
const MAX_FILE: u64 = 512 * 1024 * 1024;

#[cfg(windows)]
fn scaled(w: u32, h: u32) -> (u32, u32) {
    let ratio = 1f64.min(960. / w as f64).min(540. / h as f64);
    (
        ((w as f64 * ratio).floor() as u32).max(1),
        ((h as f64 * ratio).floor() as u32).max(1),
    )
}

enum Local {
    Library(PathBuf),
    Unpacked(TempPath),
}
impl Local {
    fn path(&self) -> &Path {
        match self {
            Self::Library(p) => p,
            Self::Unpacked(p) => p,
        }
    }
    fn open(source: &Resources, name: &str, ext: &str, cancel: &AtomicBool) -> Result<Self> {
        ensure!(
            matches!(
                ext,
                "mov" | "mp4" | "avi" | "webm" | "mkv" | "wmv" | "m4v" | "flv" | "mpg" | "mpeg"
            ),
            "未知视频格式"
        );
        match source.open()? {
            Reader::Library(files) => {
                // 只信任曲库已有的哈希路径，不把谱面中的名称拼到磁盘路径上。
                let p = files
                    .get(&crate::lazer::music::normalized(name))
                    .context("缺少本机视频")?;
                let path = fs::canonicalize(p).context("缺少本机视频")?;
                let info = path.metadata()?;
                ensure!(
                    info.is_file() && (1..=MAX_FILE).contains(&info.len()),
                    "视频为空或超过 512 MiB"
                );
                Ok(Self::Library(path))
            }
            Reader::Archive(mut zip) => {
                let mut entry = zip.by_name(name).context("谱面包缺少视频")?;
                let len = entry.size();
                ensure!(
                    entry.is_file() && (1..=MAX_FILE).contains(&len),
                    "视频为空或超过 512 MiB"
                );
                // 用随机生成的文件名，保留受限扩展名。分块解压避免整段视频驻留内存。
                let mut file = tempfile::Builder::new()
                    .prefix("osufun-video-")
                    .suffix(&format!(".{ext}"))
                    .tempfile()?;
                let mut buf = vec![0; 128 * 1024];
                let mut total = 0u64;
                loop {
                    ensure!(!cancel.load(Ordering::Acquire), "已取消解压");
                    let n = entry.read(&mut buf)?;
                    if n == 0 {
                        break;
                    }
                    total += n as u64;
                    ensure!(total <= len, "视频长度超过目录记录");
                    file.write_all(&buf[..n])?;
                }
                ensure!(total == len, "视频内容不完整");
                Ok(Self::Unpacked(file.into_temp_path()))
            }
        }
    }
}

enum Backend {
    #[cfg(windows)]
    Native(native::Decoder),
    Command(ffmpeg::Decoder),
}
impl Backend {
    fn open(path: &Path, ext: &str) -> Result<Self> {
        #[cfg(windows)]
        if let Ok(decoder) = native::Decoder::open(path) {
            return Ok(Self::Native(decoder));
        }
        Ok(Self::Command(
            ffmpeg::Decoder::open(path, ext).context("系统不支持该格式，可安装 FFmpeg")?,
        ))
    }
    fn frame(&mut self, slot: u32, cancel: &AtomicBool) -> Result<Option<RgbaImage>> {
        match self {
            #[cfg(windows)]
            Self::Native(d) => d.frame(slot, cancel),
            Self::Command(d) => d.frame(slot, cancel),
        }
    }
}

struct Output {
    slot: u32,
    image: Arc<RenderImage>,
    w: f32,
    h: f32,
}
enum Reply {
    Frame(Output),
    End(u32),
    Failed(String),
}

fn decode(
    source: Resources,
    name: &str,
    cancel: &AtomicBool,
    requests: Receiver<u32>,
    results: &Sender<Reply>,
    ready: &Sender<()>,
) -> Result<()> {
    let ext = name
        .rsplit_once('.')
        .context("无法识别视频类型")?
        .1
        .to_ascii_lowercase();
    let file = Local::open(&source, name, &ext, cancel)?;
    ensure!(!cancel.load(Ordering::Acquire), "已取消视频");
    let mut backend = Backend::open(file.path(), &ext)?;
    while let Ok(slot) = requests.recv_blocking() {
        if cancel.load(Ordering::Acquire) {
            break;
        }
        let image = backend.frame(slot, cancel);
        #[cfg(windows)]
        let image = if image.is_err()
            && matches!(backend, Backend::Native(_))
            && !cancel.load(Ordering::Acquire)
            && let Ok(command) = ffmpeg::Decoder::open(file.path(), &ext)
        {
            backend = Backend::Command(command);
            backend.frame(slot, cancel)
        } else {
            image
        };
        let reply = match image? {
            Some(pixels) => {
                let (w, h) = pixels.dimensions();
                ensure!(
                    w > 0 && h > 0 && u64::from(w) * u64::from(h) <= MAX_PIXELS,
                    "视频帧尺寸无效"
                );
                Reply::Frame(Output {
                    slot,
                    w: w as f32,
                    h: h as f32,
                    image: Arc::new(RenderImage::new(vec![Frame::new(pixels)])),
                })
            }
            None if slot == 0 => bail!("未读到视频帧"),
            None => Reply::End(slot),
        };
        if results.force_send(reply).is_err() {
            break;
        }
        // 只发送唤醒信号，图像始终由 results 这一条通道持有。
        let _ = ready.try_send(());
    }
    Ok(())
}

// 关闭回放无需在 UI 线程等待解码器。但程序退出时，Rust 不会等待分离线程，
// 压缩包解出的视频可能在 TempPath 析构前就被遗留。这里只登记控制通道，
// 不持有帧、源文件或解码器，已结束的任务在下次启动前移除。
struct Pending {
    cancel: Arc<AtomicBool>,
    requests: Sender<u32>,
    finished: mpsc::Receiver<()>,
}

static PENDING: Mutex<Vec<Pending>> = Mutex::new(Vec::new());

pub(crate) fn shutdown() {
    let pending = std::mem::take(&mut *PENDING.lock().unwrap());
    for job in &pending {
        job.cancel.store(true, Ordering::Release);
        job.requests.close();
    }
    // 所有解码器共享一个退出期限，损坏的视频不能让整个程序一直等下去。
    let until = Instant::now() + Duration::from_secs(2);
    for job in pending {
        if let Err(mpsc::RecvTimeoutError::Timeout) = job
            .finished
            .recv_timeout(until.saturating_duration_since(Instant::now()))
        {
            eprintln!("退出时视频解码器未及时关闭");
            break;
        }
    }
}

struct Worker {
    cancel: Arc<AtomicBool>,
    requests: Sender<u32>,
    results: Receiver<Reply>,
    requested: Option<u32>,
    ready: Receiver<()>,
    waiting: Arc<AtomicBool>,
}

impl Worker {
    fn start(source: Resources, name: String) -> Result<Self> {
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let (requests, rx) = async_channel::bounded(1);
        let (tx, results) = async_channel::bounded(1);
        let (pulse, ready) = async_channel::bounded(1);
        let (done, finished) = mpsc::channel();
        std::thread::Builder::new()
            .name("replay-video".into())
            .spawn(move || {
                if let Err(err) = decode(source, &name, &flag, rx, &tx, &pulse) {
                    let _ = tx.force_send(Reply::Failed(err.to_string()));
                    let _ = pulse.try_send(());
                }
                // decode 返回后，解码器和视频临时文件都已释放。
                drop(tx);
                let _ = done.send(());
            })?;
        let mut pending = PENDING.lock().unwrap();
        pending.retain(|job| matches!(job.finished.try_recv(), Err(mpsc::TryRecvError::Empty)));
        pending.push(Pending {
            cancel: cancel.clone(),
            requests: requests.clone(),
            finished,
        });
        Ok(Self {
            cancel,
            requests,
            results,
            requested: None,
            ready,
            waiting: Default::default(),
        })
    }

    fn wake_when_ready<T: 'static>(&self, cx: &mut gpui_kit::Context<T>) {
        if self.waiting.swap(true, Ordering::AcqRel) {
            return;
        }
        let ready = self.ready.clone();
        let waiting = self.waiting.clone();
        let cancel = self.cancel.clone();
        cx.spawn(async move |view, cx| {
            let _ = ready.recv().await;
            waiting.store(false, Ordering::Release);
            if !cancel.load(Ordering::Acquire) {
                let _ = view.update(cx, |_, cx| cx.notify());
            }
        })
        .detach();
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        self.requests.close();
        self.ready.close();
    }
}

#[derive(Default)]
struct State {
    worker: Option<Worker>,
    current: Option<Output>,
    end: Option<u32>,
    error: Option<String>,
}

impl State {
    fn discard(&mut self, cx: &mut App) {
        if let Some(output) = self.current.take() {
            cx.drop_image(output.image, None);
        }
    }
    fn stop(&mut self, cx: &mut App) {
        self.worker = None;
        self.discard(cx);
    }

    fn update(&mut self, video: &Video, slot: u32, cx: &mut App) -> Result<bool> {
        if let Some(worker) = &self.worker {
            // 先清除旧信号再读取结果，避免在两者之间刚到的目标帧丢失唤醒。
            if !worker.waiting.load(Ordering::Acquire) {
                let _ = worker.ready.try_recv();
            }
            match worker.results.try_recv() {
                Ok(Reply::Frame(frame)) => {
                    self.discard(cx);
                    self.current = Some(frame);
                }
                Ok(Reply::End(end)) => self.end = Some(self.end.map_or(end, |prev| prev.min(end))),
                Ok(Reply::Failed(e)) => bail!("{e}"),
                Err(TryRecvError::Closed) => bail!("视频解码已停止"),
                Err(TryRecvError::Empty) => {}
            }
        }
        if self.end.is_some_and(|end| slot >= end) {
            // 保留结束位置，释放解码器和解压文件。回拖到有效范围时再创建工作线程。
            self.stop(cx);
            return Ok(false);
        }
        if self.worker.is_none() {
            self.worker = Some(Worker::start(
                video.source.clone(),
                video.spec.name.clone(),
            )?);
        }
        let worker = self.worker.as_mut().unwrap();
        if worker.requested != Some(slot) {
            worker.requests.force_send(slot).context("视频解码已结束")?;
            worker.requested = Some(slot);
        }
        Ok(self
            .current
            .as_ref()
            .is_none_or(|current| current.slot != slot))
    }
}

pub struct Video {
    spec: Spec,
    source: Resources,
    missing_local: bool,
    state: Mutex<State>,
}

impl Video {
    pub fn new(spec: Spec, source: Resources) -> Self {
        // 谱面可能声明了视频，但本机下载的是无视频包。目录已随回放读取，
        // 只查一次文件名即可，不必每次拖动或切换背景都启动一次解码线程。
        let missing_local = matches!(&source, Resources::Library(files)
            if !files.contains_key(&crate::lazer::music::normalized(&spec.name)));
        Self {
            spec,
            source,
            missing_local,
            state: Mutex::default(),
        }
    }
    pub(crate) fn missing_local(&self) -> bool {
        self.missing_local
    }
    pub fn release(&self, cx: &mut App) {
        let mut state = self.state.lock().unwrap();
        state.discard(cx);
        *state = State::default();
    }
    pub fn error(&self) -> Option<String> {
        if self.missing_local {
            return Some("本机谱面未包含视频，已使用静态背景。".into());
        }
        self.state.lock().unwrap().error.clone()
    }

    pub fn layer<T: 'static>(
        &self,
        position: f32,
        playing: bool,
        window: &mut Window,
        cx: &mut gpui_kit::Context<T>,
    ) -> Option<impl IntoElement + use<T>> {
        if self.missing_local {
            return None;
        }
        let ms = position - self.spec.ms;
        if ms < 0. || !window.is_visible() {
            self.state.lock().unwrap().stop(cx);
            return None;
        }
        let slot = (ms * FPS as f32 / 1000.).floor() as u32;
        let mut state = self.state.lock().unwrap();
        if state.error.is_some() {
            return None;
        }
        match state.update(self, slot, cx) {
            // 播放时由 Playback 的时钟驱动。暂停拖动后等待解码线程通知一次，
            // 不在大视频解压和定位期间按显示器刷新率持续重绘。
            Ok(true) if !playing => {
                if let Some(worker) = &state.worker {
                    worker.wake_when_ready(cx);
                }
            }
            Ok(_) => {}
            Err(e) => {
                state.stop(cx);
                state.error = Some(format!("已回退至静态背景 · {e}"));
                return None;
            }
        }
        // 跳转时宁可暂时展示静态背景，避免上一段视频在目标位置闪回。
        let current = state
            .current
            .as_ref()
            .filter(|frame| frame.slot.abs_diff(slot) <= 4)?;
        let image = current.image.clone();
        let (width, height) = (current.w, current.h);
        let (dx, dy) = (self.spec.x, self.spec.y);
        Some(
            canvas(
                |_, _, _| (),
                move |bounds, _, w, _| {
                    let scale = (f32::from(bounds.size.width) / width)
                        .min(f32::from(bounds.size.height) / height);
                    let unit = f32::from(bounds.size.height) / 480.;
                    let dimensions = size(px(width * scale), px(height * scale));
                    let origin = point(
                        bounds.center().x - dimensions.width / 2. + px(dx * unit),
                        bounds.center().y - dimensions.height / 2. + px(dy * unit),
                    );
                    let rect = Bounds::new(origin, dimensions);
                    let _ = w.paint_image(rect, rect, Corners::default(), image, 0, false);
                },
            )
            .size_full(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs::File, time::Duration};

    fn archive(name: &str, bytes: &[u8]) -> (tempfile::TempDir, Resources) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("map.osz");
        let mut writer = zip::ZipWriter::new(File::create(&path).unwrap());
        writer
            .start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.write_all(bytes).unwrap();
        writer.finish().unwrap();
        (dir, Resources::Archive(path))
    }

    #[test]
    fn missing_library_video_never_needs_a_decoder() {
        let spec = || Spec {
            ms: 0.,
            name: "Video.MP4".into(),
            x: 0.,
            y: 0.,
        };
        let empty = Video::new(spec(), Resources::Library(Arc::new(Default::default())));
        assert!(empty.missing_local() && empty.error().is_some());
        let files = [("video.mp4".to_owned(), PathBuf::from("example"))]
            .into_iter()
            .collect();
        let found = Video::new(spec(), Resources::Library(Arc::new(files)));
        assert!(!found.missing_local() && found.error().is_none());
    }

    #[test]
    fn extracted_video_lifetime_and_cancel() {
        let name = "Folder/映像.MP4";
        let (_dir, source) = archive(name, b"fixture");
        let cancel = AtomicBool::new(false);
        let movie = Local::open(&source, name, "mp4", &cancel).unwrap();
        let path = movie.path().to_path_buf();
        assert_eq!(fs::read(&path).unwrap(), b"fixture");
        assert_ne!(path.file_name().unwrap(), "映像.MP4");
        drop(movie);
        assert!(!path.exists());
        assert!(Local::open(&source, "../outside.mp4", "mp4", &cancel).is_err());
        assert!(Local::open(&source, name, "txt", &cancel).is_err());
        cancel.store(true, Ordering::Release);
        assert!(Local::open(&source, name, "mp4", &cancel).is_err());
    }

    #[test]
    fn missing_resource_falls_back_and_stops() {
        let (_dir, source) = archive("wrong.avi", b"unused");
        let worker = Worker::start(source, "missing.mp4".into()).unwrap();
        let flag = worker.cancel.clone();
        let _ = worker.requests.force_send(0);
        let error = worker.results.recv_blocking().unwrap();
        assert!(matches!(error, Reply::Failed(_)));
        drop(worker);
        assert!(flag.load(Ordering::Acquire));
    }

    #[cfg(feature = "ui-tests")]
    #[gpui_kit::test]
    fn paused_seek_waits_once_and_close_cancels_the_wakeup(cx: &mut gpui_kit::TestAppContext) {
        use gpui_kit::AppContext as _;
        use std::{cell::Cell, rc::Rc};
        let (requests, _) = async_channel::bounded(1);
        let (_send, results) = async_channel::bounded(1);
        let (pulse, ready) = async_channel::bounded(1);
        let worker = Worker {
            cancel: Arc::new(AtomicBool::new(false)),
            requests,
            results,
            requested: None,
            ready,
            waiting: Default::default(),
        };
        let owner = cx.new(|_| ());
        let notified = Rc::new(Cell::new(0));
        let events = notified.clone();
        let _observer =
            cx.update(|app| app.observe(&owner, move |_, _| events.set(events.get() + 1)));
        owner.update(cx, |_, cx| {
            for _ in 0..100 {
                worker.wake_when_ready(cx);
            }
        });
        cx.run_until_parked();
        assert_eq!(notified.get(), 0);
        assert_eq!(pulse.receiver_count(), 2);
        pulse.try_send(()).unwrap();
        cx.run_until_parked();
        assert_eq!(notified.get(), 1);
        assert_eq!(pulse.receiver_count(), 1);
        owner.update(cx, |_, cx| worker.wake_when_ready(cx));
        cx.run_until_parked();
        drop(worker);
        cx.run_until_parked();
        assert!(pulse.is_closed());
        assert_eq!(notified.get(), 1);
    }

    #[cfg(feature = "ui-tests")]
    #[gpui_kit::test]
    fn seeking_across_eof_requests_the_same_frame_again(cx: &mut gpui_kit::TestAppContext) {
        let (requests, requested) = async_channel::bounded(1);
        let (send, results) = async_channel::bounded(1);
        let worker = Worker {
            cancel: Arc::new(AtomicBool::new(false)),
            requests,
            results,
            requested: None,
            ready: async_channel::bounded(1).1,
            waiting: Default::default(),
        };
        let video = Video::new(
            Spec {
                ms: 0.,
                name: "test.mp4".into(),
                x: 0.,
                y: 0.,
            },
            Resources::Archive(PathBuf::new()),
        );
        let mut state = State {
            worker: Some(worker),
            end: Some(144),
            ..Default::default()
        };
        cx.update(|cx| {
            assert!(state.update(&video, 42, cx).unwrap());
            assert_eq!(requested.try_recv().unwrap(), 42);
            let frame = Output {
                slot: 42,
                image: Arc::new(RenderImage::new(vec![Frame::new(RgbaImage::new(2, 2))])),
                w: 2.,
                h: 2.,
            };
            let weak = Arc::downgrade(&frame.image);
            assert!(send.try_send(Reply::Frame(frame)).is_ok());
            assert!(!state.update(&video, 42, cx).unwrap());
            assert!(!state.update(&video, 180, cx).unwrap());
            assert!(weak.upgrade().is_none());
            assert!(requested.is_closed());
            assert!(!state.update(&video, 181, cx).unwrap());
            assert!(state.worker.is_none());
            let (requests, requested) = async_channel::bounded(1);
            let (_send, results) = async_channel::bounded(1);
            state.worker = Some(Worker {
                cancel: Arc::new(AtomicBool::new(false)),
                requests,
                results,
                requested: None,
                ready: async_channel::bounded(1).1,
                waiting: Default::default(),
            });
            assert!(state.update(&video, 42, cx).unwrap());
            assert_eq!(requested.try_recv().unwrap(), 42);
            // 反复拖动时最多一个等待中的定位任务。
            for slot in 50..120 {
                assert!(state.update(&video, slot, cx).unwrap());
            }
            assert_eq!(requested.len(), 1);
            assert_eq!(requested.try_recv().unwrap(), 119);
        });
    }

    #[test]
    #[ignore = "Read-only sampling of the local lazer video library, with no audio output"]
    fn local_chart_video() -> Result<()> {
        use crate::lazer::{Location, scores};
        use crate::preview::recording::Recording;
        let location = Location::default();
        let (_, plays) =
            scores::recent(&location.resolve()?, "", 0, None)?.context("需要本机录像")?;
        let cancel = AtomicBool::new(false);
        let mut found = 0;
        let mut decoded = 0;
        let mut seen = std::collections::HashSet::new();
        for local in plays
            .iter()
            .filter_map(|p| p.local.as_ref())
            .filter(|l| l.has_replay())
            .take(100)
        {
            let bytes = local.bytes()?;
            if !String::from_utf8_lossy(&bytes).lines().any(|row| {
                let row = row.trim_start();
                (row.starts_with("Video,") || row.starts_with("1,"))
                    && row.to_ascii_lowercase().contains(".mp4")
            }) {
                continue;
            }
            let rec = Recording::load(
                &local.replay_bytes(&cancel)?,
                location.clone(),
                None,
                &cancel,
            )?;
            let Some(video) = &rec.track.video else {
                continue;
            };
            let Ok(file) = Local::open(&video.source, &video.spec.name, "mp4", &cancel) else {
                continue;
            };
            if !seen.insert(file.path().to_path_buf()) {
                continue;
            }
            found += 1;
            if let Ok(mut movie) = Backend::open(file.path(), "mp4")
                && let Ok(Some(frame)) = movie.frame(0, &cancel)
                && let Ok(Some(next)) = movie.frame(24, &cancel)
                && let Ok(Some(seek)) = movie.frame(0, &cancel)
            {
                ensure!(
                    frame.dimensions() == next.dimensions()
                        && frame.dimensions() == seek.dimensions()
                );
                ensure!(u64::from(frame.width()) * u64::from(frame.height()) <= MAX_PIXELS);
                decoded += 1;
            }
            if found >= 3 {
                break;
            }
        }
        println!("本机谱面视频可解码并回跳 {decoded}/{found}");
        ensure!(decoded > 0, "未找到可验证的本机 MP4");
        Ok(())
    }

    #[test]
    #[ignore = "Requires target/replay-video.mp4, a 6 second 320x180 silent synthetic test clip"]
    fn video_worker_seek_and_cancel() -> Result<()> {
        let (_dir, source) = archive("nested/clip.mp4", &fs::read("target/replay-video.mp4")?);
        let worker = Worker::start(source, "nested/clip.mp4".into())?;
        let request = |slot| -> Result<Option<Arc<RenderImage>>> {
            worker.requests.force_send(slot).context("解码器已退出")?;
            let now = std::time::Instant::now();
            loop {
                ensure!(now.elapsed() < Duration::from_secs(10), "等待视频帧超时");
                match worker.results.try_recv() {
                    Ok(Reply::Frame(out)) => {
                        assert_eq!((out.slot, out.w, out.h), (slot, 320., 180.));
                        return Ok(Some(out.image));
                    }
                    Ok(Reply::End(_)) => return Ok(None),
                    Ok(Reply::Failed(msg)) => bail!(msg),
                    Err(TryRecvError::Closed) => bail!("解码中断"),
                    Err(TryRecvError::Empty) => std::thread::sleep(Duration::from_millis(3)),
                }
            }
        };
        let first = request(0)?.context("无首帧")?;
        let later = request(84)?.context("无中段画面")?;
        ensure!(first.as_bytes(0) != later.as_bytes(0));
        for slot in 85..103 {
            ensure!(request(slot)?.is_some());
        }
        ensure!(request(151)?.is_none());
        let rewind = request(0)?.context("回退失败")?;
        ensure!(rewind.as_bytes(0) == first.as_bytes(0));
        let results = worker.results.clone();
        drop(worker);
        shutdown();
        ensure!(results.is_closed(), "退出后仍有视频工作线程");
        println!(
            "decoded, sought, advanced to EOF, rewound · {}×{}",
            320, 180
        );
        Ok(())
    }
}
