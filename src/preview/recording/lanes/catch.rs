//! 水果与大水滴影响连击。小水滴另行核对，不混入 Miss 跳转。
mod objects;
use super::{
    Beatmap, Replay, judgement, pp,
    scoring::{CatchTotals, Kind as ScoreKind, Trace},
};
use anyhow::{Result, ensure};
use objects::Kind;
use rosu_map::section::hit_objects::HitObjectKind;
use std::sync::atomic::{AtomicBool, Ordering};

pub(crate) struct Target {
    pub at: f32,
    pub x: f32,
    pub droplet: bool,
    pub missed: bool,
}

pub(crate) struct Counts {
    pub fruits: u32,
    pub droplets: u32,
    pub tiny: u32,
    pub missed: u32,
    pub tiny_missed: u32,
}

pub(crate) fn statistics(replay: &Replay) -> Counts {
    let s = &replay.recorded;
    // lazer 的扩展区按大小分别记录，旧头部用 100、50、喝以及合并的 Miss。
    let extended = s.large_tick_hit | s.large_tick_miss | s.small_tick_hit | s.small_tick_miss != 0;
    Counts {
        fruits: s.great,
        droplets: if extended { s.large_tick_hit } else { s.ok },
        tiny: if extended { s.small_tick_hit } else { s.meh },
        missed: s.miss.saturating_add(s.large_tick_miss),
        tiny_missed: if extended { s.small_tick_miss } else { s.good },
    }
}

fn half_width(cs: f32) -> f32 {
    let scale = (1. - f64::from(0.7_f32) * ((f64::from(cs) - 5.) / 5.)) as f32;
    106.75 * scale * 0.8 * 0.5
}

pub(super) struct Verified {
    pub targets: Vec<Target>,
    pub bananas: Option<Box<[(f32, f32)]>>,
    pub tiny: [Vec<f32>; 2],
    pub tiny_complete: bool,
    pub score_events: Option<Trace>,
}

struct Layout {
    hard_rock: bool,
    radius: f32,
    mirror: bool,
}

impl Layout {
    fn new(cs: f32, replay: &Replay) -> Option<Self> {
        if !(0.0..=10.).contains(&cs) {
            return None;
        }
        let mut adjusted = None;
        let mut mirror = false;
        let mut hard_rock = false;
        for m in &replay.mods {
            let value = match m["acronym"].as_str()? {
                "WU" | "WD" if replay.is_lazer && replay.is_variable() => continue,
                "CL" | "NM" | "NF" | "HD" | "FL" | "SD" | "PF" | "DT" | "NC" | "HT" | "DC" => {
                    continue;
                }
                "MR" if !mirror => {
                    mirror = true;
                    continue;
                }
                "EZ" => cs * 0.5,
                "HR" => {
                    hard_rock = true;
                    (cs * 1.3).min(10.)
                }
                "DA" if replay.is_lazer => {
                    let settings = &m["settings"];
                    if !settings["hard_rock_offsets"].is_null() {
                        hard_rock = settings["hard_rock_offsets"].as_bool()?;
                    }
                    super::da_value(settings, "circle_size", cs, 0.0..=11.0)?
                }
                _ => return None,
            };
            if adjusted.replace(value).is_some() {
                return None;
            }
        }
        Some(Self {
            radius: half_width(adjusted.unwrap_or(cs)),
            mirror,
            hard_rock,
        })
    }
}

// DrawableCatchHitObject 在首个到达目标时刻的更新里判断位置。录像中的位置可能
// 正好来自该次更新，也可能只来自它前后的移动帧。插值结果若与相邻的实际位置
// 跨过接取边界，仅凭总数无法排除两个漏接标记互换，宁可只显示原始移动轨迹。
fn missed_at(
    frames: &[crate::replay::Frame],
    at: f32,
    x: f32,
    radius: f32,
    replay: &Replay,
) -> Option<bool> {
    let side = |p: f32| {
        (0.0..=512.).contains(&p).then_some(if x < p - radius {
            -1
        } else if x > p + radius {
            1
        } else {
            0
        })
    };
    let mut index = frames.partition_point(|f| f.ms < at);
    let mut sample = at;
    // lazer 会在 NewResult 时额外录帧，保存时将绝对时间舍入到整数毫秒。
    // 例如 80002.18 ms 的落点可能记录在 80002，下一帧已经在冲向别的水果。
    // 只调整取样位置，判定和片段的谱面时钟仍然保留原来的小数。
    if replay.is_lazer
        && !replay.sparse_judgements
        && index > 0
        && let prev = &frames[index - 1]
        && prev.ms == at.round_ties_even()
        && let Some(next) = frames.get(index)
        && let Some(rate) = replay.constant_rate_between(prev.ms, next.ms)
        && next.ms <= replay.advance(at, 20.) + 1.
        && (next.ms - prev.ms + 1. >= crate::replay::Frame::sample_interval(rate)
            || (index >= 2
                && prev.forced_after(&frames[index - 2], rate)
                && !next.forced_after(prev, rate)))
    {
        sample = prev.ms;
        index = if index >= 2 && frames[index - 2].ms == sample {
            frames[..index].partition_point(|f| f.ms < sample)
        } else {
            index - 1
        };
    }
    let end = frames.get(index)?;
    let side_end = side(end.x)?;
    if end.ms == sample {
        // 同一毫秒可能保留多个按键变化，不能用最后一条位置覆盖已经发生的接取。
        if frames.get(index + 1).is_some_and(|next| next.ms == sample) {
            let last = frames.partition_point(|f| f.ms <= sample);
            // 异常密集的重复时间戳不能让每个目标都重新扫描大量帧。
            if last - index > 32
                || frames[index + 1..last]
                    .iter()
                    .any(|f| side(f.x) != Some(side_end))
            {
                return None;
            }
        }
        return Some(side_end != 0);
    }
    let start = frames.get(index.checked_sub(1)?)?;
    side(start.x)?;
    let interpolate = |time| start.x + (time - start.ms) / (end.ms - start.ms) * (end.x - start.x);
    let expected = side(interpolate(at))?;
    // 单次推进上限按 60 Hz 的 1.2 帧估计，并留出导出时间的毫秒舍入误差。
    // 稀疏旧录像的整个插值区间可能长达数秒，不直接以远处的下一帧当成落点。
    let latest = replay.advance(at, 20.) + 1.;
    let possible = if end.ms <= latest {
        side_end
    } else {
        side(interpolate(latest))?
    };
    (possible == expected).then_some(expected != 0)
}

