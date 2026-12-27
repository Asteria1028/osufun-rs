//! 复盘数据按需建立。按键、判定和 PP 都通过谱面时间查询，播放与回拖使用同一条路径。
mod clock;
mod tempo;
use super::{
    ReplayTrack,
    aim::{AimStats, Filter},
    judgement::Judgements,
    keys::KeyStats,
    pp::{self, PpTimeline},
};
use crate::{
    performance::game_mods,
    preview::{Chart, Mods, Resources},
    replay::Replay,
};
use anyhow::{Result, ensure};
use rosu_pp::{Beatmap, Difficulty, any::Strains, osu::OsuStrains};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
pub use tempo::Mark;
use tempo::Tempo;

pub struct Analysis {
    pub aim: AimStats,
    pub keys: KeyStats,
    pub pp: Option<Arc<PpTimeline>>,
    pub pressure: Option<Pressure>,
    tempo: Tempo,
    markers: [Arc<[f32]>; 6],
}

impl Analysis {
    pub fn build(
        chart: &Chart,
        mods: Mods,
        replay: &Replay,
        j: &Judgements,
        tempos: &[(f32, f32)],
        cancel: &AtomicBool,
    ) -> Result<Self> {
        let aim = AimStats::build(chart, mods, replay, j, cancel)?;
        let keys = KeyStats::build(replay, cancel)?;
        let duration = chart.duration;
        let tempo = Tempo::build(
            replay,
            tempos,
            chart.notes.first().map_or(0., |n| n.start),
            chart.notes.last().map_or(duration, |n| n.latest_end),
            cancel,
        )?;
        // 同一毫秒可能出现多个节点。画布按像素分桶，逐个导航仍使用完整事件索引。
        let markers = Filter::ALL.map(|filter| {
            let mut prev = None;
            aim.indices(filter)
                .iter()
                .filter_map(|&i| {
                    let fraction = (j.events[i].ms / duration).clamp(0., 1.);
                    let bucket = ((fraction * 1200.) as usize).min(1199);
                    (prev.replace(bucket) != Some(bucket)).then_some(fraction)
                })
                .collect()
        });
        Ok(Self {
            aim,
            keys,
            tempo,
            pp: None,
            pressure: None,
            markers,
        })
    }

    pub fn tempo_range(&self, metric: Metric) -> Option<[Mark; 2]> {
        self.tempo.range(metric)
    }

    pub fn estimated_tempo(&self) -> bool {
        self.tempo.estimated
    }

    pub fn markers(&self, filter: Filter) -> Arc<[f32]> {
        let i = Filter::ALL.iter().position(|&f| f == filter).unwrap();
        self.markers[i].clone()
    }

    /// 仅在需要复盘 PP 时重新读取同一版本的小型谱面文件，不让整个谱面包常驻内存。
    pub fn estimate(
        source: &Resources,
        replay: &Replay,
        j: &Judgements,
        cancel: &AtomicBool,
    ) -> Result<PpTimeline> {
        ensure!(!cancel.load(Ordering::Relaxed), "已取消");
        if replay.is_variable() {
            return Ok(PpTimeline::default());
        }
        let raw = Self::read_map(source, replay, cancel)?;
        PpTimeline::build(&raw, replay, j, cancel)
    }

    fn read_map(source: &Resources, replay: &Replay, cancel: &AtomicBool) -> Result<Vec<u8>> {
        ensure!(!cancel.load(Ordering::Relaxed), "已取消");
        let hash = &replay.beatmap_md5;
        let mut reader = source.open()?;
        let raw = match source {
            Resources::Library(_) => {
                let bytes = reader.read(&format!("{hash}.osu"), 16 * 1024 * 1024, cancel)?;
                ensure!(super::matches_chart(&bytes, hash), "谱面版本已变化");
                bytes
            }
            Resources::Archive(_) => super::from_archive(&mut reader, hash, cancel)?,
        };
        Ok(raw)
    }
}

