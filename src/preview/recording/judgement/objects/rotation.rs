//! 转盘只读原始光标和动作帧。按每圈的基线累计，已结算的圈数不会因为反转而减少。
//! 录制间隔可能跨过按键边沿、圆心或转盘边界，保留这些区间的歧义供后续录帧核对。

use super::{Budget, Frame, Note, Point2, Replay, Result, slider::MAX_FRAME_GAP};

fn angle(x: f32, y: f32) -> f32 {
    -(x - 256.).atan2(y - 192.).to_degrees()
}

fn signed_angle(mut delta: f32) -> f32 {
    // 与 SpinnerRotationTracker 相同，正好转过半圈时保留原方向。
    if delta > 180. {
        delta -= 360.;
    } else if delta < -180. {
        delta += 360.;
    }
    delta
}

#[derive(Default)]
struct Sweep {
    total: f32,
    baseline: f32,
    furthest: f32,
    turns: u32,
    // 最后一圈暂缓到下一圈再发出。这样即使判定帧晚于普通轨迹帧也只响一次。
    pending: Option<(f32, f32)>,
    // 只保留尚未发出的那一圈前一帧的角度区间，后续录帧可以佐证松键到重按间的位移。
    earlier: Option<Crossing>,
}

struct Crossing {
    ms: f32,
    from: f32,
    to: f32,
}

impl Sweep {
    fn offset(&self) -> f32 {
        self.total - self.baseline
    }

    fn settle(&mut self, ms: f32, mut earlier: Option<Crossing>, on_spin: &mut impl FnMut(f32)) {
        self.furthest = self.furthest.max(self.offset().abs());
        while self.furthest >= 360. {
            self.turns += 1;
            let direction = self.offset().signum();
            if let Some((t, _)) = self.pending.replace((ms, direction)) {
                on_spin(t);
            }
            self.earlier = earlier.take();
            self.baseline += direction * 360.;
            self.furthest = self.offset().abs();
        }
    }

    /// 按下前可能带入一截松键移动，松开前也可能少记一截按住时的角度。
    /// 先保留按键边界最后一毫秒的位移，再尝试完整位移。只有修正后恰在
    /// 同键额外录帧跨圈才采纳，不能把每次按下都视作漏记了一个采样周期。
    fn reconcile(
        &mut self,
        entry: (f32, [f32; 2]),
        released: [f32; 2],
        before: f32,
        ms: f32,
        delta: f32,
    ) -> bool {
        let (pressed_at, [onset, adjusted]) = entry;
        let [release, adjusted_release] = released;
        let after = self.offset();
        for correction in [
            adjusted,
            adjusted - adjusted_release,
            -adjusted_release,
            onset,
            onset - release,
            -release,
        ] {
            let a = before - correction;
            let b = after - correction;
            // 已经记下的那一圈只是过早结算，此时修正时刻而不重复计分。
            let previous = self
                .pending
                .is_some_and(|(at, dir)| at >= pressed_at && dir * delta > 0.)
                && a * b <= 0.
                && a != 0.
                && before * after > 0.
                && b.signum() == after.signum();
            let current = a.abs() < 360. && b.abs() >= 360. && after.abs() < 360.;
            if previous || current {
                self.total -= correction;
                self.furthest = self.offset().abs();
                if previous {
                    self.pending = Some((ms, delta.signum()));
                    self.earlier = None;
                } else if let Some(edge) = self.earlier.take()
                    && let Some((at, direction)) = &mut self.pending
                    && edge.ms >= pressed_at
                    && *direction * delta > 0.
                    && (edge.from - correction).abs() < 360.
                    && (edge.to - correction) * *direction >= 360.
                {
                    // 同一段连续按住期间，若已证实的角度修正使上一圈在相邻的
                    // 候选帧就跨线，只前移尚未发布的奖励，不额外补圈。
                    *at = edge.ms;
                }
                return true;
            }
        }
        false
    }

