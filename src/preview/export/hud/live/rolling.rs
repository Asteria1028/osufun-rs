//! 直接从最近的阶跃变化求一阶平滑值，按时刻取样。跳到片段中间与从头播放结果一致。
//! 只影响实况大数字。记分卡和最终成绩始终走准确的快照。
use super::Frame;

fn time_constant(decimals: u8) -> f64 {
    // 每 1/60 秒保留一部分差值。换算为连续时间后，不依赖视频帧率或采样倍率。
    -(1000. / 60.) / (0.75 - f64::from(decimals) * 0.125).ln()
}

fn eased(
    ms: f32,
    tau: f64,
    initial: f64,
    changes: impl DoubleEndedIterator<Item = (f32, f64)>,
) -> f64 {
    let mut left = 1.;
    let mut shown = 0.;
    for (i, (at, target)) in changes.rev().enumerate() {
        let dt = (ms - at).max(0.) as f64;
        // 大量同时判定也只回看固定数目。极小的历史权重直接合并到当前值。
        if dt >= tau * 18. || i == 63 {
            return shown + left * target;
        }
        let rest = (-dt / tau).exp();
        shown += (left - rest) * target;
        left = rest;
    }
    shown + left * initial
}

impl Frame<'_, '_> {
    fn animate(&self, enabled: bool) -> bool {
        enabled && self.ms < self.scene.track.played_until
    }
    pub(super) fn score(&self) -> Option<u64> {
        let score = &self.scene.track.score;
        if !self.animate(self.scene.style.rolling_score) {
            return score.at(self.ms);
        }
        score.multiplier?;
        let series = score
            .through(self.ms)
            .iter()
            .map(|&(t, v)| (t, f64::from(v)));
        Some(eased(self.ms, time_constant(0), 0., series).round() as u64)
    }
    pub(super) fn accuracy(&self) -> f32 {
        if !self.animate(self.scene.style.rolling_accuracy) {
            return self.stats.accuracy;
        }
        let series = self.scene.track.judgements.accuracies(self.ms);
        eased(self.ms, time_constant(2), 1., series) as f32
    }
    pub(super) fn pp(&self) -> Option<f32> {
        let timeline = self.scene.pp?;
        let actual = timeline.at(self.ms)?;
        if !self.animate(self.scene.style.rolling_pp) {
            return Some(actual);
        }
        let series = timeline
            .through(self.ms)
            .iter()
            .map(|&(t, v, _)| (t, f64::from(v)));
        Some(eased(
            self.ms,
            time_constant(self.scene.style.look.pp_decimals),
            0.,
            series,
        ) as f32)
    }
}

#[test]
fn rolling_counts_handle_seeks_simultaneous_steps_and_reversals() {
    let values = [(100., 1.), (100., 4.), (175., 3.), (300., 10.)];
    let sample = |ms| {
        eased(
            ms,
            25.,
            0.,
            values[..values.partition_point(|v| v.0 <= ms)]
                .iter()
                .copied(),
        )
    };
    assert_eq!(sample(100.), 0.);
    let first = sample(120.);
    assert!((first - 4. * (1. - (-0.8f64).exp())).abs() < 1e-8);
    assert!((3.0..4.0).contains(&sample(186.)));
    assert_eq!(sample(999.), 10.);
    assert_eq!(sample(120.), first);
}