/// 400 ms 一个区间，分别相对本局已玩片段的瞄准和速度峰值归一。
/// 这是谱面的难度信号，不能与回放里实际按下的速度或累计星级混用。
#[derive(Default)]
pub struct Pressure {
    sections: Vec<[f32; 2]>,
    // 仅变速时保存区间右边界，避免为悬停或回拖保留一整份录像。
    edges: Vec<f64>,
    first_end: f64,
    step: f64,
    start: f32,
    end: f32,
    peak_ms: [Option<f32>; 2],
}

impl Pressure {
    pub fn build(
        source: &Resources,
        replay: &Replay,
        j: &Judgements,
        cancel: &AtomicBool,
    ) -> Result<Self> {
        let count = j.objects.len();
        let variable = replay.is_variable();
        ensure!(
            (2..=pp::MAX_OBJECTS).contains(&count)
                && j.events.len() <= pp::MAX_NODES
                && replay.mods.iter().all(|m| m["acronym"]
                    .as_str()
                    .is_some_and(|id| pp::SUPPORTED.contains(&id)
                        || variable && matches!(id, "WU" | "WD" | "AS"))),
            "本局无法计算分段难度"
        );
        let raw = Analysis::read_map(source, replay, cancel)?;
        ensure!(raw.len() <= 8 * 1024 * 1024, "谱面文件过大");
        let map = crate::beatmap::decode::<Beatmap>(&raw, cancel)?;
        drop(raw);
        ensure!(map.hit_objects.len() == count, "谱面物件与录像不符");
        Self::calculate(map, replay, cancel)
    }

    fn calculate(mut map: Beatmap, replay: &Replay, cancel: &AtomicBool) -> Result<Self> {
        let count = map.hit_objects.len();
        let variable = replay.is_variable();
        let rate = if variable {
            1.
        } else {
            f64::from(replay.clock_rate)
        };
        ensure!(
            map.mode as u8 == 0
                && (2..=pp::MAX_OBJECTS).contains(&count)
                && (0.1..=10.).contains(&rate)
                && replay.real_time(map.hit_objects[count - 1].start_time)
                    - replay.real_time(map.hit_objects[0].start_time)
                    <= 3_600_000.
                && pp::within_budget(&map),
            "本局无法计算分段难度"
        );
        let end = super::judgement::scoring_end(replay);
        let passed = map
            .hit_objects
            .partition_point(|o| o.start_time <= f64::from(end));
        ensure!(
            passed >= 2 && !cancel.load(Ordering::Relaxed),
            "分段难度样本不足"
        );
        let start = (map.hit_objects[1].start_time as f32)
            .max(replay.first_ms)
            .max(0.);
        if variable {
            clock::project(&mut map, replay, cancel)?;
            ensure!(pp::within_budget(&map), "变速后的物件超出分析范围");
        }
        let settings = Difficulty::new()
            .mods(game_mods(0, &replay.mods)?)
            .clock_rate(rate)
            .lazer(replay.is_lazer)
            .passed_objects(passed as u32);
        let Strains::Osu(values) = settings.checked_strains(&map)? else {
            anyhow::bail!("仅支持标准模式");
        };
        ensure!(!cancel.load(Ordering::Relaxed), "已取消");
        // 第一个物件没有移动难度。计算器从第二个物件所在的真实时间区间开始。
        let second = map.hit_objects[1].start_time;
        let first_end =
            (second / rate / OsuStrains::SECTION_LEN).ceil() * OsuStrains::SECTION_LEN * rate;
        let step = OsuStrains::SECTION_LEN * rate;
        let sections = values
            .aim
            .into_iter()
            .zip(values.speed)
            .map(|(a, s)| [a as f32, s as f32])
            .collect();
        Ok(Self::normalize(
            sections,
            first_end,
            step,
            start,
            end,
            variable.then_some(replay),
        ))
    }

