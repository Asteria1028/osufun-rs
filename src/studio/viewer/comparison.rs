//! 两次游玩共用主局的播放器和谱面时间。副局只加载输入、判定与计分，
//! 不启动音频、视频或故事板。关闭面板、切换录像和拖入新文件都会使旧请求失效。
mod roster;
use super::{Playback, replay::read_recording};
use crate::preview::recording::ghost::{Ghost, Spectators};
use crate::preview::recording::judgement::segment::Segment;
use crate::preview::recording::knockout::{self, Match};
use crate::preview::recording::lanes::compare::{Pair, Stats};
use crate::{
    lazer::{
        Location,
        replays::alternatives::{self, Candidate},
    },
    preview::recording::compare::{Companion, Primary},
};
use anyhow::{Result, ensure};
use gpui_kit::{Context, PathPromptOptions, ScrollHandle};
pub(crate) use roster::Roster;
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Clone)]
pub(super) enum Input {
    Local(Box<Candidate>),
    History(Box<crate::lazer::scores::Local>),
    File(PathBuf),
}

impl Input {
    pub(super) fn bytes(&self, cancel: &AtomicBool) -> Result<Vec<u8>> {
        match self {
            Input::File(path) => read_recording(path, cancel),
            Input::Local(row) => row.replay_bytes(cancel),
            Input::History(row) => row.replay_bytes(cancel),
        }
    }
}

/// 同一时间只保留一种对照，换局和切回选择页都会释放整份结果。
enum Loaded {
    Standard(Box<Companion>),
    Lanes(Box<Pair>),
    Race(Roster),
}

/// 两类回放都以谱面时间缓存 A/B。即使某段在对照局里没有记录，
/// 也要保留选区，不能回退到与选区无关的累计数据。
enum Selection {
    Standard(Segment),
    Lanes(InputSegment),
}

pub(crate) struct InputSegment {
    pub range: (f32, f32),
    pub stats: Option<[Stats; 2]>,
}

pub(crate) struct Session {
    pub(super) input: Option<Input>,
    pending_group: Vec<Input>,
    location: Location,
    cancel: Arc<AtomicBool>,
    pub busy: Option<&'static str>,
    pub error: Option<String>,
    pub candidates: Vec<Candidate>,
    loaded: Option<Loaded>,
    selection: Option<Selection>,
    pub cumulative: bool,
    pub scroll: ScrollHandle,
    pub visible: bool,
    pub trail: bool,
    pub primary: u32,
    pub color: u32,
    selected: Option<usize>,
}

impl Drop for Session {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release)
    }
}

impl Session {
    fn begin(&mut self, status: &'static str) -> Arc<AtomicBool> {
        self.cancel.store(true, Ordering::Release);
        self.cancel = Default::default();
        self.busy = Some(status);
        self.error = None;
        self.selected = None;
        self.loaded = None;
        self.selection = None;
        self.cumulative = false;
        self.input = None;
        self.pending_group.clear();
        self.scroll = ScrollHandle::new();
        self.cancel.clone()
    }

    fn current(&self, ticket: &Arc<AtomicBool>) -> bool {
        Arc::ptr_eq(&self.cancel, ticket) && !ticket.load(Ordering::Acquire)
    }

    pub fn companion(&self) -> Option<&Companion> {
        if let Loaded::Standard(c) = self.loaded.as_ref()? {
            Some(c)
        } else {
            None
        }
    }

    pub fn segment(&self) -> Option<&Segment> {
        match self.selection.as_ref()? {
            Selection::Standard(segment) => Some(segment),
            _ => None,
        }
    }

    pub fn input_segment(&self) -> Option<&InputSegment> {
        match self.selection.as_ref()? {
            Selection::Lanes(segment) => Some(segment),
            _ => None,
        }
    }

    pub fn selected_range(&self) -> Option<(f32, f32)> {
        match self.selection.as_ref()? {
            Selection::Standard(segment) => Some(segment.range),
            Selection::Lanes(segment) => Some(segment.range),
        }
    }

    pub fn lanes(&self) -> Option<&Pair> {
        if let Loaded::Lanes(c) = self.loaded.as_ref()? {
            Some(c)
        } else {
            None
        }
    }

    pub fn race(&self) -> Option<&Roster> {
        if let Loaded::Race(c) = self.loaded.as_ref()? {
            Some(c)
        } else {
            None
        }
    }

    pub fn ghost(&self) -> Option<Ghost> {
        let other = self.companion()?;
        Some(Ghost {
            data: other.data.clone(),
            relative_flip: other.relative_flip,
            visible: self.visible,
            color: self.color,
            primary: self.primary,
            trail: self.trail,
        })
    }

    pub fn spectators(&self) -> Option<Spectators> {
        self.race()
            .map(|r| Spectators::Group(r.data.clone()))
            .or_else(|| self.ghost().map(Spectators::Duel))
    }

