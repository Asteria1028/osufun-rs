//! 从 lazer 的录帧时序检查滑条尾。常规轨迹帧按 60 Hz 限流，按键和判定
//! 会额外录帧。这里仅消解贴近跟随圈边界时的插值歧义，不使用录像结算值。

use super::{
    Budget, FOLLOW_SCALE, Input, Result, Schedule, TAIL_LENIENCY, TrackingFrames, sample_gap,
};
use crate::replay::Frame;
use rosu_map::section::hit_objects::{SliderEvent, SliderEventType};

// 两个时间戳分别取整，帧间隔最多差 1 ms，采样点相对谱面还可能偏半毫秒。
// 仅用这个界限判断距离是否存在歧义，不直接扩大内圈或外圈。
const SAMPLE_UNCERTAINTY: f32 = 1.5;

struct TailWindow {
    gate: f64,
    first: usize,
    last: usize,
    rate: f32,
}

impl Input<'_> {
    /// 在刻度计分前同时修正录制帧和跟随区间，让节点、跳转与音效保持一致。
    pub(super) fn check_tail(
        &self,
        schedule: &Schedule<'_>,
        ticks: &mut Vec<SliderEvent>,
        intervals: &mut Vec<(usize, f32, f32)>,
        held: &mut TrackingFrames,
        budget: &mut Budget<'_>,
    ) -> Result<()> {
        let Some(window) = self.tail_window(schedule, held) else {
            return Ok(());
        };

        // 最后一颗刻度或折返也会产生额外录帧，甚至推迟尾判窗口。
        let margin = 1. + f64::from(window.rate);
        for e in schedule.events(ticks) {
            budget.spend()?;
            if matches!(e.kind, SliderEventType::Tick | SliderEventType::Repeat)
                && e.time >= window.gate - margin
            {
                return Ok(());
            }
        }
        if held.get(window.first) {
            if let Some(interval) = intervals.last_mut().filter(|i| i.0 == self.object) {
                self.check_break(schedule, window, interval, held, budget)?;
            }
            Ok(())
        } else {
            self.check_contact(schedule, window, intervals, held, budget)
        }
    }

    fn tail_window(&self, schedule: &Schedule<'_>, held: &TrackingFrames) -> Option<TailWindow> {
        let end = schedule.end();
        let gate = end - TAIL_LENIENCY;
        if !self.replay.is_lazer
            || self.overlaps
            || f64::from(self.action.ms.max(self.note.start)) >= gate
            || end > f64::from(self.rules.end)
        {
            return None;
        }
        let frames = self.replay.frames();
        let first = frames.partition_point(|f| f.ms < gate.round_ties_even() as f32);
        let prev = frames.get(first.checked_sub(1)?)?;
        let frame = frames.get(first)?;
        let rate = self
            .rules
            .sample_rate(self.replay, prev.ms, end as f32 + 3.)?;
        let gap = frame.ms - prev.ms;
        let delay = frame.ms - gate as f32;
        if first < self.action.frame
            || frame.buttons == 0
            || !frame.same_actions(prev)
            || gap > sample_gap(rate)
        {
            return None;
        }

        if held.get(first) {
            // 额外录帧与跟随吻合，或上一帧也可能已经到达窗口，就不推断断跟。
            if frame.forced_after(prev, rate)
                || !held.get(first - 1)
                || f64::from(prev.ms) + 0.5 >= gate
                || !self.possible_gap(schedule, first, gate, delay, rate)
            {
                return None;
            }
        } else if !frame.forced_after(prev, rate) || delay > 1. + rate {
            // 仅在窗口开启时多出一帧且没有按键变化才尝试恢复跟随。
            return None;
        }
        // 必须同时保留结束帧，提前失败或缺帧时不作推断。
        let last = frames.partition_point(|f| f.ms < end.round_ties_even() as f32);
        if last <= first
            || first < held.first
            || last >= held.first + held.state.len()
            || frames[last].ms - end as f32 > 1. + rate
        {
            return None;
        }
        Some(TailWindow {
            gate,
            first,
            last,
            rate,
        })
    }

    fn possible_gap(
        &self,
        schedule: &Schedule<'_>,
        first: usize,
        gate: f64,
        delay: f32,
        rate: f32,
    ) -> bool {
        let frames = self.replay.frames();
        let Some(next) = frames.get(first + 1) else {
            return false;
        };
        let frame = &frames[first];
        let prev = &frames[first - 1];
        let gap = frame.ms - prev.ms;
        let cadence = Frame::sample_interval(rate);

        // 60 Hz 是录制上限，实际场地可能在一次更新里越过窗口好几毫秒。
        // 用窗口前连续同键的短采样估计波动，而非假定相邻两次更新间隔相等。
        let mut longest = gap;
        let mut previous_regular = false;
        for pair in frames[first.saturating_sub(4)..first].windows(2).rev() {
            let dt = pair[1].ms - pair[0].ms;
            if !pair[0].same_actions(&pair[1]) || dt < cadence - 1. || dt > sample_gap(rate) {
                break;
            }
            longest = longest.max(dt);
            previous_regular = true;
        }
        if delay > 1. + (longest - cadence).max(rate) {
            return true;
        }
        // 若下一帧符合普通轨迹的采样间隔，可反推当前采样最晚可能发生的时刻。
        let latest = f64::from(next.ms) + 0.5 - f64::from(cadence);
        if next.ms - frame.ms >= cadence - 1. && next.same_actions(frame) && latest < gate {
            return true;
        }
        // 同毫秒同位置的普通采样和松键可能来自同一批输入。
        if next.ms == frame.ms {
            return next.buttons == 0
                && next.x == frame.x
                && next.y == frame.y
                && f64::from(frame.ms) < gate;
        }
        if gap < cadence {
            return false;
        }
        // 光标擦过外沿，或两个连续采样都偏离超过一个直径。漏头时还需
        // 考虑在窗口前刚扫出外圈的快速移动。此处只筛选，随后核对整段轨迹。
        let d = self.distance_squared(schedule, frame);
        if d <= self.rules.radius.powi(2) {
            return false;
        }
        let earlier = self.at(schedule, f64::from(frame.ms) - 0.5);
        let diameter_sq = (2. * self.rules.radius).powi(2);
        // 门槛前一帧若由换键等操作触发，会重置录帧节奏。这时门槛处的一帧
        // 也可能是向下取整的命中。只在向外移动前后都有连续常规采样时推断。
        let previous = self.distance_squared(schedule, prev);
        if delay < 0.
            && previous_regular
            && next.same_actions(frame)
            && (cadence - 1. ..=sample_gap(rate)).contains(&(next.ms - frame.ms))
            && previous > self.rules.radius.powi(2)
            && previous < d
            && self.distance_squared(schedule, next)
                > (self.rules.radius * (FOLLOW_SCALE + 1.)).powi(2)
        {
            return true;
        }
        !super::inside(earlier, frame.x, frame.y, self.rules.radius * FOLLOW_SCALE)
            || d >= diameter_sq
                && (previous >= diameter_sq || !self.action.grade.hit() && delay <= 0.5)
    }

    fn distance_squared(&self, schedule: &Schedule<'_>, f: &Frame) -> f32 {
        let p = self.at(schedule, f.ms.into());
        (p.0 - f.x).powi(2) + (p.1 - f.y).powi(2)
    }

    fn check_break(
        &self,
        schedule: &Schedule<'_>,
        window: TailWindow,
        interval: &mut (usize, f32, f32),
        held: &mut TrackingFrames,
        budget: &mut Budget<'_>,
    ) -> Result<()> {
        let TailWindow {
            first,
            last,
            gate,
            rate,
        } = window;
        let frames = self.replay.frames();
        let inner = self.rules.radius.powi(2);
        if interval.1 > frames[first - 1].ms || interval.2 < frames[first].ms {
            return Ok(());
        }
        // 窗口内有额外录帧或光标回到内圈，都无法排除晚接。结束时
        // 父滑条本身也会触发录帧，不能用这一帧单独证明命中。
        for i in first..=last {
            budget.spend()?;
            let f = &frames[i];
            if f.ms - frames[i - 1].ms > sample_gap(rate)
                || (i < last && f.forced_after(&frames[i - 1], rate))
                || self.distance_squared(schedule, f) <= inner
            {
                return Ok(());
            }
        }
        // 只看最近一次进入内圈以后的连续跟随段，取偏离最大的采样点估计断跟时刻。
        let mut loss = gate as f32;
        let mut farthest = self.distance_squared(schedule, &frames[first]);
        for i in (held.first..first).rev() {
            budget.spend()?;
            if !held.get(i) || frames[i].ms < interval.1 {
                break;
            }
            let d = self.distance_squared(schedule, &frames[i]);
            if d <= inner {
                break;
            }
            if d > farthest {
                farthest = d;
                loss = frames[i].ms;
            }
        }
        let first_frame = frames[first];
        let early_sample = f64::from(first_frame.ms) < gate;
        let delayed = f64::from(first_frame.ms) - gate > 1. + f64::from(rate);
        // 若采样恰好落在窗口附近，以光标和滑条球的速度估算取整期间的最大位移。
        let speed = |a: Frame, b: Frame| {
            ((b.x - a.x).powi(2) + (b.y - a.y).powi(2)).sqrt() / (b.ms - a.ms).max(1.)
        };
        let movement =
            speed(frames[first - 1], first_frame).max(speed(first_frame, frames[first + 1]));
        let margin = (movement + schedule.velocity as f32) * SAMPLE_UNCERTAINTY;
        let near_edge = farthest.sqrt() + margin >= self.rules.radius * FOLLOW_SCALE;
        // 若场地更新恰好跟随普通的采样节奏，窗口开启后过几毫秒才录到下一帧
        // 也可能一直在跟随。只凭这一帧偏远不能推断断跟。还要有窗口前的
        // 远距离采样，或在滑条结束时看到独立于常规采样的额外判定帧。
        let diameter_sq = (2. * self.rules.radius).powi(2);
        let late_outside = delayed
            && farthest >= diameter_sq
            && (frames[last].forced_after(&frames[last - 1], rate)
                || self.distance_squared(schedule, &frames[first - 1]) >= diameter_sq);
        loss = loss.min(first_frame.ms);
        if (early_sample || late_outside || near_edge) && loss > interval.1 {
            let from = frames.partition_point(|f| f.ms < loss).max(held.first);
            held.state[from - held.first..].fill(false);
            interval.2 = loss;
        }
        Ok(())
    }

    fn check_contact(
        &self,
        schedule: &Schedule<'_>,
        window: TailWindow,
        intervals: &mut Vec<(usize, f32, f32)>,
        held: &mut TrackingFrames,
        budget: &mut Budget<'_>,
    ) -> Result<()> {
        let TailWindow {
            first, last, gate, ..
        } = window;
        let frames = self.replay.frames();
        let frame = &frames[first];
        let earlier = intervals.last().filter(|i| i.0 == self.object);
        if earlier.is_some_and(|i| i.2 > frame.ms) {
            return Ok(());
        }
        // 只有一直按住有效键且真实采样都在外圈内，才允许跨过插值造成的断跟。
        // 窗口首帧的坐标对应取整前的时刻，可能比录制时间早或晚半毫秒。
        let radius = self.rules.radius * FOLLOW_SCALE;
        let mut begin = first;
        let near = self.rules.radius + SAMPLE_UNCERTAINTY * schedule.velocity as f32;
        let mut continuous = frame.buttons;
        let mut entry = None;
        while !held.get(begin) {
            budget.spend()?;
            let f = &frames[begin];
            continuous &= f.buttons;
            if begin <= held.first
                || continuous == 0
                || f.ms - frames[begin - 1].ms > sample_gap(window.rate)
            {
                return Ok(());
            }
            let d = self.distance_squared(schedule, f);
            if d > radius.powi(2)
                && (begin != first || !self.edge_contact(schedule, f, radius, gate))
            {
                return Ok(());
            }
            // 漏头或先前确有断跟时，必须另有靠近内圈的采样支持重新接住。
            if d <= near.powi(2)
                && f.ms >= self.note.start
                && (self.action.key == 0 || self.action.key & continuous != 0)
            {
                entry = Some(begin);
                break;
            }
            begin -= 1;
        }
        if entry.is_none()
            && (earlier.is_none_or(|i| frames[begin].ms >= i.2)
                || !frames[begin].same_actions(frame))
        {
            return Ok(());
        }
        let mut until = first + 1;
        while until < last
            && frames[until].same_actions(frame)
            && self.distance_squared(schedule, &frames[until]) <= radius.powi(2)
        {
            budget.spend()?;
            until += 1;
        }
        held.state[begin - held.first..until - held.first].fill(true);
        let end = frames[until].ms.min(self.note.end.next_up());
        if let Some(start) = entry {
            super::ensure!(intervals.len() < super::MAX_EVENTS, "滑条跟踪区间过多");
            intervals.push((self.object, frames[start].ms, end));
        } else if let Some(interval) = intervals.last_mut() {
            interval.2 = end;
        }
        Ok(())
    }
}
