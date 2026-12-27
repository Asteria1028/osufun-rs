//! 从已排序的原始按键一次构建整局操作频率。空白区不插值，长谱也只保留 64 个定位点。
use super::{Lane, Replay, mask};
use anyhow::Result;

const MAX_BINS: usize = 64;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Rate {
    pub ms: f32,
    pub count: u32,
}

#[derive(Debug, PartialEq)]
pub(crate) struct Activity {
    pub peak: Rate,
    pub bins: Box<[Rate]>,
    duration: f32,
}

impl Activity {
    fn new(duration: f32) -> Self {
        let duration = duration.max(1.);
        let n = ((duration / 300.).ceil() as usize).clamp(8, MAX_BINS);
        Self {
            peak: Rate::default(),
            bins: vec![Rate::default(); n].into_boxed_slice(),
            duration,
        }
    }

    fn index(&self, at: f32) -> usize {
        ((at / self.duration * self.bins.len() as f32) as usize).min(self.bins.len() - 1)
    }

    fn observe(&mut self, ms: f32, count: u32) {
        let i = self.index(ms);
        // 相同峰值保留第一次达到它的时刻，重复点击不会跳到另一处。
        let point = Rate { ms, count };
        if count > self.bins[i].count {
            self.bins[i] = point;
        }
        if count > self.peak.count {
            self.peak = point;
        }
    }

    pub fn point_at(&self, fraction: f32) -> Rate {
        let ms = fraction.clamp(0., 1.) * self.duration;
        let bin = self.bins[self.index(ms)];
        if bin.count == 0 {
            Rate { ms, count: 0 }
        } else {
            bin
        }
    }
}

/// 录像已按时间排序，1 秒窗口只须保留左边界的帧下标和按键状态。
/// 同一毫秒出现再多次切换，也不需要复制一份变长队列。
pub(super) struct RateTracker {
    first: usize,
    previous: u32,
    presses: u32,
    activity: Activity,
}

impl RateTracker {
    pub(super) fn new(replay: &Replay) -> Self {
        Self {
            first: 0,
            previous: 0,
            presses: 0,
            activity: Activity::new(replay.last_ms),
        }
    }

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
        if at >= 0. {
            self.activity.observe(at, self.presses);
        }
        Ok(())
    }

    pub(super) fn finish(mut self, replay: &Replay, lanes: &[Lane]) -> Activity {
        // 负时间的输入仍会影响 0 秒读数，但播放器不能跳到负数。只补查开始时的 1 秒窗口。
        if replay.first_ms < 0. {
            let from = replay.advance(0., -1000.);
            let count: usize = lanes.iter().map(|l| l.at(0., from).2).sum();
            let zero = Rate {
                ms: 0.,
                count: count as u32,
            };
            if zero.count >= self.activity.bins[0].count {
                self.activity.bins[0] = zero;
            }
            if zero.count >= self.activity.peak.count {
                self.activity.peak = zero;
            }
        }
        self.activity
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_bars_seek_freely_and_full_bars_keep_their_earliest_peak() {
        let mut a = Activity::new(64_000.);
        for (ms, count) in [(0., 2), (1320., 4), (1530., 7), (1540., 7), (63999., 6)] {
            a.observe(ms, count);
        }
        assert_eq!(
            a.peak,
            Rate {
                ms: 1530.,
                count: 7
            }
        );
        assert_eq!(a.point_at(-1.).ms, 0.);
        assert_eq!(a.point_at(1.125 / 64.).ms, 1530.);
        assert_eq!(
            a.point_at(0.5),
            Rate {
                ms: 32_000.,
                count: 0
            }
        );
        assert_eq!(a.point_at(1.).ms, 63_999.);
        a.observe(64_000., 8);
        assert_eq!(a.point_at(1.1).ms, 64_000.);
        let long = Activity::new(86_400_000.);
        assert!(std::mem::size_of_val(&*long.bins) <= 512);
    }
}