    pub fn markers(&self) -> Arc<[f32]> {
        match &self.loaded {
            Some(Loaded::Standard(c)) => c.markers.clone(),
            Some(Loaded::Lanes(c)) => c.markers.clone(),
            Some(Loaded::Race(r)) => r.data.markers.clone(),
            None => Arc::default(),
        }
    }

    pub fn nearest(&self, ms: f32, radius: f32) -> Option<usize> {
        match self.loaded.as_ref()? {
            Loaded::Standard(c) => c.nearest(ms, radius),
            Loaded::Lanes(c) => c.nearest(ms, radius),
            Loaded::Race(r) => r.data.nearest(ms, radius),
        }
    }

    fn difference_ms(&self, i: usize) -> Option<f32> {
        match self.loaded.as_ref()? {
            Loaded::Standard(c) => Some(c.differences.get(i)?.ms),
            Loaded::Lanes(c) => Some(c.differences.get(i)?.ms),
            Loaded::Race(r) => r.data.moments.get(i).copied(),
        }
    }

    /// 重叠节点和同一时刻的和弦只在当前位置用手选序号消歧。
    pub fn selected_at(&self, ms: f32) -> Option<usize> {
        self.selected
            .filter(|&i| self.difference_ms(i).is_some_and(|t| (t - ms).abs() < 0.5))
    }

    pub fn latest(&self, ms: f32) -> Option<usize> {
        self.selected_at(ms)
            .or_else(|| match self.loaded.as_ref()? {
                Loaded::Standard(c) => c.differences.partition_point(|d| d.ms <= ms).checked_sub(1),
                Loaded::Lanes(c) => c.differences.partition_point(|d| d.ms <= ms).checked_sub(1),
                Loaded::Race(r) => r.data.moments.partition_point(|&t| t <= ms).checked_sub(1),
            })
    }
}

impl Playback {
    /// 片段统计和播放头无关。每次更换对照局或设置新的 A/B 才重新计算。
    pub(crate) fn sync_segment(&mut self) {
        let Some(c) = &mut self.comparison else {
            return;
        };
        let p = &self.player;
        let range = p.loop_start.zip(p.loop_end);
        if c.selected_range() == range {
            return;
        }
        c.cumulative = false;
        c.selection = None;
        let (Some(track), Some((a, b))) = (p.replay.as_ref(), range) else {
            return;
        };
        c.selection = match c.loaded.as_ref() {
            Some(Loaded::Standard(other)) if track.data.is_lazer && other.data.is_lazer => {
                Some(Selection::Standard(Segment::build(
                    &p.media.chart,
                    (&track.data, &track.judgements),
                    (&other.data, &other.judgements),
                    (a, b),
                )))
            }
            Some(Loaded::Lanes(pair)) => track.lanes.as_ref().map(|input| {
                Selection::Lanes(InputSegment {
                    range: (a, b),
                    stats: pair.range(input, a, b),
                })
            }),
            _ => None,
        };
    }

    pub(crate) fn toggle_comparison(&mut self, cx: &mut Context<Self>) {
        self.close_clips();
        self.options_open = false;
        self.scrub = None;
        if self.comparison.take().is_some() {
            cx.notify();
            return;
        }
        let Some(owner) = self.owner.upgrade() else {
            return;
        };
        self.start_comparison(owner.read(cx).location(), None, cx);
    }

    pub(super) fn start_comparison(
        &mut self,
        location: Location,
        other: Option<Input>,
        cx: &mut Context<Self>,
    ) {
        if self.player.replay.is_none() {
            return;
        }
        self.review.open = false;
        self.review.hover = None;
        self.review.dragging = false;
        self.review.first_break = false;
        self.player.pause_replay();
        self.comparison = Some(Box::new(Session {
            location,
            input: None,
            pending_group: vec![],
            cancel: Default::default(),
            busy: None,
            error: None,
            candidates: vec![],
            loaded: None,
            selection: None,
            cumulative: false,
            selected: None,
            scroll: Default::default(),
            visible: true,
            trail: true,
            primary: 0xff75a3,
            color: 0x67e4ff,
        }));
        if let Some(input) = other {
            self.load_companion(input, cx);
        } else {
            self.load_candidates(cx);
        }
    }

    pub(super) fn restore_comparison(&mut self, mut session: Box<Session>, cx: &mut Context<Self>) {
        // 副局不使用主局的皮肤。已算好的对照结果可转移，仍在加载的只重发输入请求。
        let pending = session.busy.is_some();
        let group = std::mem::take(&mut session.pending_group);
        let input = if pending { session.input.take() } else { None };
        self.comparison = Some(session);
        if !pending {
            return;
        }
        if !group.is_empty() {
            self.load_knockout(group, cx);
        } else if let Some(input) = input {
            self.load_companion(input, cx);
        } else {
            self.load_candidates(cx);
        }
    }