    fn normalize(
        mut sections: Vec<[f32; 2]>,
        first_end: f64,
        step: f64,
        start: f32,
        end: f32,
        variable: Option<&Replay>,
    ) -> Self {
        // 将真实 400 ms 的分界换回谱面时间。常速保持常量空间和 O(1) 定位。
        let edges: Vec<_> = variable
            .map(|r| {
                (0..=sections.len())
                    .map(|i| r.map_time(first_end + step * (i as f64 - 1.)))
                    .collect()
            })
            .unwrap_or_default();
        let mut peak_ms = [None; 2];
        for (axis, peak) in peak_ms.iter_mut().enumerate() {
            let mut max = 0.;
            for (i, pair) in sections.iter_mut().enumerate() {
                let (left, right) = if edges.is_empty() {
                    let right = first_end + step * i as f64;
                    (right - step, right)
                } else {
                    (edges[i], edges[i + 1])
                };
                let a = (left as f32).max(start);
                let b = (right as f32).min(end);
                if a > b || !pair[axis].is_finite() || pair[axis] < 0. {
                    pair[axis] = f32::NAN;
                } else if pair[axis] > max {
                    max = pair[axis];
                    *peak = Some((a + b) * 0.5);
                }
            }
            if max > 0. {
                for pair in &mut sections {
                    pair[axis] = pair[axis] / max * 100.;
                }
            }
        }
        Self {
            sections,
            edges,
            first_end,
            step,
            start,
            end,
            peak_ms,
        }
    }

    pub fn peak(&self, metric: Metric) -> Option<f32> {
        self.peak_ms[metric.axis()?]
    }

    fn at(&self, metric: Metric, ms: f32) -> Option<f32> {
        self.range_peak(metric, ms, ms)
    }

    // 全局曲线可能每像素覆盖多个 400 ms 区间。绘制时取最高点，悬停时仍按原区间读取。
    fn range_peak(&self, metric: Metric, from: f32, to: f32) -> Option<f32> {
        let axis = metric.axis()?;
        self.peak_ms[axis]?;
        let (from, to) = (from.max(self.start), to.min(self.end));
        if to < from {
            return None;
        }
        // 计算器的分段是左开右闭，恰好落在边界的物件仍计入前一段。
        let index = |ms| {
            if self.edges.is_empty() {
                ((f64::from(ms) - self.first_end) / self.step).ceil() as usize
            } else {
                self.edges[1..].partition_point(|right| *right < f64::from(ms))
            }
        };
        let end = index(to).min(self.sections.len().checked_sub(1)?);
        self.sections
            .get(index(from)..=end)?
            .iter()
            .map(|pair| pair[axis])
            .filter(|value| value.is_finite())
            .reduce(f32::max)
    }
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub enum Metric {
    Pp,
    Accuracy,
    #[default]
    Combo,
    Ur,
    Kps,
    Stability,
    Health,
    Density,
    Stars,
    Timing,
    AimPressure,
    SpeedPressure,
    Rate,
    Bpm,
}

/// 每类保留四条曲线，动态变速的两项替换与普通模式共享入口。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MetricGroup {
    Score,
    Input,
    Difficulty,
}

impl MetricGroup {
    pub const ALL: [Self; 3] = [Self::Score, Self::Input, Self::Difficulty];

    pub fn initial(self) -> Metric {
        match self {
            Self::Score => Metric::Combo,
            Self::Input => Metric::Kps,
            Self::Difficulty => Metric::Density,
        }
    }
}

impl Metric {
    pub fn group(self) -> MetricGroup {
        match self {
            Self::Pp | Self::Rate | Self::Accuracy | Self::Combo | Self::Health => {
                MetricGroup::Score
            }
            Self::Kps | Self::Stability | Self::Ur | Self::Timing => MetricGroup::Input,
            Self::Density | Self::Bpm | Self::Stars | Self::AimPressure | Self::SpeedPressure => {
                MetricGroup::Difficulty
            }
        }
    }

    // 动态时钟下没有可信的 PP 和累计星级，保留原有布局，换成原局倍率和实际 BPM。
    pub fn visible(variable: bool) -> [Self; 12] {
        [
            if variable { Self::Rate } else { Self::Pp },
            Self::Accuracy,
            Self::Combo,
            Self::Ur,
            Self::Kps,
            Self::Stability,
            Self::Health,
            Self::Density,
            if variable { Self::Bpm } else { Self::Stars },
            Self::Timing,
            Self::AimPressure,
            Self::SpeedPressure,
        ]
    }

