//! 回放与选图预览共享画布和音频时钟。回放必须使用原局的难度版本和操作轨迹，
//! 不能借用选图预览的同名难度兜底或自动光标。
pub mod judgement;
pub mod score;
mod stack;
use super::sounds::Sounds;
use super::{Beatmap, Media, Mods, Player, Reader, Resources};
use crate::{
    lazer::{Location, replays},
    replay::Replay,
};
use crate::{
    preferences::{ReplayOptions, ReplaySkin},
    skin::Skin,
    storyboard::Storyboard,
};
use anyhow::{Context, Result, bail, ensure};
use judgement::{Judgements, Part};
use md5::{Digest, Md5};
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

pub struct ReplayTrack {
    pub data: Arc<Replay>,
    pub judgements: Arc<Judgements>,
    pub score: score::ScoreTimeline,
    pub skin: Option<Arc<Skin>>,
    pub storyboard: Option<Arc<Storyboard>>,
    pub story_warning: Option<String>,
    pub video: Option<Arc<super::video::Video>>,
    pub options: ReplayOptions,
    pub(super) sounds: Arc<Sounds>,
    pub mistakes: Arc<[f32]>,
    pub title: String,
    pub artist: String,
    pub version: String,
    pub mods_label: String,
    pub warning: Option<String>,
}

impl ReplayTrack {
    pub fn sync_effects(&self) {
        self.sounds.apply(&self.options);
    }
    pub fn sound_count(&self) -> usize {
        self.sounds.count()
    }
}

pub struct Recording {
    media: Media,
    pub(super) track: ReplayTrack,
    mods: Mods,
}

fn matches_chart(bytes: &[u8], expected: &str) -> bool {
    format!("{:x}", Md5::digest(bytes)).eq_ignore_ascii_case(expected)
}

fn from_archive(reader: &mut Reader<'_>, hash: &str, cancel: &AtomicBool) -> Result<Vec<u8>> {
    let mut remaining = 128 * 1024 * 1024;
    for name in reader.charts()? {
        let bytes = reader.read(&name, 16 * 1024 * 1024, cancel)?;
        ensure!(bytes.len() <= remaining, "谱面包中的难度文件过大");
        remaining -= bytes.len();
        if matches_chart(&bytes, hash) {
            return Ok(bytes);
        }
    }
    bail!("所选谱面包中没有这场回放对应的谱面版本，请选择游玩时的原始 .osz 文件")
}

impl Recording {
    /// 解压、版本匹配、资源读取都在工作线程上完成。只读本机文件，不调用在线搜索。
    #[cfg(test)]
    pub fn load(
        bytes: &[u8],
        location: Location,
        archive: Option<&Path>,
        cancel: &AtomicBool,
    ) -> Result<Self> {
        Self::with_options(bytes, location, archive, ReplayOptions::default(), cancel)
    }

