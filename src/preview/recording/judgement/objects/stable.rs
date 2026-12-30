//! 旧版标准模式的转盘。输入端估计本次手势，积分端只消费上一次手势。
//! 判定阈值按 [osu! wiki](https://osu.ppy.sh/wiki/en/Gameplay/Judgement/osu%21#spinners)
//! 的半圈单位及 2019 年版本分界计算，奖励按 [ScoreV1](https://osu.ppy.sh/wiki/en/Gameplay/Score/ScoreV1/osu%21#spinners) 记账。
use super::{Budget, Grade, MAX_EVENTS, Note, Replay, Result, ensure};
use std::f64::consts::{PI, TAU};

const FRAME_MS: f64 = 1000. / 60.;
const NEW_SPINNERS: i32 = 20190510;

/// 录帧时间以谱面毫秒计，采样频率和加速度以真实时间计。
/// 速度单位为弧度/毫秒，零位移会消耗一次短暂的惯性。
struct Gesture {
    radians: Option<f64>,
    last_motion: Option<f64>,
    cadence: f64,
    rate: f64,
}

impl Gesture {
    fn new(rate: f64, old: bool) -> Self {
        Self {
            radians: old.then_some(0.),
            last_motion: None,
            cadence: FRAME_MS,
            rate,
        }
    }

    fn sample(&mut self, angle: f64, held: bool, elapsed: f64) -> f64 {
        let elapsed_weight = 1. - 0.999_f64.powf(elapsed);
        self.cadence += elapsed_weight * (elapsed - self.cadence);
        let Some(origin) = self.radians.replace(angle) else {
            return 0.;
        };
        let arc = angle - origin;
        // 跨过 -π/π 的短弧才是移动方向。相差恰好半圈时方向不可判定。
        let arc = arc - TAU * (arc / TAU).round();
        if arc == 0. {
            return self.last_motion.take().unwrap_or_default() / 3.;
        }

        // 正常帧率下固定采样间隔，避免毫秒取整和同帧按键导致速度突变。
        let period = if self.cadence / self.rate <= FRAME_MS * 1.04 {
            FRAME_MS
        } else {
            elapsed / self.rate
        };
        let velocity = if held && arc.abs() < PI && period > 0. {
            arc / period
        } else {
            0.
        };
        self.last_motion = Some(velocity);
        velocity
    }
}

#[derive(Default)]
struct Rotor {
    velocity: f64,
    progress: f32,
    crossings: u32,
}

impl Rotor {
    /// 按上一输入求本区间可达到的速度，再累加绝对路程。兼容旧录像的
    /// 单精度角度与圈数。缺帧跨过多个半圈时，单次录帧只触发一次判定。
    fn integrate(&mut self, elapsed: f64, demand: f64, change: f64) -> bool {
        self.velocity = demand
            .clamp(-0.05, 0.05)
            .clamp(self.velocity - change, self.velocity + change);
        let distance = (elapsed * self.velocity.abs()) as f32;
        let before = self.progress as u32;
        self.progress += (f64::from(distance) / PI) as f32;
        if self.progress as u32 == before {
            return false;
        }
        self.crossings += 1;
        true
    }
}

fn grade(half: u32, required: u32, old: bool) -> Grade {
    let [meh, ok, great] = if old {
        [required, required + 1, required + 2]
    } else if required == 0 {
        [0; 3]
    } else {
        [required / 4, required - 1, required + 1]
    };
    if half < meh {
        Grade::Miss
    } else if half < ok {
        Grade::Meh
    } else if half < great {
        Grade::Ok
    } else {
        Grade::Great
    }
}

fn bonus(half: u32, required: u32) -> u32 {
    let extra = half.saturating_sub(required + 3);
    match (extra, half % 2) {
        (n, _) if n >= 2 && n.is_multiple_of(2) => 1100,
        (_, 0) => 100,
        _ => 0,
    }
}

