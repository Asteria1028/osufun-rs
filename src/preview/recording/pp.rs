//! 回放中的分段 PP 估算。只在加载线程推进一次难度计算器，跳转时查询不可变快照。
use super::judgement::{Grade, Judgements, Part};
use crate::{performance::game_mods, replay::Replay};
use anyhow::{Result, ensure};
use rosu_pp::{
    Beatmap, Difficulty,
    osu::{OsuGradualPerformance, OsuScoreState},
};
use std::sync::{
    Arc, Mutex, OnceLock,
    atomic::{AtomicBool, Ordering},
};

// 渐进难度计算仍要对已处理部分的应变峰值重新求值。长图降低取样频率，
// 极端谱面省去这条可选曲线，避免它占用比判定重演更多的加载时间。
pub(super) const MAX_OBJECTS: usize = 16_000;
const MAX_SAMPLES: usize = 256;
const WORK_BUDGET: usize = 800_000;
pub(super) const MAX_NODES: usize = 100_000;
pub(super) const SUPPORTED: &[&str] = &[
    "NM", "HD", "HR", "EZ", "DT", "NC", "HT", "DC", "FL", "NF", "SO", "PF", "SD", "CL", "TD", "MR",
    "DA",
];

// 渐进计算器构造时会展开整张图的所有滑条。提前失败的录像只有前半局事件，
// 因而还要独立检查未游玩部分的折返、刻度和控制点预算。
pub(super) fn within_budget(map: &Beatmap) -> bool {
    crate::beatmap::check_replay(map, map.mode, MAX_NODES)
}

/// 只属于一局已加载的录像。复盘、对比和导出编辑器共享计算结果，
/// 不缓存谱面文件、渐进计算器或副局。空曲线表示已判定不支持该组合。
#[derive(Default)]
pub(crate) struct TimelineCache {
    ready: OnceLock<Arc<PpTimeline>>,
    computing: Mutex<()>,
}

impl TimelineCache {
    // UI 只读已完成的值，不等待工作线程。
    pub(crate) fn get(&self) -> Option<Arc<PpTimeline>> {
        self.ready.get().cloned()
    }

    pub(crate) fn resolve(
        &self,
        cancel: &AtomicBool,
        build: impl FnOnce() -> Result<PpTimeline>,
    ) -> Result<Arc<PpTimeline>> {
        ensure!(!cancel.load(Ordering::Acquire), "已取消");
        if let Some(value) = self.get() {
            return Ok(value);
        }
        // 两个面板同时打开时只由一个后台任务计算。中途取消或文件读取失败
        // 都不写入缓存，后一个任务仍能重试。
        let _guard = self.computing.lock().unwrap_or_else(|e| e.into_inner());
        ensure!(!cancel.load(Ordering::Acquire), "已取消");
        if let Some(value) = self.get() {
            return Ok(value);
        }
        let result = Arc::new(build()?);
        ensure!(!cancel.load(Ordering::Acquire), "已取消");
        Ok(self.ready.get_or_init(|| result).clone())
    }
}

#[derive(Clone, Default)]
pub struct PpTimeline {
    // 同一次渐进计算返回的时刻、PP 和已结算谱面前缀的星级。
    points: Vec<(f32, f32, f32)>,
    peak: Option<f32>,
}

impl PpTimeline {
    pub fn build(
        raw: &[u8],
        replay: &Replay,
        judgements: &Judgements,
        cancel: &AtomicBool,
    ) -> Result<Self> {
        ensure!(!cancel.load(Ordering::Relaxed), "已取消");
        let timeline = Self::estimate(raw, replay, judgements, cancel);
        ensure!(!cancel.load(Ordering::Relaxed), "已取消");
        Ok(timeline.unwrap_or_default())
    }

    pub fn at(&self, ms: f32) -> Option<f32> {
        let first = self.points.first()?;
        if ms < first.0 {
            return Some(0.);
        }
        self.snapshot(ms).map(|p| p.1)
    }

    pub fn stars_at(&self, ms: f32) -> Option<f32> {
        self.snapshot(ms).map(|p| p.2)
    }

    fn snapshot(&self, ms: f32) -> Option<&(f32, f32, f32)> {
        self.through(ms).last()
    }

    pub(in crate::preview) fn through(&self, ms: f32) -> &[(f32, f32, f32)] {
        let end = self.points.partition_point(|p| p.0 <= ms);
        &self.points[..end]
    }

    pub fn peak(&self) -> Option<f32> {
        self.peak
    }

