//! 实战手速。按原局的真实时间计算，查找和跳转使用谱面时间。
//! 录像只记录游戏动作。这里的左右键不代表玩家实际使用的手指。

use crate::replay::Replay;
use anyhow::{Result, ensure};
use std::sync::atomic::{AtomicBool, Ordering};

const MAX_GAP_MS: f32 = 250.;
const MIN_STREAM_PRESSES: u32 = 8;
const BLOCK: usize = 32;

#[derive(Clone, Copy, Debug, Default)]
pub struct KeySample {
    pub kps: f32,
    pub stability: Option<f32>,
}

#[derive(Clone, Copy, Debug)]
pub struct Stream {
    pub start_ms: f32,
    pub end_ms: f32,
    pub presses: u32,
    /// 按十六分音符换算的等效 BPM，与谱面红线 BPM 可以不同。
    pub bpm: f32,
    pub stability: f32,
    /// 至少 16 键才比较首尾各三分之一的平均速度，避免用单次间隔判断掉速。
    pub change: Option<f32>,
}

#[derive(Clone, Copy, Debug)]
pub struct Band {
    pub label: &'static str,
    pub best: Option<Stream>,
}

#[derive(Clone, Copy, Debug)]
pub struct Slowdown {
    pub start_ms: f32,
    pub end_ms: f32,
    pub initial_bpm: f32,
    pub bpm: f32,
    pub loss: f32,
}

pub struct KeyStats {
    pub left: u32,
    pub right: u32,
    pub peak_kps: u32,
    pub peak_ms: f32,
    pub alternation: Option<f32>,
    pub longest_alt: u32,
    pub first_stability: Option<f32>,
    pub second_stability: Option<f32>,
    pub best: Option<Stream>,
    pub slowdown: Option<Slowdown>,
    pub bands: [Band; 4],
    timeline: Vec<Pulse>,
    checkpoints: Vec<Intervals>,
}

// 每个有按键的谱面毫秒只存一项。动态变速下，下一个真实秒的终点
// 要对原局速率积分，不能直接把当前的倍率乘以 1000。
struct Pulse {
    ms: f32,
    expires: f32,
    total: u32,
    // 到上一个有效单键的真实间隔。0 表示停顿或同毫秒多键造成的边界。
    gap: f32,
}

#[derive(Clone, Copy, Default)]
struct Intervals {
    n: u32,
    sum: f64,
    squares: f64,
}

impl Intervals {
    fn add(&mut self, gap: f32) {
        let x = f64::from(gap);
        self.n += 1;
        self.sum += x;
        self.squares += x * x;
    }

    fn extend(&mut self, points: &[Pulse]) {
        for pulse in points {
            if pulse.gap > 0. {
                self.add(pulse.gap);
            }
        }
    }

    // 与手速测试器相同，使用相邻按键间隔的总体变异系数。
    fn stability(&self) -> Option<f32> {
        if self.n < 2 || self.sum <= 0. {
            return None;
        }
        let cv = (self.squares * f64::from(self.n) / self.sum.powi(2) - 1.)
            .max(0.)
            .sqrt();
        Some((100. * (1. - cv).max(0.)) as f32)
    }
}

#[derive(Default)]
struct Run {
    start_ms: f32,
    gaps: Intervals,
}

impl Run {
    fn push(&mut self, previous: f32, gap: f32, stats: &mut KeyStats) {
        // 至少连续八次，允许单击有少量波动。速度突变时从切换处重新计数，
        // 避免把两个速度完全不同的片段合并为一个并不存在的中间速度。
        let regular = (30.0..=150.).contains(&gap);
        if !regular
            || (self.gaps.n > 0
                && (f64::from(gap) * f64::from(self.gaps.n) - self.gaps.sum).abs()
                    > self.gaps.sum * 0.35)
        {
            self.finish(previous, stats);
        }
        if regular {
            if self.gaps.n == 0 {
                self.start_ms = previous;
            }
            self.gaps.add(gap);
        }
    }