    pub fn with_options(
        bytes: &[u8],
        location: Location,
        archive: Option<&Path>,
        options: ReplayOptions,
        cancel: &AtomicBool,
    ) -> Result<Self> {
        let replay = Replay::parse_with_cancel(bytes, cancel)?;
        ensure!(
            replay.last_ms.is_finite() && replay.last_ms > 0. && replay.last_ms <= 86_400_000.,
            "回放缺少有效的播放时段"
        );
        let hash = &replay.beatmap_md5;
        let (source, local) = if let Some(path) = archive {
            (Resources::Archive(path.into()), None)
        } else {
            let mut files = replays::resolve(location.clone(), hash, cancel)?;
            files
                .resources
                .insert(format!("{hash}.osu"), files.chart_path);
            (
                Resources::Library(Arc::new(files.resources)),
                Some(files.chart),
            )
        };
        let mut reader = source.open().context("无法读取谱面资源")?;
        let raw = match local {
            Some(bytes) => bytes,
            None => from_archive(&mut reader, hash, cancel)?,
        };
        let mut map = Beatmap::from_bytes(&raw)?;
        let mut replay = replay;
        ensure!(map.mode as u8 == 0, "此版本仅支持 osu! 标准模式回放");
        ensure!(
            [&map.title, &map.artist, &map.version]
                .iter()
                .all(|v| v.len() <= 4096),
            "谱面标题、歌手或难度名称过长"
        );
        ensure!(!cancel.load(Ordering::Relaxed), "已取消");
        let score_base = score::Base::new(&map);
        let layout = layout(&replay.mods, &mut map);
        let format = map.format_version;
        let leniency = map.stack_leniency;
        let mut chart = super::Chart::new(&mut map, Some(replay.last_ms), cancel)?;
        chart.start = chart
            .start
            .min(replay.first_ms.max(0.))
            .min((chart.duration - 1500.).max(0.));
        stack::apply(&mut chart, &layout, format, leniency, cancel)?;
        let (score, judgements) = reconstruct(
            &map,
            &chart,
            layout.mods,
            &mut replay,
            score_base,
            location.exe.as_deref().map(|exe| (raw.as_slice(), exe)),
            cancel,
        )?;
        let mut warnings = layout.warning.into_iter().collect::<Vec<_>>();
        if replay.mods.iter().any(|m| m["acronym"] == "AS") {
            warnings.push("AS 速度由命中结果估算".into());
        }
        // 时间轴最多绘制 1200 个分桶标记，逐个跳转仍按完整判定表查找。
        let mut mistakes = Vec::new();
        let mut previous = None;
        for &i in judgements.mistakes() {
            let t = (judgements.events[i].ms / chart.duration).clamp(0., 1.);
            let bucket = ((t * 1200.) as u32).min(1199);
            if previous != Some(bucket) {
                mistakes.push(t);
                previous = Some(bucket);
            }
        }
        ensure!(!cancel.load(Ordering::Relaxed), "已取消");
        let mut skin = match &options.skin {
            ReplaySkin::Native => Ok(None),
            ReplaySkin::File(path) => Skin::load(path, cancel).map(Some),
            ReplaySkin::Lazer => replays::selected_skin(&location, cancel)
                .and_then(|files| Skin::from_library(&files, cancel))
                .map(Some),
        }
        .unwrap_or_else(|e| {
            warnings.push(format!("已使用默认皮肤 · {e}"));
            None
        });
        let mut story_warning = None;
        let storyboard =
            match Storyboard::parse(&raw, &map, &mut reader, &replay, &judgements, cancel) {
                Ok(story) => {
                    let story = if options.storyboard {
                        story.load_images(&mut reader, skin.as_ref(), cancel)?
                    } else {
                        story
                    };
                    story_warning = story.warning();
                    (!story.is_empty() || story.has_sprites()).then(|| Arc::new(story))
                }
                Err(err) => {
                    warnings.push(format!("故事板不可用 · {err}"));
                    None
                }
            };
        let video = storyboard
            .as_deref()
            .and_then(Storyboard::video)
            .map(|spec| Arc::new(super::video::Video::new(spec.clone(), source.clone())));
        drop(raw);
        let sounds = Sounds::build(
            super::sounds::Timeline {
                map: &map,
                chart: &chart,
                events: &judgements,
                replay: &replay,
            },
            skin.as_ref(),
            storyboard.as_deref(),
            &mut reader,
            cancel,
        )?;
        sounds.apply(&options);
        if let Some(skin) = &mut skin {
            skin.discard_samples();
        }
        // 先丢弃判定用的原始物件和曲线，再读入音乐和背景，降低加载峰值。
        let Beatmap {
            title,
            artist,
            version,
            audio_file,
            background_file,
            ..
        } = map;
        drop(map.hit_objects);
        ensure!(!cancel.load(Ordering::Relaxed), "已取消");
        let media = Media::assemble(
            &mut reader,
            source.clone(),
            chart,
            &audio_file,
            &background_file,
            cancel,
        )?;
        Ok(Self {
            media,
            track: ReplayTrack {
                title,
                artist,
                version,
                data: Arc::new(replay),
                mods_label: layout.label,
                warning: (!warnings.is_empty()).then(|| warnings.join("  ·  ")),
                judgements: Arc::new(judgements),
                score,
                mistakes: mistakes.into(),
                skin: skin.map(Arc::new),
                storyboard,
                story_warning,
                video,
                options,
                sounds: Arc::new(sounds),
            },
            mods: layout.mods,
        })
    }

    pub fn into_player(self, muted: bool, hidden: bool) -> Player {
        Player::start(self.media, self.mods, muted, Some(self.track), hidden)
    }
}

