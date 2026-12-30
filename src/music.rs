//! 试听和本地歌曲的音频引擎。工作线程持有输出设备，界面通过 [`Handle`] 发送 [`Control`]，
//! 通过 [`Signal`] 接收进度和播放结果。谱面预览有独立的播放器，见 [`crate::preview::Player`]。
pub(crate) mod ambience;
pub(crate) mod decoder;
pub(crate) mod effects;
pub(crate) mod explore;
pub(crate) mod library;
pub(crate) mod sound;
mod spectrum;
pub(crate) mod stretch;
mod tuning;
pub(crate) use tuning::Tuning;
mod log;

use crate::{api::Api, lazer::music::Track};
use anyhow::{Context, Result, ensure};
use rodio::{DeviceSinkBuilder, Player as AudioPlayer, Source};
use std::{
    collections::VecDeque,
    fs::File,
    io::Read,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU32, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

const MAX_SAMPLE: usize = 2 * 1024 * 1024;
const CACHE_LIMIT: usize = 8 * 1024 * 1024;
const MAX_ENTRIES: usize = 32;
pub(crate) const METER_INTERVAL: Duration = Duration::from_millis(40);

#[derive(Default)]
struct Samples {
    entries: VecDeque<(u32, Arc<[u8]>)>,
    bytes: usize,
}

impl Samples {
    fn get(&mut self, sid: u32) -> Option<Arc<[u8]>> {
        let i = self.entries.iter().position(|s| s.0 == sid)?;
        let entry = self.entries.remove(i)?;
        let bytes = entry.1.clone();
        self.entries.push_front(entry);
        Some(bytes)
    }

    fn insert(&mut self, sid: u32, data: Arc<[u8]>) {
        if data.len() > MAX_SAMPLE || self.get(sid).is_some() {
            return;
        }
        self.bytes += data.len();
        self.entries.push_front((sid, data));
        while (self.bytes > CACHE_LIMIT || self.entries.len() > MAX_ENTRIES)
            && let Some((_, old)) = self.entries.pop_back()
        {
            self.bytes -= old.len();
        }
    }
}

fn download(api: &Api, sid: u32, cancel: &AtomicBool) -> Result<Arc<[u8]>> {
    let routes = api.routes();
    routes.try_sources(&[crate::network::Service::Audio], |_| {
        ensure!(!cancel.load(Ordering::Acquire), "已取消试听");
        let mut response = routes
            .client
            .get(format!("https://b.ppy.sh/preview/{sid}.mp3"))
            .timeout(Duration::from_secs(10))
            .send()?
            .error_for_status()?;
        ensure!(
            response.content_length().unwrap_or_default() <= MAX_SAMPLE as u64,
            "试听片段过大"
        );
        let mut bytes = Vec::new();
        let mut buf = [0; 16384];
        while !cancel.load(Ordering::Relaxed) {
            let n = response.read(&mut buf)?;
            if n == 0 {
                break;
            }
            ensure!(bytes.len() + n <= MAX_SAMPLE, "试听片段过大");
            bytes.extend_from_slice(&buf[..n]);
        }
        ensure!(
            !cancel.load(Ordering::Relaxed) && !bytes.is_empty(),
            "没有可用的试听片段"
        );
        Ok(bytes.into())
    })
}

type Audio = Box<dyn Source<Item = f32> + Send>;

// Seek to the chart's preview time without decoding the preceding minutes.
// Keep the timeline relative to the clip when scrubbing.
struct Clip {
    source: Audio,
    offset: Duration,
    length: Duration,
    remaining: u64,
}
impl Clip {
    fn new(mut source: Audio, ms: i32) -> Result<Self> {
        let total = source.total_duration().context("本地音轨时长未知")?;
        let offset = Duration::from_millis(ms.max(0) as u64);
        let offset = if ms < 0 || offset >= total {
            total / 3
        } else {
            offset
        };
        let length = (total - offset).min(Duration::from_secs(30));
        if offset > Duration::ZERO {
            source
                .try_seek(offset)
                .map_err(|_| anyhow::anyhow!("本地音轨定位失败"))?;
        }
        let mut clip = Self {
            source,
            offset,
            length,
            remaining: 0,
        };
        clip.remaining = clip.samples(length);
        Ok(clip)
    }
    fn samples(&self, d: Duration) -> u64 {
        (d.as_secs_f64()
            * f64::from(self.source.sample_rate().get())
            * f64::from(self.source.channels().get())) as u64
    }
}
impl Iterator for Clip {
    type Item = f32;
    fn next(&mut self) -> Option<f32> {
        self.remaining = self.remaining.checked_sub(1)?;
        self.source.next()
    }
}
impl Source for Clip {
    fn current_span_len(&self) -> Option<usize> {
        Some(
            self.source
                .current_span_len()
                .unwrap_or(usize::MAX)
                .min(self.remaining as usize),
        )
    }
    fn channels(&self) -> rodio::ChannelCount {
        self.source.channels()
    }
    fn sample_rate(&self) -> rodio::SampleRate {
        self.source.sample_rate()
    }
    fn total_duration(&self) -> Option<Duration> {
        Some(self.length)
    }
    fn try_seek(&mut self, pos: Duration) -> Result<(), rodio::source::SeekError> {
        let pos = pos.min(self.length);
        self.source.try_seek(self.offset + pos)?;
        self.remaining = self.samples(self.length - pos);
        Ok(())
    }
}

fn decode_sample(bytes: Arc<[u8]>) -> Result<Audio> {
    let decoder = decoder::bytes(bytes, Some("mp3"))?;
    Ok(Box::new(decoder.take_duration(Duration::from_secs(45))))
}

pub enum Request {
    Sample(u32, crate::lazer::music::Lookup),
    Local(PathBuf, Track, Duration, Tuning),
}

// 用带类型的错误上下文区分曲目和设备错误，避免根据驱动返回的文案判断是否切歌。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Lookup,
    Open,
    Decode,
    Output,
    Sample,
}