    pub(crate) fn load_candidates(&mut self, cx: &mut Context<Self>) {
        let (Some(c), Some(track)) = (&mut self.comparison, &self.player.replay) else {
            return;
        };
        let ticket = c.begin("正在查找同版本回放…");
        c.candidates.clear();
        let data = track.data.clone();
        let location = c.location.clone();
        let cancel = ticket.clone();
        cx.spawn(async move |view, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { alternatives::find(location, &data, &cancel) })
                .await;
            let _ = view.update(cx, |v, cx| {
                let Some(c) = v.comparison.as_mut().filter(|c| c.current(&ticket)) else {
                    return;
                };
                c.busy = None;
                match result {
                    Ok(rows) => c.candidates = rows,
                    Err(_) => c.error = Some("本机曲库不可用，仍可选择 .osr 文件".into()),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn choose_again(&mut self, cx: &mut Context<Self>) {
        if let Some(c) = self.comparison.as_mut() {
            // 从练习室直达对比时没有扫描完整候选。仅在玩家要求换局时再查一次。
            let find_others = matches!(c.input, Some(Input::History(_))) && c.candidates.is_empty();
            c.cancel.store(true, Ordering::Release);
            c.cancel = Default::default();
            c.loaded = None;
            c.selection = None;
            c.cumulative = false;
            c.input = None;
            c.pending_group.clear();
            c.busy = None;
            c.error = None;
            c.selected = None;
            c.scroll = Default::default();
            self.player.pause_replay();
            if find_others {
                self.load_candidates(cx);
            }
            cx.notify();
        }
    }

    pub(crate) fn choose_local(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(c) = self
            .comparison
            .as_ref()
            .and_then(|c| c.candidates.get(index))
            .cloned()
        {
            self.load_companion(Input::Local(Box::new(c)), cx);
        }
    }

    pub(crate) fn compare_file(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.load_companion(Input::File(path), cx)
    }

    pub(crate) fn pick_companion(&mut self, multiple: bool, cx: &mut Context<Self>) {
        let Some(c) = self.comparison.as_ref() else {
            return;
        };
        let ticket = c.cancel.clone();
        let dialog = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple,
            prompt: Some(
                if multiple {
                    "选择最多五局同版本回放"
                } else {
                    "选择另一局同版本的 .osr 回放"
                }
                .into(),
            ),
        });
        cx.spawn(async move |view, cx| {
            let result = dialog.await;
            let _ = view.update(cx, |v, cx| {
                let Some(c) = v.comparison.as_mut().filter(|c| c.current(&ticket)) else {
                    return;
                };
                match result {
                    Ok(Ok(Some(mut paths))) => {
                        if multiple && !paths.is_empty() {
                            v.choose_group(paths, cx);
                        } else if let Some(path) = paths.pop() {
                            v.compare_file(path, cx)
                        }
                    }
                    Ok(Ok(None)) => {}
                    _ => {
                        c.error = Some("无法打开文件选择器".into());
                        cx.notify()
                    }
                }
            });
        })
        .detach();
    }

    fn load_companion(&mut self, input: Input, cx: &mut Context<Self>) {
        self.close_clips();
        let (Some(c), Some(track)) = (&mut self.comparison, &self.player.replay) else {
            return;
        };
        self.options_open = false;
        self.scrub = None;
        let ticket = c.begin("正在对齐输入与判定…");
        c.input = Some(input.clone());
        let exe = c.location.exe.clone();
        let replay = track.data.clone();
        let lanes = track.lanes.clone();
        let judgements = track.judgements.clone();
        let source = self.player.media.archive.clone();
        let duration = self.player.media.chart.duration;
        let pp = track.pp_cache.clone();
        let cancel = ticket.clone();
        cx.spawn(async move |view, cx| {
            let result: Result<Loaded> = cx
                .background_executor()
                .spawn(async move {
                    ensure!(!cancel.load(Ordering::Acquire), "已取消");
                    let bytes = input.bytes(&cancel)?;
                    if let Some(lanes) = lanes {
                        let pair =
                            Pair::load(&source, &replay, &lanes, &bytes, exe.as_deref(), &cancel)?;
                        return Ok(Loaded::Lanes(Box::new(pair)));
                    }
                    let primary = Primary {
                        source: &source,
                        replay: &replay,
                        judgements: &judgements,
                        duration,
                        pp: &pp,
                    };
                    Companion::load(primary, &bytes, exe.as_deref(), &cancel)
                        .map(|c| Loaded::Standard(Box::new(c)))
                })
                .await;
            let _ = view.update(cx, |v, cx| {
                let Some(c) = v.comparison.as_mut().filter(|c| c.current(&ticket)) else {
                    return;
                };
                c.busy = None;
                match result {
                    Ok(other) => {
                        if let Loaded::Standard(primary) = &other
                            && let Some(review) = v.review.data.as_mut()
                            && review.pp.is_none()
                        {
                            review.pp = Some(primary.primary_pp.clone());
                        }
                        c.loaded = Some(other);
                    }
                    Err(e) => c.error = Some(e.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn jump_difference(&mut self, forward: bool, cx: &mut Context<Self>) {
        let Some(c) = self.comparison.as_ref() else {
            return;
        };
        let ms = self.player.position();
        let at = match &c.loaded {
            Some(Loaded::Race(r)) => r.data.adjacent(ms, forward),
            Some(Loaded::Standard(other)) => other.adjacent(ms, c.selected_at(ms), forward),
            Some(Loaded::Lanes(other)) => other.adjacent(ms, c.selected_at(ms), forward),
            None => None,
        };
        if let Some(i) = at {
            self.locate_difference(i, false, cx);
        }
    }

    pub(crate) fn locate_difference(&mut self, index: usize, repeat: bool, cx: &mut Context<Self>) {
        let Some(c) = self.comparison.as_mut() else {
            return;
        };
        let Some(ms) = c.difference_ms(index) else {
            return;
        };
        self.scrub = None;
        c.selected = Some(index);
        if repeat {
            self.player.review_at(ms);
        } else {
            if self.player.playing {
                self.player.toggle_play()
            }
            self.player.seek(ms);
        }
        cx.notify();
    }

    pub(crate) fn loop_differences(&mut self, cx: &mut Context<Self>) {
        let Some((a, b, _)) = self
            .comparison
            .as_ref()
            .and_then(|c| c.companion()?.highlight)
        else {
            return;
        };
        if b - a < 100. {
            return;
        }
        self.scrub = None;
        let p = &mut self.player;
        p.loop_start = Some(a);
        p.loop_end = Some(b);
        p.playing = true;
        p.seek(a);
        cx.notify();
    }
}

impl Playback {
    pub(crate) fn choose_group(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        self.load_knockout(paths.into_iter().map(Input::File).collect(), cx)
    }
    pub(crate) fn choose_local_group(&mut self, cx: &mut Context<Self>) {
        let Some(c) = self.comparison.as_ref() else {
            return;
        };
        let inputs = c
            .candidates
            .iter()
            .take(knockout::MAX - 1)
            .cloned()
            .map(|c| Input::Local(Box::new(c)))
            .collect();
        self.load_knockout(inputs, cx);
    }
    fn load_knockout(&mut self, inputs: Vec<Input>, cx: &mut Context<Self>) {
        self.close_clips();
        let (Some(c), Some(track)) = (&mut self.comparison, &self.player.replay) else {
            return;
        };
        if track.lanes.is_some() {
            c.error = Some("当前玩法请一次选择一局对照录像".into());
            cx.notify();
            return;
        }
        if inputs.is_empty() || inputs.len() >= knockout::MAX {
            c.error = Some("请选择 1 到 5 份其他录像".into());
            cx.notify();
            return;
        }
        self.scrub = None;
        self.options_open = false;
        let ticket = c.begin("正在按顺序核对各局录像…");
        c.pending_group.clone_from(&inputs);
        let cancel = ticket.clone();
        let exe = c.location.exe.clone();
        let replay = track.data.clone();
        let label = track.mods_label.clone();
        let pp = track.pp_cache.clone();
        let judgements = track.judgements.clone();
        let source = self.player.media.archive.clone();
        let duration = self.player.media.chart.duration;
        let end = self
            .player
            .media
            .chart
            .notes
            .last()
            .map_or(duration, |n| n.end)
            .min(duration);
        cx.spawn(async move |view, cx| {
            let group = cx
                .background_executor()
                .spawn(async move {
                    let files = inputs.into_iter().map(|input| input.bytes(&cancel));
                    let primary = Primary {
                        source: &source,
                        replay: &replay,
                        judgements: &judgements,
                        duration,
                        pp: &pp,
                    };
                    Match::build(&replay, primary, label, end, files, exe.as_deref(), &cancel)
                })
                .await;
            let _ = view.update(cx, |v, cx| {
                let Some(c) = v.comparison.as_mut().filter(|c| c.current(&ticket)) else {
                    return;
                };
                c.busy = None;
                let sources = std::mem::take(&mut c.pending_group);
                match group {
                    Ok(race) => {
                        c.loaded = Some(Loaded::Race(Roster::new(race, &sources)));
                        v.player.clear_loop();
                        if v.player.playing {
                            v.player.toggle_play()
                        }
                        v.player.seek(v.player.media.chart.start);
                    }
                    Err(e) => c.error = Some(e.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}
