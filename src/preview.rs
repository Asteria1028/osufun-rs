pub mod ratings;
use crate::api::Difficulty;
use anyhow::{Context, Result, bail, ensure};
use rodio::{Decoder, OutputStream, OutputStreamBuilder, Sink, Source};
use rosu_map::{
    Beatmap,
    section::{
        hit_objects::{HitObjectKind, hit_samples::HitSoundType},
        metadata::Metadata,
    },
};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{Cursor, Read},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use zip::ZipArchive;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Hash)]
pub struct Mods {
    pub hard: bool,
    pub easy: bool,
    pub hidden: bool,
    pub mirror: bool,
    pub dt: bool,
    pub ht: bool,
}

impl Mods {
    pub const OPTIONS: [(&'static str, &'static str); 6] = [
        ("EZ", "Easy"),
        ("HR", "Hard Rock"),
        ("HD", "Hidden"),
        ("MR", "Mirror"),
        ("DT", "Double Time"),
        ("HT", "Half Time"),
    ];

    pub fn active(self, id: &str) -> bool {
        match id {
            "HR" => self.hard,
            "EZ" => self.easy,
            "HD" => self.hidden,
            "MR" => self.mirror,
            "DT" => self.dt,
            "HT" => self.ht,
            _ => false,
        }
    }
    pub fn toggle(&mut self, id: &str) {
        match id {
            "HR" => {
                self.hard = !self.hard;
                self.easy = false
            }
            "EZ" => {
                self.easy = !self.easy;
                self.hard = false
            }
            "HD" => self.hidden = !self.hidden,
            "MR" => self.mirror = !self.mirror,
            "DT" => {
                self.dt = !self.dt;
                self.ht = false
            }
            "HT" => {
                self.ht = !self.ht;
                self.dt = false
            }
            _ => {}
        }
    }