pub(super) fn evaluate(
    map: &Beatmap,
    replay: &Replay,
    cancel: &AtomicBool,
) -> Result<Option<Verified>> {
    ensure!(!cancel.load(Ordering::Acquire), "已取消接取核对");
    if replay.is_variable() && map.mode as u8 != 2 {
        return Ok(None);
    }
    if !(1..=pp::MAX_OBJECTS).contains(&map.hit_objects.len()) {
        return Ok(None);
    }
    let Some(layout) = Layout::new(map.circle_size, replay) else {
        return Ok(None);
    };
    let until = super::judgement::scoring_end(replay);
    // 短录像和减速尾帧本身无法证明何时停止判定。只接受有归零记录且其后
    // 仍在录帧的失败，NF 和只有推算时刻的录像沿用原来的核对范围。
    let failure = replay.health().last().and_then(|&(ms, hp)| {
        (hp == 0. && ms > 0. && ms.ceil() == until && until < replay.last_ms).then_some(ms)
    });
    let mut result = scan(map, replay, cancel, &layout, until, failure);
    if result.is_err() && failure.is_some() && !cancel.load(Ordering::Relaxed) {
        // 未游玩区间也可能有异常长的果汁流或香蕉雨。整图展开失败时，
        // 放弃分数，仍按原预算核对失败前的接取，避免后面的坏数据抹掉前缀。
        result = scan(map, replay, cancel, &layout, until, None);
    }
    ensure!(!cancel.load(Ordering::Relaxed), "已取消接取核对");
    Ok(result.unwrap_or_default())
}