    /// 有效区间右端是开区间。用结束前最后一个完整毫秒的位置估算进度，
    /// 结束帧本身不能贡献角度。仅当额外录帧也在结束边界且已提前跨圈才发奖励。
    fn finish_gap(
        &mut self,
        note: &Note,
        replay: &Replay,
        a: Frame,
        b: Frame,
        on_spin: &mut impl FnMut(f32),
    ) {
        let gap = b.ms - a.ms;
        if !replay.is_lazer
            || self.turns == 0
            || a.ms < note.start
            || a.buttons == 0
            || !a.same_actions(&b)
            || gap > MAX_FRAME_GAP + 1.
            || gap <= 1.
            || note.end - a.ms <= 1.
        {
            return;
        }
        let ms = note.end - 1.;
        let p = Point2(a.x, a.y).lerp(Point2(b.x, b.y), (ms - a.ms) / gap);
        let step = signed_angle(angle(p.0, p.1) - angle(a.x, a.y)) * replay.rate_at(note.end);
        let motion = self.offset() + step;
        if motion.abs() >= 360. && b.ms == note.end && b.forced_after(&a, replay.rate_at(note.end))
        {
            self.total += step;
            self.settle(ms, None, on_spin);
        } else {
            self.furthest = self.furthest.max(motion.abs().min(360_f32.next_down()));
        }
    }
}

/// 按下后第一段轨迹穿过圆心附近时，最短角可能反向。只有圆心距连线
/// 不到约一毫秒的移动距离，且两侧的动作和旋转方向连续时才选择长弧。
fn crosses_centre(a: Frame, b: Frame, next: Frame, delta: f32, rate: f32) -> bool {
    if next.buttons != b.buttons
        || next.ms <= b.ms
        || next.ms - b.ms > MAX_FRAME_GAP + 1.
        || signed_angle(angle(next.x, next.y) - angle(b.x, b.y)) * delta >= 0.
    {
        return false;
    }
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let chord_sq = dx * dx + dy * dy;
    let area = ((a.x - 256.) * dy - (a.y - 192.) * dx).abs();
    chord_sq > 0. && area * (b.ms - a.ms) <= chord_sq * rate
}