    pub fn speed(self) -> f32 {
        if self.dt {
            1.5
        } else if self.ht {
            0.75
        } else {
            1.
        }
    }
    pub fn adjust(self, value: f32, cs: bool) -> f32 {
        let mult = if self.hard {
            if cs { 1.3 } else { 1.4 }
        } else if self.easy {
            0.5
        } else {
            1.
        };
        (value * mult).clamp(0., 10.)
    }
    pub fn approach(self, ar: f32) -> f32 {
        let ar = self.adjust(ar, false);
        1200. - (ar - 5.) * if ar < 5. { 120. } else { 150. }
    }
    pub fn radius(self, cs: f32) -> f32 {
        54.4 - 4.48 * self.adjust(cs, true)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point2(pub f32, pub f32);
impl Point2 {
    pub fn lerp(self, p: Self, t: f32) -> Self {
        Self(self.0 + (p.0 - self.0) * t, self.1 + (p.1 - self.1) * t)
    }
    pub fn flip(self, mods: Mods) -> Self {
        Self(
            if mods.mirror { 512. - self.0 } else { self.0 },
            if mods.hard { 384. - self.1 } else { self.1 },
        )
    }
}

pub struct Note {
    pub start: f32,
    pub end: f32,
    pub pos: Point2,
    pub spinner: bool,
    pub path: Vec<Point2>,
    pub spans: i32,
    pub number: u32,
    pub combo: usize,
    pub rim: bool,
    pub big: bool,
    latest_end: f32,
}

impl Note {
    pub fn at(&self, ms: f32) -> Point2 {
        if self.path.is_empty() {
            return self.pos;
        }
        let span = (ms - self.start).max(0.) / (self.end - self.start).max(0.01);
        let progress = (span.min(1.) * self.spans as f32) % 2.;
        let index = (1. - (progress - 1.).abs()) * (self.path.len() - 1) as f32;
        let left = index as usize;
        self.path[left].lerp(
            self.path[(left + 1).min(self.path.len() - 1)],
            index.fract(),
        )
    }
}

pub struct Chart {
    pub notes: Vec<Note>,
    pub mode: u8,
    pub cs: f32,
    pub ar: f32,
    pub duration: f32,
    pub start: f32,
    pub density: Vec<f32>,
}

impl Chart {
    fn new(mut map: Beatmap) -> Result<Self> {
        ensure!(!map.hit_objects.is_empty(), "该难度没有可播放的物件");
        let mut combo = 0;
        let mut number = 0;
        let mut last = 0f32;
        let mut notes = Vec::with_capacity(map.hit_objects.len());
        for obj in &mut map.hit_objects {
            let start = obj.start_time as f32;
            let end = obj.end_time() as f32;
            ensure!(
                start.is_finite() && end.is_finite() && end < 86_400_000.,
                "谱面时间异常"
            );
            if obj.new_combo() && !notes.is_empty() {
                combo += 1;
                number = 0;
            }
            number += 1;
            let mut path = vec![];
            let mut spans = 1;
            let pos = match &mut obj.kind {
                HitObjectKind::Circle(c) => Point2(c.pos.x, c.pos.y),
                HitObjectKind::Hold(h) => Point2(h.pos_x, 192.),
                HitObjectKind::Spinner(_) => Point2(256., 192.),
                HitObjectKind::Slider(s) => {
                    spans = s.span_count();
                    let curve = s.path.curve();
                    // Sample the decoded curve at equal distances for constant ball velocity.
                    let n = ((curve.dist() / 5.).ceil() as usize).clamp(1, 512);
                    path = (0..=n)
                        .map(|i| {
                            let p = curve.position_at(i as f64 / n as f64);
                            Point2(s.pos.x + p.x, s.pos.y + p.y)
                        })
                        .collect();
                    Point2(s.pos.x, s.pos.y)
                }
            };
            let sound = HitSoundType::from(obj.samples.as_slice());
            last = last.max(end);
            notes.push(Note {
                start,
                end,
                pos,
                path,
                spans,
                spinner: matches!(obj.kind, HitObjectKind::Spinner(_)),
                number,
                combo,
                rim: sound.has_flag(HitSoundType::WHISTLE | HitSoundType::CLAP),
                big: sound.has_flag(HitSoundType::FINISH),
                latest_end: last,
            });
        }
        let duration = last + 1000.;
        let mut density = vec![0f32; 160];
        for n in &notes {
            let i = (n.start / duration * density.len() as f32) as usize;
            if let Some(v) = density.get_mut(i) {
                *v += 1.;
            }
        }
        let max = density.iter().copied().fold(1f32, f32::max);
        for v in &mut density {
            *v = (*v / max).sqrt();
        }
        Ok(Self {
            mode: map.mode as u8,
            cs: map.circle_size,
            ar: map.approach_rate,
            duration,
            start: (notes[0].start - 1300.).max(0.),
            notes,
            density,
        })
    }

    pub fn visible(&self, ms: f32, approach: f32) -> &[Note] {
        // The running maximum keeps long sliders/holds visible across short overlaps.
        let begin = self.notes.partition_point(|n| n.latest_end < ms - 180.);
        let end = self.notes.partition_point(|n| n.start <= ms + approach);
        &self.notes[begin.min(end)..end]
    }

    pub fn cursor(&self, ms: f32) -> Point2 {
        let index = self.notes.partition_point(|n| n.start <= ms);
        if index == 0 {
            return self.notes[0].pos;
        }
        let prev = &self.notes[index - 1];
        if prev.spinner && ms < prev.end && self.mode == 0 {
            let a = (ms - prev.start) * 0.025;
            return Point2(256. + a.cos() * 65., 192. + a.sin() * 65.);
        }
        let pos = prev.at(ms);
        if ms <= prev.end || index >= self.notes.len() {
            return pos;
        }
        let next = &self.notes[index];
        let t = ((ms - prev.end) / (next.start - prev.end).max(1.)).clamp(0., 1.);
        pos.lerp(next.pos, t * t * (3. - 2. * t))
    }
}

/// The same image in a lazer file store and a preview archive has the
/// same SHA-256. Compute it with the archive reader, off the render thread.
pub struct Background {
    pub id: [u8; 32],
    pub data: Arc<Vec<u8>>,
}

impl Background {
    pub fn new(data: Vec<u8>) -> Option<Self> {
        if !data.starts_with(&[255, 216]) && !data.starts_with(b"\x89PNG\r\n\x1a\n") {
            return None;
        }
        let hash = Sha256::digest(&data);
        Some(Self {
            id: hash.into(),
            data: Arc::new(data),
        })
    }
}

#[derive(Clone)]
pub enum Resources {
    Archive(PathBuf),
    Library(Arc<std::collections::HashMap<String, PathBuf>>),
}
enum Reader<'a> {
    Archive(ZipArchive<File>),
    Library(&'a std::collections::HashMap<String, PathBuf>),
}
impl Resources {
    pub fn local(
        lookup: &crate::lazer::music::Lookup,
        sid: u32,
        cancel: &AtomicBool,
    ) -> Result<Self> {
        Ok(Self::Library(Arc::new(lookup.files(sid, cancel)?)))
    }
    fn open(&self) -> Result<Reader<'_>> {
        match self {
            Self::Archive(path) => Ok(Reader::Archive(ZipArchive::new(File::open(path)?)?)),
            Self::Library(paths) => Ok(Reader::Library(paths)),
        }
    }
    pub fn sample(&self, cancel: &AtomicBool) -> Result<(PathBuf, i32)> {
        let Self::Library(paths) = self else {
            bail!("缺少本机文件")
        };
        let mut reader = self.open()?;
        for name in reader.charts()? {
            let chart = reader.read(&name, 16 * 1024 * 1024, cancel)?;
            if let Ok(general) = rosu_map::from_bytes::<rosu_map::section::general::General>(&chart)
                && let Some(path) = paths.get(&crate::lazer::music::normalized(&general.audio_file))
            {
                return Ok((path.clone(), general.preview_time));
            }
        }
        bail!("未找到本机音频")
    }
}
impl Reader<'_> {
    fn charts(&self) -> Result<Vec<String>> {
        match self {
            Self::Archive(zip) => chart_names(zip),
            Self::Library(paths) => {
                let names: Vec<_> = paths
                    .keys()
                    .filter(|k| k.ends_with(".osu"))
                    .cloned()
                    .collect();
                ensure!(names.len() <= 512, "本机谱面难度过多");
                Ok(names)
            }
        }
    }
    fn read(&mut self, name: &str, limit: u64, cancel: &AtomicBool) -> Result<Vec<u8>> {
        match self {
            Self::Archive(zip) => read_entry(zip, name, limit, cancel),
            Self::Library(paths) => {
                let path = paths
                    .get(&crate::lazer::music::normalized(name))
                    .context("本机文件缺失")?;
                let mut file = File::open(path)?;
                let size = file.metadata()?.len();
                ensure!(size <= limit, "资源过大");
                let mut bytes = vec![0; size as usize];
                for chunk in bytes.chunks_mut(64 * 1024) {
                    ensure!(!cancel.load(Ordering::Relaxed), "已取消");
                    file.read_exact(chunk)?;
                }
                Ok(bytes)
            }
        }
    }
}

