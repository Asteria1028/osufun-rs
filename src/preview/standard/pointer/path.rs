//! 上一个实际落点是长拖尾的间距原点。拐弯时沿两点之间的直线量距离，不能把转弯前
//! 没走完的路程加到新方向上。每 32 个输入帧记一次原点，便于向前或向后随机定位。
use super::*;
use crate::replay::Frame;
use std::collections::VecDeque;

const GROUP: usize = 32;
const MAX_SEGMENTS: usize = 4096;

#[derive(Default)]
pub(crate) struct TrailPath {
    source: Option<(usize, usize, u32)>,
    prefix: Vec<P>,
    recent: VecDeque<Run>,
}

/// 极端光标跳跃也只写一个区间，绘制时才按剩余预算展开成若干个点。
struct Run {
    origin: P,
    stride: P,
    count: u32,
    ms: f32,
}

fn advance(anchor: &mut P, a: &Frame, b: &Frame, step: f32, mut emit: impl FnMut(Run)) {
    let gap = (b.ms - a.ms).max(0.);
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let span = (b.x - anchor.0).powi(2) + (b.y - anchor.1).powi(2);
    if span <= step * step {
        return;
    }
    // 一般输入在 1~17 ms 内。只对明显缺帧的长区间降低细分数。
    let n = (gap as u32).clamp(1, 128);
    for part in 1..=n {
        let t = part as f32 / n as f32;
        let x = a.x + dx * t - anchor.0;
        let y = a.y + dy * t - anchor.1;
        let d2 = x * x + y * y;
        if d2 <= step * step {
            continue;
        }
        let d = d2.sqrt();
        let count = ((d / step).ceil() as u32).saturating_sub(1);
        if count == 0 {
            continue;
        }
        let stride = P(x * (step / d), y * (step / d));
        emit(Run {
            origin: *anchor,
            stride,
            count,
            ms: a.ms + gap * t,
        });
        let fraction = (step * count as f32 / d).min(1.);
        *anchor = P(anchor.0 + x * fraction, anchor.1 + y * fraction);
    }
}

impl TrailPath {
    fn anchor(&mut self, frames: &[Frame], block: usize, step: f32) -> P {
        let key = (frames.as_ptr() as usize, frames.len(), step.to_bits());
        if self.source != Some(key) {
            self.source = Some(key);
            self.prefix.clear();
            self.prefix.push(P(frames[0].x, frames[0].y));
        }
        while self.prefix.len() <= block {
            let start = (self.prefix.len() - 1) * GROUP;
            let mut p = *self.prefix.last().unwrap();
            for pair in frames[start..=start + GROUP].windows(2) {
                advance(&mut p, &pair[0], &pair[1], step, |_| {});
            }
            self.prefix.push(p);
        }
        self.prefix[block]
    }