impl Stage {
    pub fn track_error(self) -> bool {
        matches!(self, Self::Lookup | Self::Open | Self::Decode)
    }
}

impl std::fmt::Display for Stage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Lookup => "无法读取曲库文件关联",
            Self::Open => "本机音频文件不可用",
            Self::Decode => "无法解码这首歌",
            Self::Output => "无法打开音频输出设备",
            Self::Sample => "试听失败",
        })
    }
}

pub enum Signal {
    Ready(Option<Duration>, Option<PathBuf>),
    Progress(Duration, f32),
    Failed(Stage, String),
    SeekFailed,
    TuneFailed(Tuning),
    Finished,
}

pub enum Control {
    Pause(bool),
    Volume(u8),
    Seek(Duration),
    Tune(Tuning),
    Sound(sound::Sound),
}

pub struct Handle {
    bus: Arc<sound::Bus>,
    tx: mpsc::Sender<Control>,
    cancel: Arc<AtomicBool>,
    animate: Arc<AtomicBool>,
    spectrum: Arc<spectrum::Display>,
}

impl Handle {
    #[cfg(all(test, feature = "ui-tests"))]
    pub(crate) fn silent() -> Self {
        Self {
            tx: mpsc::channel().0,
            bus: Arc::default(),
            cancel: Arc::default(),
            animate: Arc::default(),
            spectrum: Arc::default(),
        }
    }
    pub(crate) fn switching(&self) {
        self.bus.switching.store(true, Ordering::Release);
    }
    pub fn animate(&self, active: bool, spectrum: bool) {
        self.animate.store(active, Ordering::Relaxed);
        self.spectrum.enable(active && spectrum);
    }
    pub(crate) fn bands(&self) -> Option<[f32; 32]> {
        self.spectrum.read()
    }
    pub fn send(&self, event: Control) {
        let _ = self.tx.send(event);
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // 切歌时释放旧句柄即可发出取消信号。随后 tx 也会被释放，唤醒等待控制命令的线程。
        self.cancel.store(true, Ordering::Release);
    }
}

struct Job {
    bus: Arc<sound::Bus>,
    analyzer: Arc<sound::Analyzer>,
    #[cfg(test)]
    allow_device: bool,
    emit: Box<dyn Fn(Signal) -> bool + Send>,
    request: Request,
    volume: u8,
    cancel: Arc<AtomicBool>,
    animate: Arc<AtomicBool>,
    spectrum: Arc<spectrum::Display>,
    rx: mpsc::Receiver<Control>,
}

