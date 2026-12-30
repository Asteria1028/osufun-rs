//! stable 的滑条按录像采样推进。路径分段取整、提前点头与节点时刻统一在这里处理。
//! [滑条结构](https://github.com/ppy/osu/wiki/Anatomy-of-a-slider)、
//! [osu! PR #24762](https://github.com/ppy/osu/pull/24762)。
//! 节点时刻依据 [SliderEventGenerator](https://github.com/ppy/osu/blob/2026.1223.1/osu.Game/Rulesets/Objects/SliderEventGenerator.cs)。
//! 实际到期顺序由录帧和连续跟随区间确定，缺帧时不补造按键。
use super::{
    Budget, Event, Frame, Grade, Input, NodeTime, Part, Result, Schedule, TAIL_LENIENCY,
    TrackingFrames, TrackingKeys, first_tracking,
};
use rosu_map::util::Pos;

/// 尾判和末刻度可能落入同一个采样窗口。只改变这批刻度的计分权重，
/// 仍保留它们各自的命中时间、音效和连击。缺帧时只接受门槛之后的刻度。
pub(super) fn mark_end_value(nodes: &mut [Event], tail: f32, replay: &crate::replay::Replay) {
    let Some(last) = nodes.last().filter(|e| e.part == Part::Tick) else {
        return;
    };
    let gap = 2. * Frame::sample_interval(replay.clock_rate) + 1.;
    if last.ms + gap < tail {
        return;
    }
    let frames = replay.frames();
    let (past, future) = frames.split_at(frames.partition_point(|f| f.ms < tail));
    let Some(judge) = future.first() else { return };
    let prev = past.last().map_or(f32::NEG_INFINITY, |f| f.ms);
    let contiguous = judge.ms - prev <= gap;
    let due = nodes
        .iter_mut()
        .rev()
        .take_while(|e| e.part == Part::Tick && e.ms > prev);
    for tick in due.filter(|e| e.result == Grade::Hit && (contiguous || e.ms >= tail)) {
        tick.legacy_end_value = true;
    }
}