fn scan(
    map: &Beatmap,
    replay: &Replay,
    cancel: &AtomicBool,
    layout: &Layout,
    until: f32,
    failure: Option<f32>,
) -> Result<Option<Verified>> {
    let counts = statistics(replay);
    let r = &replay.recorded;
    let extended = r.large_tick_hit | r.large_tick_miss | r.small_tick_hit | r.small_tick_miss != 0;
    let stable =
        !replay.is_lazer && !replay.has_statistics && !extended && matches!(map.mode as u8, 0 | 2);
    let current = map.mode as u8 == 2 && super::scoring::supports_native(replay);
    let mut can_score = replay.mode == 2
        && (stable || current)
        && (until == replay.last_ms || failure.is_some())
        && (r.perfect | r.small_bonus | r.slider_tail_hit) == 0
        && (!extended || (r.ok | r.meh | r.good) == 0);
    // 旧头部没有香蕉奖励字段。零次奖励与未提供奖励统计必须区分开来。
    let check_bananas = current && can_score && replay.has_statistics;
    let include_suffix = can_score && failure.is_some();
    let mut bananas = Vec::new();
    let mut saw_shower = false;
    let frames = replay.frames();
    let frames = &frames[..frames.partition_point(|f| f.ms <= until)];
    let check_tiny =
        (1..=pp::MAX_NODES as u32).contains(&counts.tiny.saturating_add(counts.tiny_missed));
    let mut tiny_ok = check_tiny;
    let mut saw_tiny = false;
    let mut tiny = [Vec::new(), Vec::new()];
    let mut targets = Vec::new();
    let mut totals = CatchTotals::default();
    // 原谱物件数加展开后的落点数作为保守上界，包含整场香蕉雨中的漏接。
    let mut nodes = map.hit_objects.len();
    let mut main_nodes = 0;
    let mut hits = [0u32; 2];
    let mut misses = [0u32; 2];
    let add = |at: f32, x: f32, kind: Kind| -> Result<()> {
        // HR 或小水滴需要沿用随机序列，重叠果汁流可能遍历到录像结束之后。
        // 这些水果和水滴即使不进分母、不分配目标，也要占用整图的展开预算。
        // 香蕉和小水滴另由 Offsets::reserve 在生成前统一限量。
        if matches!(kind, Kind::Fruit | Kind::Droplet) {
            ensure!(main_nodes < pp::MAX_NODES, "接取点过多");
            main_nodes += 1;
        }
        if at > until && !include_suffix {
            can_score = false;
            return Ok(());
        }
        // 满分按整张谱的父子顺序累加。重叠的果汁流不能用接取顺序作为分母。
        // 未游玩部分只记入分母和预算，不查位置，也不分配事件。
        nodes += 1;
        if (current && can_score) || include_suffix {
            ensure!(at.is_finite(), "接取时刻异常");
            totals.add(match kind {
                Kind::Fruit => ScoreKind::Fruit,
                Kind::Droplet => ScoreKind::Droplet,
                Kind::Tiny => ScoreKind::Tiny,
                Kind::Banana => ScoreKind::Banana,
            });
        }
        if at > until {
            return Ok(());
        }
        // scoring_end 为兼容旧时间图向上取整。这一毫秒内的边界不据此猜测。
        can_score &= failure.is_none_or(|ms| at <= ms);
        can_score &= x.is_finite() && (replay.first_ms..=until).contains(&at);
        // MR 作用于最终落点，录像中的移动路径已经是玩家实际位置。
        let x = if layout.mirror { 512. - x } else { x }.clamp(0., 512.);
        if kind == Kind::Banana {
            saw_shower = true;
            can_score &= check_bananas;
            if can_score {
                match missed_at(frames, at, x, layout.radius, replay) {
                    Some(false) => {
                        // 提前超过可核对的总数就停止保留落点，继续推进后续随机序列。
                        if bananas.len() < (r.large_bonus as usize).min(super::scoring::MAX_STEPS) {
                            bananas.push((at, x));
                        } else {
                            bananas = Vec::new();
                            can_score = false;
                        }
                    }
                    Some(true) => {}
                    None => can_score = false,
                }
            }
            return Ok(());
        }
        if kind == Kind::Tiny {
            saw_tiny = true;
            can_score &= check_tiny;
            if tiny_ok {
                match missed_at(frames, at, x, layout.radius, replay) {
                    Some(missed)
                        if x.is_finite() && (replay.first_ms..=replay.last_ms).contains(&at) =>
                    {
                        tiny[usize::from(missed)].push(at)
                    }
                    _ => tiny_ok = false,
                }
            }
            return Ok(());
        }
        let droplet = kind == Kind::Droplet;
        ensure!(
            at.is_finite() && x.is_finite() && (replay.first_ms..=replay.last_ms).contains(&at),
            "接取时刻不在录像内"
        );
        if targets.len().is_multiple_of(1024) {
            ensure!(!cancel.load(Ordering::Relaxed), "已取消接取核对");
        }
        let Some(missed) = missed_at(frames, at, x, layout.radius, replay) else {
            anyhow::bail!("录像位置不足以确定接取结果")
        };
        let index = usize::from(droplet);
        if missed {
            misses[index] += 1;
        } else {
            hits[index] += 1;
        }
        targets.push(Target {
            at,
            x,
            droplet,
            missed,
        });
        Ok(())
    };
    let complete = objects::walk(
        map,
        layout.hard_rock,
        check_tiny || include_suffix,
        check_bananas || include_suffix,
        if include_suffix { f32::INFINITY } else { until },
        cancel,
        add,
    )?;
    ensure!(!cancel.load(Ordering::Relaxed), "已取消接取核对");
    if targets.is_empty()
        || hits != [counts.fruits, counts.droplets]
        || misses[0] + misses[1] != counts.missed
    {
        return Ok(None);
    }
    if extended && misses != [r.miss, r.large_tick_miss] {
        return Ok(None);
    }
    targets.sort_unstable_by(|a, b| a.at.total_cmp(&b.at));
    ensure!(!cancel.load(Ordering::Relaxed), "已取消接取核对");
    // 少一个时间点或有任何落点跨过接取边界，都只放弃小水滴统计。
    let tiny_verified = tiny_ok
        && tiny[0].len() == counts.tiny as usize
        && tiny[1].len() == counts.tiny_missed as usize;
    if tiny_verified {
        for times in &mut tiny {
            times.sort_unstable_by(f32::total_cmp);
        }
    } else {
        tiny = Default::default();
        can_score &= counts.tiny == 0 && counts.tiny_missed == 0;
    }
    ensure!(!cancel.load(Ordering::Relaxed), "已取消接取核对");
    let score_events = if can_score
        && complete
        && bananas.len() == r.large_bonus as usize
        // 旧头部合并记录水果和大水滴漏接，前面已核验两者之和。
        && (stable || misses == [r.miss, r.large_tick_miss])
    {
        score_trace(&targets, &tiny, &bananas, totals, cancel)?.map(|t| t.with_nodes(nodes))
    } else {
        None
    };
    // 只记录接住的香蕉。漏接不影响连击或准确率，不能混到主物件和 Miss 列表里。
    // 每个落点保留时间和横坐标。重叠香蕉雨按时间排好，回拖时直接二分取可见区间。
    let bananas = (check_bananas && saw_shower && score_events.is_some()).then(|| {
        bananas.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        bananas.into_boxed_slice()
    });
    ensure!(!cancel.load(Ordering::Relaxed), "已取消接取核对");
    Ok(Some(Verified {
        targets,
        bananas,
        tiny,
        // walk 在漏掉小水滴生成时会返回不完整。只有确实没有小水滴或
        // 命中与漏接都能核对时，才能把主物件和小水滴放在同一个分母里。
        tiny_complete: tiny_verified
            || (complete && !saw_tiny && counts.tiny == 0 && counts.tiny_missed == 0),
        score_events,
    }))
}