    fn finish(&mut self, end_ms: f32, stats: &mut KeyStats) {
        let gaps = std::mem::take(&mut self.gaps);
        let presses = gaps.n + 1;
        if presses < MIN_STREAM_PRESSES {
            return;
        }
        let Some(stability) = gaps.stability().filter(|&v| v >= 75.) else {
            return;
        };
        let bpm = (15_000. * f64::from(gaps.n) / gaps.sum) as f32;
        let change = (presses >= 16).then(|| {
            // finish 调用时，下一段的首个按键尚未进入 timeline。
            let points = &stats.timeline[stats.timeline.len() - gaps.n as usize..];
            find_slowdown(points, &mut stats.slowdown);
            let count = points.len() / 3;
            let head = points[..count].iter().map(|p| p.gap).sum::<f32>();
            let tail = points[points.len() - count..]
                .iter()
                .map(|p| p.gap)
                .sum::<f32>();
            (head / tail - 1.) * 100.
        });
        let stream = Stream {
            start_ms: self.start_ms,
            end_ms,
            presses,
            bpm,
            stability,
            change,
        };
        let band = [150., 180., 210.].partition_point(|&boundary| boundary <= bpm.round());
        for best in [&mut stats.bands[band].best, &mut stats.best] {
            if best
                .is_none_or(|old| (presses, stability, bpm) > (old.presses, old.stability, old.bpm))
            {
                *best = Some(stream);
            }
        }
    }
}

// 同一长串内比较开头六个间隔与后续不重叠的六个间隔。至少五次明显放慢，
// 并且均速下降 10% 才标记，单次漏击或节拍抖动不能独自触发。
fn find_slowdown(points: &[Pulse], best: &mut Option<Slowdown>) {
    const N: usize = 6;
    let head = &points[..N];
    let base = head.iter().map(|p| p.gap).sum::<f32>() / N as f32;
    for window in points[N - 1..].windows(N + 1) {
        let mut sum = 0.;
        let mut slow = 0;
        for p in &window[1..] {
            sum += p.gap;
            slow += usize::from(p.gap >= base * 1.08);
        }
        let mean = sum / N as f32;
        if slow < 5 || mean < base / 0.9 {
            continue;
        }
        let loss = (1. - base / mean) * 100.;
        if best.is_none_or(|old| old.loss < loss) {
            *best = Some(Slowdown {
                start_ms: window[0].ms,
                end_ms: window[N].ms,
                initial_bpm: 15_000. / base,
                bpm: 15_000. / mean,
                loss,
            });
        }
    }
}

