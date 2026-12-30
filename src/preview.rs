//! 谱面预览。[`Media`] 负责从本机曲库或压缩包读取资源，
//! [`Player`] 管理播放时间与 Mods。画面由 [`crate::playfield`] 根据当前进度绘制。

mod adjustment;
mod audio;
mod dance;
pub(crate) mod export;
pub mod ratings;
pub mod recording;
mod sounds;
pub(crate) mod standard;
pub mod video;
pub(crate) mod visibility;
use crate::api::Difficulty;
pub(crate) use adjustment::{Adjustments, Parameter};
use anyhow::{Context, Result, bail, ensure};
use audio::{Audio, Position};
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
    io::Read,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};
use zip::ZipArchive;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Hash)]
pub struct Mods {
    pub(crate) da: Adjustments,
    pub hard: bool,
    pub easy: bool,
    pub hidden: bool,
    pub(crate) only_fade_approach: bool,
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
            "DA" => self.da.active(),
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
                self.da = Adjustments::default();
                self.easy = false
            }
            "EZ" => {
                self.easy = !self.easy;
                self.da = Adjustments::default();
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
        if let Some(ar) = self.da.get(Parameter::Ar) {
            // OsuHitObject 的 TimePreempt 按 double 插值后截为整数，不截断 AR 本身。
            let delta = (f64::from(ar) - 5.) / 5.;
            return (1200. - delta * if ar < 5. { 600. } else { 750. }).trunc() as f32;
        }
        let ar = self.adjust(ar, false);
        1200. - (ar - 5.) * if ar < 5. { 120. } else { 150. }
    }
    pub fn radius(self, cs: f32) -> f32 {
        54.4 - 4.48 * self.parameter(Parameter::Cs, cs)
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
    // 纵向 MR 会在叠打阶段改变路径，原始相对坐标仍须同步翻转。
    reflected_y: bool,
    // 经典锁定还要区分正叠打和滑条末尾的负叠打，不能从偏移后的坐标反推。
    positive_stack: bool,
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
    block_ends: Vec<f32>,
    pub mode: u8,
    pub cs: f32,
    pub ar: f32,
    pub duration: f32,
    pub start: f32,
    pub density: Vec<f32>,
}

impl Chart {
    const BLOCK: usize = 32;