/// 播放和只读校验使用同一条纯 Rust 路径，测试无需启动音频设备或加载贴图。
fn reconstruct(
    map: &Beatmap,
    chart: &super::Chart,
    mods: Mods,
    replay: &mut Replay,
    score_base: score::Base,
    source: Option<(&[u8], &Path)>,
    cancel: &AtomicBool,
) -> Result<(score::ScoreTimeline, Judgements)> {
    replay.configure_ramp(chart.notes[0].start, chart.notes.last().unwrap().end);
    let mut judgements = Judgements::trace(map, chart, mods, replay, cancel)?;
    if replay.mods.iter().any(|m| m["acronym"] == "AS") {
        let starts = chart
            .notes
            .iter()
            .filter(|n| !n.spinner)
            .map(|n| n.start)
            .collect::<Vec<_>>();
        replay.configure_adaptive(judgements.events.iter().filter_map(|event| {
            if !matches!(event.part, Part::Circle | Part::Head) {
                return None;
            }
            let scheduled = chart.notes[event.object].start;
            let prev = starts.partition_point(|&t| t < scheduled).checked_sub(1)?;
            Some((event.ms, scheduled - starts[prev], event.offset_ms))
        }));
        drop(judgements);
        judgements = Judgements::trace(map, chart, mods, replay, cancel)?;
    }
    let score = score::ScoreTimeline::select(
        map,
        chart,
        replay,
        &mut judgements,
        score_base,
        source,
        cancel,
    )?;
    Ok((score, judgements))
}

struct Layout {
    mods: Mods,
    vertical: bool,
    label: String,
    warning: Option<String>,
}

fn layout(raw: &[serde_json::Value], map: &mut Beatmap) -> Layout {
    let mut mods = Mods::default();
    let mut vertical = false;
    let mut labels = Vec::new();
    let mut approximate = Vec::new();
    for m in raw {
        let Some(id) = m["acronym"].as_str().or_else(|| m.as_str()) else {
            continue;
        };
        let params = &m["settings"];
        labels.push(id);
        match id {
            "HR" => mods.hard = true,
            "EZ" => mods.easy = true,
            "HD" => mods.hidden = true,
            "WU" | "WD" | "AS" => {}
            "DT" | "NC" => mods.dt = true,
            "HT" | "DC" => mods.ht = true,
            "MR" => {
                // lazer 可沿水平、垂直或两轴镜像。与 HR 的难度调整分开处理。
                match params["reflection"]
                    .as_str()
                    .unwrap_or("horizontal")
                    .to_ascii_lowercase()
                    .as_str()
                {
                    "vertical" => vertical = true,
                    "both" => {
                        vertical = true;
                        mods.mirror = true;
                    }
                    _ => mods.mirror = true,
                }
            }
            "DA" => {
                if let Some(od) = params["overall_difficulty"].as_f64() {
                    map.overall_difficulty = od.clamp(0., 10.) as f32;
                }
                if let Some(ar) = params["approach_rate"].as_f64() {
                    map.approach_rate = ar.clamp(0., 10.) as f32;
                }
                if let Some(cs) = params["circle_size"].as_f64() {
                    map.circle_size = cs.clamp(0., 10.) as f32;
                }
            }
            "NM" | "NF" | "SO" | "PF" | "SD" | "CL" | "RX" | "AP" | "TD" | "V2" | "AT" => {}
            _ => approximate.push(id),
        }
    }
    Layout {
        mods,
        vertical,
        label: if labels.is_empty() {
            "NM".into()
        } else {
            labels.join(" ")
        },
        warning: (!approximate.is_empty())
            .then(|| format!("{} 效果未模拟，轨迹为原始记录", approximate.join(" "))),
    }
}

pub struct Resume {
    ms: f32,
    watch_rate: f32,
    a: Option<f32>,
    b: Option<f32>,
    playing: bool,
}

impl Player {
    pub fn bookmark(&self) -> Resume {
        Resume {
            ms: self.position,
            watch_rate: self.watch_rate,
            a: self.loop_start,
            b: self.loop_end,
            playing: self.playing || self.resume_on_show,
        }
    }
    pub fn restore(&mut self, state: Resume, hidden: bool) {
        self.watch_rate = state.watch_rate;
        self.loop_start = state.a;
        self.loop_end = state.b;
        self.playing = state.playing && !hidden;
        self.resume_on_show = state.playing && hidden;
        self.seek(state.ms);
    }

