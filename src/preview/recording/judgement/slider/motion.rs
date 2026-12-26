//! 录帧之间只重建运动轨迹，不额外分发按键或判定。所有状态仅在当前滑条内有效。

use super::{
    Budget, Frame, Input, MAX_FRAME_GAP, Point2, Result, Schedule, SliderEvent, SliderEventType,
    inside,
};

/// 非等间隔的三次 Hermite 插值。用前后帧的时间差求切线，避免直线插值
/// 切过弯道。原始端点不变，缺帧、同毫秒输入和 stable 仍用直线。
pub(super) struct Segment {
    from: Point2,
    to: Point2,
    bends: Option<(Point2, Point2)>,
}

impl Segment {
    pub(super) fn new(
        frames: &[Frame],
        index: usize,
        start: f32,
        from: Point2,
        smooth: bool,
    ) -> Self {
        let f = frames[index];
        let to = Point2(f.x, f.y);
        let mut segment = Self {
            from,
            to,
            bends: None,
        };
        if !smooth || index < 2 || index + 1 >= frames.len() || frames[index - 1].ms != start {
            return segment;
        }
        let a = frames[index - 2];
        let b = frames[index + 1];
        let span = f.ms - start;
        if [start - a.ms, span, b.ms - f.ms]
            .iter()
            .any(|&t| t <= 0. || t > MAX_FRAME_GAP + 1.)
        {
            return segment;
        }
        let left = span / (f.ms - a.ms);
        let right = span / (b.ms - start);
        let dx = to.0 - from.0;
        let dy = to.1 - from.1;
        segment.bends = Some((
            Point2((to.0 - a.x) * left - dx, (to.1 - a.y) * left - dy),
            Point2((b.x - from.0) * right - dx, (b.y - from.1) * right - dy),
        ));
        segment
    }

    pub(super) fn at(&self, t: f32) -> Point2 {
        let base = self.from.lerp(self.to, t);
        let Some((a, b)) = self.bends else {
            return base;
        };
        let u = 1. - t;
        Point2(
            base.0 + t * u * (u * a.0 - t * b.0),
            base.1 + t * u * (u * a.1 - t * b.1),
        )
    }
}

#[derive(Default)]
pub(super) struct Motion {
    sample: Option<(f32, Point2)>,
    previous: Option<Step>,
}

struct Step {
    ms: f32,
    distance: f32,
    speed: f32,
    rising: bool,
}

impl Motion {
    /// 两次时间取整会带来最多 1 ms 的相对误差。仅当插值距离先升后降，
    /// 且按球与光标的速度上界有可能越界时，才进一步核对真实录帧。
    pub(super) fn possible_exit(
        &mut self,
        ms: f32,
        cursor: Point2,
        recorded: bool,
        distance: Option<f32>,
        ball_speed: f32,
        outer: f32,
    ) -> Option<f32> {
        let previous = self.previous.take();
        let candidate = previous
            .as_ref()
            .filter(|p| {
                p.rising
                    && ms > p.ms
                    && distance.is_some_and(|d| d < p.distance)
                    && p.distance + p.speed >= outer
            })
            .map(|p| p.ms);
        if recorded {
            self.sample = Some((ms, cursor));
        } else if let (Some((t, a)), Some(d)) = (self.sample, distance)
            && ms > t
            && ms - t < MAX_FRAME_GAP
        {
            let v = ((cursor.0 - a.0).powi(2) + (cursor.1 - a.1).powi(2)).sqrt() / (ms - t);
            self.previous = Some(Step {
                ms,
                distance: d,
                speed: v + ball_speed,
                rising: previous.is_some_and(|p| d > p.distance),
            });
        }
        candidate
    }
}

impl Input<'_> {
    /// 插值峰值仅提供可能性。要求节点前后录帧都支持持续离开内圈，
    /// 离节点不到一帧、或紧接着回到内圈时保留原跟随。正常尾判单独使用录帧证据。
    pub(super) fn sustained_graze(
        &self,
        schedule: &Schedule<'_>,
        peak: f32,
        ticks: &mut Vec<SliderEvent>,
        budget: &mut Budget<'_>,
    ) -> Result<bool> {
        if self.overlaps || peak < self.note.start || peak > self.note.end + 1. {
            return Ok(false);
        }
        let frames = self.replay.frames();
        for e in schedule.events(ticks) {
            budget.spend()?;
            match e.kind {
                SliderEventType::Tick | SliderEventType::Repeat => {}
                SliderEventType::Tail if self.action.ms >= self.note.end => {}
                _ => continue,
            }
            let when = (e.time as f32).max(self.action.ms);
            if when <= peak {
                continue;
            }
            if when - peak <= MAX_FRAME_GAP {
                return Ok(false);
            }
            let pos = frames
                .partition_point(|f| f.ms < e.time.round_ties_even() as f32)
                .max(self.action.frame);
            let Some(after) = frames.get(pos + 1) else {
                return Ok(false);
            };
            let from = frames.partition_point(|f| f.ms <= peak);
            if from >= pos || after.ms > self.rules.end {
                return Ok(false);
            }
            for i in from..=pos + 1 {
                budget.spend()?;
                let f = frames[i];
                if i == 0
                    || f.ms - frames[i - 1].ms > MAX_FRAME_GAP + 1.
                    || f.buttons == 0
                    || inside(self.at(schedule, f.ms.into()), f.x, f.y, self.rules.radius)
                {
                    return Ok(false);
                }
            }
            return Ok(true);
        }
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::tests::recorded;
    use super::*;
    #[test]
    fn interpolation_preserves_samples_and_falls_back_across_gaps() {
        let at_middle = |gap| {
            let r = recorded(&format!("0|0|0|0,17|17|20|1,17|34|20|1,{gap}|51|0|0,"));
            let segment = Segment::new(r.frames(), 2, 17., Point2(17., 20.), true);
            assert_eq!(segment.at(0.), Point2(17., 20.));
            assert_eq!(segment.at(1.), Point2(34., 20.));
            segment.at(0.5)
        };
        assert_eq!(at_middle(17), Point2(25.5, 22.5));
        assert_eq!(at_middle(50), Point2(25.5, 20.));
        assert_eq!(at_middle(0), Point2(25.5, 20.));
    }
}