pub(super) fn evaluate(
    note: &Note,
    od: f32,
    auto: bool,
    replay: &Replay,
    budget: &mut Budget<'_>,
    points: &mut Vec<(f32, u32)>,
) -> Result<Grade> {
    let duration = f64::from(note.end - note.start).max(0.);
    let od = f64::from(od);
    let half_per_second = 5. + (od - 5.) * if od < 5. { 0.4 } else { 0.5 };
    let required = (duration / 1000. * half_per_second) as u32;
    let rate = f64::from(replay.clock_rate);
    let acceleration = 0.00008 + (5000. - duration).max(0.) / 2_000_000.;
    let old = replay.version < NEW_SPINNERS;
    let mut input = Gesture::new(rate, old);
    let mut rotor = Rotor::default();
    let mut demand = 0.;
    let frames = replay.frames();
    let first = frames.partition_point(|f| f.ms <= note.start);
    let mut previous = first.checked_sub(1).map_or(note.start, |i| frames[i].ms);
    let mut position = None;
    for frame in frames[first..].iter().take_while(|f| f.ms < note.end) {
        budget.spend()?;
        let elapsed = f64::from(frame.ms - previous);
        previous = frame.ms;
        let xy = (frame.x, frame.y);
        // 同时刻同位置补录的按键没有产生新的位移，不能提前消耗惯性。
        if position.replace(xy) == Some(xy) && elapsed == 0. && !old {
            continue;
        }
        let (requested, change) = if auto {
            (0.03, f64::INFINITY)
        } else {
            let angle = f64::from(frame.y - 192.).atan2(f64::from(frame.x - 256.));
            let next = input.sample(angle, frame.buttons != 0, elapsed);
            (
                std::mem::replace(&mut demand, next),
                acceleration * (elapsed / rate),
            )
        };
        if !rotor.integrate(elapsed, requested, change) {
            continue;
        }
        let value = bonus(rotor.crossings, required);
        if value > 0 {
            ensure!(points.len() < MAX_EVENTS, "转盘奖励记录过多");
            points.push((frame.ms, value));
        }
    }
    Ok(grade(rotor.crossings, required, old))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_spinners_need_an_extra_half_turn_and_do_not_grant_short_spinners() {
        assert_eq!(grade(0, 0, true), Grade::Meh);
        for (count, expected) in [Grade::Miss, Grade::Meh, Grade::Ok, Grade::Great]
            .into_iter()
            .enumerate()
        {
            assert_eq!(grade(count as u32 + 7, 8, true), expected);
        }
        assert_eq!(grade(0, 0, false), Grade::Great);
        assert_eq!(grade(9, 8, false), Grade::Great);
    }

    #[test]
    fn angular_wrap_and_release_do_not_add_a_full_turn() {
        let mut input = Gesture::new(1., false);
        let mut rotor = Rotor::default();
        let mut demand = 0.;
        for angle in [PI - 0.1, -PI + 0.1, -PI + 0.3] {
            assert!(!rotor.integrate(FRAME_MS, demand, FRAME_MS * 0.00008));
            demand = input.sample(angle, true, FRAME_MS);
        }
        assert!(rotor.progress > 0. && rotor.progress < 0.1);
        let before = rotor.progress;
        assert!(!rotor.integrate(FRAME_MS, demand, FRAME_MS * 0.00008));
        assert!(rotor.progress > before);
        assert_eq!(input.sample(-PI + 0.4, false, FRAME_MS), 0.);
        for _ in 0..10 {
            rotor.integrate(FRAME_MS, 0., FRAME_MS * 0.00008);
        }
        assert_eq!(rotor.velocity, 0.);
    }

    #[test]
    fn an_idle_sample_only_carries_motion_once() {
        let mut input = Gesture::new(1., false);
        assert_eq!(input.sample(0., true, FRAME_MS), 0.);
        let turning = input.sample(0.2, true, FRAME_MS);
        assert_eq!(input.sample(0.2, true, FRAME_MS), turning / 3.);
        assert_eq!(input.sample(0.2, true, FRAME_MS), 0.);
        let mut rotor = Rotor::default();
        assert!(rotor.integrate(500., -1., 1.));
        assert_eq!(rotor.velocity, -0.05);
        assert_eq!(rotor.crossings, 1);
    }

    #[test]
    fn half_turns_and_excess_spins_score_only_once() {
        for (count, expected) in [
            (1, Grade::Miss),
            (2, Grade::Meh),
            (7, Grade::Ok),
            (8, Grade::Ok),
            (9, Grade::Great),
        ] {
            assert_eq!(grade(count, 8, false), expected);
        }
        for (count, expected) in [(1, 0), (2, 100), (8, 100), (10, 1100), (11, 0), (12, 1100)] {
            assert_eq!(bonus(count, 5), expected);
        }
    }
}
