//! 实况方案的滑条运动只依赖本次取样时刻。球与滑条身可以追赶进度，跟随圈始终沿原轨迹移动。
use super::{Frame, Note, Part};
use crate::preview::recording::judgement::{Event, Grade};

/// 用三次多项式消除迟按导致的位置差。起点落在滑条头，追上时误差和误差的
/// 导数同时归零，再接回原速度。保留末段的 1/3 给下一个节点，不再构造辅助路径。
fn catch_up(ms: f32, start: f32, hit: f32, next: f32) -> f32 {
    let lag = hit - start;
    let available = next - hit;
    if lag <= 0. || available <= 0. {
        return ms;
    }
    let elapsed = (ms - hit).max(0.);
    let t = (elapsed * (2. / lag).max(1.5 / available)).min(1.);
    let residual = (1. - t).powi(2) * (1. + 0.75 * t);
    ms.max(hit) - lag * residual
}

/// 玩家拿到提前尾判后可以在滑条结束前松键。只认这一段跟随里已拿到的尾判，
/// 不能把稍后重新跟上取得的命中用于先前的脱离动画。
fn tail_was_hit(events: &[Event], index: usize, start: f32, stop: f32) -> bool {
    let until = events.partition_point(|e| e.ms <= stop);
    events[..until]
        .iter()
        .rev()
        .take(512)
        .take_while(|e| e.ms >= start)
        .any(|e| e.object == index && e.part == Part::Tail && e.result == Grade::Hit)
}

impl Frame<'_> {
    /// 尾判可能提前 36 ms，视觉终点必须取谱面的真实尾端。
    fn next_node(&self, index: usize, after: f32, end: f32) -> f32 {
        let Some(j) = self.judgements else { return end };
        let from = j.events.partition_point(|e| e.ms <= after);
        j.events[from..]
            .iter()
            .take(512)
            .take_while(|e| e.ms < end)
            .find(|e| e.object == index && matches!(e.part, Part::Tick | Part::Repeat(_)))
            .map_or(end, |e| e.ms)
    }

    pub(super) fn snake_time(&self, n: &Note, index: usize, head: f32, span_ms: f32) -> f32 {
        let last_span = n.end - span_ms;
        // 仅在最后一段才收起滑条。提前按、正常按和已追上的帧走常规路径。
        if !self.look.live
            || !self.look.snake_out
            || self.ms < head
            || head <= last_span
            || self.ms >= n.end
            || self.ms - head >= (head - last_span) * 0.5
        {
            return self.ms;
        }
        catch_up(self.ms, last_span, head, self.next_node(index, head, n.end))
    }

    pub(super) fn live_follower(
        &self,
        n: &Note,
        index: usize,
        head: f32,
        hold: (f32, f32),
    ) -> Option<(f32, f32)> {
        let (start, stop) = hold;
        let start = start.max(head).max(n.start);
        let lost = (stop < n.end
            && self.ms >= stop
            && self
                .judgements
                .is_some_and(|j| !tail_was_hit(&j.events, index, start, stop)))
        .then(|| self.next_node(index, stop, n.end));
        let (mut size, alpha) = live_follow(self.ms, start, n.end, lost)?;
        if lost.is_none()
            && self.ms >= start + 180.
            && self.ms < n.end
            && let Some(j) = self.judgements
        {
            let until = j.events.partition_point(|e| e.ms <= self.ms);
            if let Some(node) = j.events[..until]
                .iter()
                .rev()
                .take(512)
                .take_while(|e| self.ms - e.ms < 200.)
                .find(|e| e.object == index && matches!(e.part, Part::Tick | Part::Repeat(_)))
            {
                // 经过刻度和折返时短暂放大，不把尾判当成另一次脉冲。
                size += 0.1 * (1. - (self.ms - node.ms) / 200.);
            }
        }
        Some((size, alpha))
    }
}