fn score_trace(
    targets: &[Target],
    tiny: &[Vec<f32>; 2],
    bananas: &[(f32, f32)],
    totals: CatchTotals,
    cancel: &AtomicBool,
) -> Result<Option<Trace>> {
    // 接取没有按键时间偏差，以已核对的位置对应的谱面落点为时刻。
    // 同时刻多个影响连击的目标若判定不同，录像无法证明其先后。
    let events = targets.len() + tiny[0].len() + tiny[1].len() + bananas.len();
    if events > super::scoring::MAX_STEPS {
        return Ok(None);
    }
    let mut trace = Trace::new(targets.len());
    trace.catch_totals = Some(totals);
    trace.events.reserve_exact(events);
    for (i, target) in targets.iter().enumerate() {
        if i.is_multiple_of(1024) {
            ensure!(!cancel.load(Ordering::Relaxed), "已取消接取核对");
        }
        if i > 0 {
            let prev = &targets[i - 1];
            if prev.at == target.at
                && (prev.missed != target.missed || prev.droplet != target.droplet)
            {
                return Ok(None);
            }
        }
        let kind = match (target.droplet, target.missed) {
            (false, false) => ScoreKind::Fruit,
            (false, true) => ScoreKind::FruitMiss,
            (true, false) => ScoreKind::Droplet,
            (true, true) => ScoreKind::DropletMiss,
        };
        trace.add(target.at, target.at, kind);
    }
    let extras = tiny[0]
        .iter()
        .map(|&at| (at, ScoreKind::Tiny))
        .chain(tiny[1].iter().map(|&at| (at, ScoreKind::TinyMiss)))
        .chain(bananas.iter().map(|&(at, _)| (at, ScoreKind::Banana)));
    for (i, (at, kind)) in extras.enumerate() {
        if i.is_multiple_of(1024) {
            ensure!(!cancel.load(Ordering::Relaxed), "已取消接取核对");
        }
        trace.add(at, at, kind);
    }
    // 分数事件由公共计分器按时间归并，此处无需再次排序或复制。
    Ok((trace.events.len() == events).then_some(trace))
}

#[cfg(test)]
mod tests {
    use super::super::scoring::weight;
    use super::*;
    use crate::profile::Judgments;
    use serde_json::json;

    const STILL: &str = "0|100|0|0,3000|100|0|0,";

    fn chart(mode: u8, objects: &str) -> Beatmap {
        format!(
            "osu file format v14\n[General]\nMode:{mode}\n[Difficulty]\nCircleSize:5\nSliderMultiplier:1\nSliderTickRate:1\n[TimingPoints]\n0,200,4,1,0,100,1,0\n[HitObjects]\n{objects}\n"
        ).parse().unwrap()
    }

    fn replay(frames: &str, statistics: Judgments) -> Replay {
        let mut bytes = crate::replay::test_frames_osr(&"2".repeat(32), frames);
        bytes[0] = 2;
        let mut r = Replay::for_mode(&bytes, 2, &AtomicBool::new(false)).unwrap();
        r.recorded = statistics;
        r.has_statistics = true;
        r
    }

    fn verify(map: &Beatmap, replay: &Replay) -> Verified {
        evaluate(map, replay, &AtomicBool::new(false))
            .unwrap()
            .unwrap()
    }