pub struct Media {
    pub archive: Resources,
    pub chart: Arc<Chart>,
    pub background: Option<Background>,
    audio: Option<AudioData>,
}

// Keep the uncompressed buffer directly. Converting Vec to Arc<[u8]> copies
// the entire track before the original allocation can be released.
#[derive(Clone)]
struct AudioData(Arc<Vec<u8>>);
impl AsRef<[u8]> for AudioData {
    fn as_ref(&self) -> &[u8] {
        self.0.as_slice()
    }
}

fn read_entry(
    zip: &mut ZipArchive<File>,
    name: &str,
    limit: u64,
    cancel: &AtomicBool,
) -> Result<Vec<u8>> {
    ensure!(!cancel.load(Ordering::Relaxed), "已取消");
    let key = name.replace('\\', "/");
    let idx = zip
        .file_names()
        .position(|s| s.replace('\\', "/").eq_ignore_ascii_case(&key))
        .context("压缩包内找不到资源")?;
    let mut file = zip.by_index(idx)?;
    ensure!(file.size() <= limit, "资源过大");
    let mut bytes = vec![0; file.size() as usize];
    for chunk in bytes.chunks_mut(64 * 1024) {
        ensure!(!cancel.load(Ordering::Relaxed), "已取消");
        file.read_exact(chunk)?;
    }
    // Read to EOF for zip's checksum verification and reject a false size.
    ensure!(file.read(&mut [0])? == 0, "资源大小与压缩包目录不符");
    Ok(bytes)
}