pub struct Engine {
    analyzer: Arc<sound::Analyzer>,
    samples: async_channel::Sender<Job>,
    library: async_channel::Sender<Job>,
}

impl Engine {
    pub fn new(api: Api, log_dir: Option<PathBuf>) -> Self {
        let cache = Arc::new(Mutex::new(Samples::default()));
        // 试听和本地播放各有一条队列，网络慢时不影响播放本地歌曲。
        // 快速切歌时，每条队列只保留最后一个尚未开始的请求。
        let workers = |count| {
            let (tx, rx) = async_channel::bounded::<Job>(1);
            for _ in 0..count {
                let (rx, api, cache) = (rx.clone(), api.clone(), cache.clone());
                let log_dir = log_dir.clone();
                std::thread::spawn(move || {
                    while let Ok(job) = rx.recv_blocking() {
                        let send = |event| !job.cancel.load(Ordering::Acquire) && (job.emit)(event);
                        if !job.cancel.load(Ordering::Acquire)
                            && let Err(e) = job.run(&api, &cache, send)
                        {
                            let stage = e.downcast_ref::<Stage>().copied().unwrap_or(Stage::Sample);
                            let message = format!("{e:#}");
                            if let Request::Local(_, track, _, _) = &job.request
                                && let Some(dir) = &log_dir
                                && !job.cancel.load(Ordering::Acquire)
                            {
                                // 只有本机歌曲的单个工作线程写日志。写入失败不影响后续切歌。
                                let _ = log::record(dir, track.sid, stage, &message);
                            }
                            send(Signal::Failed(stage, message));
                        }
                    }
                });
            }
            tx
        };
        Self {
            analyzer: Arc::default(),
            samples: workers(2),
            library: workers(1),
        }
    }

    pub fn start(
        &self,
        request: Request,
        volume: u8,
        sound: sound::Sound,
        emit: impl Fn(Signal) -> bool + Send + 'static,
    ) -> Handle {
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let animate = Arc::new(AtomicBool::new(false));
        let spectrum = Arc::<spectrum::Display>::default();
        let bus = Arc::<sound::Bus>::default();
        bus.change(sound);
        let queue = match request {
            Request::Sample(..) => &self.samples,
            Request::Local(..) => &self.library,
        };
        let _ = queue.force_send(Job {
            bus: bus.clone(),
            analyzer: self.analyzer.clone(),
            #[cfg(test)]
            allow_device: crate::test_audio::allowed(),
            emit: Box::new(emit),
            request,
            volume,
            cancel: cancel.clone(),
            animate: animate.clone(),
            spectrum: spectrum.clone(),
            rx,
        });
        Handle {
            bus,
            tx,
            cancel,
            animate,
            spectrum,
        }
    }
}

struct Opened {
    source: Audio,
    art: Option<PathBuf>,
    path: Option<PathBuf>,
}

impl Opened {
    fn sample(source: Audio) -> Self {
        Self {
            source,
            art: None,
            path: None,
        }
    }
}

fn local_audio(path: &std::path::Path) -> Result<Audio> {
    let file = File::open(path).context(Stage::Open)?;
    Ok(Box::new(decoder::file(file).context(Stage::Decode)?))
}

struct Playback {
    sink: AudioPlayer,
    origin: Duration,
    tuning: Tuning,
    spectrum: spectrum::Reader,
}

impl Playback {
    fn new(
        output: &rodio::MixerDeviceSink,
        source: Audio,
        origin: Duration,
        tuning: Tuning,
        volume: u8,
        level: &Arc<AtomicU32>,
    ) -> Self {
        let sink = AudioPlayer::connect_new(output.mixer());
        sink.pause();
        let (capture, spectrum) =
            spectrum::channel(source.sample_rate().get(), source.channels().get());
        let player = Self {
            sink,
            origin,
            tuning,
            spectrum,
        };
        player.volume(volume);
        player.sink.append(Meter {
            source,
            capture,
            level: level.clone(),
            squares: 0.,
            count: 0,
        });
        player
    }
    fn volume(&self, volume: u8) {
        self.sink.set_volume(if cfg!(test) {
            0.
        } else {
            f32::from(volume) / 100.
        });
    }
    fn position(&self) -> Duration {
        self.origin + self.sink.get_pos().mul_f32(self.tuning.rate())
    }
}