    pub fn axis(self) -> Option<usize> {
        match self {
            Self::AimPressure => Some(0),
            Self::SpeedPressure => Some(1),
            _ => None,
        }
    }

    pub fn at(self, info: &Analysis, track: &ReplayTrack, chart: &Chart, ms: f32) -> Option<f32> {
        let replay = &track.data;
        let j = &track.judgements;
        let value = match self {
            Self::Rate | Self::Bpm if !info.tempo.contains(ms) => return None,
            Self::Rate => replay.rate_at(ms),
            Self::Bpm => track.bpm(ms)?,
            Self::Pp => info.pp.as_ref()?.at(ms)?,
            Self::Stars => info.pp.as_ref()?.stars_at(ms)?,
            Self::Accuracy => {
                if j.events.first().is_none_or(|e| e.ms > ms) {
                    return None;
                }
                j.at(ms).accuracy * 100.
            }
            Self::Combo => j.at(ms).combo as f32,
            Self::Ur => j.ur(ms)?,
            Self::Timing => info.aim.timing_at(chart, replay, j, ms)?,
            Self::AimPressure | Self::SpeedPressure => info.pressure.as_ref()?.at(self, ms)?,
            Self::Kps => info.keys.at(ms).kps,
            Self::Stability => info.keys.at(ms).stability?,
            Self::Health => {
                // 原局血量不一定连续记录。保留最近的实测值，不凭空插值或补满血。
                let samples = replay.health();
                let i = samples.partition_point(|&(time, _)| time <= ms);
                samples[i.checked_sub(1)?].1 * 100.
            }
            Self::Density => {
                let before = replay.advance(ms, -1000.);
                let end = chart.notes.partition_point(|n| n.start <= ms);
                (end - chart.notes[..end].partition_point(|n| n.start <= before)) as f32
            }
        };
        value.is_finite().then_some(value)
    }
}

/// 缓存当前视区的一组绘图点。只有曲线、可见时段或 PP 计算结果变化时才重建。
pub struct Trace {
    pub metric: Metric,
    pub start: f32,
    pub end: f32,
    pub low: f32,
    pub high: f32,
    pub has_samples: bool,
    pub samples: Arc<[Option<f32>]>,
}

