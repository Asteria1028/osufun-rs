//! 每个回放窗口有独立的复盘状态。只在首次展开时计算，关闭播放器会取消正在运行的任务。
use super::Playback;
use crate::preview::{
    Player,
    recording::{
        ReplayTrack,
        aim::Filter,
        analysis::{Analysis, Metric, MetricGroup, Pressure, Trace},
    },
};
use gpui_kit::Context;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

#[derive(Default)]
pub(crate) struct Review {
    pub first_break: bool,
    pub open: bool,
    pub keys: bool,
    pub filter: Filter,
    pub metric: Metric,
    last_metric: [Option<Metric>; MetricGroup::ALL.len()],
    pub data: Option<Box<Analysis>>,
    pub trace: Option<Trace>,
    pub hover: Option<f32>,
    pub dragging: bool,
    pub zoom: u8,
    pub start: f32,
    pub pending: bool,
    pressure_pending: bool,
    pub failed: bool,
    /// 原始判定序号，普通回放和不同筛选列表里的行号不能互换。
    selected: Option<usize>,
    cancel: Arc<AtomicBool>,
}

impl Drop for Review {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

impl Playback {
    pub(crate) fn choose_metric(&mut self, metric: Metric, cx: &mut Context<Self>) {
        if self.review.metric == metric {
            return;
        }
        self.review.metric = metric;
        self.review.last_metric[metric.group() as usize] = Some(metric);
        self.review.hover = None;
        self.review.dragging = false;
        self.request_pressure(cx);
        cx.notify();
    }

    pub(crate) fn show_metric_group(&mut self, group: MetricGroup, cx: &mut Context<Self>) {
        let metric = self.review.last_metric[group as usize].unwrap_or_else(|| group.initial());
        self.choose_metric(metric, cx);
    }