impl KeyStats {
    pub fn build(replay: &Replay, cancel: &AtomicBool) -> Result<Self> {
        ensure!(!cancel.load(Ordering::Relaxed), "已取消按键分析");
        let (left, right) = replay.key_counts(replay.last_ms);
        let mut stats = Self {
            left: left as u32,
            right: right as u32,
            peak_kps: 0,
            peak_ms: 0.,
            alternation: None,
            longest_alt: 0,
            first_stability: None,
            second_stability: None,
            best: None,
            slowdown: None,
            bands: ["<150", "150–179", "180–209", "≥210"].map(|label| Band { label, best: None }),
            timeline: Vec::new(),
            checkpoints: vec![Intervals::default()],
        };
        let midpoint = replay.map_time(
            (replay.real_time(replay.first_ms.into()) + replay.real_time(replay.last_ms.into()))
                * 0.5,
        ) as f32;
        let mut halves = [Intervals::default(), Intervals::default()];
        let mut all = Intervals::default();
        let mut previous_ms = 0.;
        let mut previous_key = None;
        let mut alternating = 0;
        let mut switches = 0;
        let mut pairs = 0;
        let mut run = Run::default();
        let mut first = 0;
        let mut total = 0;
        for group in replay.presses().chunk_by(|a, b| a.ms == b.ms) {
            ensure!(!cancel.load(Ordering::Relaxed), "已取消按键分析");
            let ms = group[0].ms;
            total += group.len() as u32;
            // 同一毫秒出现多个按键时计入总数和 KPS，但不猜按键先后顺序。
            let key = (group.len() == 1).then_some(group[0].left);
            let gap = group[0]
                .interval_ms
                .filter(|&gap| {
                    key.is_some() && previous_key.is_some() && gap > 0. && gap <= MAX_GAP_MS
                })
                .unwrap_or_default();
            if gap > 0. {
                all.add(gap);
                pairs += 1;
                if key != previous_key {
                    switches += 1;
                    alternating += 1;
                    stats.longest_alt = stats.longest_alt.max(alternating + 1);
                } else {
                    alternating = 0;
                }
                if (previous_ms < midpoint) == (ms < midpoint) {
                    halves[usize::from(ms >= midpoint)].add(gap);
                }
            } else {
                alternating = 0;
            }
            run.push(previous_ms, gap, &mut stats);
            previous_ms = ms;
            previous_key = key;
            stats.timeline.push(Pulse {
                ms,
                expires: replay.advance(ms, 1000.),
                total,
                gap,
            });
            if stats.timeline.len().is_multiple_of(BLOCK) {
                stats.checkpoints.push(all);
            }
            while stats.timeline[first].expires <= ms {
                first += 1;
            }
            let kps = total - stats.before(first);
            if kps > stats.peak_kps {
                stats.peak_kps = kps;
                stats.peak_ms = ms;
            }
        }
        run.finish(previous_ms, &mut stats);
        if pairs > 0 {
            stats.alternation = Some(100. * switches as f32 / pairs as f32);
        }
        stats.first_stability = halves[0].stability();
        stats.second_stability = halves[1].stability();
        Ok(stats)
    }

    fn before(&self, index: usize) -> u32 {
        self.timeline[..index].last().map_or(0, |point| point.total)
    }

    fn stability(&self, first: usize, end: usize) -> Option<f32> {
        if end - first < 3 {
            return None;
        }
        // 窗口的第一个按键与前一键的间隔跨越左边界，必须剔除。
        // 中间整块用前缀相减。两端至多再读 2 × 31 项，密集按键也不需批量回扫。
        let lo = first + 1;
        let a = lo.div_ceil(BLOCK);
        let b = end / BLOCK;
        let mut gaps = Intervals::default();
        if a < b {
            let earlier = self.checkpoints[a];
            let later = self.checkpoints[b];
            gaps.n = later.n - earlier.n;
            gaps.sum = later.sum - earlier.sum;
            gaps.squares = later.squares - earlier.squares;
            gaps.extend(&self.timeline[lo..a * BLOCK]);
            gaps.extend(&self.timeline[b * BLOCK..end]);
        } else {
            gaps.extend(&self.timeline[lo..end]);
        }
        gaps.stability()
    }