impl Trace {
    pub fn build(
        metric: Metric,
        start: f32,
        end: f32,
        info: &Analysis,
        track: &ReplayTrack,
        chart: &Chart,
    ) -> Self {
        const STEPS: usize = 512;
        let mut low = f32::INFINITY;
        let mut high = 0f32;
        let pressure = info.pressure.as_ref().filter(|_| metric.axis().is_some());
        let half = (end - start) / (2 * STEPS) as f32;
        let mut samples: Arc<[Option<f32>]> = (0..=STEPS)
            .map(|i| {
                let t = if i == STEPS {
                    end
                } else {
                    start + (end - start) * (i as f32 / STEPS as f32)
                };
                let sample = if let Some(p) = pressure {
                    p.range_peak(metric, (t - half).max(start), (t + half).min(end))
                } else {
                    metric.at(info, track, chart, t)
                };
                if let Some(v) = sample {
                    low = low.min(v);
                    high = high.max(v);
                }
                sample
            })
            .collect();
        // 压缩显示时把两处极值投到最邻近的绘图点，悬停和定位仍使用精确时刻。
        if let Some(marks) = info.tempo_range(metric) {
            let slots = Arc::get_mut(&mut samples).unwrap();
            for mark in marks {
                if (start..=end).contains(&mark.ms) {
                    let fraction = (mark.ms - start) / (end - start).max(0.001);
                    slots[(fraction * STEPS as f32).round() as usize] = Some(mark.value);
                    low = low.min(mark.value);
                    high = high.max(mark.value);
                }
            }
        }
        let has_samples = low.is_finite();
        if !has_samples {
            low = 0.;
        }
        match metric {
            Metric::Rate | Metric::Bpm => {
                let unit = if metric == Metric::Rate { 0.01 } else { 1. };
                low = ((low / unit).floor() - 1.).max(0.) * unit;
                high = ((high / unit).ceil() + 1.) * unit;
            }
            Metric::Accuracy => {
                low = (low - 1.).clamp(0., 95.).floor();
                high = 100.;
            }
            Metric::Timing => {
                high = (high.max(-low).max(5.) / 5.).ceil() * 5.;
                low = -high;
            }
            Metric::Health | Metric::Stability | Metric::AimPressure | Metric::SpeedPressure => {
                low = 0.;
                high = 100.;
            }
            _ => {
                low = 0.;
                if metric == Metric::Pp {
                    high = high.max(
                        info.pp
                            .as_deref()
                            .and_then(PpTimeline::peak)
                            .unwrap_or_default(),
                    );
                } else if metric == Metric::Kps {
                    high = high.max(info.keys.peak_kps as f32);
                } else if metric == Metric::Combo {
                    high = high.max(track.judgements.at(chart.duration).max_combo as f32);
                }
                high = high.ceil().max(1.);
            }
        }
        Self {
            metric,
            start,
            end,
            low,
            high,
            has_samples,
            samples,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Metric, Pressure};
    use crate::preview::recording::{Recording, fixture};
    use std::sync::atomic::AtomicBool;

    #[test]
    fn relative_peaks_respect_clock_boundaries_and_truncate_after_failure() {
        let p = Pressure::normalize(
            vec![[5., 1.], [10., 0.5], [0., 2.], [30., 30.]],
            1200.,
            600.,
            1100.,
            2150.,
            None,
        );
        let aim = Metric::AimPressure;
        let speed = Metric::SpeedPressure;
        assert_eq!(p.at(aim, 1099.), None);
        assert_eq!(p.at(aim, 1200.), Some(50.));
        assert_eq!(p.at(aim, 1201.), Some(100.));
        assert_eq!(p.at(speed, 1800.), Some(25.));
        assert_eq!(p.at(speed, 2150.), Some(100.));
        assert_eq!(p.at(speed, 2151.), None);
        assert_eq!(p.peak(aim), Some(1500.));
        assert_eq!(p.peak(speed), Some(1975.));
        assert_eq!(p.range_peak(aim, 1100., 2150.), Some(100.));
        assert_eq!(p.at(Metric::Kps, 1200.), None);
    }

    #[test]
    fn pressure_skips_absent_samples_and_uses_played_objects_only() {
        let p = Pressure::normalize(vec![[f32::NAN, 0.], [4., 0.]], 400., 400., 0., 800., None);
        assert!(p.at(Metric::AimPressure, 250.).is_none());
        assert_eq!(p.at(Metric::AimPressure, 600.), Some(100.));
        assert!(p.at(Metric::SpeedPressure, 250.).is_none());
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("sample.osz");
        let cancel = AtomicBool::new(false);
        let recording =
            Recording::load(&fixture(&path), Default::default(), Some(&path), &cancel).unwrap();
        let source = &recording.media.archive;
        let track = recording.track();
        let p = Pressure::build(source, &track.data, &track.judgements, &cancel).unwrap();
        // 首个移动物件在 1180 ms，录像于 5000 ms 截止，不能计入谱面其余时段。
        assert_eq!(p.first_end, 1200.);
        assert!(!p.sections.is_empty() && p.sections.len() <= 11);
        for metric in [Metric::AimPressure, Metric::SpeedPressure] {
            let peak = p.peak(metric).unwrap();
            assert!((1180. ..=5000.).contains(&peak));
            assert_eq!(p.at(metric, peak), Some(100.));
        }
        assert!(
            Pressure::build(
                source,
                &track.data,
                &track.judgements,
                &AtomicBool::new(true)
            )
            .is_err()
        );
    }
}
