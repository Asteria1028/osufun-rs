//! 回放与选图预览共享画布和音频时钟。回放必须使用原局的难度版本和操作轨迹，
//! 不能借用选图预览的同名难度兜底或自动光标。
pub mod aim;
pub mod analysis;
pub(crate) mod clips;
pub mod compare;
#[cfg(test)]
mod fixtures;
pub(crate) mod ghost;
pub mod judgement;
pub mod keys;
pub mod knockout;
pub(crate) mod lanes;
mod loose;
pub mod pp;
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
    skin::{Parts, Skin},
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

#[derive(Clone)]
pub struct ReplayTrack {
    pub(crate) clip_key: Option<clips::ChartKey>,
    /// 结算可能早于录像末帧。加载后只存时刻，避免每帧再分析血量与录帧间隔。
    pub(crate) played_until: f32,
    pub(crate) pp_cache: Arc<pp::TimelineCache>,
    pub(crate) lanes: Option<Arc<lanes::Inputs>>,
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
    pub(crate) tempos: Arc<[(f32, f32)]>,
    pub title: String,
    pub artist: String,
    pub version: String,
    pub mods_label: String,
    pub warning: Option<String>,
}

fn bpm_at(tempos: &[(f32, f32)], ms: f32, rate: f32) -> Option<f32> {
    let i = tempos.partition_point(|&(t, _)| t <= ms).saturating_sub(1);
    tempos
        .get(i)
        .map(|&(_, bpm)| bpm * rate)
        .filter(|bpm| bpm.is_finite() && *bpm > 0.)
}

impl ReplayTrack {
    /// 游戏区、复盘标记和读数共用这个判断。只有完整的皮肤布局会改变游戏区。
    pub(crate) fn hud_skin(&self) -> Option<&Arc<Skin>> {
        self.skin
            .as_ref()
            .filter(|s| self.options.skin_hud && s.has_hud())
    }

    pub(crate) fn end_marker(&self) -> Option<f32> {
        if let Some(inputs) = &self.lanes {
            return inputs.end_marker();
        }
        (self.played_until < self.data.last_ms).then_some(self.played_until)
    }

    pub fn bpm(&self, ms: f32) -> Option<f32> {
        bpm_at(&self.tempos, ms, self.data.rate_at(ms))
    }
    pub fn sync_effects(&self) {
        self.sounds.apply(&self.options);
    }
    pub fn sound_count(&self) -> usize {
        self.sounds.count()
    }
}

#[cfg_attr(test, derive(Clone))]
pub struct Recording {
    pub(super) media: Media,
    pub(super) track: ReplayTrack,
    pub(super) mods: Mods,
}

fn matches_chart(bytes: &[u8], expected: &str) -> bool {
    format!("{:x}", Md5::digest(bytes)).eq_ignore_ascii_case(expected)
}

/// 只在录像头与操作帧都解码成功、但原始谱面不可用时开放独立操作视图。
#[derive(Debug)]
pub(crate) struct MapUnavailable;

impl std::fmt::Display for MapUnavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("无法匹配原始谱面")
    }
}

fn read_replay(bytes: &[u8], cancel: &AtomicBool) -> Result<Replay> {
    let mode = *bytes.first().context("回放文件为空")?;
    let replay = Replay::for_mode(bytes, mode, cancel)?;
    ensure!(
        replay.last_ms.is_finite() && replay.last_ms > 0. && replay.last_ms <= 86_400_000.,
        "回放缺少有效的播放时段"
    );
    Ok(replay)
}

fn from_archive(reader: &mut Reader<'_>, hash: &str, cancel: &AtomicBool) -> Result<Vec<u8>> {
    let mut remaining = 128 * 1024 * 1024u64;
    for name in reader.charts()? {
        let bytes = reader.read(
            &name,
            remaining.min(crate::download::CHART_FILE_LIMIT),
            cancel,
        )?;
        remaining -= bytes.len() as u64;
        if matches_chart(&bytes, hash) {
            return Ok(bytes);
        }
    }
    bail!("所选谱面包中没有这场回放对应的谱面版本，请选择游玩时的原始 .osz 文件")
}