fn chart_names(zip: &ZipArchive<File>) -> Result<Vec<String>> {
    let names: Vec<_> = zip
        .file_names()
        .filter(|n| n.to_ascii_lowercase().ends_with(".osu"))
        .take(513)
        .map(String::from)
        .collect();
    ensure!(names.len() <= 512, "压缩包内谱面过多");
    Ok(names)
}

impl Media {
    #[cfg(test)]
    pub fn load(path: &Path, diff: &Difficulty) -> Result<Self> {
        Self::load_until(path, diff, &AtomicBool::new(false))
    }
    pub fn load_until(path: &Path, diff: &Difficulty, cancel: &AtomicBool) -> Result<Self> {
        Self::from_source(Resources::Archive(path.to_owned()), diff, cancel)
    }
    pub fn from_source(source: Resources, diff: &Difficulty, cancel: &AtomicBool) -> Result<Self> {
        ensure!(!cancel.load(Ordering::Relaxed), "已取消");
        let mut reader = source.open()?;
        let mut matched = None;
        for name in reader.charts()? {
            let bytes = reader.read(&name, 16 * 1024 * 1024, cancel)?;
            let info: Metadata = rosu_map::from_bytes(&bytes)?;
            // Some mirror entries have a truncated BID. Prefer the exact ID,
            // but keep a matching version in the same ruleset as a fallback.
            let exact = info.beatmap_id as u32 == diff.bid;
            if !exact && info.version != diff.version {
                continue;
            }
            let map = Beatmap::from_bytes(&bytes)?;
            if map.mode as u8 != diff.mode {
                continue;
            }
            matched = Some(map);
            if exact {
                break;
            }
        }
        if let Some(map) = matched {
            let audio = reader
                .read(&map.audio_file, 128 * 1024 * 1024, cancel)
                .ok()
                .map(|data| AudioData(Arc::new(data)));
            let background = reader
                .read(&map.background_file, 24 * 1024 * 1024, cancel)
                .ok()
                .and_then(Background::new);
            ensure!(!cancel.load(Ordering::Relaxed), "已取消");
            return Ok(Self {
                archive: source,
                chart: Arc::new(Chart::new(map)?),
                audio,
                background,
            });
        }
        bail!("压缩包内没有匹配的难度 #{}，可能是谱面版本已变更", diff.bid)
    }
}

struct Audio {
    sink: Sink,
    _output: OutputStream,
    position: Arc<AtomicU64>,
}

impl Audio {
    fn open(bytes: AudioData, ms: f32, mods: Mods, muted: bool, playing: bool) -> Result<Self> {
        let mut stream = OutputStreamBuilder::open_default_stream()?;
        stream.log_on_drop(false);
        let sink = Sink::connect_new(stream.mixer());
        if !playing {
            sink.pause();
        }
        sink.set_volume(if muted { 0. } else { 0.38 });
        sink.set_speed(mods.speed());
        let mut source = Decoder::try_from(Cursor::new(bytes))?.track_position();
        if ms > 0. {
            source
                .try_seek(Duration::from_secs_f32(ms / 1000.))
                .map_err(|e| anyhow::anyhow!("{e}"))?;
        }
        let position = Arc::new(AtomicU64::new(ms as u64));
        let pos = position.clone();
        // Measure source time before speed conversion. DT and HT then share the same timeline.
        sink.append(
            source.periodic_access(Duration::from_millis(5), move |src| {
                pos.store(src.get_pos().as_millis() as u64, Ordering::Relaxed);
            }),
        );
        Ok(Self {
            sink,
            _output: stream,
            position,
        })
    }
}