    // 回放的循环点和结束点依赖界面时钟。隐藏后暂停音轨，只有自动暂停的会话才随窗口恢复。
    pub fn replay_visibility(&mut self, visible: bool) {
        if !visible && self.playing {
            self.resume_on_show = true;
            self.toggle_play();
        } else if visible && self.resume_on_show {
            self.resume_on_show = false;
            if !self.playing {
                self.toggle_play();
            }
        }
    }

    pub(super) fn playback_rate(&self) -> f32 {
        self.replay.as_ref().map_or_else(
            || self.mods.speed(),
            |r| r.data.rate_at(self.position) * self.watch_rate,
        )
    }

    pub fn set_watch_rate(&mut self, speed: f32) {
        if self.replay.is_none() || !(0.25..=1.5).contains(&speed) || self.watch_rate == speed {
            return;
        }
        self.tick();
        self.watch_rate = speed;
        self.sync_audio(None);
    }

    /// 暂停在重演出现失误的时刻，方便继续逐帧检查。
    pub fn jump_mistake(&mut self, forward: bool) {
        let Some(track) = self.replay.as_ref() else {
            return;
        };
        let Some(target) = track
            .judgements
            .next_mistake(self.position, forward)
            .map(|e| e.ms)
        else {
            return;
        };
        if self.playing {
            self.toggle_play();
        }
        self.seek(target);
    }

    pub fn nearest_mistake(&self, ms: f32, radius: f32) -> Option<usize> {
        let j = &self.replay.as_ref()?.judgements;
        let mistakes = j.mistakes();
        let next = mistakes.partition_point(|&i| j.events[i].ms < ms);
        let distance = |i: usize| (j.events[mistakes[i]].ms - ms).abs();
        (next.saturating_sub(1)..(next + 1).min(mistakes.len()))
            .min_by(|&i, &k| distance(i).total_cmp(&distance(k)))
            .filter(|&i| distance(i) <= radius)
    }

    /// 失误附近的回看片段以原局游玩时间定长。DT、WU、AS 下也保留 3 秒上下文。
    pub fn review_mistake(&mut self, index: usize) {
        let Some(track) = self.replay.as_ref() else {
            return;
        };
        let Some(&event) = track.judgements.mistakes().get(index) else {
            return;
        };
        let ms = track.judgements.events[event].ms;
        let start = track.data.advance(ms, -3000.).max(0.);
        let end = track.data.advance(ms, 1500.).min(self.media.chart.duration);
        if end - start < 100. {
            return;
        }
        self.loop_start = Some(start);
        self.loop_end = Some(end);
        self.playing = true;
        self.seek(start);
    }

    /// 逐帧按原始输入时刻找前后帧，和显示器刷新率无关。
    pub fn step_frame(&mut self, forward: bool) {
        let Some(track) = &self.replay else {
            return;
        };
        let next = track.data.step(self.position, forward);
        self.playing = false;
        self.seek(next);
    }

    pub fn mark_a(&mut self) {
        if self.position + 100. > self.media.chart.duration {
            return;
        }
        self.loop_start = Some(self.position);
        self.loop_end = None;
    }
    pub fn mark_b(&mut self) {
        let start = self.loop_start.unwrap_or(0.);
        if self.position < start + 100. {
            return;
        }
        self.loop_start = Some(start);
        self.loop_end = Some(self.position);
        self.seek(start);
    }
    pub fn clear_loop(&mut self) {
        self.loop_start = None;
        self.loop_end = None;
    }
}