impl Recording {
    pub(crate) fn track(&self) -> &ReplayTrack {
        &self.track
    }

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

    #[cfg(test)]
    pub fn with_options(
        bytes: &[u8],
        location: Location,
        archive: Option<&Path>,
        options: ReplayOptions,
        cancel: &AtomicBool,
    ) -> Result<Self> {
        Self::read(bytes, location, archive, options, None, cancel)
    }

    /// 普通回放随时可以切换音画，导出则只需本次任务启用的资源。
    pub(crate) fn read(
        bytes: &[u8],
        location: Location,
        archive: Option<&Path>,
        mut options: ReplayOptions,
        export: Option<&super::export::Settings>,
        cancel: &AtomicBool,
    ) -> Result<Self> {
        let mode = *bytes.first().context("回放文件为空")?;
        let interactive = export.is_none();
        if let Some(job) = export {
            ensure!(mode == 0, "仅支持导出标准模式回放");
            options.hits = job.hits;
            options.storyboard = job.style.story;
            options.video = job.style.video;
            options.dim = Some(job.style.dim);
        }
        let replay = read_replay(bytes, cancel)?;
        let hash = &replay.beatmap_md5;
        let direct = archive.filter(|path| {
            path.extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("osu"))
        });
        let (source, local, decoded) = if let Some(path) = direct {
            let (files, bytes, map) = loose::open(path, hash, cancel).context(MapUnavailable)?;
            (files, Some(bytes), Some(map))
        } else if let Some(path) = archive {
            (Resources::Archive(path.into()), None, None)
        } else {
            let mut files =
                replays::resolve(location.clone(), hash, cancel).context(MapUnavailable)?;
            files
                .resources
                .insert(format!("{hash}.osu"), files.chart_path);
            (
                Resources::Library(Arc::new(files.resources)),
                Some(files.chart),
                None,
            )
        };
        let mut reader = source
            .open()
            .context("无法读取谱面资源")
            .context(MapUnavailable)?;
        let raw = match local {
            Some(bytes) => bytes,
            None => from_archive(&mut reader, hash, cancel).context(MapUnavailable)?,
        };
        let mut map = match decoded {
            Some(map) => map,
            None => crate::beatmap::decode::<Beatmap>(&raw, cancel).context(MapUnavailable)?,
        };
        let mut replay = replay;
        ensure!(
            map.mode as u8 == mode || map.mode as u8 == 0,
            "谱面与录像的模式不一致"
        );
        ensure!(
            [&map.title, &map.artist, &map.version]
                .iter()
                .all(|v| v.len() <= 4096),
            "谱面标题、歌手或难度名称过长"
        );
        ensure!(!cancel.load(Ordering::Relaxed), "已取消");
        let keep = |hash: &str, story: Option<&Storyboard>| {
            if direct.is_some() {
                loose::playback(&source, hash, story)
            } else {
                source.clone()
            }
        };
        if mode != 0 {
            let playback = keep(&replay.beatmap_md5, None);
            return lanes::recording(
                map,
                (raw, playback),
                replay,
                &mut reader,
                options,
                location.exe.as_deref(),
                cancel,
            );
        }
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
        let storyboard = if interactive || options.storyboard || options.video_visible() {
            match Storyboard::parse(&raw, &map, &mut reader, &replay, &judgements, cancel) {
                Ok(story) => Some(story),
                Err(err) => {
                    warnings.push(format!("故事板不可用 · {err}"));
                    None
                }
            }
        } else {
            None
        };
        let clip_key = if interactive {
            clips::ChartKey::paired(&raw, &replay)
        } else {
            None
        };
        drop(raw);
        let playback = keep(&replay.beatmap_md5, storyboard.as_ref());
        let video = storyboard
            .as_ref()
            .filter(|_| interactive || options.video_visible())
            .and_then(Storyboard::video)
            .map(|spec| Arc::new(super::video::Video::new(spec.clone(), playback.clone())));
        // 仅需视频时到此即可丢弃脚本。关闭物件皮肤时，故事板与打击音仍可能借用皮肤。
        let storyboard = storyboard.filter(|_| interactive || options.storyboard);
        let parts = Parts {
            images: export.is_none_or(|job| job.style.skin)
                || storyboard
                    .as_ref()
                    .is_some_and(Storyboard::uses_skin_images),
            samples: interactive || options.hits,
        };
        if !parts.images && !parts.samples {
            options.skin = ReplaySkin::Native;
        }
        let mut skin = match &options.skin {
            ReplaySkin::Native => Ok(None),
            ReplaySkin::File(path) => Skin::load_parts(path, parts, cancel).map(Some),
            ReplaySkin::Lazer => replays::selected_skin(&location, cancel)
                .and_then(|files| Skin::library_parts(&files, parts, cancel))
                .map(Some),
        }
        .unwrap_or_else(|e| {
            warnings.push(format!("已使用默认皮肤 · {e}"));
            None
        });
        let mut story_warning = None;
        let storyboard = if let Some(story) = storyboard {
            let story = if options.storyboard {
                story.load_images(&mut reader, skin.as_ref(), cancel)?
            } else {
                story
            };
            story_warning = story.warning();
            (!story.is_empty() || story.has_sprites()).then(|| Arc::new(story))
        } else {
            None
        };
        let sounds = if parts.samples {
            Sounds::build(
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
            )?
        } else {
            Sounds::default()
        };
        sounds.apply(&options);
        if export.is_some_and(|job| !job.style.skin) {
            // 故事板会独立持有引用的图片，打击音已转换为 PCM，可以释放其余皮肤素材。
            skin = None;
        } else if let Some(skin) = &mut skin {
            skin.discard_samples();
        }
        // 先丢弃判定用的原始物件和曲线，再读入音乐和背景，降低加载峰值。
        let tempos = map
            .control_points
            .timing_points
            .iter()
            .filter(|t| t.beat_len.is_finite() && t.beat_len > 0.)
            .map(|t| (t.time as f32, (60_000. / t.beat_len) as f32))
            .collect();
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
        let media = Media::with_files(
            &mut reader,
            playback,
            chart,
            export
                .is_none_or(|job| job.music)
                .then_some(audio_file.as_str()),
            (interactive || options.background_visible()).then_some(background_file.as_str()),
            cancel,
        )?;
        Ok(Self {
            media,
            track: ReplayTrack {
                clip_key,
                played_until: judgement::scoring_end(&replay),
                pp_cache: Default::default(),
                lanes: None,
                title,
                artist,
                version,
                data: Arc::new(replay),
                mods_label: layout.label,
                warning: (!warnings.is_empty()).then(|| warnings.join("  ·  ")),
                judgements: Arc::new(judgements),
                score,
                tempos,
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

    pub(crate) fn inputs_only(bytes: &[u8], cancel: &AtomicBool) -> Result<Self> {
        lanes::unpaired(read_replay(bytes, cancel)?, cancel)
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
    restore_clock(map, chart, mods, replay, cancel)?;
    let mut judgements = Judgements::trace(map, chart, mods, replay, cancel)?;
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

/// AS 先按初始速度重演一次，再从命中时差恢复速率曲线。导出对照局也要用同一条时钟。
fn restore_clock(
    map: &Beatmap,
    chart: &super::Chart,
    mods: Mods,
    replay: &mut Replay,
    cancel: &AtomicBool,
) -> Result<()> {
    // IBeatmap.GetLastObjectTime 取所有结束时刻的最大值。最后开始的不一定最后结束。
    replay.configure_ramp(chart.notes[0].start, chart.notes.last().unwrap().latest_end);
    if replay.mods.iter().any(|m| m["acronym"] == "AS") {
        let judgements = Judgements::trace(map, chart, mods, replay, cancel)?;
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
    }
    Ok(())
}

struct Layout {
    mods: Mods,
    vertical: bool,
    label: String,
    warning: Option<String>,
}

fn mod_label(raw: &[serde_json::Value]) -> String {
    let labels = raw
        .iter()
        .filter_map(|m| m["acronym"].as_str().or_else(|| m.as_str()))
        .collect::<Vec<_>>();
    if labels.is_empty() {
        "NM".into()
    } else {
        labels.join(" ")
    }
}

// 回放可含多份 DA。逐项覆盖，判定与转盘奖励都读取最后一次明确指定的 OD。
fn replay_od(replay: &Replay) -> Option<f64> {
    replay
        .mods
        .iter()
        .rev()
        .filter(|m| m["acronym"] == "DA")
        .find_map(|m| m["settings"]["overall_difficulty"].as_f64())
        .map(|od| od.clamp(0., 11.))
}

fn layout(raw: &[serde_json::Value], map: &mut Beatmap) -> Layout {
    let mut mods = Mods::default();
    let mut vertical = false;
    let mut approximate = Vec::new();
    for m in raw {
        let Some(id) = m["acronym"].as_str().or_else(|| m.as_str()) else {
            continue;
        };
        let params = &m["settings"];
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
                mods.da.overlay(params);
                mods.da.apply(map);
            }
            "NM" | "NF" | "SO" | "PF" | "SD" | "CL" | "RX" | "AP" | "TD" | "V2" | "SV2" | "AT"
            | "ST" => {}
            _ => approximate.push(id),
        }
    }
    Layout {
        mods,
        vertical,
        label: mod_label(raw),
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
            ms: self.position(),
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

    /// 主动暂停优先于窗口隐藏时登记的自动恢复。加载对照局和选择练习段时，
    /// 即使加载期间窗口一直隐藏，也应该等玩家明确开始。
    pub(crate) fn pause_replay(&mut self) {
        self.resume_on_show = false;
        if self.playing {
            self.toggle_play();
        }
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
            |r| r.data.rate_at(self.position()) * self.watch_rate,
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
    pub fn jump_mistake(&mut self, forward: bool, selected: Option<usize>) -> Option<usize> {
        let track = self.replay.as_ref()?;
        if let Some(inputs) = &track.lanes {
            let idx = inputs.missed.partition_point(|&(t, _)| {
                if forward {
                    t <= self.position()
                } else {
                    t < self.position()
                }
            });
            let target = if forward {
                inputs.missed.get(idx)
            } else {
                idx.checked_sub(1).and_then(|i| inputs.missed.get(i))
            }
            .copied();
            if let Some((ms, _)) = target {
                if self.playing {
                    self.toggle_play()
                }
                self.seek(ms);
            }
            return None;
        }
        let id = track
            .judgements
            .next_mistake(self.position(), forward, selected)?;
        let target = track.judgements.events[id].ms;
        if self.playing {
            self.toggle_play();
        }
        self.seek(target);
        Some(id)
    }

    pub fn nearest_mistake(&self, ms: f32, radius: f32) -> Option<usize> {
        if let Some(data) = &self.replay.as_ref()?.lanes {
            let i = data.missed.partition_point(|&(t, _)| t < ms);
            let dist = |k: usize| (data.missed[k].0 - ms).abs();
            return (i.saturating_sub(1)..(i + 1).min(data.missed.len()))
                .min_by(|a, b| dist(*a).total_cmp(&dist(*b)))
                .filter(|&k| dist(k) <= radius);
        }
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
        if let Some(inputs) = &track.lanes {
            if let Some(&(ms, _)) = inputs.missed.get(index) {
                self.review_at(ms)
            }
            return;
        }
        let Some(&event) = track.judgements.mistakes().get(index) else {
            return;
        };
        let ms = track.judgements.events[event].ms;
        self.review_at(ms);
    }

    pub fn review_at(&mut self, ms: f32) {
        let Some((start, end)) = self.review_range(ms) else {
            return;
        };
        self.play_range(start, end);
    }

    pub(crate) fn review_range(&self, ms: f32) -> Option<(f32, f32)> {
        let track = self.replay.as_ref()?;
        let start = track.data.advance(ms, -3000.).max(0.);
        let end = track.data.advance(ms, 1500.).min(self.media.chart.duration);
        (end - start >= 100.).then_some((start, end))
    }

    pub(crate) fn play_range(&mut self, start: f32, end: f32) {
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
        let next = track.data.step(self.position(), forward);
        self.playing = false;
        self.seek(next);
    }

    pub fn mark_a(&mut self) {
        if self.position() + 100. > self.media.chart.duration {
            return;
        }
        self.loop_start = Some(self.position());
        self.loop_end = None;
    }
    pub fn mark_b(&mut self) {
        let start = self.loop_start.unwrap_or(0.);
        if self.position() < start + 100. {
            return;
        }
        self.loop_start = Some(start);
        self.loop_end = Some(self.position());
        self.seek(start);
    }
    pub fn clear_loop(&mut self) {
        self.loop_start = None;
        self.loop_end = None;
    }
}

/// 给历史成绩补全连击上限，只解析物件，不创建回放画布或加载任何媒体。
/// 返回主物件数、滑条数、刻度与折返总数，复用重演的旧版绿线及刻度规则。
pub(crate) fn combo_counts(raw: &[u8], cancel: &AtomicBool) -> Result<(u32, u32, u32)> {
    use rosu_map::section::hit_objects::{CurveBuffers, HitObjectKind};
    ensure!(!cancel.load(Ordering::Relaxed), "已取消");
    let map = crate::beatmap::decode::<Beatmap>(raw, cancel)?;
    let objects = map.hit_objects.len();
    ensure!(
        map.mode as u8 == 0 && (1..=250_000).contains(&objects),
        "不是有效的标准模式谱面"
    );
    let mut scratch = CurveBuffers::default();
    let mut sliders = 0;
    let mut ticks = 0;
    for (index, object) in map.hit_objects.iter().enumerate() {
        ensure!(!cancel.load(Ordering::Relaxed), "已取消");
        match &object.kind {
            HitObjectKind::Circle(_) | HitObjectKind::Spinner(_) => {}
            HitObjectKind::Slider(slider) => {
                ensure!(slider.path.control_points().len() <= 4096, "滑条过于复杂");
                sliders += 1;
                ticks += judgement::nested_count(&map, index, &mut scratch)?;
                ensure!(objects + sliders + ticks <= 500_000, "谱面判定点过多");
            }
            HitObjectKind::Hold(_) => bail!("标准模式谱面包含长按键"),
        }
    }
    Ok((objects as u32, sliders as u32, ticks as u32))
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
    fn export_loads_only_requested_media_and_keeps_skin_dependencies() -> Result<()> {
        use crate::preview::{
            export::{Settings, Style},
            sounds::Mix,
        };
        use std::{fs, io::Write};
        let dir = tempfile::tempdir()?;
        let cancel = AtomicBool::new(false);
        let folder = dir.path().join("skin");
        fs::create_dir(&folder)?;
        fs::write(folder.join("skin.ini"), "[General]\nLayeredHitSounds: 0\n")?;
        let circle = folder.join("hitcircle.png");
        image::RgbaImage::from_pixel(8, 8, image::Rgba([5, 20, 80, 255])).save(&circle)?;
        // 64 个单声道静音采样。若错误使用默认打击音，下方会读到非零值。
        let mut wav = b"RIFF\xa4\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0".to_vec();
        wav.extend(44100u32.to_le_bytes());
        wav.extend(88200u32.to_le_bytes());
        wav.extend(b"\x02\0\x10\0data\x80\0\0\0");
        wav.resize(44 + 128, 0);
        fs::write(folder.join("normal-hitnormal.wav"), &wav)?;
        let sounds = Skin::load_parts(
            &folder,
            Parts {
                images: false,
                samples: true,
            },
            &cancel,
        )?;
        assert!(sounds.frame("hitcircle", 0.).is_none());
        assert!(!sounds.layered_hitsounds());
        assert_eq!(sounds.sample("normal-hitnormal").as_deref(), Some(&wav));
        let images = Skin::load_parts(
            &folder,
            Parts {
                images: true,
                samples: false,
            },
            &cancel,
        )?;
        assert!(images.frame("hitcircle", 0.).is_some());
        assert!(images.sample("normal-hitnormal").is_none());

        let raw = br#"osu file format v14
[General]
AudioFilename: song.wav
UseSkinSprites:1
[Events]
0,0,"back.png",0,0
Video,800,"clip.mp4"
Sprite,Overlay,Centre,"hitcircle.png",320,240
 F,0,0,2000,1
[TimingPoints]
0,500,4,1,0,100,1,0
[HitObjects]
100,50,500,1,0,1:1:0:100:
"#;
        let path = dir.path().join("map.osz");
        let mut zip = zip::ZipWriter::new(fs::File::create(&path)?);
        let png = fs::read(&circle)?;
        for (name, bytes) in [
            ("map.osu", raw.as_slice()),
            ("back.png", png.as_slice()),
            ("song.wav", wav.as_slice()),
            ("clip.mp4", b"placeholder".as_slice()),
        ] {
            zip.start_file(name, zip::write::SimpleFileOptions::default())?;
            zip.write_all(bytes)?;
        }
        zip.finish()?;
        let bytes = crate::replay::test_osr(&format!("{:x}", Md5::digest(raw)));
        let options = ReplayOptions {
            skin: ReplaySkin::File(folder),
            storyboard: false,
            video: false,
            hits: false,
            dim: Some(100),
            ..Default::default()
        };
        let read = |settings: Option<&Settings>| {
            Recording::read(
                &bytes,
                Location::default(),
                Some(&path),
                options.clone(),
                settings,
                &cancel,
            )
        };
        let live = read(None)?;
        assert!(live.media.audio.is_some() && live.media.background.is_some());
        assert!(live.track.skin.is_some() && live.track.video.is_some());
        assert!(live.track.sound_count() > 0);
        assert!(
            live.track
                .storyboard
                .as_ref()
                .is_some_and(|s| s.has_sprites() && !s.has_visuals())
        );

        let mut job = Settings {
            music: false,
            hits: false,
            style: Style {
                skin: false,
                story: false,
                video: false,
                dim: 100,
                ..Default::default()
            },
            ..Default::default()
        };
        let bare = read(Some(&job))?;
        assert!(bare.media.audio.is_none() && bare.media.background.is_none());
        assert!(bare.track.storyboard.is_none() && bare.track.video.is_none());
        assert!(bare.track.skin.is_none() && bare.track.sound_count() == 0);
        assert_eq!(bare.track.options.skin, ReplaySkin::Native);
        assert_eq!(live.track.judgements.events, bare.track.judgements.events);

        job.style.video = true;
        job.style.dim = 50;
        let clip = read(Some(&job))?;
        assert!(clip.track.video.is_some() && clip.track.storyboard.is_none());
        assert!(clip.media.background.is_some() && clip.media.audio.is_none());
        job.style.dim = 100;
        job.style.story = true;
        job.music = true;
        let overlay = read(Some(&job))?;
        assert!(overlay.media.audio.is_some() && overlay.media.background.is_none());
        assert!(overlay.track.skin.is_none() && overlay.track.video.is_none());
        assert!(
            overlay
                .track
                .storyboard
                .as_ref()
                .is_some_and(|s| s.has_visuals())
        );
        job.style.story = false;
        job.hits = true;
        job.music = false;
        let hits = read(Some(&job))?;
        assert!(hits.media.audio.is_none() && hits.track.skin.is_none());
        assert!(hits.track.sound_count() > 0);
        assert!(Mix::new(hits.track.sounds.clone(), 500., 510., None).all(|v| v == 0.));
        job.style.skin = true;
        job.hits = false;
        let visuals = read(Some(&job))?;
        assert!(visuals.track.skin.is_some() && visuals.track.sound_count() == 0);
        Ok(())
    }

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
        assert_eq!(p.position(), 5000.);
        p.toggle_play();
        assert_eq!(p.position(), 0.);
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
        assert_eq!(p.position(), 500.);
        assert!(!p.playing);
        p.toggle_play();
        p.advance_to(1199.);
        assert_eq!(p.position(), 1199.);
        p.advance_to(1201.);
        assert_eq!(p.position(), 500.);
        assert!(p.playing);
        p.step_frame(true);
        assert_eq!(p.position(), 700.);
        assert!(!p.playing);
        p.step_frame(false);
        assert_eq!(p.position(), 500.);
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
    fn overlapping_last_note_keeps_the_longer_object_in_the_ramp() -> Result<()> {
        use std::io::Write;
        let root = tempfile::tempdir()?;
        let cancel = AtomicBool::new(false);
        for mode in [0, 3] {
            let path = root.path().join(format!("ramp-{mode}.osz"));
            let long = if mode == 0 {
                "256,192,500,8,0,4500"
            } else {
                "64,192,500,128,0,4500:0:0:0:0:"
            };
            let map = format!(
                "osu file format v14\n[General]\nMode:{mode}\n[Difficulty]\nCircleSize:4\n[HitObjects]\n{long}\n300,192,2300,1,0\n"
            );
            let mut zip = zip::ZipWriter::new(std::fs::File::create(&path)?);
            zip.start_file("original.osu", zip::write::SimpleFileOptions::default())?;
            zip.write_all(map.as_bytes())?;
            zip.finish()?;
            let mut data = crate::replay::test_modded_osr(
                &format!("{:x}", Md5::digest(map.as_bytes())),
                r#"{"mods":[{"acronym":"WU"}]}"#,
            );
            data[0] = mode;
            let rec = Recording::load(&data, Location::default(), Some(&path), &cancel)?;
            assert_eq!(rec.track.data.rate_at(2000.), 1.25);
            assert_eq!(rec.track.data.rate_at(3500.), 1.5);
            if mode == 0 {
                let mut partner = Replay::parse(&data)?;
                rec.restore_guest_clock(&mut partner, &cancel)?;
                assert_eq!(partner.rate_at(2000.), 1.25);
            }
        }
        Ok(())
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
    fn paused_open_keeps_tracks_idle_until_actual_playback() -> Result<()> {
        let requests = crate::test_audio::preview_requests();
        let recording = dynamic_recording("WU")?;
        let sounds = Arc::downgrade(&recording.track.sounds);
        let mut p = recording.into_player(false, true);
        p.pause_replay();
        p.replay_visibility(true);
        assert!(!p.playing && p.has_audio());
        for ms in 1..=1000 {
            p.seek(ms as f32);
        }
        p.set_watch_rate(0.75);
        p.toggle_mute();
        assert!(p.audio_pending && p.audio.is_none());
        assert_eq!(crate::test_audio::preview_requests(), requests);
        assert_eq!(sounds.strong_count(), 1);
        p.toggle_play();
        // 普通单元测试在申请设备前返回失败，只尝试一次，媒体仍可静音播放。
        assert!(!p.audio_pending && p.audio.is_none());
        assert!(p.playing && p.muted);
        assert_eq!((p.position(), p.watch_rate), (1000., 0.75));
        p.toggle_play();
        p.seek(2000.);
        p.toggle_play();
        assert!(p.audio.is_none() && !p.has_audio());
        assert_eq!(crate::test_audio::preview_requests(), requests + 1);
        drop(p);
        assert!(sounds.upgrade().is_none());
        Ok(())
    }

    #[test]
    fn ordinary_replay_tests_keep_hit_samples_off_the_output_device() -> Result<()> {
        let recording = dynamic_recording("WU")?;
        assert!(recording.track.sound_count() > 0);
        let mut player = recording.into_player(false, false);
        assert!(player.audio.is_none());
        player.toggle_mute();
        player.toggle_mute();
        assert!(!player.has_audio());
        Ok(())
    }

    #[test]
    fn silent_dynamic_rates_advance_identically_across_frame_rates() -> Result<()> {
        for id in ["WU", "WD", "AS"] {
            let mut recording = dynamic_recording(id)?;
            recording.track.sounds = Arc::default();
            let track = recording.track.data.clone();
            let mut p = recording.into_player(true, false);
            assert!(!p.has_audio());
            p.set_watch_rate(0.75);
            for fps in [30, 60, 144, 240] {
                p.seek(800.);
                for _ in 0..fps * 2 {
                    p.advance_to(p.predict(1000. / f64::from(fps)));
                }
                let expected = track.map_time(track.real_time(800.) + 1500.);
                assert!((p.time_ms - expected).abs() < 0.001, "{id} at {fps} FPS");
            }
        }
        Ok(())
    }

    #[test]
    #[ignore = "Uses the local output device muted, with only synthetic hit samples"]
    fn muted_dynamic_replay_clock() -> Result<()> {
        let _device = crate::test_audio::muted_device();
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
                    ensure!((p.position() - ms).abs() < 80.);
                    checks += 1;
                }
                if p.position() > 1600. {
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            ensure!(checks >= 8 && p.position() > 1600., "{id} 音效时钟未推进");
            p.toggle_play();
            p.seek(0.);
            p.jump_mistake(true, None);
            ensure!(p.position() > 3900. && !p.playing);
        }
        Ok(())
    }

    #[test]
    fn review_keeps_three_real_seconds_before_a_mistake() -> Result<()> {
        for name in ["DT", "HT", "AS", "WD", "WU"] {
            let mut p = dynamic_recording(name)?.into_player(true, true);
            p.set_watch_rate(0.5);
            p.jump_mistake(true, None);
            let at = p.position();
            assert_eq!(p.nearest_mistake(at - 5., 4.), None);
            assert_eq!(p.nearest_mistake(at + 2., 4.), Some(0));
            p.review_mistake(0);
            let r = &p.replay.as_ref().unwrap().data;
            assert!((p.position() - r.advance(at, -3000.).max(0.)).abs() < 0.01);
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
    fn repeated_adjustments_replace_only_explicit_fields() {
        let mut map = Beatmap::default();
        let settings = [
            json!({"acronym":"DA","settings":{"approach_rate":4.0,"circle_size":4.6,"overall_difficulty":7.0}}),
            json!({"acronym":"DA","settings":{"approach_rate":9.6,"overall_difficulty":8.1}}),
        ];
        let config = layout(&settings, &mut map);
        let mut r = Replay::parse(&crate::replay::test_osr(&"a".repeat(32))).unwrap();
        r.mods = settings.to_vec();
        assert_eq!(replay_od(&r), Some(8.1));
        assert_eq!(
            (map.approach_rate, map.circle_size, map.overall_difficulty),
            (9.6, 4.6, 8.1)
        );
        let mut other = Beatmap::default();
        config.mods.da.apply(&mut other);
        assert_eq!((other.approach_rate, other.circle_size), (9.6, 4.6));
    }

    #[test]
    #[ignore = "Read one local standard replay and exercise its real audio at zero volume"]
    fn local_replay_clock() -> Result<()> {
        let _device = crate::test_audio::muted_device();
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
                if p.position() > start + 100. {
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
            let previous = p.position();
            std::thread::sleep(Duration::from_millis(5));
            p.tick();
            if p.position() < previous && p.position() == 3000. {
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
