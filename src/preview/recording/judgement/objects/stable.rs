//! 旧版标准模式转盘。按录制帧估算角速度和惯性，判定和奖励使用同一条
//! 半圈时间线。这里只消费原始输入，不能从结算分数倒推旋转圈数。
//! 对照 OsuLegacyScoreSimulator 及 danser-go 对 stable 录像的转盘处理。
use super::{Budget, Grade, MAX_EVENTS, Note, Replay, Result, ensure};
use std::f64::consts::{PI, TAU};

const STEP: f64 = 1000. / 60.;
const MAX_OMEGA: f64 = 0.05; // 每毫秒弧度，约 477 RPM。
// 2019-05-10 以前的录像每个档位相差半圈，首帧角度以零为基准。
// https://osu.ppy.sh/wiki/en/Gameplay/Judgement/osu%21#history
const NEW_SPINNERS: i32 = 20190510;

#[derive(Default)]
struct Wheel {
    angle: Option<f64>,
    target: f64,
    speed: f64,
    interval: f64,
    idle: bool,
    progress: f32,
}

impl Wheel {
    /// 本帧积累的转角由上一次采样的速度决定。松开后仍有短暂的惯性。
    fn update(
        &mut self,
        dt: f64,
        rate: f64,
        acceleration: f64,
        auto: bool,
        angle: f64,
        held: bool,
    ) -> bool {
        let real = dt / rate;
        let limit = acceleration * real;
        if auto {
            self.speed = 0.03;
        } else {
            self.speed = (self.speed + (self.target - self.speed).clamp(-limit, limit))
                .clamp(-MAX_OMEGA, MAX_OMEGA);
        }
        let old = self.progress as u32;
        self.progress += (f64::from((self.speed * dt) as f32).abs() / PI) as f32;
        self.interval += (dt - self.interval) * (1. - 0.999_f64.powf(dt));
        let last = self.angle.replace(angle).unwrap_or(angle);
        let mut diff = angle - last;
        if diff > PI {
            diff -= TAU;
        } else if diff < -PI {
            diff += TAU;
        }
        if diff == 0. {
            self.target = if self.idle { 0. } else { self.target / 3. };
            self.idle = true;
        } else {
            self.idle = false;
            // 通常按 60 Hz 估计目标速度。持续低帧率时才采用实测帧间隔。
            let interval = if self.interval / rate > STEP * 1.04 {
                real
            } else {
                STEP
            };
            self.target = if held && diff.abs() < PI && interval > 0. {
                diff / interval
            } else {
                0.
            };
        }
        self.progress as u32 > old
    }
}

fn bonus(half: u32, required: u32) -> u32 {
    let threshold = required + 3;
    if half > threshold && (half - threshold).is_multiple_of(2) {
        1100
    } else if half.is_multiple_of(2) {
        100
    } else {
        0
    }
}

fn before_update(half: u32, required: u32) -> Grade {
    match half.checked_sub(required) {
        None => Grade::Miss,
        Some(0) => Grade::Meh,
        Some(1) => Grade::Ok,
        Some(_) => Grade::Great,
    }
}

fn grade(half: u32, required: u32) -> Grade {
    if required == 0 || half > required {
        Grade::Great
    } else if half + 1 >= required {
        Grade::Ok
    } else if half >= required / 4 {
        Grade::Meh
    } else {
        Grade::Miss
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
    let rate = f64::from(replay.clock_rate);
    let required = (duration / 1000. * (5. + (od - 5.) * if od < 5. { 0.4 } else { 0.5 })) as u32;
    let accel = 0.00008 + (5000. - duration).max(0.) / 2_000_000.;
    let frames = replay.frames();
    // 旧版只在转盘开始之后、结束之前的录制帧上积分。边界外的位移
    // 不参与角速度计算，否则容易虚增一档奖励。
    let first = frames.partition_point(|f| f.ms <= note.start);
    let old = replay.version < NEW_SPINNERS;
    let mut wheel = Wheel {
        interval: STEP,
        angle: old.then_some(0.),
        ..Default::default()
    };
    let mut prev = if first > 0 {
        frames[first - 1].ms
    } else {
        note.start
    };
    let mut half = 0;
    for (i, f) in frames.iter().enumerate().skip(first) {
        if f.ms >= note.end {
            break;
        }
        budget.spend()?;
        // 同毫秒补写的按键帧可能沿用上一次的位置。此时没有新的运动采样，
        // 不能把重复位置当成停转，再把目标角速度衰减一次。原始换键记录仍保留。
        if !old && f.ms == prev && i > first && f.x == frames[i - 1].x && f.y == frames[i - 1].y {
            continue;
        }
        let dt = f64::from(f.ms - prev);
        prev = f.ms;
        let angle = f64::from(f.y - 192.).atan2(f64::from(f.x - 256.));
        if wheel.update(dt, rate, accel, auto, angle, f.buttons != 0) {
            half += 1;
            let value = bonus(half, required);
            if value != 0 {
                ensure!(points.len() < MAX_EVENTS, "转盘奖励记录过多");
                points.push((f.ms, value));
            }
        }
    }
    Ok(if old {
        before_update(half, required)
    } else {
        grade(half, required)
    })
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_spinners_need_an_extra_half_turn_and_do_not_grant_short_spinners() {
        assert_eq!(before_update(0, 0), Grade::Meh);
        assert_eq!(before_update(7, 8), Grade::Miss);
        assert_eq!(before_update(8, 8), Grade::Meh);
        assert_eq!(before_update(9, 8), Grade::Ok);
        assert_eq!(before_update(10, 8), Grade::Great);
        assert_eq!(grade(0, 0), Grade::Great);
        assert_eq!(grade(9, 8), Grade::Great);
    }

    #[test]
    fn angular_wrap_and_release_do_not_add_a_full_turn() {
        let mut wheel = Wheel {
            interval: STEP,
            ..Default::default()
        };
        for angle in [PI - 0.1, -PI + 0.1, -PI + 0.3] {
            assert!(!wheel.update(STEP, 1., 0.00008, false, angle, true));
        }
        assert!(wheel.progress > 0. && wheel.progress < 0.1);
        let before = wheel.progress;
        assert!(!wheel.update(STEP, 1., 0.00008, false, -PI + 0.4, false));
        assert!(wheel.progress > before);
        assert_eq!(wheel.target, 0.);
        for _ in 0..10 {
            wheel.update(STEP, 1., 0.00008, false, 0., false);
        }
        assert_eq!(wheel.speed, 0.);
    }

    #[test]
    fn half_turns_and_excess_spins_score_only_once() {
        assert_eq!(grade(0, 0), Grade::Great);
        assert_eq!(grade(1, 8), Grade::Miss);
        assert_eq!(grade(2, 8), Grade::Meh);
        assert_eq!(grade(7, 8), Grade::Ok);
        assert_eq!(grade(8, 8), Grade::Ok);
        assert_eq!(grade(9, 8), Grade::Great);
        assert_eq!(bonus(1, 5), 0);
        assert_eq!(bonus(2, 5), 100);
        assert_eq!(bonus(8, 5), 100);
        assert_eq!(bonus(10, 5), 1100);
        assert_eq!(bonus(11, 5), 0);
        assert_eq!(bonus(12, 5), 1100);
    }
}