impl Schedule<'_> {
    /// 将折返视为原始曲线的反向视图。沿时间递增方向二分，单个区间只计算
    /// 两个端点的取整时间。即使折返数很大，也无需构造展开后的轨迹表。
    pub(super) fn legacy_position(&self, ms: f64) -> Option<Pos> {
        let curve = self.legacy.as_ref()?;
        let path = curve.path();
        let lengths = curve.lengths();
        let len = path.len().min(lengths.len());
        if len < 2 || self.span_ms < 1. || self.length <= 0. {
            return None;
        }
        let span = ((ms - self.start) / self.span_ms)
            .floor()
            .clamp(0., f64::from(self.spans - 1));
        let reverse = (span as i32) % 2 != 0;
        let origin = self.start + span * self.span_ms;
        let vertex = |i: usize| if reverse { len - 1 - i } else { i };
        let at = |i: usize| {
            let d = lengths[vertex(i)];
            let offset = if reverse { self.length - d } else { d };
            (origin + offset / self.velocity).floor()
        };
        let (mut lo, mut hi) = (0, len - 1);
        while hi - lo > 1 {
            let mid = lo + (hi - lo) / 2;
            if at(mid) < ms {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        let (begin, finish) = (at(lo), at(hi));
        if finish <= begin {
            return Some(path[vertex(hi)]);
        }
        let t = ((ms - begin) / (finish - begin)).clamp(0., 1.) as f32;
        let from = path[vertex(lo)];
        Some(from + (path[vertex(hi)] - from) * t)
    }
}

impl Input<'_> {
    /// 在物件起点之前就可能已经点中了头。若此时另一键一直按住，
    /// 松开新键后它不能直接接管，需要先看到另一键真正松开。
    pub(super) fn early_keys(
        &self,
        frames: &[Frame],
        first: usize,
        keys: &mut TrackingKeys,
        budget: &mut Budget<'_>,
    ) -> Result<()> {
        let action = &self.action;
        if action.frame >= first || action.key == 0 || !action.grade.hit() {
            return Ok(());
        }
        keys.head = action.key;
        keys.previous = action.frame.checked_sub(1).map_or(0, |i| frames[i].buttons);
        for f in &frames[action.frame..first] {
            budget.spend()?;
            keys.accepts(f.ms, f.buttons);
            if keys.accept_after.is_some() {
                break;
            }
        }
        Ok(())
    }

    /// 旧版在尾前 36 ms 检查，短滑条最早在中点。这是一个固定判定点，
    /// 不允许在之后的 36 ms 里重新入圈补尾。若恰在门槛有录帧，按第一帧
    /// 的键和光标判断，不能让同毫秒后续的松键覆盖先前命中。
    pub(super) fn legacy_node(
        &self,
        tracking: &[(usize, f32, f32)],
        held: &TrackingFrames,
        part: Part,
        expected: f64,
        previous: f32,
    ) -> (Option<NodeTime>, NodeTime) {
        let at = if part == Part::Tail {
            let start = f64::from(self.note.start);
            (expected.floor() - TAIL_LENIENCY).max(start + ((expected - start) * 0.5).floor())
        } else {
            expected.floor()
        } as f32;
        let frames = self.replay.frames();
        let tracking_at_gate = first_tracking(tracking, at, at).is_some();
        // 旧版按滑条节点顺序处理。尾部提前 36 ms 后可能早于末刻度，
        // 此时必须等到刻度到期再采样，但新入圈的时限仍是原来的尾判门槛。
        // 没有录到该帧时沿用下面的缺帧处理，回拖时尾判也不能排到刻度之前。
        let deferred = part == Part::Tail && self.replay.version >= 20190506 && previous > at;
        let point = (if deferred { previous } else { at }, u32::MAX);
        if deferred {
            let i = frames.partition_point(|f| f.ms < previous);
            if frames.get(i).is_some_and(|f| f.ms <= self.note.end) {
                return ((tracking_at_gate && held.get(i)).then_some(point), point);
            }
        }
        let mut index = frames.partition_point(|f| f.ms < at);
        if part == Part::Tail
            && index > 0
            && frames[index - 1].ms == at - 1.
            && frames.get(index).is_none_or(|f| f.ms != at)
        {
            // 旧录像的实际尾判帧可能早 1 ms。两端的时间戳取整会各带来
            // 1 ms 偏差，前后两帧都很近时，优先采纳额外录制的判定帧。
            let p = index - 1;
            let earlier = p > 0 && frames[p].forced_after(&frames[p - 1], self.replay.clock_rate);
            if earlier || frames.get(index).is_none_or(|f| f.ms > at + 2.) {
                index = p;
            }
        }
        let success = frames.get(index).is_some_and(|f| {
            // 普通录帧并不严格等间隔。只有整整跨过两个 60 Hz 周期，
            // 并扣除端点取整误差后仍有空档，才按缺帧处理。
            let missing = f.ms > at
                && index > 0
                && f.ms - frames[index - 1].ms
                    > 2. * Frame::sample_interval(self.replay.clock_rate) + 1.;
            if f.ms > self.note.end || missing {
                // 滑条离场后的操作或跨过采样间隙的松键，不能撤销之前的跟随。
                // 例如 200 ms 才收到一次输入，不能拿这帧松键同时抹掉前面多个刻度。
                tracking_at_gate
            } else {
                // 迟到的采样只有在这段跟随已经开始时才能确认命中。
                held.get(index) && (f.ms <= at || tracking_at_gate)
            }
        });
        (success.then_some(point), point)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rosu_map::{
        Beatmap,
        section::hit_objects::{CurveBuffers, HitObjectKind},
    };

    #[test]
    fn each_segment_uses_its_own_integer_clock_in_both_directions() {
        let map=Beatmap::from_bytes(b"osu file format v14\n[Difficulty]\nSliderMultiplier:1\n[TimingPoints]\n0,151.5,4,1,0,100,1,0\n[HitObjects]\n100,50,500,2,0,L|160:50|160:90,2,100\n").unwrap();
        let HitObjectKind::Slider(s) = &map.hit_objects[0].kind else {
            panic!()
        };
        let mut storage = CurveBuffers::default();
        let curve = s.path.borrowed_curve(&mut storage);
        let mut timing = Schedule::new(&map, 500., curve, 2).unwrap();
        assert!(timing.legacy_position(590.).is_none());
        timing.legacy = Some(timing.curve.to_owned_curve());
        // 第一段 90.9 ms，下一段在 651.5 ms 折返。回到拐点的
        // 712.1 ms 按 712 算，而不能用上次截断的 651 作为新起点。
        for (ms, x, y) in [
            (500., 0., 0.),
            (545., 30., 0.),
            (590., 60., 0.),
            (651., 60., 40.),
            (712., 60., 0.),
            (803., 0., 0.),
        ] {
            let p = timing.legacy_position(ms).unwrap();
            assert!(
                (p.x - x).abs() < 0.001 && (p.y - y).abs() < 0.001,
                "{ms}: {p:?}"
            );
        }
        // 调整折返数量只影响时钟，不应扩大路径缓存。
        timing.spans = 10_000;
        let p = timing.legacy_position(timing.end()).unwrap();
        assert_eq!((p.x, p.y), (0., 0.));
        assert!(timing.legacy.as_ref().unwrap().path().len() <= 4);
    }
}