    /// 难度峰值需要展开谱面物件。等 PP 计算完成后，仅在查看对应曲线时做一次。
    pub(crate) fn request_pressure(&mut self, cx: &mut Context<Self>) {
        let review = &mut self.review;
        if !review.open
            || review.metric.axis().is_none()
            || review.pending
            || review.pressure_pending
            || review.data.as_ref().is_none_or(|d| d.pressure.is_some())
        {
            return;
        }
        let Some(track) = &self.player.replay else {
            return;
        };
        let source = self.player.media.archive.clone();
        let replay = track.data.clone();
        let j = track.judgements.clone();
        let flag = review.cancel.clone();
        review.pressure_pending = true;
        cx.spawn(async move |view, cx| {
            let value = cx
                .background_executor()
                .spawn(
                    async move { Pressure::build(&source, &replay, &j, &flag).unwrap_or_default() },
                )
                .await;
            let _ = view.update(cx, |v, cx| {
                v.review.pressure_pending = false;
                if let Some(data) = &mut v.review.data {
                    data.pressure = Some(value);
                }
                if v.review.metric.axis().is_some() {
                    v.review.trace = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn toggle_review(&mut self, cx: &mut Context<Self>) {
        self.close_clips();
        let Some(track) = self.player.replay.as_ref() else {
            return;
        };
        self.options_open = false;
        self.comparison = None;
        self.scrub = None;
        let review = &mut self.review;
        review.open = !review.open;
        review.hover = None;
        review.dragging = false;
        cx.notify();
        if !review.open || review.pending || review.data.is_some() {
            self.request_pressure(cx);
            return;
        }
        review.failed = false;
        review.pending = true;
        let tempos = track.tempos.clone();
        let cache = track.pp_cache.clone();
        let chart = self.player.media.chart.clone();
        let mods = self.player.mods;
        let source = self.player.media.archive.clone();
        let replay = track.data.clone();
        let j = track.judgements.clone();
        let flag = review.cancel.clone();
        cx.spawn(async move |view, cx| {
            // 分两步返回。PP 的渐进计算无需阻塞失误定位或按键分析。
            let inputs = replay.clone();
            let scores = j.clone();
            let cancel = flag.clone();
            let result: anyhow::Result<_> = cx
                .background_executor()
                .spawn(async move {
                    Analysis::build(&chart, mods, &inputs, &scores, &tempos, &cancel).map(Box::new)
                })
                .await;
            // 变速曲线已在输入分析中完成，无需再排一个只返回空 PP 数据的后台任务。
            let cached = (!replay.is_variable()).then(|| cache.get()).flatten();
            let need_pp = result.is_ok() && !replay.is_variable() && cached.is_none();
            if view
                .update(cx, |v, cx| {
                    v.review.pending = need_pp;
                    v.review.failed = result.is_err();
                    v.review.data = result.ok().map(|mut analysis| {
                        analysis.pp = cached;
                        analysis
                    });
                    if std::mem::take(&mut v.review.first_break)
                        && let Some(data) = &v.review.data
                    {
                        // 先定位最早的断连节点，原局有差异时仍能在“全部”内手动检查。
                        let first = [Filter::Miss, Filter::Tick, Filter::Tail]
                            .into_iter()
                            .filter_map(|f| data.aim.indices(f).first().map(|&i| (i, f)))
                            .min_by_key(|(i, _)| *i);
                        v.review.filter = first.map_or(Filter::All, |(_, f)| f);
                        v.review.locate(&mut v.player, 0);
                    }
                    if !need_pp {
                        v.request_pressure(cx);
                    }
                    cx.notify();
                })
                .is_err()
                || !need_pp
                || flag.load(Ordering::Acquire)
            {
                return;
            }
            let pp = cx
                .background_executor()
                .spawn(async move {
                    cache.resolve(&flag, || Analysis::estimate(&source, &replay, &j, &flag))
                })
                .await;
            let _ = view.update(cx, |v, cx| {
                if let Some(info) = &mut v.review.data {
                    info.pp = pp.ok();
                }
                v.review.pending = false;
                if matches!(v.review.metric, Metric::Pp | Metric::Stars) {
                    v.review.trace = None;
                }
                v.request_pressure(cx);
                cx.notify();
            });
        })
        .detach();
    }
}

impl Review {
    /// 复盘任务只会回写原来的播放实体。已完成的曲线可直接转移，
    /// 未完成的任务由旧实体取消，只把用户的筛选和缩放交给新实体。
    pub(super) fn take_for_skin(&mut self) -> Self {
        let mut next = std::mem::take(self);
        if next.pending || next.pressure_pending {
            next.cancel.store(true, Ordering::Release);
            next.cancel = Default::default();
            next.pending = false;
            next.pressure_pending = false;
            next.data = None;
            next.trace = None;
        }
        next.hover = None;
        next.dragging = false;
        next
    }

    pub fn active_aim(&self) -> bool {
        self.open && !self.keys && self.data.is_some()
    }

    pub fn indices(&self) -> &[usize] {
        self.data
            .as_ref()
            .map_or(&[], |d| d.aim.indices(self.filter))
    }

    pub fn ordinal(&self, track: &ReplayTrack, ms: f32) -> Option<usize> {
        let list = self.indices();
        if list.is_empty() {
            return None;
        }
        if let Some(id) = self.selected_at(track, ms)
            && let Ok(i) = list.binary_search(&id)
        {
            return Some(i);
        }
        // 尚未到首个失误时先展示第一处，只有显式点击才会移动播放头。
        Some(
            list.partition_point(|&i| track.judgements.events[i].ms <= ms)
                .saturating_sub(1),
        )
    }

    pub fn select(&mut self, player: &mut Player, filter: Filter) {
        self.filter = filter;
        let Some(track) = player.replay.as_ref() else {
            return;
        };
        let list = self.indices();
        let i = self
            .selected_at(track, player.position())
            .and_then(|id| list.binary_search(&id).ok())
            .unwrap_or_else(|| {
                list.partition_point(|&n| track.judgements.events[n].ms < player.position())
            });
        self.locate(player, i.min(list.len().saturating_sub(1)));
    }

    pub fn adjacent(&self, track: &ReplayTrack, ms: f32, forward: bool) -> Option<usize> {
        track
            .judgements
            .adjacent_index(self.indices(), ms, self.selected, forward)
    }

    pub fn selected_at(&self, track: &ReplayTrack, ms: f32) -> Option<usize> {
        track.judgements.selected_at(ms, self.selected)
    }

    pub fn mistake_count(&self, track: &ReplayTrack, ms: f32) -> usize {
        let j = &track.judgements;
        if let Some(id) = self.selected_at(track, ms) {
            j.mistakes().partition_point(|&i| i <= id)
        } else {
            j.mistakes().partition_point(|&i| j.events[i].ms <= ms)
        }
    }

    pub fn jump_mistake(&mut self, player: &mut Player, forward: bool) {
        if let Some(id) = player.jump_mistake(forward, self.selected) {
            self.remember_mistake(player, id);
        }
    }

    pub fn locate_mistake(&mut self, player: &mut Player, index: usize) {
        if let Some(track) = &player.replay
            && let Some(&id) = track.judgements.mistakes().get(index)
        {
            self.inspect(player, track.judgements.events[id].ms);
            self.remember_mistake(player, id);
        }
    }

    fn remember_mistake(&mut self, player: &Player, id: usize) {
        self.first_break = false;
        self.selected = Some(id);
        // 用户在普通回放主动选了失误，重新进入复盘时不能让旧筛选遮住它。
        if !self.open
            && let Some(track) = &player.replay
        {
            self.keys = false;
            if Filter::classify(&track.judgements.events[id]) != Some(self.filter) {
                self.filter = Filter::All;
            }
        }
    }

    pub fn jump(&mut self, player: &mut Player, forward: bool) {
        if let Some(track) = &player.replay
            && let Some(i) = self.adjacent(track, player.position(), forward)
        {
            self.locate(player, i);
        }
    }

    pub fn locate(&mut self, player: &mut Player, i: usize) {
        if let Some(track) = &player.replay
            && let Some(&id) = self.indices().get(i)
        {
            let ms = track.judgements.events[id].ms;
            self.inspect(player, ms);
            self.selected = Some(id);
        }
    }

    pub fn inspect(&mut self, player: &mut Player, ms: f32) {
        self.selected = None;
        if player.playing {
            player.toggle_play();
        }
        player.seek(ms);
        self.center(player.position(), player.media.chart.duration);
    }

    pub fn nearest(&self, track: &ReplayTrack, ms: f32, radius: f32) -> Option<f32> {
        let list = self.indices();
        let at = |i: usize| track.judgements.events[list[i]].ms;
        let next = list.partition_point(|&i| track.judgements.events[i].ms < ms);
        (next.saturating_sub(1)..(next + 1).min(list.len()))
            .map(at)
            .min_by(|a, b| (a - ms).abs().total_cmp(&(b - ms).abs()))
            .filter(|t| (*t - ms).abs() <= radius)
    }

    pub fn span(&self, duration: f32) -> f32 {
        duration / (1u32 << self.zoom) as f32
    }

    pub fn center(&mut self, ms: f32, duration: f32) {
        let span = self.span(duration);
        self.start = (ms - span * 0.5).clamp(0., duration - span);
        self.hover = None;
    }

    pub fn zoom_at(&mut self, duration: f32, fraction: f32, direction: i8) {
        let pivot = self.start + fraction * self.span(duration);
        self.zoom = if direction == 0 {
            0
        } else {
            self.zoom.saturating_add_signed(direction).min(4)
        };
        let span = self.span(duration);
        self.start = (pivot - fraction * span).clamp(0., duration - span);
        self.hover = (direction != 0).then_some(self.start + fraction * span);
    }

    pub fn update_trace(&mut self, p: &Player) {
        let (Some(track), Some(info)) = (&p.replay, &self.data) else {
            return;
        };
        let chart = &p.media.chart;
        let span = self.span(chart.duration);
        if p.playing
            && !self.dragging
            && self.hover.is_none()
            && (p.position() < self.start || p.position() > self.start + span)
        {
            self.start = (p.position() - span * 0.18).clamp(0., chart.duration - span);
        }
        let end = (self.start + span).min(chart.duration);
        if self
            .trace
            .as_ref()
            .is_none_or(|t| t.metric != self.metric || t.start != self.start || t.end != end)
        {
            self.trace = Some(Trace::build(
                self.metric,
                self.start,
                end,
                info,
                track,
                chart,
            ));
        }
    }
}