    #[test]
    fn fractional_fruit_uses_the_rounded_judgement_frame_without_shifting_the_target() {
        let play = |raw| replay(raw, Judgments::default());
        let outcome = |r: &Replay, at| missed_at(r.frames(), at, 100., 40., r);
        let mut r = play("0|100|0|0,985|100|0|0,15|100|0|0,17|220|0|0,17|320|0|0,");
        assert_eq!(outcome(&r, 1000.25), Some(false));
        assert_eq!(outcome(&r, 1000.75), None);
        r.sparse_judgements = true;
        assert_eq!(outcome(&r, 1000.25), None);
        let missing = play("0|100|0|0,1000|140|0|0,200|260|0|0,");
        assert_eq!(outcome(&missing, 1000.25), Some(true));
        let conflict = play("0|100|0|0,1000|180|0|0,0|100|0|0,17|200|0|0,");
        assert_eq!(outcome(&conflict, 1000.25), None);
        let later = play("0|100|0|0,1000|100|0|0,1|170|0|0,");
        assert_eq!(outcome(&later, 1000.25), None);
    }

    #[test]
    fn stable_counts_droplet_misses_without_breaking_combo_on_a_tiny_miss() {
        let play = |map: &Beatmap, r: &Replay| {
            super::super::Inputs::new(map, &[], r, &AtomicBool::new(false)).unwrap()
        };
        let map = chart(
            2,
            "100,192,500,1,0\n100,192,1000,2,0,L|300:192,1,200\n0,192,2000,2,0,L|200:192,1,200",
        );
        let mut r = replay(
            STILL,
            Judgments {
                great: 2,
                ok: 1,
                meh: 3,
                good: 1,
                miss: 4,
                ..Default::default()
            },
        );
        r.has_statistics = false;
        r.is_lazer = false;
        r.version = 20220829;
        r.max_combo = 2;
        r.score = 730;
        let data = play(&map, &r);
        for (t, combo, points) in [
            (2400., 0, 730),
            (2200., 1, 720),
            (1100., 2, 610),
            (1200., 0, 610),
            (2100., 0, 620),
            (2282., 1, 730),
        ] {
            assert_eq!(data.score_at(t), Some((combo, points)));
        }
        r.score += 1;
        let hidden = play(&map, &r);
        assert_eq!(hidden.score_at(2200.), None);
        assert_eq!(hidden.verified_combo(2200.), Some(1));
        assert_eq!(hidden.verified_combo(1100.), Some(2));
        r.max_combo += 1;
        assert_eq!(play(&map, &r).verified_combo(1100.), None);
    }

    #[test]
    fn legacy_catch_does_not_infer_banana_counts_or_simultaneous_hit_order() {
        let mut r = replay(
            STILL,
            Judgments {
                great: 1,
                ..Default::default()
            },
        );
        r.has_statistics = false;
        r.is_lazer = false;
        r.version = 20220829;
        r.max_combo = 1;
        r.score = 300;
        let map = chart(2, "100,192,500,1,0\n256,192,1000,8,0,2000");
        let data = super::super::Inputs::new(&map, &[], &r, &AtomicBool::new(false)).unwrap();
        assert!(data.checked && data.score_at(500.).is_none());
        assert_eq!(data.verified_combo(500.), Some(1));
        r.recorded.miss = 1;
        let ambiguous = chart(2, "100,192,500,1,0\n300,192,500,1,0");
        let data = super::super::Inputs::new(&ambiguous, &[], &r, &AtomicBool::new(false)).unwrap();
        assert_eq!(data.score_at(500.), None);
        assert_eq!(data.verified_combo(500.), None);
    }

    #[test]
    fn stream_events_cover_all_six_results_without_using_score_or_combo() {
        use ScoreKind::*;
        let map = chart(
            2,
            "100,192,500,1,0\n100,192,1000,2,0,L|300:192,1,200\n0,192,2000,2,0,L|200:192,1,200",
        );
        let mut r = replay(
            STILL,
            Judgments {
                great: 2,
                miss: 3,
                large_tick_hit: 1,
                large_tick_miss: 1,
                small_tick_hit: 3,
                small_tick_miss: 1,
                ..Default::default()
            },
        );
        let v = verify(&map, &r);
        assert_eq!(v.targets.len(), 7);
        let trace = v.score_events.unwrap();
        let mut events = trace
            .events
            .iter()
            .map(|e| {
                assert_eq!(e.at, e.target);
                (e.at, e.kind)
            })
            .collect::<Vec<_>>();
        events.sort_by(|a, b| a.0.total_cmp(&b.0));
        assert_eq!(
            events,
            [
                (500., Fruit),
                (1000., Fruit),
                (1100., Tiny),
                (1200., DropletMiss),
                (1282., TinyMiss),
                (1400., FruitMiss),
                (2000., FruitMiss),
                (2100., Tiny),
                (2200., Droplet),
                (2282., Tiny),
                (2400., FruitMiss),
            ]
        );
        r.max_combo = 0;
        r.score = 0;
        assert_eq!(verify(&map, &r).score_events.unwrap().events, trace.events);
        for (hit, miss) in [(4, 0), (0, 0), (u32::MAX, 1)] {
            r.recorded.small_tick_hit = hit;
            r.recorded.small_tick_miss = miss;
            let v = verify(&map, &r);
            assert!(v.score_events.is_none() && v.tiny.iter().all(Vec::is_empty));
            assert_eq!(v.targets.len(), 7);
        }
    }