    fn estimate(
        raw: &[u8],
        replay: &Replay,
        judgements: &Judgements,
        cancel: &AtomicBool,
    ) -> Option<Self> {
        let count = judgements.objects.len();
        if !(1..=MAX_OBJECTS).contains(&count)
            || judgements.events.is_empty()
            || judgements.events.len() > MAX_NODES
            || raw.len() > 8 * 1024 * 1024
            || replay.is_variable()
            || !replay.mods.iter().all(|m| {
                // 仅估算可用固定时钟描述的常见 Mods。未知变速、自动操作等不按 NM 代算。
                m["acronym"]
                    .as_str()
                    .is_some_and(|id| SUPPORTED.contains(&id))
            })
        {
            return None;
        }
        let mods = game_mods(0, &replay.mods).ok()?;
        let map = crate::beatmap::decode::<Beatmap>(raw, cancel).ok()?;
        if map.mode as u8 != 0
            || map.hit_objects.len() != count
            || map.hit_objects.last()?.start_time - map.hit_objects.first()?.start_time > 3_600_000.
            || cancel.load(Ordering::Relaxed)
            || !within_budget(&map)
        {
            return None;
        }
        let settings = Difficulty::new().mods(mods).lazer(replay.is_lazer);
        let mut gradual = OsuGradualPerformance::checked_new(settings, &map).ok()?;
        let limit = MAX_SAMPLES.min(WORK_BUDGET / count);
        let stride = count.div_ceil(limit - 1);
        let mut result = Self::default();
        let mut previous = 0;
        let mut state = OsuScoreState::new();
        let mut pending = None;
        let mut sliders = 0usize;
        let mut seen = 0;
        let mut classic = false;
        let mut sample = |ms, mut current: OsuScoreState, skip| -> Option<()> {
            current.max_combo = judgements.at(ms).max_combo;
            // nth 的参数是要跳过的物件数，连同当前物件共前进 skip + 1 个。
            let sample = gradual.nth(current, skip)?;
            let pp = sample.pp as f32;
            let stars = sample.difficulty.stars as f32;
            if !pp.is_finite() || pp < 0. || !stars.is_finite() || stars < 0. {
                return None;
            }
            result.points.push((ms, pp, stars));
            result.peak = Some(result.peak.unwrap_or(0.).max(pp));
            Some(())
        };
        for batch in judgements.events.chunk_by(|a, b| a.ms == b.ms) {
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            let ms = batch[0].ms;
            for event in batch {
                seen = seen.max(event.object + 1);
                match event.part {
                    Part::Head => {
                        sliders += 1;
                        classic = matches!(event.result, Grade::Hit | Grade::Drop);
                    }
                    Part::Tail => sliders = sliders.checked_sub(1)?,
                    _ => {}
                }
                let hits = &mut state.hitresults;
                match event.result {
                    Grade::Great => hits.n300 += 1,
                    Grade::Ok => hits.n100 += 1,
                    Grade::Meh => hits.n50 += 1,
                    Grade::Miss => hits.misses += 1,
                    Grade::Hit if replay.is_lazer => match event.part {
                        Part::Tail if classic => hits.small_tick_hits += 1,
                        Part::Tail => hits.slider_end_hits += 1,
                        _ => hits.large_tick_hits += 1,
                    },
                    Grade::Hit | Grade::Drop => {}
                }
            }
            // 滑条头已判定时，计算器会按整条滑条计入应有的刻度和尾判。
            // 等所有已开始物件结算，避免将未到的节点计为漏击，或把跨序命中算到前一物件。
            let n = state.hitresults.total_hits() as usize;
            if sliders != 0 || n != seen || n <= previous {
                continue;
            }
            if previous == 0 || n - previous >= stride {
                sample(ms, state.clone(), n - previous - 1)?;
                previous = n;
                pending = None;
            } else {
                pending = Some((ms, state.clone()));
            }
        }
        // 提前失败、末段不足一个采样步长时，依然记录最后一组完整判定。
        if let Some((ms, state)) = pending {
            let n = state.hitresults.total_hits() as usize;
            sample(ms, state, n - previous - 1)?;
        }
        Some(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::preview::{Chart, Mods};
    use rosu_pp::{Performance, any::ScoreState};
    use serde_json::json;

    #[test]
    fn concurrent_views_compute_one_curve_and_release_it_with_the_track() {
        use std::sync::{Barrier, atomic::AtomicUsize};
        let calls = AtomicUsize::new(0);
        let cache = TimelineCache::default();
        let flag = AtomicBool::new(false);
        let start = Barrier::new(4);
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    start.wait();
                    let shared = cache
                        .resolve(&flag, || {
                            calls.fetch_add(1, Ordering::Relaxed);
                            // 模拟 UI 在计算期间查询，不能等自己持有的锁。
                            assert!(cache.get().is_none());
                            Ok(PpTimeline::default())
                        })
                        .unwrap();
                    assert!(Arc::ptr_eq(&shared, &cache.get().unwrap()));
                });
            }
        });
        assert_eq!(calls.load(Ordering::Relaxed), 1);
        let weak = Arc::downgrade(&cache.get().unwrap());
        drop(cache);
        assert!(weak.upgrade().is_none());
    }

    #[test]
    fn cancelled_or_failed_builds_can_retry_and_cannot_evict_a_valid_curve() {
        let cache = TimelineCache::default();
        let flag = AtomicBool::new(false);
        assert!(cache.resolve(&flag, || anyhow::bail!("读取失败")).is_err());
        assert!(
            cache
                .resolve(&flag, || {
                    flag.store(true, Ordering::Release);
                    Ok(PpTimeline::default())
                })
                .is_err()
        );
        assert!(cache.get().is_none());
        flag.store(false, Ordering::Release);
        let shared = cache.resolve(&flag, || Ok(PpTimeline::default())).unwrap();
        flag.store(true, Ordering::Release);
        assert!(cache.resolve(&flag, || panic!()).is_err());
        assert!(Arc::ptr_eq(&shared, &cache.get().unwrap()));
    }

    fn replay() -> Replay {
        Replay::parse(&crate::replay::test_osr("0123456789abcdef0123456789abcdef")).unwrap()
    }

    fn trace(replay: &Replay, objects: &str) -> (Vec<u8>, Judgements) {
        let raw = format!(
            "osu file format v14\n[Difficulty]\nCircleSize:4\nOverallDifficulty:5\nSliderMultiplier:1\nSliderTickRate:2\n[TimingPoints]\n0,100,4,2,1,75,1,0\n[HitObjects]\n{objects}\n"
        ).into_bytes();
        let cancel = AtomicBool::new(false);
        let mut map = rosu_map::Beatmap::from_bytes(&raw).unwrap();
        let chart = Chart::new(&mut map, Some(replay.last_ms), &cancel).unwrap();
        let events = Judgements::build(&map, &chart, Mods::default(), replay, &cancel).unwrap();
        (raw, events)
    }

    #[test]
    fn settled_slider_and_combo_match_full_pp_without_using_recorded_totals() {
        let cancel = AtomicBool::new(false);
        let mut replay = replay();
        for classic in [false, true] {
            replay.mods = vec![json!({"acronym":"HD"})];
            if classic {
                replay.mods.push(json!({"acronym":"CL"}));
            }
            let (raw, j) = trace(
                &replay,
                "100,50,500,2,0,L|220:50,2,120\n180,120,800,1,0\n240,180,1200,1,0\n10,10,1500,1,0",
            );
            let curve = PpTimeline::build(&raw, &replay, &j, &cancel).unwrap();
            let end = j.at(replay.last_ms);
            assert!(end.max_combo > end.combo);
            let mut state = ScoreState::new();
            state.n300 = end.great;
            state.n100 = end.ok;
            state.n50 = end.meh;
            state.misses = end.miss;
            state.max_combo = end.max_combo;
            // 4 个刻度和 1 次折返均命中，尾判丢失。CL 滑条头额外计入大刻度。
            state.osu_large_tick_hits = if classic { 6 } else { 5 };
            let map = Beatmap::from_bytes(&raw).unwrap();
            let expected = Performance::new(&map)
                .difficulty(
                    Difficulty::new()
                        .mods(game_mods(0, &replay.mods).unwrap())
                        .lazer(true),
                )
                .state(state)
                .calculate();
            let stars = curve.stars_at(replay.last_ms).unwrap();
            assert!((stars - expected.stars() as f32).abs() < 1e-3);
            assert_eq!(curve.stars_at(600.), None);
            let expected = expected.pp() as f32;
            let last = curve.at(replay.last_ms).unwrap();
            assert!(
                (last - expected).abs() < 1e-3,
                "{classic} {last} {expected}"
            );
            assert_eq!(curve.at(600.), Some(0.));
            assert_eq!(curve.points.len(), 4);
            assert!(curve.peak().unwrap() >= last);
            assert_eq!(curve.at(800.), curve.at(1050.));
            assert_eq!(curve.at(replay.last_ms), Some(last));
            replay.recorded = Default::default();
            replay.score = 0;
            replay.max_combo = 0;
            let blind = PpTimeline::build(&raw, &replay, &j, &cancel).unwrap();
            assert_eq!(curve.points, blind.points);
        }
    }

    #[test]
    #[ignore = "合成一万六千个物件，验证多面板和反复回拖复用主局曲线"]
    fn local_primary_pp_cache() -> Result<()> {
        use std::fmt::Write;
        let mut objects = String::new();
        let mut frames = String::from("0|100|50|0,");
        for i in 0..MAX_OBJECTS {
            let (x, y) = (96 + 64 * (i % 6), 72 + 60 * (i % 5));
            writeln!(objects, "{x},{y},{},1,0", 500 + i * 150)?;
            write!(
                frames,
                "{}|{x}|{y}|1,40|{x}|{y}|0,",
                if i == 0 { 500 } else { 110 }
            )?;
        }
        frames.push_str("600|256|192|0,");
        let r = Replay::parse(&crate::replay::test_frames_osr(&"b".repeat(32), &frames))?;
        let (raw, j) = trace(&r, &objects);
        assert_eq!(j.objects.len(), MAX_OBJECTS);
        let cache = TimelineCache::default();
        let flag = AtomicBool::new(false);
        let start = std::time::Instant::now();
        let first = cache.resolve(&flag, || PpTimeline::build(&raw, &r, &j, &flag))?;
        let build = start.elapsed();
        let bytes = first.points.capacity() * std::mem::size_of::<(f32, f32, f32)>();
        assert!(first.peak().is_some() && first.points.len() <= MAX_SAMPLES);
        let start = std::time::Instant::now();
        for i in (0..100_000).rev() {
            let timeline = cache.resolve(&flag, || panic!("主局曲线重复计算"))?;
            let at = i as f32 * r.last_ms / 100_000.;
            assert!(timeline.at(at).is_some() && Arc::ptr_eq(&first, &timeline));
        }
        println!(
            "build {build:?}, 100k reads {:?}, {} samples, {bytes} B",
            start.elapsed(),
            first.points.len()
        );
        Ok(())
    }

    #[test]
    fn sparse_sampling_keeps_last_complete_prefix_after_early_end() {
        let mut replay = replay();
        replay.last_ms = 40_000.;
        let mut objects = String::new();
        for i in 0..600 {
            objects.push_str(&format!("100,50,{},1,0\n", 500 + i * 100));
        }
        let (raw, j) = trace(&replay, &objects);
        let curve = PpTimeline::build(&raw, &replay, &j, &AtomicBool::new(false)).unwrap();
        assert!(!curve.points.is_empty() && curve.points.len() <= MAX_SAMPLES);
        assert!(curve.points.windows(2).all(|pair| pair[0].0 < pair[1].0));
        assert_eq!(curve.points.last().unwrap().0, j.events.last().unwrap().ms);
        assert!(curve.points.last().unwrap().0 <= replay.last_ms);
    }

    #[test]
    fn unseen_slider_cannot_force_expansion_after_failure() {
        let map = Beatmap::from_bytes(b"osu file format v14\n[Difficulty]\nSliderMultiplier:1\nSliderTickRate:4\n[HitObjects]\n100,50,500,1,0\n180,120,6000,2,0,L|220:50,1000,5000\n").unwrap();
        assert_eq!(map.hit_objects.len(), 2);
        assert!(!within_budget(&map));
    }

    #[test]
    fn optional_estimate_degrades_without_aborting_replay_but_respects_cancellation() {
        let mut replay = replay();
        let (raw, j) = trace(&replay, "100,50,500,1,0");
        let cancel = AtomicBool::new(false);
        assert!(
            PpTimeline::build(b"invalid", &replay, &j, &cancel)
                .unwrap()
                .peak()
                .is_none()
        );
        for acronym in ["WU", "AS", "WD", "RX"] {
            replay.mods = vec![json!({"acronym":acronym})];
            let curve = PpTimeline::build(&raw, &replay, &j, &cancel).unwrap();
            assert_eq!(curve.peak(), None);
            assert_eq!(curve.at(1000.), None);
        }
        cancel.store(true, Ordering::Relaxed);
        assert!(PpTimeline::build(&raw, &replay, &j, &cancel).is_err());
    }
}
