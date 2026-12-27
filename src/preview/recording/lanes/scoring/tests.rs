use super::{Kind::*, *};

fn sample(mode: u8) -> Replay {
    let mut bytes = crate::replay::test_frames_osr(&"a".repeat(32), "0|100|0|0,6100|100|0|0,");
    bytes[0] = mode;
    let mut r = Replay::for_mode(&bytes, mode, &AtomicBool::new(false)).unwrap();
    r.has_statistics = true;
    r
}

fn full_catch(trace: &mut Trace) {
    let mut totals = CatchTotals::default();
    for e in &trace.events {
        totals.add(e.kind);
    }
    trace.catch_totals = Some(totals);
}

fn drums() -> Trace {
    let mut trace = Trace::new(6);
    for (at, target, kind) in [
        (545., 500., TaikoOk),
        (780., 800., TaikoGreat),
        (802., 800., StrongHit),
        (1000., 1000., TaikoGreat),
        (1000., 1000., StrongHit),
        (1240., 1250., TaikoMiss),
        (1583., 1500., TaikoMiss),
        (2009., 2000., DrumTick),
        (2009., 2000., StrongTick),
        (2490., 2500., DrumTick),
        (2490., 2500., StrongTick),
        (4135., 4000., Swell),
    ] {
        trace.add(at, target, kind);
    }
    trace
}

#[test]
fn partial_drums_keep_the_full_denominator_and_distinct_bonuses() -> Result<()> {
    let trace = drums();
    let cancel = AtomicBool::new(false);
    let h = trace.calculate(1, 1., &cancel)?.unwrap();
    assert_eq!(h.max_combo, 3);
    assert_eq!(h.at(544.), (0, 0));
    assert_eq!(h.at(802.), (2, h.at(780.).1 + 350));
    assert_eq!(h.at(1000.).0, 3);
    // 连击中断后，连打、强击与转盘只加分，不增加连击。
    let before = h.at(1583.).1;
    assert_eq!(h.at(4200.), (0, before + 370));
    assert_eq!(h.at(2009.), (0, before + 160));
    assert!(trace.calculate(1, 1., &AtomicBool::new(true)).is_err());
    Ok(())
}

#[test]
fn tiny_misses_never_break_combo_and_bananas_only_affect_score() -> Result<()> {
    let mut trace = Trace::new(2);
    for (i, kind) in [Fruit, TinyMiss, Droplet, Tiny, Banana]
        .into_iter()
        .enumerate()
    {
        let at = i as f32;
        trace.add(at, at, kind);
    }
    full_catch(&mut trace);
    let h = trace.calculate(2, 1., &AtomicBool::new(false))?.unwrap();
    assert_eq!(h.at(0.), (1, 550_000));
    assert_eq!(h.at(1.), h.at(0.));
    assert_eq!(h.points.len(), 4);
    assert_eq!(h.at(2.), (2, 733_333));
    assert_eq!(h.at(3.), (2, 866_667));
    assert_eq!(h.at(4.), (2, 866_867));
    trace.total += 1;
    assert!(trace.calculate(2, 1., &AtomicBool::new(false))?.is_none());
    Ok(())
}

#[test]
fn oversized_invalid_or_foreign_events_cannot_publish_a_score() -> Result<()> {
    let r = sample(1);
    let map = "osu file format v14\n[General]\nMode:1\n[HitObjects]\n256,192,500,1,0\n".parse()?;
    let cancel = AtomicBool::new(false);
    assert!(Trace::new(1).with_nodes(RULESET_NODES).in_budget());
    assert!(!Trace::new(1).with_nodes(RULESET_NODES + 1).in_budget());
    for (at, target, kind) in [
        (f32::NAN, 0., TaikoGreat),
        (0., f32::INFINITY, TaikoOk),
        (0., 0., Fruit),
        (r.last_ms + 1., 0., StrongHit),
    ] {
        let mut t = Trace::new(1);
        t.add(at, target, kind);
        assert!(t.finish(&map, &r, None, &cancel)?.is_none());
    }
    let mut t = Trace::new(1);
    for _ in 0..=MAX_STEPS {
        t.add(500., 500., DrumTick);
    }
    assert_eq!(t.events.capacity(), 0);
    assert!(t.finish(&map, &r, None, &cancel)?.is_none());
    Ok(())
}

