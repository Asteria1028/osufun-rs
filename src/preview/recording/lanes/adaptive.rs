//! 估算非标准模式的 Adaptive Speed。只使用真正影响准度的操作，
//! 不把长按断连、大音符第二手、连打和转盘奖励当作新节拍。
//! https://github.com/ppy/osu/blob/master/osu.Game/Rulesets/Mods/ModAdaptiveSpeed.cs
use super::{Beatmap, Inputs, Reference, Replay, mania, mask, pp};
use anyhow::{Result, ensure};
use rosu_map::section::hit_objects::HitObjectKind;
use std::sync::atomic::{AtomicBool, Ordering};

struct Action {
    target: f32,
    at: f32,
    order: u32,
    missed: bool,
    tail: bool,
}

#[derive(Default)]
pub(super) struct Feedback {
    enabled: bool,
    actions: Vec<Action>,
}

impl Feedback {
    pub(super) fn new(replay: &Replay) -> Self {
        Self {
            enabled: replay.is_lazer && replay.mods.iter().any(|m| m["acronym"] == "AS"),
            actions: Vec::new(),
        }
    }

    pub(super) fn enabled(&self) -> bool {
        self.enabled
    }

    pub(super) fn add(&mut self, target: f32, at: f32, order: u32, missed: bool, tail: bool) {
        if !self.enabled {
            return;
        }
        if self.actions.len() >= pp::MAX_NODES {
            // 过大的估算曲线不应影响按键图，更不能只套用前半段倍速。
            *self = Self::default();
            return;
        }
        self.actions.push(Action {
            target,
            at,
            order,
            missed,
            tail,
        });
    }

    pub(super) fn restore(
        mut self,
        map: &Beatmap,
        replay: &mut Replay,
        data: &mut Inputs,
        cancel: &AtomicBool,
    ) -> Result<bool> {
        if !self.enabled
            || self.actions.is_empty()
            || !data.checked
            || data.converted
            || map.hit_objects.len() > pp::MAX_NODES
        {
            return Ok(false);
        }
        let tap_only = mania::hold_rule(replay) == Some(mania::HoldRule::Tap);
        let mut ends = Vec::with_capacity(map.hit_objects.len());
        for (i, n) in map.hit_objects.iter().enumerate() {
            if i.is_multiple_of(1024) {
                ensure!(!cancel.load(Ordering::Relaxed), "已取消变速分析");
            }
            let at = n.start_time as f32;
            match &n.kind {
                HitObjectKind::Circle(_) => ends.push(at),
                HitObjectKind::Hold(h) if replay.mode == 3 => {
                    ends.push(at);
                    if !tap_only {
                        ends.push(at + h.duration as f32);
                    }
                }
                _ => {}
            }
            if ends.len() > pp::MAX_NODES {
                return Ok(false);
            }
        }
        // 间隔按物件的目标时刻计算。和弦共享上一个不同的目标时刻，
        // 即使按键有先后，和弦内部的间隔也不能取为零。
        ends.sort_unstable_by(f32::total_cmp);
        ends.dedup();
        if ends.is_empty() {
            return Ok(false);
        }
        self.actions
            .sort_by(|a, b| a.at.total_cmp(&b.at).then(a.order.cmp(&b.order)));
        ensure!(!cancel.load(Ordering::Relaxed), "已取消变速分析");
        replay.configure_adaptive(self.actions.iter().filter_map(|a| {
            let prev = ends.partition_point(|&t| t < a.target).checked_sub(1)?;
            Some((
                a.at,
                a.target - ends[prev],
                (!a.missed).then_some(a.at - a.target),
            ))
        }));
        drop(ends);
        // 没有明确血量的失败局有时只能由减速尾帧判断结束。若重建后
        // 截止时刻变化，放弃这个时钟，不用新的速度倒推并改写既有判定。
        if (super::judgement::scoring_end(replay) - data.until).abs() > 1. {
            return Ok(false);
        }
        let mut count = 0;
        let mut sum = 0.;
        for action in self.actions {
            if !action.missed && !action.tail {
                count += 1;
                sum += replay.real_time(action.at.into()) - replay.real_time(action.target.into());
            }
        }
        data.mean = (count != 0).then(|| (sum / f64::from(count)) as f32);
        if let Some(reference) = data.reference.take() {
            data.reference = Some(Reference::measure(
                reference.columns,
                replay,
                &data.lanes,
                cancel,
            )?);
        }
        // 只重算受时钟影响的峰值。沿用已经生成的按键区间、判定和计分结果。
        let mut window = Peak::default();
        let mut held = 0;
        for (i, f) in replay.frames().iter().enumerate() {
            if i.is_multiple_of(2048) {
                ensure!(!cancel.load(Ordering::Relaxed), "已取消变速分析");
            }
            let now = mask(f, replay.mode)?;
            let fresh = (now & !held).count_ones();
            if fresh > 0 {
                window.add(replay, f.ms, fresh)?;
            }
            held = now;
        }
        data.peak = window.highest;
        Ok(true)
    }
}

/// 录像已按时间排序，1 秒窗口只须保留左边界的帧下标和按键状态。
/// 同一毫秒出现再多次切换，也不需要复制一份变长队列。
#[derive(Default)]
pub(super) struct Peak {
    first: usize,
    previous: u32,
    presses: u32,
    pub(super) highest: u32,
}

impl Peak {
    pub(super) fn add(&mut self, replay: &Replay, at: f32, fresh: u32) -> Result<()> {
        let start = replay.advance(at, -1000.);
        while let Some(frame) = replay
            .frames()
            .get(self.first)
            .filter(|f| f.ms <= start && f.ms < at)
        {
            let now = mask(frame, replay.mode)?;
            self.presses -= (now & !self.previous).count_ones();
            self.previous = now;
            self.first += 1;
        }
        self.presses += fresh;
        self.highest = self.highest.max(self.presses);
        Ok(())
    }
}