/// 由跟随区间两端的距离直接计算不透明度和相对尺寸，便于乱序取样。
/// 释放后保留两种反馈。正常结束向内收，丢失跟随则在下一节点前向外扩散。
fn live_follow(ms: f32, start: f32, end: f32, lost_at: Option<f32>) -> Option<(f32, f32)> {
    let length = end - start;
    if length <= 0. || ms < start {
        return None;
    }
    if let Some(deadline) = lost_at {
        let scatter = 1. - ((deadline - ms) / 100.).clamp(0., 1.);
        return (scatter < 1.).then_some((1. + scatter, 1. - scatter));
    }
    let age = ms - start;
    let exit = (ms - end).max(0.) / 200.;
    if exit >= 1. {
        return None;
    }
    let expand = (age / length.min(180.)).min(1.);
    let opacity = (age / length.min(60.)).min(1.) * (1. - exit * exit);
    let shrink = exit * (2. - exit);
    Some((1. - 0.5 * (1. - expand).powi(2) - 0.2 * shrink, opacity))
}

#[cfg(test)]
mod tests {
    use super::{Event, Grade, Part, catch_up, live_follow, tail_was_hit};

    #[test]
    fn releasing_after_a_successful_tail_does_not_play_the_drop_animation() {
        let event = Event {
            ms: 472.,
            object: 1,
            part: Part::Tail,
            result: Grade::Hit,
            pos: Default::default(),
            frame: 0,
            node: 1,
            sound: true,
            legacy_end_value: false,
            offset_ms: None,
        };
        assert!(tail_was_hit(&[event], 1, 414., 500.));
        assert!(tail_was_hit(&[event], 1, 414., 472.));
        assert!(!tail_was_hit(&[event], 1, 414., 471.));
        assert!(!tail_was_hit(&[event], 1, 490., 500.));
        assert!(!tail_was_hit(&[event], 2, 414., 500.));
        let drop = Event {
            result: Grade::Drop,
            ..event
        };
        assert!(!tail_was_hit(&[drop], 1, 414., 500.));
    }

    #[test]
    fn late_ball_leaves_the_head_and_rejoins_by_the_next_tick_when_seeking() {
        let sample = |ms| catch_up(ms, 1000., 1100., 1500.);
        assert_eq!(sample(1100.), 1000.);
        let middle = sample(1125.);
        assert!(middle > 1000. && middle < 1125.);
        assert_eq!(sample(1150.), 1150.);
        assert_eq!(sample(1380.), 1380.);
        assert_eq!(sample(1125.), middle);
        assert_eq!(catch_up(1114., 1000., 1100., 1120.), 1114.);
        assert_eq!(catch_up(1000., 1000., 1000., 1500.), 1000.);
        assert_eq!(catch_up(1100., 1000., 1100., 1100.), 1100.);
    }

    #[test]
    fn late_ball_cannot_overtake_the_song_or_reverse_on_a_short_span() {
        for delay in [0.5, 7., 100., 160.] {
            for gap in [1., 16., 500.] {
                let head = 50_000. + delay;
                let mut last = 50_000.;
                for i in 0..=128 {
                    let now = head + gap * (i as f32 / 128.);
                    let draw = catch_up(now, 50_000., head, head + gap);
                    assert!(draw >= last && draw <= now);
                    last = draw;
                }
                assert_eq!(last, head + gap);
            }
        }
    }

    #[test]
    fn live_slider_waits_for_a_late_head_and_distinguishes_a_dropped_hold() {
        assert_eq!(live_follow(504., 505., 750., None), None);
        assert_eq!(live_follow(505., 505., 750., None), Some((0.5, 0.)));
        assert_eq!(live_follow(595., 505., 750., None), Some((0.875, 1.)));
        assert_eq!(live_follow(750., 505., 750., None), Some((1., 1.)));
        let (scale, opacity) = live_follow(850., 505., 750., None).unwrap();
        assert!((scale - 0.85).abs() < 0.0001);
        assert_eq!(opacity, 0.75);
        assert_eq!(live_follow(950., 505., 750., None), None);
        assert_eq!(live_follow(700., 505., 750., Some(750.)), Some((1.5, 0.5)));
        assert_eq!(live_follow(750., 505., 750., Some(750.)), None);
        assert_eq!(live_follow(510., 510., 505., None), None);
    }
}