    fn new(map: &mut Beatmap, replay_end: Option<f32>, cancel: &AtomicBool) -> Result<Self> {
        ensure!(!map.hit_objects.is_empty(), "该难度没有可播放的物件");
        ensure!(map.hit_objects.len() <= 250_000, "谱面物件过多，无法预览");
        // 长图按滑条数摊分采样预算，路径点本身最多约占 32 MiB。
        let sliders = map
            .hit_objects
            .iter()
            .filter(|o| matches!(o.kind, HitObjectKind::Slider(_)))
            .count();
        let sample_cap = ((4 * 1024 * 1024) / sliders.max(1) - 1).clamp(1, 512);
        let mut combo = 0;
        let mut number = 0;
        let mut last = 0f32;
        let mut notes = Vec::with_capacity(map.hit_objects.len());
        for obj in &mut map.hit_objects {
            ensure!(!cancel.load(Ordering::Relaxed), "已取消");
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
                    let n = ((curve.dist() / 5.).ceil() as usize).clamp(1, sample_cap);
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
                reflected_y: false,
                positive_stack: false,
                spinner: matches!(obj.kind, HitObjectKind::Spinner(_)),
                number,
                combo,
                rim: sound.has_flag(HitSoundType::WHISTLE | HitSoundType::CLAP),
                big: sound.has_flag(HitSoundType::FINISH),
                latest_end: last,
            });
        }
        // 失败、提前结束的录像只播放到最后一帧。密度图也要按同一时长分桶。
        let duration = replay_end.unwrap_or(last + 1000.);
        let density = Self::density(duration, notes.iter().map(|n| n.start));
        Ok(Self {
            mode: map.mode as u8,
            block_ends: notes
                .chunks(Self::BLOCK)
                .map(|chunk| {
                    chunk
                        .iter()
                        .map(|n| n.end)
                        .fold(f32::NEG_INFINITY, f32::max)
                })
                .collect(),
            cs: map.circle_size,
            ar: map.approach_rate,
            duration,
            start: (notes[0].start - 1300.).max(0.),
            notes,
            density,
        })
    }

    fn density(duration: f32, starts: impl Iterator<Item = f32>) -> Vec<f32> {
        let mut density = vec![0f32; 160];
        for start in starts {
            let i = (start / duration * density.len() as f32) as usize;
            if let Some(v) = density.get_mut(i) {
                *v += 1.;
            }
        }
        let max = density.iter().copied().fold(1f32, f32::max);
        for v in &mut density {
            *v = (*v / max).sqrt();
        }
        density
    }

    pub fn visible(
        &self,
        ms: f32,
        approach: f32,
    ) -> impl DoubleEndedIterator<Item = (usize, &Note)> {
        // 用前缀最晚结束时间二分。长滑条或长按键跨越上千个短物件时，
        // 再按块跳过已经结束的部分，原下标仍可直接查找回放判定。
        let from = ms - 180.;
        let begin = self.notes.partition_point(|n| n.latest_end < from);
        let end = self.notes.partition_point(|n| n.start <= ms + approach);
        self.notes[..end]
            .chunks(Self::BLOCK)
            .zip(&self.block_ends)
            .enumerate()
            .skip(begin / Self::BLOCK)
            .filter(move |(_, (_, last))| **last >= from)
            .flat_map(move |(block, (chunk, _))| {
                chunk
                    .iter()
                    .enumerate()
                    .filter(move |(_, note)| note.end >= from)
                    .map(move |(i, note)| (block * Self::BLOCK + i, note))
            })
    }

    pub fn cursor(&self, ms: f32) -> Point2 {
        let index = self.notes.partition_point(|n| n.start <= ms);
        if index == 0 {
            return self.notes.first().map_or(Point2(256., 192.), |n| n.pos);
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
#[cfg_attr(test, derive(Clone))]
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
pub(crate) enum Reader<'a> {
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
    pub(crate) fn open(&self) -> Result<Reader<'_>> {
        match self {
            Self::Archive(path) => {
                let zip = ZipArchive::new(File::open(path)?)?;
                ensure!(zip.len() <= 32768, "压缩包文件目录过大");
                let mut bytes_left = 8 * 1024 * 1024_usize;
                for name in zip.file_names() {
                    bytes_left = bytes_left
                        .checked_sub(name?.len())
                        .context("压缩包文件目录过大")?;
                }
                Ok(Reader::Archive(zip))
            }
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
    pub(crate) fn names(&self) -> Result<Vec<String>> {
        match self {
            Self::Archive(zip) => zip.file_names().map(|s| Ok(s?.into_owned())).collect(),
            Self::Library(paths) => Ok(paths.keys().cloned().collect()),
        }
    }
    pub(crate) fn charts(&self) -> Result<Vec<String>> {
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
    pub(crate) fn read(&mut self, name: &str, limit: u64, cancel: &AtomicBool) -> Result<Vec<u8>> {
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

#[cfg_attr(test, derive(Clone))]
pub struct Media {
    pub archive: Resources,
    pub chart: Arc<Chart>,
    // 选图 API 可能省略或截断参数，调节 DA 时保留实际加载的原谱值。
    pub(crate) preview_difficulty: Option<[f32; 4]>,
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
        .index_for_name(name)
        .or_else(|| {
            zip.file_names()
                .position(|s| s.is_ok_and(|s| s.replace('\\', "/").eq_ignore_ascii_case(&key)))
        })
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
    let mut names = Vec::new();
    for name in zip.file_names() {
        let name = name?;
        if name
            .rsplit_once('.')
            .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("osu"))
        {
            ensure!(names.len() < 512, "压缩包内谱面过多");
            names.push(name.into_owned());
        }
    }
    Ok(names)
}

/// 先看难度编号、名称和模式。即使有多个同名难度，也只为最终选中的文件展开滑条。
fn matching_chart(
    reader: &mut Reader<'_>,
    diff: &Difficulty,
    cancel: &AtomicBool,
    mut remaining: u64,
) -> Result<Vec<u8>> {
    use rosu_map::section::general::General;

    // 本机未上传谱面的编号可能为 0 或 -1，两者都不能当作精确匹配。
    let bid = i32::try_from(diff.bid).ok().filter(|&id| id > 0);
    let mut fallback = None;
    for name in reader.charts()? {
        ensure!(!cancel.load(Ordering::Relaxed), "已取消");
        let bytes = reader.read(
            &name,
            remaining.min(crate::download::CHART_FILE_LIMIT),
            cancel,
        )?;
        remaining -= bytes.len() as u64;
        let info: Metadata = rosu_map::from_bytes(&bytes)?;
        let exact = bid == Some(info.beatmap_id);
        if !exact && (fallback.is_some() || info.version != diff.version) {
            continue;
        }
        ensure!(!cancel.load(Ordering::Relaxed), "已取消");
        let general: General = rosu_map::from_bytes(&bytes)?;
        if general.mode as u8 != diff.mode {
            continue;
        }
        // 部分镜像会截断 BID。保留一个同模式、同名候选，继续寻找准确编号。
        if exact || bid.is_none() {
            return Ok(bytes);
        }
        fallback = Some(bytes);
    }
    ensure!(!cancel.load(Ordering::Relaxed), "已取消");
    fallback.with_context(|| format!("压缩包内没有匹配的难度 #{}，可能是谱面版本已变更", diff.bid))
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
        let mut map = {
            let bytes =
                matching_chart(&mut reader, diff, cancel, crate::download::CHART_SCAN_LIMIT)?;
            crate::beatmap::decode::<Beatmap>(&bytes, cancel)?
        };
        ensure!(map.mode as u8 == diff.mode, "谱面模式不匹配");
        let chart = Chart::new(&mut map, None, cancel)?;
        let mut media = Self::assemble(
            &mut reader,
            source.clone(),
            chart,
            &map.audio_file,
            Some(&map.background_file),
            cancel,
        )?;
        media.preview_difficulty = Some([
            map.circle_size,
            map.approach_rate,
            map.overall_difficulty,
            map.hp_drain_rate,
        ]);
        Ok(media)
    }

    fn assemble(
        reader: &mut Reader<'_>,
        source: Resources,
        chart: Chart,
        audio_file: &str,
        background_file: Option<&str>,
        cancel: &AtomicBool,
    ) -> Result<Self> {
        Self::with_files(
            reader,
            source,
            chart,
            Some(audio_file),
            background_file,
            cancel,
        )
    }

    fn with_files(
        reader: &mut Reader<'_>,
        source: Resources,
        chart: Chart,
        audio_file: Option<&str>,
        background_file: Option<&str>,
        cancel: &AtomicBool,
    ) -> Result<Self> {
        let audio = audio_file
            .and_then(|file| reader.read(file, 128 * 1024 * 1024, cancel).ok())
            .map(|data| AudioData(Arc::new(data)));
        ensure!(!cancel.load(Ordering::Relaxed), "已取消");
        let background = background_file
            .and_then(|file| reader.read(file, 24 * 1024 * 1024, cancel).ok())
            .and_then(Background::new);
        ensure!(!cancel.load(Ordering::Relaxed), "已取消");
        Ok(Self {
            archive: source,
            chart: Arc::new(chart),
            preview_difficulty: None,
            audio,
            background,
        })
    }
}

pub struct Player {
    pub media: Media,
    pub replay: Option<recording::ReplayTrack>,
    /// 观看速度独立于原局的实际倍率，不能改变原始 KPS 和按键间隔。
    pub watch_rate: f32,
    pub loop_start: Option<f32>,
    pub loop_end: Option<f32>,
    resume_on_show: bool,
    dance: bool,
    pub mods: Mods,
    pub playing: bool,
    pub muted: bool,
    // 只在查询画面时收窄为 f32。高刷新率下每帧把数毫秒加到长谱的
    // 大时间戳会持续积累误差，连续快进再回退也可能偏离原帧。
    time_ms: f64,
    /// 跳转、循环和手动变速都会中断可比较的连续计时区间。
    pub(crate) clock_epoch: u64,
    last: Instant,
    audio: Option<Audio>,
    // 暂停打开的回放只保留素材。第一次真正播放才申请设备、建立解码线程。
    audio_pending: bool,
}

impl Player {
    pub fn new(media: Media, mods: Mods, muted: bool) -> Self {
        Self::start(media, mods, muted, None, false)
    }

    fn start(
        media: Media,
        mods: Mods,
        muted: bool,
        replay: Option<recording::ReplayTrack>,
        hidden: bool,
    ) -> Self {
        let time_ms = f64::from(media.chart.start);
        let audio_pending =
            media.audio.is_some() || replay.as_ref().is_some_and(|r| !r.sounds.is_empty());
        let mut p = Self {
            media,
            replay,
            watch_rate: 1.,
            loop_start: None,
            loop_end: None,
            mods,
            muted,
            playing: !hidden,
            resume_on_show: hidden,
            dance: false,
            time_ms,
            clock_epoch: 0,
            last: Instant::now(),
            audio: None,
            audio_pending,
        };
        p.sync_audio(None);
        p
    }

    pub fn has_audio(&self) -> bool {
        self.audio_pending || self.audio.as_ref().is_some_and(Audio::available)
    }

    pub fn position(&self) -> f32 {
        self.time_ms as f32
    }

    fn predict(&self, elapsed: f64) -> f64 {
        if let Some(track) = &self.replay
            && track.data.is_variable()
        {
            let real = track.data.real_time(self.time_ms);
            track
                .data
                .map_time(real + elapsed * f64::from(self.watch_rate))
        } else {
            self.time_ms + elapsed * f64::from(self.playback_rate())
        }
    }

    pub fn tick(&mut self) {
        if !self.playing {
            return;
        }
        // 一帧可能只过了几毫秒，也可能刚从最小化恢复。按实际时间差推进，
        // 再用音轨纠正较大的偏差。没有可用音频时，画面仍能按相同规则前进。
        let now = Instant::now();
        let elapsed = now.duration_since(self.last).as_secs_f64() * 1000.;
        self.last = now;
        let predicted = self.predict(elapsed);
        let position = match self.audio.as_ref().map(Audio::position) {
            Some(Position::Preparing) => return,
            Some(Position::Playing(clock)) if (f64::from(clock) - predicted).abs() > 40. => {
                f64::from(clock)
            }
            _ => predicted,
        };
        self.advance_to(position);
    }
    fn advance_to(&mut self, position: f64) {
        self.time_ms = if let (Some(a), Some(b)) = (self.loop_start, self.loop_end) {
            if position >= f64::from(b) {
                self.seek(a);
                return;
            }
            // 解码器可能先回报 A 点之前的音频包。等待时钟追上，避免不停重建音源。
            position.max(f64::from(a))
        } else {
            position
        };
        if self.time_ms >= f64::from(self.media.chart.duration) {
            self.time_ms = f64::from(self.media.chart.duration);
            self.playing = false;
            self.sync_audio(None);
        }
    }
    fn sink_speed(&self) -> f32 {
        if self.replay.is_some() {
            self.watch_rate
        } else {
            self.mods.speed()
        }
    }
    fn sync_audio(&mut self, seek: Option<f32>) {
        let rate = self.sink_speed();
        if let Some(audio) = &mut self.audio {
            audio.sync(seek, self.playing, self.muted, rate);
        } else if self.audio_pending && self.playing {
            // 从现在的播放头开始。若设备不可用，后续循环、逐帧和跳转沿用静音时钟。
            self.audio_pending = false;
            let tracks = audio::Tracks {
                music: self.media.audio.take(),
                replay: self
                    .replay
                    .as_ref()
                    .map(|r| (r.sounds.clone(), r.data.clone())),
            };
            self.audio = Audio::start(tracks, self.position(), rate, self.muted, true).ok();
        }
    }
    pub fn seek(&mut self, ms: f32) {
        self.seek_to(f64::from(ms));
    }

    pub fn seek_by(&mut self, delta_ms: f64) {
        self.seek_to(self.time_ms + delta_ms);
    }

    fn seek_to(&mut self, ms: f64) {
        if !ms.is_finite() {
            return;
        }
        self.time_ms = ms.clamp(0., f64::from(self.media.chart.duration));
        self.clock_epoch = self.clock_epoch.wrapping_add(1);
        if let (Some(a), Some(b)) = (self.loop_start, self.loop_end)
            && !(a..=b).contains(&self.position())
        {
            self.clear_loop();
        }
        self.sync_audio(Some(self.position()));
        self.last = Instant::now();
    }
    pub fn restart(&mut self) {
        self.clear_loop();
        self.playing = true;
        self.seek(0.);
    }

    pub fn toggle_play(&mut self) {
        if !self.playing
            && let (Some(a), Some(b)) = (self.loop_start, self.loop_end)
            && !(a..b).contains(&self.position())
        {
            self.seek(a)
        } else if !self.playing && self.position() >= self.media.chart.duration {
            self.seek(0.)
        }
        self.playing = !self.playing;
        self.last = Instant::now();
        self.sync_audio(None);
    }
    pub fn set_mods(&mut self, mods: Mods) {
        if self.replay.is_some() {
            return;
        }
        let changed_speed = self.mods.speed() != mods.speed();
        if changed_speed {
            self.tick();
            self.clock_epoch = self.clock_epoch.wrapping_add(1);
        }
        self.mods = mods;
        if changed_speed {
            self.sync_audio(None);
        }
    }
    pub fn toggle_mute(&mut self) {
        self.muted = !self.muted;
        self.sync_audio(None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rodio::Source;
    use std::time::Duration;
    #[test]
    fn long_silent_preview_keeps_submillisecond_time_when_seeking_and_advancing() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("fixture.osz");
        let detail = ratings::sample_set(&path);
        let mut media = Media::load(&path, &detail.bid_data[0]).unwrap();
        Arc::get_mut(&mut media.chart).unwrap().duration = 7_200_000.;
        let mut p = Player::new(media, Mods::default(), true);
        let original = 7734.8623;
        p.seek(original);
        for _ in 0..128 {
            p.seek_by(5000.);
        }
        for _ in 0..128 {
            p.seek_by(-5000.);
        }
        assert_eq!(p.position(), original);
        p.seek(3_600_000.);
        for _ in 0..24_000 {
            p.advance_to(p.predict(1000. / 240.));
        }
        assert_eq!(p.position(), 3_700_000.);
        p.seek_by(f64::NAN);
        assert_eq!(p.position(), 3_700_000.);
        p.seek_by(-4_000_000.);
        assert_eq!(p.position(), 0.);
    }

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
    fn preview_matches_mode_and_positive_id_before_name_with_a_shared_budget() -> Result<()> {
        use std::io::Write;
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("modes.osz");
        let mut archive = zip::ZipWriter::new(File::create(&path)?);
        let mut charts = Vec::new();
        for (mode, id, name, start) in [
            (1, 42, "Same", 300),
            (0, 0, "Same", 400),
            (0, 42, "Renamed", 500),
            (0, 0, "Other", 600),
        ] {
            let bytes = format!(
                "osu file format v14\n[General]\nMode:{mode}\n[Metadata]\nTitle:Test\nVersion:{name}\nBeatmapID:{id}\n[HitObjects]\n64,192,{start},1,0\n"
            ).into_bytes();
            archive.start_file(
                format!("{start}.osu"),
                zip::write::SimpleFileOptions::default(),
            )?;
            archive.write_all(&bytes)?;
            charts.push(bytes);
        }
        drop(archive.finish()?);
        let diff = |bid, name: &str| Difficulty {
            bid,
            version: name.into(),
            mode: 0,
            ..Default::default()
        };
        let source = Resources::Archive(path.clone());
        let cancel = AtomicBool::new(false);
        let read =
            |diff: &Difficulty, budget| matching_chart(&mut source.open()?, diff, &cancel, budget);
        let prefix = charts[..3].iter().map(|c| c.len() as u64).sum::<u64>();
        let total = prefix + charts[3].len() as u64;
        // 错误模式的同编号、同模式的同名候选都要计入读量，但不能压过后来的精确结果。
        let exact = diff(42, "Same");
        assert_eq!(read(&exact, prefix)?, charts[2]);
        assert!(read(&exact, prefix - 1).is_err());
        assert_eq!(Media::load(&path, &exact)?.chart.notes[0].start, 500.);
        assert_eq!(read(&diff(99, "Same"), total)?, charts[1]);
        assert_eq!(read(&diff(0, "Other"), total)?, charts[3]);
        assert!(read(&diff(0, "Missing"), total).is_err());
        cancel.store(true, Ordering::Relaxed);
        assert!(read(&exact, total).is_err());
        Ok(())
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
        let mut map: Beatmap = "osu file format v14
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
        let c = Chart::new(&mut map, None, &AtomicBool::new(false)).unwrap();
        assert_eq!(c.notes[0].end, 3000.);
        assert_eq!(c.notes[0].at(2000.), Point2(300., 100.));
        assert_eq!(c.notes[0].at(3000.), Point2(100., 100.));
        assert_eq!(c.visible(2600., 800.).next().unwrap().1.start, 1000.);
    }

    #[test]
    fn long_holds_do_not_keep_expired_objects_in_the_draw_list() {
        let mut raw = String::from(
            "osu file format v14\n[General]\nMode:3\n[HitObjects]\n64,192,1000,128,0,60000:0:0:0:0:\n",
        );
        for i in 1..=2000 {
            raw.push_str(&format!("256,192,{},1,0\n", 1000 + 20 * i));
        }
        let c = Chart::new(&mut raw.parse().unwrap(), None, &AtomicBool::new(false)).unwrap();
        for ms in [30_000., 1500., 59_000., 60_500.] {
            let expected: Vec<_> = c
                .notes
                .iter()
                .enumerate()
                .rev()
                .filter(|(_, n)| n.end >= ms - 180. && n.start <= ms + 700.)
                .map(|(i, _)| i)
                .collect();
            assert_eq!(
                c.visible(ms, 700.)
                    .rev()
                    .map(|(i, _)| i)
                    .collect::<Vec<_>>(),
                expected
            );
        }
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
                let _device = crate::test_audio::muted_device();
                let stream = Audio::open(audio.clone(), 0., 1., true, true).unwrap();
                let deadline = Instant::now() + Duration::from_secs(4);
                while !matches!(stream.position(), Position::Playing(ms) if ms > 0.)
                    && Instant::now() < deadline
                {
                    std::thread::sleep(Duration::from_millis(50));
                }
                assert!(
                    matches!(stream.position(), Position::Playing(ms) if ms > 0.),
                    "audio stream stalled"
                );
                println!("muted audio stream is advancing");
            }
            let mut decoder = crate::music::decoder::bytes(audio, None).unwrap();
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