impl Job {
    fn open(&self, api: &Api, cache: &Mutex<Samples>) -> Result<Opened> {
        match &self.request {
            Request::Sample(sid, lookup) => {
                if let Ok(local) = crate::preview::Resources::local(lookup, *sid, &self.cancel)
                    && let Ok((path, ms)) = local.sample(&self.cancel)
                    && let Ok(file) = File::open(path)
                    && let Ok(decoder) = decoder::file(file)
                    && let Ok(clip) = Clip::new(Box::new(decoder), ms)
                {
                    return Ok(Opened::sample(Box::new(clip)));
                }
                ensure!(!self.cancel.load(Ordering::Acquire), "已取消试听");
                let cached = cache.lock().unwrap().get(*sid);
                if let Some(data) = cached {
                    return Ok(Opened::sample(decode_sample(data)?));
                }
                let path = crate::download::cache_dir()
                    .join("preview")
                    .join(format!("sample-{sid}.mp3"));
                if let Ok(file) = File::open(&path) {
                    let mut bytes = Vec::new();
                    if file
                        .take((MAX_SAMPLE + 1) as u64)
                        .read_to_end(&mut bytes)
                        .is_ok()
                        && bytes.len() <= MAX_SAMPLE
                        && let Ok(audio) = decode_sample(bytes.into())
                    {
                        return Ok(Opened::sample(audio));
                    }
                }
                let data =
                    download(api, *sid, &self.cancel).context("暂时无法获取这首歌的试听片段")?;
                let source = decode_sample(data.clone()).context("无法解码试听片段")?;
                let _ = crate::profile::store(&path, &data);
                cache.lock().unwrap().insert(*sid, data);
                Ok(Opened::sample(source))
            }
            Request::Local(root, track, _, _) => {
                let files = track.files(root).context(Stage::Lookup)?;
                Ok(Opened {
                    source: local_audio(&files.audio)?,
                    art: files.background,
                    path: Some(files.audio),
                })
            }
        }
    }