/// 同一个临时谱面包内有四个同名难度，回放只能选中校验值相同的那一份。
#[cfg(test)]
pub(crate) fn fixture(path: &Path) -> Vec<u8> {
    use std::{fs::File, io::Read};
    super::ratings::sample_set(path);
    let mut zip = zip::ZipArchive::new(File::open(path).unwrap()).unwrap();
    let mut map = Vec::new();
    zip.by_name("1.osu").unwrap().read_to_end(&mut map).unwrap();
    crate::replay::test_osr(&format!("{:x}", Md5::digest(map)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn version_check_precedes_playback_and_end_follows_last_input() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("original.osz");
        let bytes = fixture(&path);
        let load = |bytes: &[u8], cancel| {
            Recording::load(
                bytes,
                Location::default(),
                Some(&path),
                &AtomicBool::new(cancel),
            )
        };
        assert!(load(&bytes, true).is_err());
        assert!(load(&crate::replay::test_osr(&"a".repeat(32)), false).is_err());
        let mut p = load(&bytes, false).unwrap().into_player(true, false);
        assert!(!p.has_audio());
        assert_eq!(p.media.chart.duration, 5000.);
        assert_eq!(p.replay.as_ref().unwrap().title, "Test");
        p.advance_to(5001.);
        assert!(!p.playing);
        assert_eq!(p.position, 5000.);
        p.toggle_play();
        assert_eq!(p.position, 0.);
    }

    #[test]
    fn playback_rate_is_separate_from_recorded_mods_and_loop_uses_map_time() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("original.osz");
        let bytes = fixture(&path);
        let mut rec = Recording::load(
            &bytes,
            Location::default(),
            Some(&path),
            &AtomicBool::new(false),
        )
        .unwrap();
        Arc::get_mut(&mut rec.track.data).unwrap().clock_rate = 1.25;
        let mut p = rec.into_player(true, false);
        p.toggle_play();
        p.set_watch_rate(0.5);
        assert_eq!(p.playback_rate(), 0.625);
        p.set_watch_rate(f32::NAN);
        p.set_mods(Mods {
            hard: true,
            ..Default::default()
        });
        assert_eq!(p.playback_rate(), 0.625);
        assert!(!p.mods.hard);
        p.seek(500.);
        p.mark_a();
        p.seek(510.);
        p.mark_b();
        assert!(p.loop_end.is_none());
        p.seek(1200.);
        p.mark_b();
        assert_eq!(p.position, 500.);
        assert!(!p.playing);
        p.toggle_play();
        p.advance_to(1199.);
        assert_eq!(p.position, 1199.);
        p.advance_to(1201.);
        assert_eq!(p.position, 500.);
        assert!(p.playing);
        p.step_frame(true);
        assert_eq!(p.position, 700.);
        assert!(!p.playing);
        p.step_frame(false);
        assert_eq!(p.position, 500.);
        p.seek(2000.);
        assert!(p.loop_end.is_none() && p.loop_start.is_none());
        p.mark_b();
        assert_eq!(p.loop_start, Some(0.));
        p.clear_loop();
        assert!(p.loop_end.is_none());
    }

    // 人工谱面包含三次偏早点击和一次 Miss，刻意不带音乐，以便隔离混音时钟。
    fn dynamic_recording(acronym: &str) -> Result<Recording> {
        use std::io::Write;
        let root = tempfile::tempdir()?;
        let path = root.path().join("speed.osz");
        let map=b"osu file format v14\n[Difficulty]\nCircleSize:4\nOverallDifficulty:5\n[TimingPoints]\n0,500,4,2,1,75,1,0\n[HitObjects]\n100,50,500,1,0\n180,120,820,1,0\n240,180,1230,1,0\n256,192,1530,1,0\n434,250,3900,1,0\n";
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&path)?);
        zip.start_file("speed.osu", zip::write::SimpleFileOptions::default())?;
        zip.write_all(map)?;
        zip.finish()?;
        let extra = json!({"mods":[{"acronym":acronym}]}).to_string();
        let osr = crate::replay::test_modded_osr(&format!("{:x}", Md5::digest(map)), &extra);
        Recording::load(
            &osr,
            Location::default(),
            Some(&path),
            &AtomicBool::new(false),
        )
    }

    #[test]
    fn replay_mod_rates_feed_timing_and_samples() -> Result<()> {
        for id in ["WU", "WD", "AS"] {
            let recording = dynamic_recording(id)?;
            let t = &recording.track;
            ensure!(t.sound_count() == 4);
            ensure!(t.judgements.at(4999.).miss == 1);
            ensure!(t.judgements.ur(1530.).is_some());
            let rate = t.data.rate_at(3000.);
            ensure!(if id == "WD" { rate < 0.8 } else { rate > 1. });
            ensure!(t.warning.is_some() == (id == "AS"));
            let at = t.data.advance(1500., 300.);
            ensure!((t.data.advance(at, -300.) - 1500.).abs() < 0.01);
        }
        Ok(())
    }

    #[test]
    #[ignore = "Uses the local output device muted, with only synthetic hit samples"]
    fn muted_dynamic_replay_clock() -> Result<()> {
        use std::time::{Duration, Instant};
        for id in ["WU", "WD", "AS"] {
            let mut p = dynamic_recording(id)?.into_player(true, false);
            p.seek(600.);
            let deadline = Instant::now() + Duration::from_secs(4);
            let mut checks = 0;
            while Instant::now() < deadline && p.has_audio() {
                p.tick();
                if let Some(super::super::Position::Playing(ms)) =
                    p.audio.as_ref().map(super::super::Audio::position)
                {
                    ensure!((p.position - ms).abs() < 80.);
                    checks += 1;
                }
                if p.position > 1600. {
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            ensure!(checks >= 8 && p.position > 1600., "{id} 音效时钟未推进");
            p.toggle_play();
            p.seek(0.);
            p.jump_mistake(true);
            ensure!(p.position > 3900. && !p.playing);
        }
        Ok(())
    }

    #[test]
    fn review_keeps_three_real_seconds_before_a_mistake() -> Result<()> {
        for name in ["DT", "HT", "AS", "WD", "WU"] {
            let mut p = dynamic_recording(name)?.into_player(true, true);
            p.set_watch_rate(0.5);
            p.jump_mistake(true);
            let at = p.position;
            assert_eq!(p.nearest_mistake(at - 5., 4.), None);
            assert_eq!(p.nearest_mistake(at + 2., 4.), Some(0));
            p.review_mistake(0);
            let r = &p.replay.as_ref().unwrap().data;
            assert!((p.position - r.advance(at, -3000.).max(0.)).abs() < 0.01);
            assert!(p.playing && p.loop_end.is_some_and(|end| end > at));
            assert_eq!(p.watch_rate, 0.5);
            p.clear_loop();
            p.review_mistake(usize::MAX);
            assert!(p.loop_start.is_none());
        }
        Ok(())
    }

    #[test]
    fn recorded_layout_controls_objects_only() {
        let mut map = Beatmap::default();
        let layout = layout(
            &[
                json!({"acronym":"HD"}),
                json!({"acronym":"MR","settings":{"reflection":"both"}}),
                json!({"acronym":"DA","settings":{"approach_rate":8.4,"circle_size":3.8}}),
                json!({"acronym":"NC"}),
                json!({"acronym":"FL"}),
            ],
            &mut map,
        );
        assert!(
            layout.mods.hidden
                && layout.vertical
                && layout.mods.mirror
                && layout.mods.dt
                && !layout.mods.hard
        );
        assert_eq!((map.approach_rate, map.circle_size), (8.4, 3.8));
        assert_eq!(layout.label, "HD MR DA NC FL");
        assert!(layout.warning.unwrap().contains("FL"));
    }

    #[test]
    #[ignore = "Read one local standard replay and exercise its real audio at zero volume"]
    fn local_replay_clock() -> Result<()> {
        use crate::lazer::scores;
        use std::time::{Duration, Instant};
        let location = Location::default();
        let (_, plays) =
            scores::recent(&location.resolve()?, "", 0, None)?.context("没有可测试的本机成绩")?;
        let local = plays
            .iter()
            .filter_map(|p| p.local.as_ref())
            .find(|s| s.has_replay())
            .context("无可用回放")?;
        let rec = Recording::load(
            &local.replay_bytes(&AtomicBool::new(false))?,
            location,
            None,
            &AtomicBool::new(false),
        )?;
        ensure!(rec.media.audio.is_some() && rec.media.chart.duration > 5000.);
        let mut p = rec.into_player(true, false);
        p.seek(1000.);
        let advance = |p: &mut Player, start: f32| -> Result<()> {
            let deadline = Instant::now() + Duration::from_secs(4);
            while p.has_audio() && Instant::now() < deadline {
                p.tick();
                if p.position > start + 100. {
                    return Ok(());
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            bail!("回放音轨没有推进")
        };
        advance(&mut p, 1000.)?;
        p.toggle_play();
        p.set_watch_rate(0.5);
        p.seek(3000.);
        p.mark_a();
        p.seek(3450.);
        p.mark_b();
        p.toggle_play();
        advance(&mut p, 3000.)?;
        let deadline = Instant::now() + Duration::from_secs(4);
        while Instant::now() < deadline {
            let previous = p.position;
            std::thread::sleep(Duration::from_millis(5));
            p.tick();
            if p.position < previous && p.position == 3000. {
                p.step_frame(true);
                ensure!(p.muted && !p.playing && p.has_audio());
                println!(
                    "Muted local replay: original clock, slow motion, seek, loop, step passed"
                );
                return Ok(());
            }
        }
        bail!("未观测到回放循环")
    }
}
