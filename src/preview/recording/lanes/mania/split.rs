//! lazer 与旧版 ScoreV2 的头尾分判。每列的按住区间只向前消费，
//! 断按单独影响连击，不计入六档判定。
//! [长按物件的头尾判定](https://github.com/ppy/osu/blob/master/osu.Game.Rulesets.Mania/Objects/Drawables/DrawableHoldNote.cs)、
//! [同列按键顺序](https://github.com/ppy/osu/blob/master/osu.Game.Rulesets.Mania/UI/OrderedHitPolicy.cs)。
use super::{Held, MISS, rank, score};
use crate::replay::Frame;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Trigger {
    Input,
    Automatic,
    // 下一音符命中后，OrderedHitPolicy 才结算同列尚未完成的音符。
    Displaced,
}

#[derive(Clone, Copy)]
pub(super) struct Mark {
    pub at: f32,
    pub grade: u8,
    pub trigger: Trigger,
}

impl Mark {
    fn miss(at: f32, trigger: Trigger) -> Self {
        Self {
            at,
            grade: MISS,
            trigger,
        }
    }

    /// 计分与 AS 按同一顺序消费。lazer 同一毫秒可以录到多帧，先按原始帧，
    /// 再按列。被后一个命中清掉的旧物件紧随这次按下，不能排在本帧之前。
    pub(super) fn order(self, frames: &[Frame], key: usize, down: bool) -> Option<u32> {
        if self.trigger == Trigger::Automatic {
            // NR 的自动尾判要等同帧按下后才能生效。
            return Some(if self.grade == MISS { 0 } else { u32::MAX });
        }
        let displaced = self.trigger == Trigger::Displaced;
        let i = score::edge(frames, self.at, key, down || displaced)?;
        let order = (i * crate::replay::MAX_COLUMNS + key) * 2 + 1 + usize::from(displaced);
        u32::try_from(order).ok()
    }
}

#[derive(Clone, Copy)]
pub(super) struct Judged {
    pub head: Mark,
    pub delta: Option<f64>,
    pub broken: Option<f32>,
    pub tail: Option<Mark>,
    released_at_expiry: bool,
}

const LENIENCE: f64 = 1.5;

impl Judged {
    /// 录制的松键时间取整到毫秒，但尾判先除以 1.5。例如 16.5 ms 的
    /// MAX 窗在长按尾变成 24.75 ms，记录为 25 ms 时有两种可能。
    pub(super) fn release_boundary(self, end: f32, hit: &[f64; 6]) -> Option<(Mark, usize)> {
        let t = self.tail?;
        if t.trigger != Trigger::Input && !self.released_at_expiry {
            return None;
        }
        let delta = (f64::from(t.at) - f64::from(end)).abs();
        let capped = self.head.grade == MISS || self.broken.is_some();
        let border = hit[..5]
            .iter()
            .position(|&w| (delta - w * LENIENCE).abs() < 0.5)?;
        // 断按或漏头时无论多接近 MAX 窗，尾判都不可能优于 50。
        (!capped || border == 4).then_some((t, border))
    }
}

#[derive(Clone, Copy)]
pub(super) struct End {
    pub at: f32,
    pub held: u32,
    pub failed: bool,
    pub no_release: bool,
}

pub(super) fn judge(
    note: Held,
    next: f32,
    hold: bool,
    presses: &mut &[Held],
    hit: &[f64; 6],
    stop: End,
    column: usize,
) -> Option<Judged> {
    let start = f64::from(note.from);
    let end = f64::from(note.to);
    while presses
        .first()
        .is_some_and(|p| f64::from(p.from) < start - hit[5])
    {
        *presses = &presses[1..];
    }
    let mut active = presses
        .first()
        .copied()
        .filter(|p| p.from < next && f64::from(p.from) <= start + hit[4]);
    let delta = active.map(|p| f64::from(p.from) - start);
    let head = if let (Some(p), Some(offset)) = (active, delta) {
        *presses = &presses[1..];
        Mark {
            at: p.from,
            grade: rank(offset, hit),
            trigger: Trigger::Input,
        }
    } else {
        let expiry = (start + hit[4]).floor() as f32 + 1.;
        if let Some(p) = presses
            .first()
            .filter(|p| p.from >= next && p.from < expiry)
        {
            Mark::miss(p.from, Trigger::Displaced)
        } else if expiry > stop.at {
            return None;
        } else {
            Mark::miss(expiry, Trigger::Automatic)
        }
    };
    let mut result = Judged {
        head,
        delta,
        broken: None,
        tail: None,
        released_at_expiry: false,
    };
    if !hold {
        return Some(result);
    }
    let expires = (end + LENIENCE * hit[4]).floor() as f32 + 1.;
    let tail = loop {
        let press = match active.take() {
            Some(p) => p,
            None => {
                let Some(&p) = presses.first() else {
                    break Mark::miss(expires, Trigger::Automatic);
                };
                // 头已经判定，重新按下只有在后一个音符不接收这次按键时
                // 才属于长按。不要让上一音符吞掉后一个音符的有效提前按键。
                if next.is_finite() && f64::from(p.from - next).abs() <= hit[4] && p.from < expires
                {
                    if note.to >= next {
                        return None;
                    }
                    break Mark::miss(p.from, Trigger::Displaced);
                }
                if p.from >= next || f64::from(p.from) > end + hit[4] {
                    break Mark::miss(expires, Trigger::Automatic);
                }
                // 若恰处于下一个音符的提前 Miss 窗，两者都可能响应，
                // 在没有判定明细的情况下不能假定按键归属。
                if f64::from(next - p.from) <= hit[5] {
                    return None;
                }
                *presses = &presses[1..];
                p
            }
        };
        // ManiaModNoRelease 在尾部到达且仍按住时自动给出最高允许档位。
        // 真正提前松手仍适用通常的尾窗，断按或漏头也仍会限制尾判。
        if stop.no_release && press.to >= note.to && note.to <= stop.at {
            break Mark {
                at: note.to.max(press.from),
                grade: if head.grade == MISS || result.broken.is_some() {
                    4
                } else {
                    0
                },
                trigger: Trigger::Automatic,
            };
        }
        let released =
            press.to < stop.at || (press.to == stop.at && stop.held & (1 << column) == 0);
        if press.to >= expires {
            // 例如 195.75 ms 的成功窗，196 ms 的真实松键和自动到期在
            // 录像内可落在同一毫秒。只有确认存在松键时才能标为临界。
            result.released_at_expiry = press.to == expires && released;
            break Mark::miss(expires, Trigger::Automatic);
        }
        // 最后一个按住区间可能只是用录像末尾封口。实际有松键帧时，
        // 即使没有多留一个完整尾窗，也能确认这次尾判。
        if !released {
            return stop.failed.then_some(result);
        }
        let offset = (f64::from(press.to) - end) / LENIENCE;
        if offset < -hit[5] {
            // 长按本体只判定一次。再次松开不能清空其他列刚打出的连击。
            result.broken.get_or_insert(press.to);
            continue;
        }
        let grade = rank(offset, hit);
        let capped = if head.grade == MISS || result.broken.is_some() {
            grade.max(4)
        } else {
            grade
        };
        break Mark {
            at: press.to,
            grade: capped,
            trigger: Trigger::Input,
        };
    };
    if tail.at > stop.at {
        return stop.failed.then_some(result);
    }
    result.tail = Some(tail);
    Some(result)
}
