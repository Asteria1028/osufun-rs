//! 只在展开变速录像的复盘时算一次极值。保存定位结果，不另建逐帧的倍率与 BPM 数组。
use super::{Metric, Replay};
use crate::preview::recording::{bpm_at, judgement::scoring_end};
use anyhow::{Result, ensure};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mark {
    pub ms: f32,
    pub value: f32,
}

#[derive(Default)]
pub(super) struct Tempo {
    start: f32,
    end: f32,
    rate: Option<[Mark; 2]>,
    bpm: Option<[Mark; 2]>,
    pub estimated: bool,
}

fn include(range: &mut Option<[Mark; 2]>, mark: Mark) {
    let [lo, hi] = range.get_or_insert([mark; 2]);
    if mark.value < lo.value || mark.value == lo.value && mark.ms < lo.ms {
        *lo = mark;
    }
    if mark.value > hi.value || mark.value == hi.value && mark.ms < hi.ms {
        *hi = mark;
    }
}

impl Tempo {
    pub fn build(
        replay: &Replay,
        tempos: &[(f32, f32)],
        first: f32,
        last: f32,
        cancel: &AtomicBool,
    ) -> Result<Self> {
        if !replay.is_variable() {
            return Ok(Self::default());
        }
        let start = first.max(replay.first_ms).max(0.);
        let end = last.min(scoring_end(replay));
        let mut out = Self {
            start,
            end,
            estimated: replay.mods.iter().any(|m| m["acronym"] == "AS"),
            ..Self::default()
        };
        if end < start {
            return Ok(out);
        }

        // AS 在两个反馈点之间单调逼近目标，WU / WD 分档变化。加上红线的左右边界，
        // 即使全图视图中一次变速短于一个像素，也能跳到可实际读出极值的时刻。
        let boundaries = [start, end]
            .into_iter()
            .chain(replay.rate_changes())
            .chain(tempos.iter().map(|&(t, _)| t));
        for (i, t) in boundaries.enumerate() {
            if i % 512 == 0 {
                ensure!(!cancel.load(Ordering::Relaxed), "已取消");
            }
            for ms in [t.next_down(), t] {
                if !(start..=end).contains(&ms) {
                    continue;
                }
                let rate = replay.rate_at(ms);
                include(&mut out.rate, Mark { ms, value: rate });
                if let Some(bpm) = bpm_at(tempos, ms, rate) {
                    include(&mut out.bpm, Mark { ms, value: bpm });
                }
            }
        }
        Ok(out)
    }

    pub fn contains(&self, ms: f32) -> bool {
        self.rate.is_some() && (self.start..=self.end).contains(&ms)
    }

    pub fn range(&self, metric: Metric) -> Option<[Mark; 2]> {
        match metric {
            Metric::Rate => self.rate,
            Metric::Bpm => self.bpm,
            _ => None,
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn clock(name: &str, count: usize) -> Replay {
        let raw = crate::replay::test_osr(&"a".repeat(32));
        let mut r = Replay::parse(&raw).unwrap();
        r.last_ms = 500. + count as f32 * 100.;
        r.mods = vec![json!({"acronym":name})];
        if name == "AS" {
            r.configure_adaptive((0..count).map(|i| {
                let offset = [Some(-6.), Some(3.), Some(-1.), None, Some(1.)][i % 5];
                (500. + i as f32 * 100., 100., offset)
            }));
        } else {
            r.configure_ramp(500., r.last_ms);
        }
        r
    }

    #[test]
    fn rate_and_red_line_extrema_survive_subpixel_changes_and_stop_at_failure() {
        let cancel = AtomicBool::new(false);
        let timing = [
            (0., 140.),
            (2500.25, 290.),
            (2500.75, 90.),
            (2501., 160.),
            (3900., 800.),
        ];
        for name in ["WU", "WD", "AS"] {
            let mut r = clock(name, 50);
            r.test_failure(3825.);
            let data = Tempo::build(&r, &timing, 500., 5200., &cancel).unwrap();
            assert_eq!(data.estimated, name == "AS");
            assert!(data.contains(500.) && data.contains(3825.));
            assert!(!data.contains(499.) && !data.contains(3826.));
            for m in [Metric::Rate, Metric::Bpm] {
                let [min, max] = data.range(m).unwrap();
                let at = |t| {
                    if m == Metric::Rate {
                        r.rate_at(t)
                    } else {
                        bpm_at(&timing, t, r.rate_at(t)).unwrap()
                    }
                };
                assert_eq!(at(min.ms), min.value);
                assert_eq!(at(max.ms), max.value);
                if m == Metric::Bpm {
                    assert!((2500.25..2500.75).contains(&max.ms));
                    assert!((2500.75..2501.).contains(&min.ms));
                }
                for i in (2000..=15300).rev() {
                    assert!(
                        (min.value..=max.value).contains(&at(i as f32 / 4.)),
                        "{name} {i}"
                    );
                }
            }
        }
    }

    #[test]
    fn constant_clocks_skip_work_and_missing_tempos_never_invent_a_bpm() {
        let cancel = AtomicBool::new(false);
        let fixed = clock("DT", 50);
        assert_eq!(
            Tempo::build(&fixed, &[], 0., 4000., &cancel)
                .unwrap()
                .range(Metric::Rate),
            None
        );
        let r = clock("WU", 50);
        let no_tempo = Tempo::build(&r, &[], 0., 4000., &cancel).unwrap();
        assert!(no_tempo.range(Metric::Rate).is_some());
        assert!(no_tempo.range(Metric::Bpm).is_none());
        assert!(Tempo::build(&r, &[], 0., 4000., &AtomicBool::new(true)).is_err());
        let tiny = Tempo::build(&r, &[], 500., 510., &cancel).unwrap();
        let [lo, hi] = tiny.range(Metric::Rate).unwrap();
        assert_eq!(lo, hi);
        assert_eq!(lo.ms, 500.);
    }

    #[test]
    #[ignore = "高密度 AS 的倍率与 BPM，含 4.5 万个反馈和红线、20 万次逆序读取"]
    fn local_tempo_limits() {
        let r = clock("AS", 45_000);
        let timings: Vec<_> = (0..45_000)
            .map(|i| (i as f32 * 100., 100. + (i % 7) as f32 * 10.))
            .collect();
        let start = std::time::Instant::now();
        for _ in 0..4 {
            let tempo =
                Tempo::build(&r, &timings, 500., r.last_ms, &AtomicBool::new(false)).unwrap();
            let [min, max] = tempo.range(Metric::Bpm).unwrap();
            for i in (0..50_000).rev() {
                let t = 500. + i as f32 * 90.;
                assert!(
                    (min.value..=max.value).contains(&bpm_at(&timings, t, r.rate_at(t)).unwrap())
                );
            }
        }
        println!(
            "4 runs + 200k reads: {:?}, retained {} B",
            start.elapsed(),
            std::mem::size_of::<Tempo>()
        );
    }
}