pub struct Player {
    pub media: Media,
    pub mods: Mods,
    pub playing: bool,
    pub muted: bool,
    pub position: f32,
    last: Instant,
    audio: Option<Audio>,
}

impl Player {
    pub fn new(media: Media, mods: Mods, muted: bool) -> Self {
        let mut p = Self {
            media,
            mods,
            muted,
            playing: true,
            position: 0.,
            last: Instant::now(),
            audio: None,
        };
        p.seek(p.media.chart.start);
        p
    }

    pub fn has_audio(&self) -> bool {
        self.audio.is_some()
    }
    pub fn tick(&mut self) {
        if !self.playing {
            return;
        }
        let elapsed = self.last.elapsed().as_secs_f32() * 1000.;
        self.last = Instant::now();
        self.position += elapsed * self.mods.speed();
        if let Some(audio) = &self.audio
            && !audio.sink.empty()
        {
            let clock = audio.position.load(Ordering::Relaxed) as f32;
            if (clock - self.position).abs() > 40. {
                self.position = clock
            }
        }
        if self.position >= self.media.chart.duration {
            self.position = self.media.chart.duration;
            self.playing = false;
            if let Some(audio) = &self.audio {
                audio.sink.pause();
            }
        }
    }
    pub fn seek(&mut self, ms: f32) {
        self.position = ms.clamp(0., self.media.chart.duration);
        if let Some(a) = &self.audio
            && !a.sink.empty()
            && a.sink
                .try_seek(Duration::from_secs_f32(
                    self.position / 1000. / self.mods.speed(),
                ))
                .is_ok()
        {
            a.position.store(self.position as u64, Ordering::Relaxed);
        } else {
            self.audio = self.media.audio.clone().and_then(|data| {
                Audio::open(data, self.position, self.mods, self.muted, self.playing).ok()
            });
        }
        self.last = Instant::now();
    }
    pub fn toggle_play(&mut self) {
        if !self.playing && self.position >= self.media.chart.duration {
            self.seek(0.)
        }
        self.playing = !self.playing;
        self.last = Instant::now();
        if let Some(a) = &self.audio {
            if self.playing {
                a.sink.play()
            } else {
                a.sink.pause()
            }
        }
    }
    pub fn set_mods(&mut self, mods: Mods) {
        self.mods = mods;
        if let Some(a) = &self.audio {
            a.sink.set_speed(mods.speed())
        }
    }
    pub fn toggle_mute(&mut self) {
        self.muted = !self.muted;
        if let Some(a) = &self.audio {
            a.sink.set_volume(if self.muted { 0. } else { 0.38 })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cancelled_preview_exits_before_reading_media() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fixture.osz");
        let detail = ratings::sample_set(&path);
        let cancel = AtomicBool::new(true);
        assert!(Media::load_until(&path, &detail.bid_data[0], &cancel).is_err());
        let mut archive = ZipArchive::new(File::open(&path).unwrap()).unwrap();
        assert!(read_entry(&mut archive, "1.osu", 1024 * 1024, &cancel).is_err());
        cancel.store(false, Ordering::Relaxed);
        assert!(Media::load_until(&path, &detail.bid_data[0], &cancel).is_ok());
    }

    #[test]
    fn mod_exclusions_and_geometry() {
        let mut m = Mods::default();
        assert_eq!(m.approach(5.), 1200.);
        m.toggle("EZ");
        m.toggle("HR");
        assert!(!m.easy);
        assert_eq!(m.approach(9.), 450.);
        m.toggle("MR");
        assert_eq!(Point2(100., 200.).flip(m), Point2(412., 184.));
        m.toggle("HT");
        m.toggle("DT");
        assert_eq!(m.speed(), 1.5);
        assert!(!m.ht);
    }

    #[test]
    fn slider_reverses_and_stays_visible() {
        let map: Beatmap = "osu file format v14
[Difficulty]
SliderMultiplier:1
[TimingPoints]
0,500,4,2,0,100,1,0
[HitObjects]
100,100,1000,2,0,L|300:100,2,200
150,120,1100,1,0
"
        .parse()
        .unwrap();
        let c = Chart::new(map).unwrap();
        assert_eq!(c.notes[0].end, 3000.);
        assert_eq!(c.notes[0].at(2000.), Point2(300., 100.));
        assert_eq!(c.notes[0].at(3000.), Point2(100., 100.));
        assert_eq!(c.visible(2600., 800.)[0].start, 1000.);
    }

    #[test]
    #[ignore = "Downloads a temporary beatmap from Sayobot"]
    fn live_preview() {
        use crate::{
            api::{Api, Set},
            download::{Downloader, Job, Package},
            preferences::{Engine, environment::default_client},
        };
        let exe = default_client();
        let temp = tempfile::tempdir().unwrap();
        let dl = Downloader::new(Api::new().unwrap());
        for (sid, mode) in [(873811, 0), (873811, 1), (2488536, 2), (2570715, 3)] {
            let job = Job::new(Set::from_id(sid), Package::Mini, temp.path());
            let n = dl.fetch(&job, |_, _| {}).unwrap();
            assert!(n.bytes > 10000 && !n.title.is_empty());
            assert_eq!(n, dl.fetch(&job, |_, _| panic!("cache miss")).unwrap());
            let detail = dl.api.detail(sid).unwrap();
            let index = detail.bid_data.iter().position(|d| d.mode == mode).unwrap();
            let diff = &detail.bid_data[index];
            let media = Media::load(&job.path, diff).unwrap();
            assert_eq!(media.chart.mode, mode);
            assert!(media.chart.duration > 10000. && media.background.is_some());
            let audio = media.audio.unwrap();
            if mode == 0 && std::env::var_os("OSUFUN_TEST_AUDIO").is_some() {
                let stream = Audio::open(audio.clone(), 0., Mods::default(), true, true).unwrap();
                let deadline = Instant::now() + Duration::from_secs(4);
                while stream.position.load(Ordering::Relaxed) == 0 && Instant::now() < deadline {
                    std::thread::sleep(Duration::from_millis(50));
                }
                assert!(
                    stream.position.load(Ordering::Relaxed) > 0,
                    "audio stream stalled"
                );
                println!("muted audio stream is advancing");
            }
            let mut decoder = Decoder::try_from(Cursor::new(audio)).unwrap();
            decoder.try_seek(Duration::from_secs(5)).unwrap();
            assert!(decoder.next().is_some());
            let cases: &[_] = if mode == 0 {
                &["DT", "HT", "HR", "EZ", "HD", "MR", "HD HR DT"]
            } else {
                &["DT"]
            };
            for case in cases {
                let mut mods = Mods::default();
                for id in case.split_whitespace() {
                    mods.toggle(id);
                }
                let values = ratings::calculate(
                    &Resources::Archive(job.path.clone()),
                    &detail.bid_data,
                    mods,
                    Engine::Auto,
                    exe.as_deref(),
                    &Default::default(),
                )
                .unwrap();
                let r = values[index].unwrap();
                println!(
                    "{} [{}] {case} {:.2} -> {:.2}, estimated={}, {}/{} rated",
                    diff.mode_name(),
                    diff.version,
                    r.base,
                    r.value,
                    r.estimated,
                    values.iter().flatten().count(),
                    values.len()
                );
                assert!(r.base > 0. && r.value > 0.);
                if *case == "DT" {
                    assert!(r.value > r.base);
                }
            }
        }
    }
}