#[test]
#[ignore = "大规模静音合成样本，重复建立分数时间线并回拖"]
fn local_other_score_pressure() -> Result<()> {
    let start = std::time::Instant::now();
    let cancel = AtomicBool::new(false);
    let total = 100_000;
    for _ in 0..4 {
        let mut trace = Trace::new(total);
        for i in 0..total {
            let at = i as f32 * 2.;
            trace.add(at, at, if i % 4 == 0 { Droplet } else { Fruit });
            trace.add(at + 1., at + 1., if i % 3 == 0 { TinyMiss } else { Tiny });
        }
        full_catch(&mut trace);
        let score = trace.calculate(2, 1., &cancel)?.unwrap();
        assert_eq!(score.max_combo, total as u32);
        for i in (0..10_000).rev() {
            let t = (i * 7) as f32 * 2.;
            assert_eq!(score.at(t).0, i * 7 + 1);
        }
    }
    println!("4 × 200k events + 40k seeks: {:?}", start.elapsed());
    Ok(())
}

#[cfg(lazer_calculator)]
#[test]
#[ignore = "独立对照本机太鼓和接水果规则集的每一步分数，包含提前失败和重叠果汁流"]
fn local_other_scores() -> Result<()> {
    use crate::preview::recording::lanes::catch;
    use anyhow::Context;
    use rosu_map::Beatmap;
    use serde_json::json;

    let exe = crate::platform::default_client().context("未找到 osu!lazer")?;
    let cancel = AtomicBool::new(false);
    let mut checked = 0;
    let chart = |mode: u8, beat: u32, notes: &str| {
        format!(
            "osu file format v14\n[General]\nMode:{mode}\n[Metadata]\nArtist:Fixture\nTitle:Check\nVersion:Check\n[Difficulty]\nCircleSize:5\nOverallDifficulty:5\nSliderMultiplier:1\nSliderTickRate:1\n[TimingPoints]\n0,{beat},4,1,0,100,1,0\n[HitObjects]\n{notes}\n"
        )
    };
    let mut compare = |raw: &str, r: &Replay, t: &Trace| -> Result<()> {
        let objects = raw.parse::<Beatmap>()?.hit_objects.len();
        let (native, _) = official::run(r, objects, &t.events, raw.as_bytes(), &exe, &cancel)?;
        let ours = t
            .calculate(r.mode, multiplier(r).unwrap(), &cancel)?
            .unwrap();
        assert_eq!(ours.max_combo, native.max_combo);
        for e in &t.events {
            assert_eq!(
                ours.at(e.at),
                native.at(e.at),
                "mode={} mods={:?} at {:?}",
                r.mode,
                r.mods,
                e
            );
            checked += 1;
        }
        Ok(())
    };
    let raw = chart(
        1,
        1000,
        concat!(
            "256,192,500,1,0\n256,192,800,1,4\n256,192,1000,1,6\n",
            "256,192,1250,1,0\n256,192,1500,1,2\n",
            "256,192,2000,2,4,L|356:192,1,100\n",
            "256,192,4000,8,0,4250\n256,192,5000,1,0"
        ),
    );
    let mut r = sample(1);
    let t = drums();
    compare(&raw, &r, &t)?;
    let bonus_only = chart(1, 1000, "256,192,2000,2,4,L|356:192,1,100");
    let mut bonus = Trace::new(0);
    bonus.add(2009., 2000., DrumTick);
    bonus.add(2009., 2000., StrongTick);
    compare(&bonus_only, &r, &bonus)?;
    for name in [
        "HR", "EZ", "WU", "WD", "AS", "CS", "CL", "HD", "DA", "NF", "FL", "DT", "HT",
    ] {
        r.clock_rate = match name {
            "DT" => 1.5,
            "HT" => 0.75,
            _ => 1.,
        };
        r.mods = vec![json!({"acronym":name})];
        compare(&raw, &r, &t)?;
    }
    let mut r = sample(2);
    r.recorded.great = 2;
    r.recorded.miss = 3;
    r.recorded.large_tick_hit = 1;
    r.recorded.large_tick_miss = 1;
    r.recorded.small_tick_hit = 3;
    r.recorded.small_tick_miss = 1;
    let raw = chart(
        2,
        200,
        "100,192,500,1,0\n100,192,1000,2,0,L|300:192,1,200\n0,192,2000,2,0,L|200:192,1,200",
    );
    let mut t = catch::evaluate(&raw.parse()?, &r, &cancel)?
        .unwrap()
        .score_events
        .unwrap();
    t.order();
    compare(&raw, &r, &t)?;
    for name in [
        "HR", "EZ", "WU", "WD", "CL", "HD", "DA", "NF", "FL", "DT", "HT", "MR",
    ] {
        r.clock_rate = match name {
            "DT" => 1.5,
            "HT" => 0.75,
            _ => 1.,
        };
        r.mods = vec![json!({"acronym":name})];
        compare(&raw, &r, &t)?;
    }
    // 全接住的重叠果汁流。满分分母按整条果汁流在前计算，判定按实际时间。
    let raw = chart(2, 200, "100,100,1000,2,0,L|100:300,1,200\n100,192,1100,1,0");
    let mut r = sample(2);
    r.recorded.great = 3;
    r.recorded.large_tick_hit = 1;
    r.recorded.small_tick_hit = 2;
    let mut t = catch::evaluate(&raw.parse()?, &r, &cancel)?
        .unwrap()
        .score_events
        .unwrap();
    t.order();
    compare(&raw, &r, &t)?;
    // 两小水滴和一颗普通水果分布在果汁流内，包含同刻判定。截止点为闭区间。
    let objects = raw.parse::<Beatmap>()?.hit_objects.len();
    let run = |r: &Replay, events: &[Event]| {
        official::run(r, objects, events, raw.as_bytes(), &exe, &cancel)
    };
    let (complete, _) = run(&r, &t.events)?;
    let mut short = t;
    short.events.retain(|e| e.at <= 1100.);
    short.total = 2;
    assert_eq!(short.events.len(), 3);
    assert!(run(&r, &short.events).is_err());
    r.test_failure(1100.);
    let (early, _) = run(&r, &short.events)?;
    assert_eq!(early.at(1100.), complete.at(1100.));
    assert_eq!(early.at(r.last_ms), complete.at(1100.));
    compare(&raw, &r, &short)?;
    let mut wrong = short.events.clone();
    wrong.iter_mut().find(|e| e.kind == Tiny).unwrap().target = 1100.125;
    assert!(run(&r, &wrong).is_err());
    wrong.retain(|e| e.kind != Tiny);
    assert!(run(&r, &wrong).is_err());
    let r = sample(2);
    let raw = chart(2, 200, "100,192,500,1,0\n256,192,1000,8,0,1300");
    let mut t = Trace::new(1);
    t.add(500., 500., Fruit);
    t.add(1000., 1000., Banana);
    t.add(1150., 1150., Banana);
    full_catch(&mut t);
    compare(&raw, &r, &t)?;
    // 超过 400 和 200 连击后，倍率和判定权重封顶。混合多个失误和命中，逐步查偏差。
    for mode in [1, 2] {
        use std::fmt::Write;
        let mut notes = String::new();
        let mut t = Trace::new(4097);
        for i in 0..4097 {
            let time = 500 + i * 120;
            writeln!(notes, "256,192,{time},1,0").unwrap();
            let kind = match (mode, i % 701) {
                (1, 0) => TaikoMiss,
                (1, 3 | 111 | 697) => TaikoOk,
                (1, _) => TaikoGreat,
                (_, 0) => FruitMiss,
                _ => Fruit,
            };
            t.add(time as f32, time as f32, kind);
        }
        let raw = chart(mode, 500, &notes);
        if mode == 2 {
            full_catch(&mut t);
        }
        let mut r = sample(mode);
        compare(&raw, &r, &t)?;
        r.mods = vec![
            json!({"acronym":"DT","settings":{"speed_change":1.25}}),
            json!({"acronym":"HD"}),
        ];
        compare(&raw, &r, &t)?;
    }
    println!("{checked} taiko/catch comparisons");
    Ok(())
}