    #[test]
    fn overlapping_streams_keep_tree_order_for_max_and_time_order_for_play() {
        let map = |start| {
            chart(
                2,
                &format!(
                    "100,192,500,1,0\n200,192,1000,2,0,L|400:192,1,200\n200,192,{start},2,0,L|400:192,1,200"
                ),
            )
        };
        let r = replay(
            STILL,
            Judgments {
                great: 1,
                miss: 4,
                large_tick_miss: 2,
                small_tick_miss: 4,
                ..Default::default()
            },
        );
        let verified = verify(&map(1150), &r);
        let trace = verified.score_events.unwrap();
        let max = |values: [f64; 7]| {
            values
                .into_iter()
                .enumerate()
                .map(|(i, v)| v * weight(i as u32 + 1))
                .sum::<f64>()
        };
        let by_time = verified
            .targets
            .iter()
            .map(|t| if t.droplet { 100. } else { 300. })
            .collect::<Vec<_>>();
        assert_eq!(by_time, [300., 300., 300., 100., 100., 300., 300.]);
        let totals = trace.catch_totals.unwrap();
        assert_ne!(totals.max, max(by_time.try_into().unwrap()));
        assert_eq!(totals.max, max([300., 300., 100., 300., 300., 100., 300.]));
        // 水果恰好与大水滴同时落下，无法区分连击先后，仍只保留原回放。
        let tied = verify(&map(1200), &r);
        assert_eq!(tied.targets.len(), 7);
        assert!(tied.score_events.is_none());
    }