    pub(super) fn points(
        &mut self,
        replay: &Replay,
        sample: Sample,
        step: f32,
        limit: u16,
        mut draw: impl FnMut(P, f32) -> bool,
    ) {
        let now = replay.real_time(f64::from(sample.ms));
        let lifetime = 150. * (1. + f64::from(limit) / 2048.);
        let begin = replay.map_time(now - lifetime) as f32;
        let frames = replay.frames();
        let end = replay.frame_number(sample.ms);
        if end == 0 || limit == 0 {
            return;
        }
        let block = replay
            .frame_number(begin)
            .saturating_sub(1)
            .min(end - 1)
            .max(end.saturating_sub(MAX_SEGMENTS))
            / GROUP;
        let mut p = self.anchor(frames, block, step);
        self.recent.clear();
        let mut retained = 0u64;
        let mut add = |points: Run| {
            if points.ms <= begin {
                return;
            }
            // 一段可能包含很多点。若只靠更新的几段已能填满绘制预算，
            // 即刻淘汰旧段，拖尾占用与用户选定的点数上限成正比。
            retained += u64::from(points.count);
            self.recent.push_back(points);
            while let Some(first) = self.recent.front()
                && retained - u64::from(first.count) >= u64::from(limit)
            {
                retained -= u64::from(first.count);
                self.recent.pop_front();
            }
        };
        for pair in frames[block * GROUP..end].windows(2) {
            advance(&mut p, &pair[0], &pair[1], step, &mut add);
        }
        // 当前输入间隔仍然按整段轨迹的整数时刻插值。不能把光标最后的不足 1ms
        // 提前算成下一次位置变化，否则同一输出帧内不同曝光采样会重复出现一个点。
        if let Some(b) = frames.get(end) {
            let a = &frames[end - 1];
            let ms = sample.ms.floor();
            if ms > a.ms {
                let t = (ms - a.ms) / (b.ms - a.ms);
                let b = Frame {
                    ms,
                    x: a.x + (b.x - a.x) * t,
                    y: a.y + (b.y - a.y) * t,
                    ..*a
                };
                advance(&mut p, a, &b, step, add);
            }
        }
        let mut left = u32::from(limit);
        // 加色混合与顺序无关。先画新的点，在异常密度下优先保留光标附近的轨迹。
        for run in self.recent.iter().rev() {
            let remaining = lifetime - (now - replay.real_time(f64::from(run.ms)));
            if remaining <= 0. {
                break;
            }
            let fade = (remaining / 300.).min(1.) as f32;
            let count = left.min(run.count);
            for n in (run.count - count + 1..=run.count).rev() {
                let pos = P(
                    run.origin.0 + run.stride.0 * n as f32,
                    run.origin.1 + run.stride.1 * n as f32,
                );
                if !draw(pos, fade) {
                    return;
                }
            }
            left -= count;
            if left == 0 {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::replay::test_frames_osr;

    #[test]
    fn a_tight_turn_stays_inside_the_previous_dot_until_the_radius_is_crossed() {
        let p = Frame {
            ms: 0.,
            x: 0.,
            y: 0.,
            buttons: 0,
            raw_actions: 0,
        };
        let q = Frame { ms: 6., x: 6., ..p };
        let r = Frame {
            ms: 12.,
            y: 6.,
            ..q
        };
        let mut anchor = P(0., 0.);
        advance(&mut anchor, &p, &q, 10., |_| panic!("too early"));
        advance(&mut anchor, &q, &r, 10., |_| panic!("too early"));
        assert_eq!(anchor, P(0., 0.));
        let end = Frame {
            ms: 18.,
            y: 12.,
            ..r
        };
        advance(&mut anchor, &r, &end, 10., |_| {});
        assert!((anchor.0.hypot(anchor.1) - 10.).abs() < 0.0001);
    }

    #[test]
    fn point_limit_keeps_exactly_the_newest_dots_even_after_scrubbing() {
        let raw = (0..200)
            .map(|i| format!("2|{}|90|0,", (i * 27) % 500))
            .collect::<String>();
        let data =
            Replay::parse(&test_frames_osr("0123456789abcdef0123456789abcdef", &raw)).unwrap();
        let mut cache = TrailPath::default();
        for ms in [360., 90., 222., 360.] {
            let mut large = Vec::new();
            cache.points(&data, data.sample(ms), 1., 2048, |p, _| {
                large.push(p);
                true
            });
            for cap in [50, 3, 1] {
                let mut small = Vec::new();
                cache.points(&data, data.sample(ms), 1., cap, |p, _| {
                    small.push(p);
                    true
                });
                assert_eq!(small, &large[..usize::from(cap)]);
                assert!(cache.recent.len() <= usize::from(cap));
            }
        }
    }

    #[test]
    fn trail_anchor_is_seekable_and_does_not_emit_while_stationary() {
        let mut data = String::new();
        for i in 0..=100 {
            data.push_str(&format!("10|{}|90|0,", i * 2));
        }
        data.push_str("500|200|90|0,");
        let replay =
            Replay::parse(&test_frames_osr("0123456789abcdef0123456789abcdef", &data)).unwrap();
        let mut path = TrailPath::default();
        let mut sample = |ms, limit| {
            let mut emitted = Vec::new();
            path.points(&replay, replay.sample(ms), 8., limit, |p, a| {
                emitted.push((p, a));
                true
            });
            emitted
        };
        let original = sample(985., 2048);
        assert_eq!(original[0].0, P(192., 90.));
        assert!((original[0].1 - 0.9533333).abs() < 0.0001);
        assert_eq!(sample(985., 3).len(), 3);
        assert!(sample(1400., 2048).is_empty());
        let _ = sample(200., 2048);
        assert_eq!(original, sample(985., 2048));
        assert!(path.prefix.len() <= 4);
    }
}