    fn run(&self, api: &Api, cache: &Mutex<Samples>, emit: impl Fn(Signal) -> bool) -> Result<()> {
        #[cfg(test)]
        if !self.allow_device && matches!(self.request, Request::Sample(..)) {
            anyhow::bail!(Stage::Output);
        }
        let Opened {
            mut source,
            art,
            path,
        } = self.open(api, cache)?;
        if self.cancel.load(Ordering::Acquire) {
            return Ok(());
        }
        #[cfg(test)]
        ensure!(self.allow_device, Stage::Output);
        let mut output = DeviceSinkBuilder::open_default_sink().context(Stage::Output)?;
        output.log_on_drop(false);
        let level = Arc::new(AtomicU32::new(0));
        let duration = source.total_duration();
        let (mut start, mut tuning) = match &self.request {
            Request::Local(_, _, at, tune) => (*at, *tune),
            Request::Sample(..) => (Duration::ZERO, Tuning::default()),
        };
        let mut volume = self.volume;
        let mut paused = false;
        for control in self.rx.try_iter() {
            match control {
                Control::Pause(value) => paused = value,
                Control::Volume(value) => volume = value,
                Control::Seek(to) => start = to,
                Control::Tune(value) if path.is_some() => tuning = value,
                Control::Tune(_) => {}
                Control::Sound(sound) => self.bus.change(sound),
            }
        }
        // 定位发生在工作线程和变速之前。设备只需打开一次，不让变速后的秒数进入书签。
        if !start.is_zero() && source.try_seek(start).is_err() {
            if let Some(path) = &path {
                source = local_audio(path)?;
            }
            start = Duration::ZERO;
            emit(Signal::SeekFailed);
            emit(Signal::Progress(start, 0.));
        }
        if let Some(path) = &path {
            self.analyzer.request(path, &self.bus, &self.cancel);
        }
        let prepare = |input, at, tuning: Tuning, opening| {
            let input = tuning.process(input);
            if path.is_none() {
                return input;
            }
            let remaining = duration.map(|d| d.saturating_sub(at).div_f32(tuning.rate()));
            self.bus.process(input, remaining, opening)
        };
        let mut playing = Playback::new(
            &output,
            prepare(source, start, tuning, true),
            start,
            tuning,
            volume,
            &level,
        );
        if self.cancel.load(Ordering::Acquire) || !emit(Signal::Ready(duration, art)) {
            return Ok(());
        }
        if !paused {
            playing.sink.play();
        }
        let mut last = Instant::now();
        while !self.cancel.load(Ordering::Acquire) {
            if playing.sink.empty() {
                emit(Signal::Finished);
                break;
            }
            let interval = if paused {
                Duration::from_secs(1)
            } else if self.animate.load(Ordering::Relaxed) {
                METER_INTERVAL
            } else {
                Duration::from_millis(80)
            };
            match self.rx.recv_timeout(interval) {
                Ok(first) => {
                    let mut seek = None;
                    let mut next = playing.tuning;
                    for command in std::iter::once(first).chain(self.rx.try_iter()) {
                        match command {
                            Control::Pause(value) => paused = value,
                            Control::Volume(value) => volume = value,
                            Control::Seek(value) => seek = Some(value),
                            Control::Tune(value) if path.is_some() => next = value,
                            Control::Tune(_) => {}
                            Control::Sound(next) => {
                                let previous = self.bus.sound();
                                self.bus.change(next);
                                if next.normalize
                                    && !previous.normalize
                                    && let Some(path) = &path
                                {
                                    self.analyzer.request(path, &self.bus, &self.cancel);
                                }
                            }
                        }
                    }
                    let retune = next != playing.tuning;
                    if retune || seek.is_some() {
                        // 合并连续指令。在新位置重置重采样和重叠窗口，旧段的尾音不会漏到新位置。
                        playing.sink.pause();
                        let at = seek.unwrap_or_else(|| playing.position());
                        if let Some(path) = &path {
                            let prepared = local_audio(path).and_then(|mut audio| {
                                if !at.is_zero() {
                                    audio.try_seek(at)?;
                                }
                                Ok(audio)
                            });
                            if self.cancel.load(Ordering::Acquire) {
                                break;
                            }
                            match prepared {
                                Ok(audio) => {
                                    playing = Playback::new(
                                        &output,
                                        prepare(audio, at, next, false),
                                        at,
                                        next,
                                        volume,
                                        &level,
                                    );
                                }
                                Err(_) if retune => {
                                    emit(Signal::TuneFailed(playing.tuning));
                                }
                                Err(_) => {
                                    emit(Signal::SeekFailed);
                                }
                            }
                        } else if playing.sink.try_seek(at).is_err() {
                            emit(Signal::SeekFailed);
                        } else {
                            playing.origin = Duration::ZERO;
                        }
                        level.store(0, Ordering::Relaxed);
                        self.spectrum.reset();
                        emit(Signal::Progress(playing.position(), 0.));
                        last = Instant::now();
                    }
                    playing.volume(volume);
                    if paused {
                        playing.sink.pause();
                        playing.spectrum.update(&self.spectrum, false);
                    } else {
                        playing.sink.play();
                    }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
            if !paused && last.elapsed() >= interval {
                playing.spectrum.update(&self.spectrum, true);
                let rms = f32::from_bits(level.load(Ordering::Relaxed));
                if !emit(Signal::Progress(playing.position(), rms)) {
                    break;
                }
                last = Instant::now();
            }
        }
        if !paused && !playing.sink.empty() && path.is_some() {
            self.bus.retire();
        }
        playing.sink.stop();
        Ok(())
    }
}

// 在应用播放音量之前，按小块更新均方根。启用频谱时同步写入单声道采样。
// 回调不分配内存、不计算 FFT、不争用 UI 锁。进度和跳转仍由 rodio 管理。
struct Meter {
    source: Audio,
    capture: spectrum::Capture,
    level: Arc<AtomicU32>,
    squares: f32,
    count: usize,
}
impl Iterator for Meter {
    type Item = f32;
    fn next(&mut self) -> Option<f32> {
        let value = self.source.next()?;
        self.capture.push(value, self.count == 0);
        self.squares += value * value;
        self.count += 1;
        if self.count == 1024 {
            let rms = (self.squares / 1024.).sqrt().min(1.);
            self.level.store(rms.to_bits(), Ordering::Relaxed);
            self.count = 0;
            self.squares = 0.;
        }
        Some(value)
    }
}
impl Source for Meter {
    fn current_span_len(&self) -> Option<usize> {
        self.source.current_span_len()
    }
    fn channels(&self) -> rodio::ChannelCount {
        self.source.channels()
    }
    fn sample_rate(&self) -> rodio::SampleRate {
        self.source.sample_rate()
    }
    fn total_duration(&self) -> Option<Duration> {
        self.source.total_duration()
    }
    fn try_seek(&mut self, pos: Duration) -> Result<(), rodio::source::SeekError> {
        self.source.try_seek(pos)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_clip_stays_within_the_preview_window_when_seeking() {
        let source = rodio::buffer::SamplesBuffer::new(
            rodio::ChannelCount::MIN,
            rodio::SampleRate::new(1000).unwrap(),
            (0..60000).map(|v| v as f32).collect::<Vec<_>>(),
        );
        let mut clip = Clip::new(Box::new(source), 10000).unwrap();
        assert_eq!(clip.next(), Some(10000.));
        assert_eq!(clip.total_duration(), Some(Duration::from_secs(30)));
        clip.try_seek(Duration::from_secs(29)).unwrap();
        assert_eq!(clip.next(), Some(39000.));
        assert_eq!(clip.count(), 999);
    }

    #[test]
    fn local_open_failure_reports_stage_and_logs_before_notification() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let logs = dir.path().join("logs");
        let engine = Engine::new(Api::new()?, Some(logs.clone()));
        let (tx, rx) = mpsc::channel();
        let mut track = Track::default();
        track.sid = 123;
        let _handle = engine.start(
            Request::Local(
                dir.path().to_owned(),
                track,
                Duration::ZERO,
                Tuning::default(),
            ),
            0,
            sound::Sound::default(),
            move |signal| tx.send(signal).is_ok(),
        );
        let Signal::Failed(Stage::Lookup, error) = rx.recv_timeout(Duration::from_secs(5))? else {
            anyhow::bail!("expected a library lookup failure");
        };
        let log = std::fs::read_to_string(logs.join("playback.log"))?;
        assert!(log.contains("sid=123 stage=Lookup"));
        assert!(log.contains(&error));
        Ok(())
    }

    #[test]
    fn cache_is_lru_and_bounded_by_count_and_bytes() {
        let mut cache = Samples::default();
        for sid in 0..32 {
            cache.insert(sid, Arc::from([1u8; 8]));
        }
        cache.get(0);
        cache.insert(32, Arc::from([1u8; 8]));
        assert!(cache.get(1).is_none() && cache.get(0).is_some());
        for sid in 40..50 {
            cache.insert(sid, vec![0; MAX_SAMPLE].into());
        }
        assert_eq!(cache.bytes, CACHE_LIMIT);
        assert_eq!(cache.entries.len(), CACHE_LIMIT / MAX_SAMPLE);
    }

    #[test]
    #[ignore = "Downloads only a short official sample, no output device required"]
    fn live_music_sample() -> Result<()> {
        let data = download(&Api::new()?, 873811, &AtomicBool::new(false))?;
        let mut source = decode_sample(data.clone())?;
        println!(
            "{} bytes, duration {:?}",
            data.len(),
            source.total_duration()
        );
        ensure!(source.next().is_some(), "empty sample");
        let duration = source.total_duration().context("missing sample duration")?;
        source
            .try_seek(duration / 2)
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        ensure!(source.next().is_some(), "sample seek failed");
        Ok(())
    }

    #[test]
    #[ignore = "Plays a local lazer song through the audio device at zero volume"]
    fn local_music_output() -> Result<()> {
        let _device = crate::test_audio::muted_device();
        let library = crate::lazer::music::scan(Default::default(), &AtomicBool::new(false))?;
        let (tx, rx) = mpsc::channel();
        let engine = Engine::new(Api::new()?, None);
        let play = |n: usize, at: Duration| {
            let tx = tx.clone();
            engine.start(
                Request::Local(
                    library.root.clone(),
                    library.tracks[n].clone(),
                    at,
                    Tuning::default(),
                ),
                0,
                sound::Sound {
                    normalize: true,
                    fade: true,
                    equalizer: true,
                    bands: sound::PRESETS[1].1,
                },
                move |event| tx.send((n as u64, event)).is_ok(),
            )
        };
        ensure!(library.tracks.len() >= 3, "needs three tracks");
        let mut handle = play(0, Duration::ZERO);
        handle.animate(true, true);
        let wait = |token: u64, accept: fn(&Signal) -> bool| -> Result<Signal> {
            let start = Instant::now();
            loop {
                let (id, event) =
                    rx.recv_timeout(Duration::from_secs(10).saturating_sub(start.elapsed()))?;
                if id != token {
                    continue;
                }
                if let Signal::Failed(_, e) = event {
                    anyhow::bail!(e)
                }
                if matches!(event, Signal::SeekFailed | Signal::TuneFailed(_)) {
                    anyhow::bail!("seek or tuning failed")
                }
                if accept(&event) {
                    return Ok(event);
                }
            }
        };
        let Signal::Ready(Some(duration), _) = wait(0, |e| matches!(e, Signal::Ready(..)))? else {
            anyhow::bail!("missing track duration")
        };
        wait(
            0,
            |e| matches!(e,Signal::Progress(position,_) if position.as_millis() > 100),
        )?;
        handle.send(Control::Pause(true));
        handle.send(Control::Tune(Tuning {
            percent: 150,
            semitones: -3,
            follow: false,
        }));
        handle.send(Control::Seek(duration / 2));
        let Signal::Progress(pos, _) =
            wait(0, |e| matches!(e,Signal::Progress(p,_) if p.as_secs() > 1))?
        else {
            unreachable!()
        };
        ensure!(
            pos.abs_diff(duration / 2) < Duration::from_secs(1),
            "seek mismatch"
        );
        let start = Instant::now();
        handle.send(Control::Pause(false));
        loop {
            let Signal::Progress(p, _) =
                wait(0, |e| matches!(e,Signal::Progress(_,level) if *level > 0.))?
            else {
                unreachable!()
            };
            let elapsed = start.elapsed();
            if elapsed >= Duration::from_secs(1) {
                ensure!(
                    p.saturating_sub(pos).abs_diff(elapsed.mul_f32(1.5))
                        < Duration::from_millis(260),
                    "1.5x playback mismatch {elapsed:?}, {p:?} vs {pos:?}"
                );
                break;
            }
            ensure!(p >= pos, "unexpected backwards jump");
        }
        ensure!(
            handle.bands().is_some_and(|b| b.iter().any(|v| *v > 0.)),
            "频谱未响应"
        );
        handle.animate(true, false);
        ensure!(handle.bands().is_none(), "频谱未停用");
        handle.send(Control::Tune(Tuning::default()));
        handle.send(Control::Sound(sound::Sound::default()));
        wait(0, |e| matches!(e,Signal::Progress(_,level) if *level > 0.))?;
        handle.send(Control::Sound(sound::Sound {
            fade: true,
            ..Default::default()
        }));
        wait(0, |e| matches!(e,Signal::Progress(_,level) if *level > 0.))?;
        handle.switching();
        drop(handle);
        drop(play(1, Duration::ZERO));
        // 真正写入再读取书签。这里用临时路径，不触碰用户配置和游戏数据库。
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("library.json");
        let mut state = crate::download::Library::default();
        state.settings.music_order = crate::preferences::Order::Shuffle;
        state.settings.music_resume = Some(library.tracks[2].bookmark(Duration::from_secs(3)));
        state.save_to(&path)?;
        let saved: crate::download::Library = serde_json::from_slice(&std::fs::read(path)?)?;
        assert_eq!(
            saved.settings.music_order,
            crate::preferences::Order::Shuffle
        );
        let resume = library
            .resume(saved.settings.music_resume.as_ref().unwrap())
            .context("recorded audio missing")?;
        assert_eq!(resume.index, 2);
        handle = play(resume.index, resume.position);
        let Signal::Ready(Some(duration), _) = wait(2, |e| matches!(e, Signal::Ready(..)))? else {
            anyhow::bail!("missing track duration")
        };
        let Signal::Progress(resumed, _) = wait(2, |e| matches!(e, Signal::Progress(..)))? else {
            unreachable!()
        };
        ensure!(
            (3.0..4.0).contains(&resumed.as_secs_f64()),
            "resume mismatch {resumed:?}"
        );
        handle.send(Control::Seek(
            duration.saturating_sub(Duration::from_secs(1)),
        ));
        wait(2, |e| matches!(e, Signal::Finished))?;
        println!("Muted playback, pause, seek, level meter, rapid switch and completion passed");
        Ok(())
    }
}