    pub fn at(&self, ms: f32) -> KeySample {
        // 与回放仪表一致，取 (t-1s, t]。二分后只需访问这一秒的不同按键时刻，
        // 不依赖之前的播放位置，哪怕重复回跳也无需重新分配。
        let end = self.timeline.partition_point(|p| p.ms <= ms);
        let first = self.timeline[..end].partition_point(|p| p.expires <= ms);
        KeySample {
            kps: (self.before(end) - self.before(first)) as f32,
            stability: self.stability(first, end),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lzma_rust2::{LzmaOptions, LzmaWriter};
    use std::io::Write;

    // 生成只有按下、松开和静止帧的无音频样例，仍走正常解码以验证计时边界。
    fn replay(events: &[(i32, u8)], end: i32, mods: u32) -> Replay {
        let mut frames = String::from("0|0|0|0,");
        let mut last = 0;
        for &(at, key) in events {
            frames.push_str(&format!("{}|0|0|{key},0|0|0|0,", at - last));
            last = at;
        }
        frames.push_str(&format!("{}|0|0|0,", end - last));
        let mut encoder = LzmaWriter::new_use_header(
            Vec::new(),
            &LzmaOptions::with_preset(0),
            Some(frames.len() as u64),
        )
        .unwrap();
        encoder.write_all(frames.as_bytes()).unwrap();
        let packed = encoder.finish().unwrap();
        let mut bytes = vec![0];
        bytes.extend(20210101_i32.to_le_bytes());
        bytes.extend([11, 32]);
        bytes.extend([b'a'; 32]);
        bytes.extend([0; 2 + 12 + 4 + 2 + 1]);
        bytes.extend(mods.to_le_bytes());
        bytes.extend([0; 9]);
        bytes.extend((packed.len() as i32).to_le_bytes());
        bytes.extend(packed);
        bytes.extend([0; 8]);
        Replay::parse(&bytes).unwrap()
    }

    fn stats(replay: &Replay) -> KeyStats {
        KeyStats::build(replay, &AtomicBool::new(false)).unwrap()
    }

    #[test]
    fn sustained_speed_uses_disjoint_ends_and_ignores_the_following_pause() {
        let mut ms = 100;
        let mut events = vec![(ms, 1)];
        for gap in [80, 90, 100] {
            for _ in 0..6 {
                ms += gap;
                events.push((ms, 1));
            }
        }
        events.push((ms + 500, 2));
        let keys = stats(&replay(&events, ms + 800, 0));
        let segment = keys.best.unwrap();
        assert_eq!(segment.presses, 19);
        assert!((segment.change.unwrap() + 20.).abs() < 0.01);
        let slow = keys.slowdown.unwrap();
        assert_eq!((slow.start_ms, slow.end_ms), (1120., 1720.));
        assert!((slow.loss - 20.).abs() < 0.01);
        assert_eq!((slow.initial_bpm, slow.bpm), (187.5, 150.));
    }

    #[test]
    fn slowdown_requires_persistent_change_and_a_long_enough_stream() {
        for (count, slow_count) in [(30, 0), (30, 4), (15, 6)] {
            let mut ms = 0;
            let mut events = vec![(ms, 1)];
            for i in 1..count {
                ms += if i >= count - slow_count { 99 } else { 80 };
                events.push((ms, 1));
            }
            let keys = stats(&replay(&events, ms + 500, 0));
            assert!(keys.best.is_some() && keys.slowdown.is_none());
        }
    }

    #[test]
    fn sparse_and_cancelled_input() {
        let empty = replay(&[], 5000, 0);
        let keys = stats(&empty);
        assert_eq!(keys.peak_kps, 0);
        assert!(keys.at(4000.).stability.is_none());
        assert!(keys.first_stability.is_none() && keys.second_stability.is_none());
        assert!(keys.alternation.is_none() && keys.best.is_none());
        assert!(KeyStats::build(&empty, &AtomicBool::new(true)).is_err());
    }

    #[test]
    fn same_time_actions_count_without_inventing_alternation() {
        let r = replay(&[(100, 1), (100, 2), (200, 3), (300, 1)], 1500, 0);
        let keys = stats(&r);
        assert_eq!((keys.left, keys.right), (3, 2));
        assert_eq!((keys.peak_kps, keys.peak_ms), (5, 300.));
        assert!(keys.alternation.is_none() && keys.at(350.).stability.is_none());
        assert_eq!(keys.longest_alt, 0);
        for t in [0., 100., 199., 300., 1300., 1100., 100.] {
            assert_eq!(keys.at(t).kps, r.sample(t).kps as f32);
        }
    }

    #[test]
    fn pauses_do_not_distort_intervals_or_connect_alternating_streaks() {
        let r = replay(
            &[
                (100, 1),
                (200, 2),
                (350, 2),
                (2100, 1),
                (2200, 2),
                (2300, 1),
            ],
            3200,
            0,
        );
        let keys = stats(&r);
        assert_eq!(keys.longest_alt, 3);
        assert_eq!(keys.alternation, Some(75.));
        assert_eq!(keys.first_stability, Some(80.));
        assert_eq!(keys.second_stability, Some(100.));
        assert!(keys.at(200.).stability.is_none());
        assert_eq!(keys.at(350.).stability, Some(80.));
        assert!(keys.at(1100.).stability.is_none());
        assert_eq!(keys.at(2300.).stability, Some(100.));
        assert!(keys.best.is_none());
    }

    #[test]
    fn sustained_speed_is_measured_in_original_play_time_across_all_bands() {
        let mut events = Vec::new();
        let mut start = 100;
        for (gap, count) in [(188, 8), (135, 9), (112, 10), (90, 11)] {
            for i in 0..count {
                events.push((start + i * gap, 1 + (i % 2) as u8));
            }
            start += (count - 1) * gap + 1800;
        }
        let r = replay(&events, start, 64);
        let keys = stats(&r);
        let best = keys.best.unwrap();
        assert_eq!(best.presses, 11);
        assert_eq!(best.bpm, 250.);
        assert_eq!(best.stability, 100.);
        assert_eq!(best.end_ms, (start - 1800) as f32);
        assert_eq!(best.start_ms, best.end_ms - 900.);
        assert_eq!(keys.bands.map(|b| b.best.unwrap().presses), [8, 9, 10, 11]);
        assert_eq!(keys.at(best.start_ms + 1500.).kps, 10.);
        assert_eq!(keys.longest_alt, 11);
    }

    #[test]
    fn separate_short_bursts_never_merge_and_speed_changes_share_one_boundary() {
        let bursts: Vec<_> = (0..7).chain(20..27).map(|i| (i * 100, 1)).collect();
        let keys = stats(&replay(&bursts, 3000, 0));
        assert!(keys.best.is_none() && keys.bands.iter().all(|b| b.best.is_none()));

        let shifted: Vec<_> = (0..8)
            .map(|i| (i * 100, 1))
            .chain((1..8).map(|i| (700 + i * 50, 1)))
            .collect();
        let keys = stats(&replay(&shifted, 1500, 0));
        let slow = keys.bands[1].best.unwrap();
        let fast = keys.bands[3].best.unwrap();
        assert_eq!((slow.bpm, slow.presses, slow.end_ms), (150., 8, 700.));
        assert_eq!((fast.bpm, fast.presses, fast.start_ms), (300., 8, 700.));
    }

    #[test]
    fn changing_rate_uses_elapsed_time_and_is_seek_independent() {
        let events: Vec<_> = (1..=14).map(|i| (i * 100, 1)).collect();
        let mut r = replay(&events, 5000, 0);
        r.mods = vec![serde_json::json!({"acronym":"WU"})];
        r.configure_ramp(0., 4000.);
        let keys = stats(&r);
        let elapsed = r.real_time(1400.) - r.real_time(100.);
        assert!((keys.best.unwrap().bpm - (15_000. * 13. / elapsed) as f32).abs() < 0.01);
        for ms in [3500., 1240., 999., 1640., 2200., 100., 1240.] {
            assert_eq!(keys.at(ms).kps, r.sample(ms).kps as f32);
        }
        assert_eq!(keys.alternation, Some(0.));
    }

    #[test]
    fn dense_windows_match_direct_measurements_when_seeking_across_blocks() {
        let events: Vec<_> = (0..1024).map(|i| (i * 3 + i % 2, 1)).collect();
        let r = replay(&events, 5000, 0);
        let keys = stats(&r);
        for ms in [
            0., 92., 93., 94., 96., 1000., 3010., 1080., 3072., 3700., 4800.,
        ] {
            let presses = r.presses();
            let first = presses.partition_point(|p| p.ms <= ms - 1000.);
            let end = presses.partition_point(|p| p.ms <= ms);
            let mut gaps = Intervals::default();
            for pair in presses[first..end].windows(2) {
                gaps.add(pair[1].ms - pair[0].ms);
            }
            let sample = keys.at(ms);
            assert_eq!(sample.kps, (end - first) as f32);
            assert_eq!(sample.stability, gaps.stability());
        }
    }
}