pub(super) fn progress(
    note: &Note,
    replay: &Replay,
    budget: &mut Budget<'_>,
    mut on_spin: impl FnMut(f32),
) -> Result<f32> {
    let frames = replay.frames();
    let begin = frames.partition_point(|f| f.ms < note.start);
    let mut sweep = Sweep::default();
    let (mut entry, mut wrapped) = (None, None);
    let mut release_motion = [0.; 2];
    let mut previous_step = 0.;
    let mut saw_regular_frame = false;
    let mut prev = begin
        .checked_sub(1)
        .map(|i| angle(frames[i].x, frames[i].y));
    for (index, &frame) in frames.iter().enumerate().skip(begin) {
        budget.spend()?;
        let prior = frames[index.saturating_sub(1)];
        if frame.ms >= note.end {
            sweep.finish_gap(note, replay, prior, frame, &mut on_spin);
            break;
        }
        let now = angle(frame.x, frame.y);
        let delta = signed_angle(now - prev.unwrap_or(now));
        prev = Some(now);
        let clock_rate = replay.rate_at(frame.ms);
        let gap = frame.ms - prior.ms;
        // 60 Hz 按实际时间限频，DT 的正常间隔换算成谱面时间已达 25 ms。
        // 仅放宽首尾运动估计的间隔，不扩大穿过圆心等方向歧义的窗口。
        let period = Frame::sample_interval(clock_rate);
        let sampled = replay.is_lazer && gap > 0. && gap <= MAX_FRAME_GAP + 1.;
        let edge_sample = replay.is_lazer && gap > 1. && gap <= MAX_FRAME_GAP.max(period) + 1.;
        saw_regular_frame |= edge_sample && gap + 1. >= period;
        // 变速跨档时，一段录帧之间可能经历多次场地更新。按实际经过的时间
        // 平均这段运动的倍率，不能直接用末尾倍率放大全段角位移。
        let rate = if edge_sample && replay.is_variable() && replay.rate_at(prior.ms) != clock_rate
        {
            let elapsed = replay.real_time(frame.ms.into()) - replay.real_time(prior.ms.into());
            (f64::from(gap) / elapsed) as f32
        } else {
            clock_rate
        };
        // 录帧最多精确到 1 ms。逐毫秒输入本身已经给出按下前的位置，没有
        // 额外的整段位移可扣。稀疏采样的首尾则保留两种候选，不改变普通轨迹。
        let edge = |fraction: f32| {
            let step = delta * rate;
            [step * fraction, step * (fraction - 1. / gap).max(0.)]
        };
        if frame.buttons == 0 {
            if prior.buttons != 0 {
                release_motion = if edge_sample { edge(1.) } else { [0.; 2] };
            }
            entry = None;
            wrapped = None;
            previous_step = 0.;
            continue;
        }
        let before = sweep.offset();
        // 转盘开始前已经按住时，仅起点之前的那部分运动有歧义。换指但持续
        // 按住时保留已有的候选角度，后面一圈的判定帧仍可以验证它。
        if prior.buttons == 0 || index == begin {
            let fraction = if prior.buttons == 0 {
                1.
            } else if gap > 0. && frame.ms >= note.start {
                ((note.start - prior.ms) / gap).clamp(0., 1.)
            } else {
                0.
            };
            entry = (edge_sample && fraction > 0.).then(|| (frame.ms, edge(fraction)));
            wrapped = None;
            previous_step = 0.;
        }
        let reversing = sampled
            && prior.buttons == frame.buttons
            && delta.abs() > 90.
            && delta.abs() < 180.
            && before * delta < 0.;
        if reversing {
            let extra = -delta.signum() * 360. * rate;
            if sweep.turns == 0
                && entry.is_some_and(|(at, d)| at == prior.ms && d[0] * delta < 0.)
                && frames
                    .get(index + 1)
                    .is_some_and(|&n| crosses_centre(prior, frame, n, delta, rate))
            {
                sweep.total += extra;
                wrapped = None;
            } else {
                wrapped = Some(extra);
            }
        }
        sweep.total += delta * rate;
        let forced = replay.is_lazer && frame.forced_after(&prior, clock_rate);
        if forced {
            if let Some(extra) = wrapped.take() {
                // 翻转本帧即可跨圈，或者先前的歧义在本帧及紧邻的采样步被证实。
                let immediate = reversing && extra * previous_step > 0.;
                let delayed = extra * delta > 0.
                    && ((before + extra).abs() < 360.
                        || (before - previous_step + extra).abs() < 360.);
                if (immediate || delayed)
                    && (sweep.offset() + extra).abs() >= 360.
                    && sweep.offset().abs() < 360.
                {
                    sweep.total += extra;
                }
            } else if saw_regular_frame
                && let Some(start) = entry
                && sweep.reconcile(start, release_motion, before, frame.ms, delta)
            {
                entry = None;
                release_motion = [0.; 2];
            }
        }
        // 例如 0.75× 下的正常间隔为 12.5 ms，取整后 12 ms 的间隔
        // 无法单独证明是一帧额外判定。仅在下一圈有独立的录帧证据时复核它。
        let mut earlier = None;
        if sweep.offset().abs() >= 360. {
            wrapped = None;
            if entry.is_some()
                && !forced
                && !replay.sparse_judgements
                && index >= 2
                && prior.same_actions(&frame)
                && previous_step * delta > 0.
                && sweep.offset() * delta > 0.
                && gap <= period + 1.
            {
                let prior_gap = prior.ms - frames[index - 2].ms;
                let nominal = Frame::sample_interval(replay.rate_at(prior.ms));
                if prior_gap < nominal
                    && prior_gap + 1. >= nominal
                    && prior.same_actions(&frames[index - 2])
                {
                    earlier = Some(Crossing {
                        ms: prior.ms,
                        from: before - previous_step,
                        to: before,
                    });
                }
            }
        }
        previous_step = if forced || prior.buttons != frame.buttons {
            0.
        } else {
            delta * rate
        };
        sweep.settle(frame.ms, earlier, &mut on_spin);
    }
    if let Some((ms, _)) = sweep.pending {
        on_spin(ms);
    }
    let turns = sweep.turns as f32;
    Ok((turns + sweep.furthest / 360.).min((turns + 1.).next_down()))
}