    #[test]
    fn banana_bonus_requires_unambiguous_hits_and_extended_statistics() {
        let map = chart(2, "66,192,500,1,0\n256,192,1000,8,0,1300");
        let mut r = replay(
            "0|446|0|0,3000|446|0|0,",
            Judgments {
                great: 1,
                large_bonus: 1,
                ..Default::default()
            },
        );
        r.mods = vec![json!({"acronym":"HR"}), json!({"acronym":"MR"})];
        let v = verify(&map, &r);
        assert_eq!(v.targets.len(), 1);
        let hits = v.bananas.as_deref().unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].0, 1000.);
        assert!((hits[0].1 - 446.449).abs() < 0.01);
        let events = v.score_events.unwrap().events;
        assert_eq!(events.len(), 2);
        assert_eq!((events[1].at, events[1].kind), (1000., ScoreKind::Banana));
        r.recorded.large_bonus = 0;
        let wrong = verify(&map, &r);
        assert!(wrong.score_events.is_none() && wrong.bananas.is_none());
        // 不知道是否记录了香蕉时，即便推算恰好为零也不能把旧头部当作核对证据。
        let mut r = replay(
            "0|256|0|0,3000|256|0|0,",
            Judgments {
                miss: 1,
                ..Default::default()
            },
        );
        let empty = verify(&map, &r);
        assert_eq!(empty.score_events.unwrap().events.len(), 1);
        assert!(empty.bananas.unwrap().is_empty());
        r.has_statistics = false;
        let unknown = verify(&map, &r);
        assert!(unknown.score_events.is_none() && unknown.bananas.is_none());
        let r = replay(
            "0|100|0|0,999|100|0|0,10|150|0|0,1991|150|0|0,",
            Judgments {
                great: 1,
                large_bonus: 1,
                ..Default::default()
            },
        );
        assert!(verify(&map, &r).score_events.is_none());
    }

    #[test]
    fn overlapping_showers_keep_their_time_order_and_do_not_add_misses() {
        let map = chart(
            2,
            "150,192,500,1,0\n256,192,1000,8,0,1300\n256,192,1010,8,0,1310",
        );
        let r = replay(
            "0|150|0|0,3000|150|0|0,",
            Judgments {
                great: 1,
                large_bonus: 3,
                ..Default::default()
            },
        );
        let cancel = AtomicBool::new(false);
        let input = super::super::Inputs::new(&map, &[], &r, &cancel).unwrap();
        assert_eq!(input.next_banana(0.), Some(1010.));
        assert_eq!(input.next_banana(1010.), Some(1150.));
        assert_eq!(input.next_banana(1150.), Some(1300.));
        assert_eq!(input.next_banana(1300.), Some(1010.));
        assert_eq!(input.bananas_between(1010., 1150.).unwrap().len(), 2);
        assert!(input.bananas_between(1300., 1010.).is_none());
        assert!(input.bananas_between(f32::NAN, 1010.).is_none());
        assert!(input.missed.is_empty());
        assert_eq!(input.progress(1500.), Some(([0, 1, 0, 0, 0, 0], 1)));
    }

    #[test]
    #[ignore = "合成约十万颗香蕉，连续回拖和反向区间查询，核对索引和释放"]
    fn local_banana_pressure() {
        use std::{fmt::Write as _, sync::Arc, time::Instant};
        let mut raw = String::from("100,192,500,1,0\n");
        for i in 0..96 {
            let start = 1000 + i * 66000;
            writeln!(raw, "256,192,{start},8,0,{}", start + 65536).unwrap();
        }
        let map = chart(2, &raw);
        let cancel = AtomicBool::new(false);
        let mut frames = String::from("0|100|0|0,500|100|0|0,");
        let mut previous = 500;
        let mut count = 0;
        objects::walk(
            &map,
            false,
            false,
            true,
            f32::INFINITY,
            &cancel,
            |at, x, kind| {
                if kind == Kind::Banana {
                    write!(frames, "{}|{x:.2}|0|0,", at as u32 - previous).unwrap();
                    previous = at as u32;
                    count += 1;
                }
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(count, 96 * 1025);
        frames.push_str("500|100|0|0,");
        let r = replay(
            &frames,
            Judgments {
                great: 1,
                large_bonus: count,
                ..Default::default()
            },
        );
        let start = Instant::now();
        let input = Arc::new(super::super::Inputs::new(&map, &[], &r, &cancel).unwrap());
        let build = start.elapsed();
        let hits = input.bananas_between(0., r.last_ms).unwrap();
        assert_eq!(hits.len(), count as usize);
        let bytes = std::mem::size_of_val(hits);
        assert_eq!(bytes, 8 * count as usize);
        let start = Instant::now();
        for (i, &(at, _)) in hits.iter().enumerate().rev() {
            assert_eq!(input.bananas_between(0., at).unwrap().len(), i + 1);
            assert_eq!(input.next_banana(at), Some(hits[(i + 1) % hits.len()].0));
            assert!(input.bananas_between(at - 2000., at + 2000.).unwrap().len() <= 63);
        }
        println!(
            "{count} 处，建表 {build:?}，落点 {bytes} B，倒序查询 {:?}",
            start.elapsed()
        );
        let weak = Arc::downgrade(&input);
        drop(input);
        assert!(weak.upgrade().is_none());
    }

    #[test]
    fn failed_in_a_stream_uses_full_map_totals_and_only_proven_events() {
        use ScoreKind::*;
        let map = chart(
            2,
            "100,192,500,1,0\n100,192,1000,2,0,L|300:192,1,200\n0,192,2000,2,0,L|200:192,1,200",
        );
        let mut r = replay(
            "0|100|0|0,1200|100|0|0,1800|100|0|0,",
            Judgments {
                great: 2,
                large_tick_miss: 1,
                small_tick_hit: 1,
                ..Default::default()
            },
        );
        r.test_failure(1200.);
        let verified = verify(&map, &r);
        assert_eq!(verified.targets.len(), 3);
        assert_eq!(verified.tiny[0], [1100.]);
        let trace = verified.score_events.unwrap();
        let totals = trace.catch_totals.unwrap();
        assert_eq!((totals.fruits, totals.main, totals.tiny), (5, 7, 4));
        let max = [300., 300., 100., 300., 300., 100., 300.]
            .into_iter()
            .enumerate()
            .map(|(i, v)| v * weight(i as u32 + 1))
            .sum::<f64>();
        assert_eq!(totals.max, max);
        let mut events = trace
            .events
            .iter()
            .map(|e| (e.at, e.kind))
            .collect::<Vec<_>>();
        events.sort_by(|a, b| a.0.total_cmp(&b.0));
        assert_eq!(
            events,
            [
                (500., Fruit),
                (1000., Fruit),
                (1100., Tiny),
                (1200., DropletMiss)
            ]
        );
        let timeline = trace
            .finish(&map, &r, None, &AtomicBool::new(false))
            .unwrap()
            .unwrap();
        assert_eq!(timeline.at(500.), (1, 78_164));
        assert_eq!(timeline.at(1000.), (2, 156_327));
        assert_eq!(timeline.at(1100.), (2, 200_771));
        assert_eq!(timeline.at(1200.), (0, 200_771));
        assert_eq!(timeline.at(r.last_ms), timeline.at(1200.));
        // 向上取整后的同毫秒落点不可靠，或实际前缀内的小水滴统计缺失。
        r.test_failure(1199.5);
        assert!(verify(&map, &r).score_events.is_none());
        r.test_failure(1200.);
        r.recorded.small_tick_hit = 0;
        let v = verify(&map, &r);
        assert_eq!(v.targets.len(), 3);
        assert!(v.score_events.is_none());
    }

    #[test]
    fn failed_during_shower_checks_only_played_bananas() {
        let map = chart(
            2,
            "100,192,500,1,0\n256,192,1000,8,0,1300\n300,192,1100,1,0\n100,192,2000,1,0",
        );
        let mut r = replay(
            "0|106|0|0,1100|106|0|0,1900|106|0|0,",
            Judgments {
                great: 1,
                miss: 1,
                large_bonus: 1,
                ..Default::default()
            },
        );
        r.test_failure(1100.);
        // 首尾两颗均在接取范围内，最后一颗落在失败动画内。
        let verified = verify(&map, &r);
        let hits = verified.bananas.unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].0, 1000.);
        let trace = verified.score_events.unwrap();
        assert_eq!(trace.catch_totals.unwrap().main, 3);
        assert_eq!(trace.events.len(), 3);
        assert!(
            trace
                .events
                .iter()
                .any(|e| e.kind == ScoreKind::Banana && e.at == 1000.)
        );
        assert!(trace.events.iter().all(|e| e.at <= 1100.));
        r.recorded.large_bonus = 2;
        assert!(verify(&map, &r).score_events.is_none());
        r.has_statistics = false;
        r.recorded.large_bonus = 0;
        assert!(verify(&map, &r).score_events.is_none());
    }

    #[test]
    fn unplayed_auxiliary_nodes_count_for_the_budget_but_need_no_recorded_hits() {
        let with_suffix =
            |tail: &str| chart(2, &format!("100,192,500,1,0\n300,192,1000,1,0\n{tail}"));
        let mut r = replay(
            "0|100|0|0,1000|100|0|0,2000|100|0|0,",
            Judgments {
                great: 1,
                miss: 1,
                ..Default::default()
            },
        );
        r.has_statistics = false;
        let map = with_suffix("256,192,3300,8,0,3600\n100,192,4000,2,0,L|300:192,1,200");
        r.test_failure(r.last_ms);
        assert!(verify(&map, &r).score_events.is_none());
        r.test_failure(1000.);
        let trace = verify(&map, &r).score_events.unwrap();
        assert_eq!(trace.events.len(), 2);
        let totals = trace.catch_totals.unwrap();
        assert_eq!((totals.fruits, totals.main, totals.tiny), (4, 5, 2));
        let huge = verify(&with_suffix("256,192,3300,8,0,12003300"), &r);
        assert_eq!(huge.targets.len(), 2);
        assert!(huge.score_events.is_none());
        r.mods = vec![json!({"acronym":"NF"})];
        assert!(verify(&map, &r).score_events.is_none());
    }

    #[test]
    fn overlapping_unplayed_stream_ticks_share_the_walk_budget() {
        // 每段 1600 px、每 25 px 一次判定，50 ms 间隔不产生小水滴。
        // 单条共 65_537 个主节点；第二条也从录像内开始，两条合计超过预算。
        // 前两条的尾部虽未游玩，HR 为了后面的水果仍需推进同一条随机序列。
        let stream = |start| {
            format!("100,192,{start},2,0,L|480:192|100:192|480:192|100:192|180:192,1024,1600")
        };
        let make = |both| {
            let mut objects = stream(500);
            if both {
                objects.push('\n');
                objects.push_str(&stream(510));
            }
            objects.push_str("\n100,192,520,1,0");
            let mut map = chart(2, &objects);
            map.slider_tick_rate = 4.;
            map
        };
        let cancel = AtomicBool::new(false);
        let mut r = replay(
            "0|100|0|0,500|100|0|1,30|100|0|0,",
            Judgments {
                great: 2,
                ..Default::default()
            },
        );
        r.mods = vec![json!({"acronym":"HR"})];
        assert_eq!(verify(&make(false), &r).targets.len(), 2);
        let map = make(true);
        r.recorded.great = 3;
        let limited = super::super::Inputs::new(&map, &[], &r, &cancel).unwrap();
        assert!(!limited.checked && limited.targets.is_empty());
        assert_eq!(limited.total, 1);
        assert!(limited.progress(530.).is_none() && limited.score_at(530.).is_none());
        // 没有依赖后续随机数的效果时，可以在每条的首个未游玩刻度处停下。
        r.mods.clear();
        let prefix = super::super::Inputs::new(&map, &[], &r, &cancel).unwrap();
        assert!(prefix.checked);
        assert_eq!(prefix.targets.len(), 3);
        assert_eq!(prefix.lanes, limited.lanes);
    }

    #[test]
    fn partial_converted_and_legacy_replays_keep_targets_without_a_score() {
        let primary = "100,192,500,1,0";
        let mut r = replay(
            STILL,
            Judgments {
                great: 1,
                ..Default::default()
            },
        );
        let full = chart(2, primary);
        assert!(verify(&full, &r).score_events.is_some());
        assert!(verify(&chart(0, primary), &r).score_events.is_none());
        for objects in [
            "100,192,500,1,0\n100,192,3400,1,0",
            "100,192,2950,2,0,L|150:192,1,50",
            "100,192,500,1,0\n256,192,2900,8,0,3600",
        ] {
            let v = verify(&chart(2, objects), &r);
            assert_eq!(v.targets.len(), 1);
            assert!(v.score_events.is_none());
        }
        r.version = 30_000_015;
        assert!(verify(&full, &r).score_events.is_none());
        r.version = 30_000_016;
        assert!(verify(&full, &r).score_events.is_some());
        r.version = 30_000_017;
        assert!(verify(&full, &r).score_events.is_some());
        r.is_lazer = false;
        assert!(verify(&full, &r).score_events.is_none());
        assert!(evaluate(&full, &r, &AtomicBool::new(true)).is_err());
    }
}
