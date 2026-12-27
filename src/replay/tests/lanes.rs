//! 从 .osr 解析到操作时间图，覆盖谱面物件、Mods、原局统计之间的关系。
use super::*;
use crate::preview::recording::lanes::Inputs;
use serde_json::json;

fn recording(
    mode: u8,
    frames: &str,
    mods: serde_json::Value,
    statistics: serde_json::Value,
) -> Replay {
    let extra = json!({"mods":mods,"statistics":statistics});
    let mut raw = fixture(MAP, LAZER, 0, frames, &extra.to_string());
    raw[0] = mode;
    Replay::for_mode(&raw, mode, &AtomicBool::new(false)).unwrap()
}

#[test]
fn native_lazer_taiko_and_catch_only_show_totals_after_two_independent_checks() {
    let flag = AtomicBool::new(false);
    for (mode, first, frames, counts, bonus) in [
        (
            1,
            4,
            "0|0|0|0,500|0|0|5,10|0|0|0,490|0|0|1,100|0|0|0,",
            json!({"great":2,"large_bonus":1}),
            350,
        ),
        (2, 0, "0|256|0|0,1300|256|0|0,", json!({"great":2}), 0),
    ] {
        let raw = format!(
            "osu file format v14\n[General]\nMode:{mode}\n[Difficulty]\nCircleSize:5\nOverallDifficulty:5\n[HitObjects]\n256,192,500,1,{first}\n256,192,1000,1,0\n"
        );
        let map = rosu_map::Beatmap::from_bytes(raw.as_bytes()).unwrap();
        let mut r = recording(mode, frames, json!([]), counts);
        r.score = u64::from(1_000_000 + bonus);
        r.max_combo = 2;
        let run = |r: &Replay| Inputs::new(&map, raw.as_bytes(), r, &flag).unwrap();
        let input = run(&r);
        assert!(input.checked);
        assert_eq!(
            input.score_at(1010.),
            Some((2, 1_000_000 + bonus)),
            "{mode}"
        );
        assert_eq!(input.score_at(500.), Some((1, 500_000 + bonus)));
        assert_eq!(input.score_at(499.), Some((0, 0)));
        r.max_combo -= 1;
        let incorrect = run(&r);
        assert!(incorrect.checked && incorrect.score_at(500.).is_none());
        r.max_combo += 1;
        r.score -= 1;
        let incorrect = run(&r);
        assert!(incorrect.checked && incorrect.score_at(500.).is_none());
        r.score += 1;
        r.version = 30_000_016;
        assert_eq!(run(&r).score_at(500.), Some((1, 500_000 + bonus)));
        r.mods = vec![json!({"acronym":"NF"})];
        let nf = (1_000_000 + bonus) / 2;
        r.score = u64::from(nf);
        assert_eq!(run(&r).score_at(1010.), Some((2, nf)));
        r.mods = vec![json!({"acronym":"CL"})];
        let cl = (1_000_000 + bonus) * 96 / 100;
        r.score = u64::from(cl);
        assert_eq!(run(&r).score_at(1010.), Some((2, cl)));
        r.version = 30_000_015;
        assert!(run(&r).score_at(500.).is_none());
    }
}

#[test]
fn taiko_speed_changes_the_reported_error_but_not_the_map_window() {
    let map = rosu_map::Beatmap::from_bytes(b"osu file format v14\n[General]\nMode:1\n[Difficulty]\nOverallDifficulty:5\n[HitObjects]\n256,192,500,1,0\n256,192,1000,1,0\n").unwrap();
    let flag = AtomicBool::new(false);
    // 误差分别为 +30 和 +42 ms。OD5 判定窗口为 34.5 / 79.5，HR 后为 28.5 / 67.5。
    let run = |mods, counts| {
        let r = recording(
            1,
            "0|0|0|0,530|0|0|1,20|0|0|0,492|0|0|4,220|0|0|0,",
            mods,
            counts,
        );
        Inputs::new(&map, &[], &r, &flag).unwrap()
    };
    let ordinary = json!({"great":1,"ok":1});
    for (name, expected) in [("DT", 24.), ("NC", 24.), ("HT", 48.), ("DC", 48.)] {
        let input = run(json!([{"acronym":name}]), ordinary.clone());
        assert!(input.checked, "{name}");
        assert_eq!(input.mean, Some(expected));
        assert_eq!(input.progress(750.).unwrap().0, [0, 1, 0, 0, 0, 0]);
    }
    let dt = run(
        json!([{"acronym":"DT","settings":{"speed_change":1.25}},{"acronym":"HR"}]),
        json!({"ok":2}),
    );
    assert_eq!(dt.mean, Some(28.8));
    let easy = run(json!([{"acronym":"EZ"}]), ordinary.clone());
    assert!(easy.checked);
    let da = json!({"acronym":"DA","settings":{"extended_limits":true,"overall_difficulty":11}});
    assert!(run(json!([da]), json!({"ok":2})).checked);
    assert!(!run(json!([da,{"acronym":"HR"}]), json!({"ok":2})).checked);
    assert!(
        !run(
            json!([{"acronym":"DA","settings":{"overall_difficulty":11}}]),
            json!({"ok":2})
        )
        .checked
    );
    assert!(!run(json!([{"acronym":"WU"}]), ordinary).checked);
}

#[test]
fn catch_mirror_adjusts_fruit_and_droplet_positions_without_flipping_replay_input() {
    let map=rosu_map::Beatmap::from_bytes(b"osu file format v14\n[General]\nMode:2\n[Difficulty]\nCircleSize:5\nSliderMultiplier:1\nSliderTickRate:1\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n112,192,500,2,0,L|312:192,1,200\n").unwrap();
    let flag = AtomicBool::new(false);
    // MR 后三处目标为 400、300、200。实际距离 50、10、6，默认半宽为 42.7。
    let run = |mods, counts| {
        let r = recording(
            2,
            "0|450|0|0,500|450|0|1,500|310|0|0,500|206|0|0,500|200|0|0,",
            mods,
            counts,
        );
        let input = Inputs::new(&map, &[], &r, &flag).unwrap();
        assert_eq!(r.frames()[1].x, 450.);
        input
    };
    let mr = json!({"acronym":"MR"});
    let regular = json!({"great":1,"large_tick_hit":1,"miss":1});
    let data = run(json!([mr]), regular.clone());
    assert!(data.checked);
    assert_eq!(
        data.targets.iter().map(|t| t.x).collect::<Vec<_>>(),
        [400., 300., 200.]
    );
    assert_eq!(data.missed, [(500., 0)]);
    let easy = run(
        json!([mr,{"acronym":"EZ"}]),
        json!({"great":2,"large_tick_hit":1}),
    );
    assert!(easy.checked && easy.missed.is_empty());
    let da = json!({"acronym":"DA","settings":{"circle_size":11,"extended_limits":true}});
    let limited = run(
        json!([mr, da]),
        json!({"great":1,"large_tick_miss":1,"miss":1}),
    );
    assert!(limited.checked);
    assert_eq!(limited.missed, [(500., 0), (1000., 0)]);
    for mods in [
        json!([mr, mr]),
        json!([mr,{"acronym":"DA","settings":{"circle_size":5,"hard_rock_offsets":42}}]),
        json!([mr,da,{"acronym":"EZ"}]),
    ] {
        let invalid = run(mods, regular.clone());
        assert!(!invalid.checked && invalid.targets.is_empty());
    }
}

#[test]
fn tiny_droplets_have_independent_counts_and_never_become_combo_breaks() {
    let map=rosu_map::Beatmap::from_bytes(b"osu file format v14\n[General]\nMode:2\n[Difficulty]\nCircleSize:5\nSliderMultiplier:1\nSliderTickRate:1\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n112,192,500,2,0,L|312:192,1,200\n").unwrap();
    // 本机规则集给出的 14 个小水滴中，x=200 可接到 6 个。头尾水果都接不到。
    for (mods, x) in [(json!([]), 200), (json!([{"acronym":"MR"}]), 312)] {
        let mut replay = recording(
            2,
            &format!("0|{x}|0|0,2100|{x}|0|0,"),
            mods,
            json!({"large_tick_hit":1,"miss":2,"small_tick_hit":6,"small_tick_miss":8}),
        );
        let run = |r: &Replay| Inputs::new(&map, &[], r, &AtomicBool::new(false)).unwrap();
        let input = run(&replay);
        assert!(input.tiny_verified());
        assert_eq!(input.missed, [(500., 0), (1500., 0)]);
        assert_eq!(input.progress(1500.), Some(([0, 0, 8, 1, 6, 2], 17)));
        assert_eq!(input.progress(1000.), Some(([0, 0, 3, 1, 4, 1], 17)));
        assert_eq!(input.progress(562.4), Some(([0, 0, 0, 0, 0, 1], 17)));
        assert_eq!(input.progress(562.5), Some(([0, 0, 1, 0, 0, 1], 17)));
        replay.recorded.small_tick_hit += 1;
        let fallback = run(&replay);
        assert!(fallback.checked && !fallback.tiny_verified());
        assert_eq!(fallback.progress(1500.), Some(([0, 0, 0, 1, 0, 2], 3)));
        assert_eq!(fallback.missed, input.missed);
    }
}

#[test]
fn catch_ambiguous_crossings_cannot_swap_misses_with_identical_totals() {
    let raw = b"osu file format v14\n[General]\nMode:2\n[Difficulty]\nCircleSize:5\n[HitObjects]\n28,192,505,1,0\n24,192,605,1,0\n";
    let map = rosu_map::Beatmap::from_bytes(raw).unwrap();
    let flag = AtomicBool::new(false);
    let run = |frames| {
        let mut bytes = fixture(
            MAP,
            LAZER,
            0,
            frames,
            r#"{"mods":[],"statistics":{"great":1,"miss":1}}"#,
        );
        bytes[0] = 2;
        let replay = Replay::for_mode(&bytes, 2, &flag).unwrap();
        Inputs::new(&map, raw, &replay, &flag).unwrap()
    };
    // CS5 半宽 42.7。两次线性插值都是 69，下一实际帧分别为 74、64，
    // 两种计算都得到一接一漏，但漏接的物件正好相反。
    let crossed = run("0|64|0|0,500|64|0|0,10|74|0|0,90|74|0|0,10|64|0|0,90|64|0|0,");
    assert!(!crossed.checked && crossed.missed.is_empty() && crossed.targets.is_empty());
    let duplicate = run("0|64|0|0,505|74|0|0,0|69|0|1,100|64|0|1,0|69|0|0,100|64|0|0,");
    assert!(!duplicate.checked);
    let exact = run("0|64|0|0,505|69|0|0,0|69|0|1,100|69|0|1,0|69|0|0,100|64|0|0,");
    assert!(exact.checked);
    assert_eq!(exact.missed, [(605., 0)]);
}

#[test]
fn catch_interpolates_fruit_and_droplet_positions_and_separates_tiny_misses() {
    use crate::preview::recording::lanes::catch_statistics;
    let map = rosu_map::Beatmap::from_bytes(b"osu file format v14\n[General]\nMode:2\n[Difficulty]\nCircleSize:5\nSliderMultiplier:1\nSliderTickRate:1\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n100,192,500,2,0,L|300:192,1,200\n50,192,1900,1,0\n").unwrap();
    let mut bytes = fixture(
        MAP,
        LAZER,
        0,
        "0|100|0|0,500|100|0|1,1000|300|0|0,1000|300|0|0,",
        r#"{"mods":[],"statistics":{"great":2,"large_tick_hit":1,"small_tick_hit":8,"small_tick_miss":2,"miss":1}}"#,
    );
    bytes[0] = 2;
    let flag = AtomicBool::new(false);
    let mut r = Replay::for_mode(&bytes, 2, &flag).unwrap();
    let counts = catch_statistics(&r);
    assert_eq!(
        [
            counts.fruits,
            counts.droplets,
            counts.tiny,
            counts.missed,
            counts.tiny_missed
        ],
        [2, 1, 8, 1, 2]
    );
    let run = |r: &Replay| Inputs::new(&map, &[], r, &flag).unwrap();
    let input = run(&r);
    assert!(input.checked);
    assert_eq!(input.targets.len(), 4);
    let mid = &input.targets[1];
    assert!(mid.droplet && !mid.missed);
    assert_eq!((mid.at, mid.x), (1000., 200.));
    assert_eq!(input.missed, [(1900., 0)]);
    r.recorded.large_tick_miss = 1;
    r.recorded.miss = 0;
    let altered = run(&r);
    assert!(!altered.checked && altered.targets.is_empty());
    r.recorded = crate::profile::Judgments {
        great: 2,
        ok: 1,
        meh: 8,
        good: 2,
        miss: 1,
        ..Default::default()
    };
    assert_eq!(catch_statistics(&r).tiny_missed, 2);
    assert!(run(&r).checked);
    r.mods = vec![serde_json::json!({"acronym":"HR"})];
    assert!(run(&r).checked);
    assert!(!run(&r).tiny_verified());
    r.mods.clear();
    r.last_ms = 1600.;
    assert!(!run(&r).checked);
}

#[test]
#[ignore = "合成 HR + MR 果汁流，检查小水滴时间索引和释放"]
fn local_catch_small_droplets() {
    use std::sync::Arc;
    let mut raw=b"osu file format v14\n[General]\nMode:2\n[Difficulty]\nCircleSize:5\nSliderMultiplier:1\nSliderTickRate:1\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n".to_vec();
    let n = 7000u32;
    for i in 0..n {
        writeln!(raw, "256,192,{},2,0,L|256:392,1,200", 500 + 1200 * i).unwrap();
    }
    let map = rosu_map::Beatmap::from_bytes(&raw).unwrap();
    let replay = recording(
        2,
        "0|256|0|0,8450000|256|0|0,",
        json!([{"acronym":"HR"},{"acronym":"MR"}]),
        json!({"great":2*n,"large_tick_hit":n,"small_tick_hit":14*n}),
    );
    let flag = AtomicBool::new(false);
    let start = std::time::Instant::now();
    for _ in 0..4 {
        let input = Arc::new(Inputs::new(&map, &raw, &replay, &flag).unwrap());
        assert!(input.tiny_verified());
        for i in [n, 1, 700, 5000, n / 2, 10] {
            let (counts, total) = input.progress(300. + 1200. * i as f32).unwrap();
            assert_eq!(counts, [0, i * 2, 0, i, i * 14, 0]);
            assert_eq!(total, 17 * n);
        }
        let weak = Arc::downgrade(&input);
        drop(input);
        assert!(weak.upgrade().is_none());
    }
    println!(
        "{} fruits and droplets + {} tiny × 4 · {:?}",
        3 * n,
        14 * n,
        start.elapsed()
    );
}

#[test]
#[ignore = "使用合成果汁流检查十万个接取点上限与退出释放"]
fn local_catch_sweep() {
    use std::sync::Arc;
    let mut bytes = fixture(
        MAP,
        LAZER,
        0,
        "0|256|0|0,8000000|256|0|0,",
        r#"{"mods":[]}"#,
    );
    bytes[0] = 2;
    let mut replay = Replay::for_mode(&bytes, 2, &AtomicBool::new(false)).unwrap();
    for n in [3000, 3040] {
        let mut raw = b"osu file format v14\n[General]\nMode:2\n[Difficulty]\nCircleSize:5\nSliderMultiplier:1\nSliderTickRate:4\n[TimingPoints]\n0,250,4,1,0,100,1,0\n[HitObjects]\n".to_vec();
        for i in 0..n {
            writeln!(raw, "256,0,{},2,0,L|256:400,2,400", 500 + i * 2200).unwrap();
        }
        let map = rosu_map::Beatmap::from_bytes(&raw).unwrap();
        replay.recorded.great = n * 3;
        replay.recorded.large_tick_hit = n * 30;
        let start = std::time::Instant::now();
        for _ in 0..4 {
            let input =
                Arc::new(Inputs::new(&map, &raw, &replay, &AtomicBool::new(false)).unwrap());
            let weak = Arc::downgrade(&input);
            if n == 3000 {
                assert!(input.checked);
                assert_eq!(input.targets.len(), 99_000);
                assert!(input.targets.windows(2).all(|p| p[0].at <= p[1].at));
                for &at in &[0., 5_000_000., 997., 7_900_000., 10_000.] {
                    let (counts, total) = input.progress(at).unwrap();
                    assert_eq!(total, 99_000);
                    let reached = input.targets.partition_point(|n| n.at <= at);
                    assert_eq!(counts[1] + counts[3], reached as u32);
                }
            } else {
                assert!(!input.checked && input.targets.is_empty());
                assert!(input.progress(7_900_000.).is_none());
            }
            drop(input);
            assert!(weak.upgrade().is_none());
        }
        println!("{} objects × 4 · {:?}", n * 33, start.elapsed());
    }
}

#[test]
fn taiko_lazer_overlapping_hits_keep_the_earlier_note_hittable() {
    let raw = b"osu file format v14\n[General]\nMode:1\n[Difficulty]\nOverallDifficulty:5\n[HitObjects]\n256,192,500,1,0\n256,192,530,1,0\n";
    let map = rosu_map::Beatmap::from_bytes(raw).unwrap();
    let cancel = AtomicBool::new(false);
    for version in [LAZER, STABLE] {
        let mut bytes = fixture(
            MAP,
            version,
            0,
            "0|0|0|0,530|0|0|1,170|0|0|0,",
            r#"{"mods":[]}"#,
        );
        bytes[0] = 1;
        let mut replay = Replay::for_mode(&bytes, 1, &cancel).unwrap();
        replay.recorded.great = 1;
        replay.recorded.miss = 1;
        let input = Inputs::new(&map, raw, &replay, &cancel).unwrap();
        if version == LAZER {
            assert!(input.checked);
            assert_eq!(input.missed, [(530., 1)]);
            assert_eq!(input.mean, Some(30.));
        } else {
            assert!(!input.checked && input.reference.is_none());
        }
    }
}

#[test]
fn taiko_second_hand_requires_uninterrupted_hold_and_includes_30ms() {
    let raw = b"osu file format v14\n[General]\nMode:1\n[Difficulty]\nOverallDifficulty:5\n[HitObjects]\n256,192,500,1,4\n256,192,550,1,0\n";
    let map = rosu_map::Beatmap::from_bytes(raw).unwrap();
    let cancel = AtomicBool::new(false);
    let run = |frames| {
        let mut bytes = fixture(
            MAP,
            LAZER,
            0,
            frames,
            r#"{"mods":[],"statistics":{"great":2}}"#,
        );
        bytes[0] = 1;
        let replay = Replay::for_mode(&bytes, 1, &cancel).unwrap();
        let input = Inputs::new(&map, raw, &replay, &cancel).unwrap();
        assert!(input.checked && input.missed.is_empty());
        input.mean
    };
    // 两种输入均为 2 Great。必须核对时间，不能靠计数发现误吞的第二击。
    assert_eq!(
        run("0|0|0|0,500|0|0|1,1|0|0|0,19|0|0|4,1|0|0|0,29|0|0|1,200|0|0|0,"),
        Some(-15.)
    );
    assert_eq!(
        run("0|0|0|0,500|0|0|1,30|0|0|5,1|0|0|0,19|0|0|1,200|0|0|0,"),
        Some(0.)
    );
    assert_eq!(
        run("0|0|0|0,500|0|0|1,31|0|0|5,1|0|0|0,18|0|0|1,200|0|0|0,"),
        Some(-9.5)
    );
}

#[test]
fn taiko_colours_strong_notes_and_second_hand_do_not_double_count() {
    // 500 大鼓面，600 鼓边，900 鼓面，1200 鼓边。第一次的第二只手不可提前吃掉 600。
    let map = rosu_map::Beatmap::from_bytes(b"osu file format v14\n[General]\nMode:1\n[Difficulty]\nOverallDifficulty:5\n[HitObjects]\n256,192,500,1,4\n256,192,600,1,8\n256,192,900,1,0\n256,192,1200,1,2\n").unwrap();
    let cancel = AtomicBool::new(false);
    let run = |frames: &str, counts: [u32; 3]| {
        let mut bytes = fixture(MAP, STABLE, 0, frames, "");
        bytes[0] = 1;
        let mut r = Replay::for_mode(&bytes, 1, &cancel).unwrap();
        [r.recorded.great, r.recorded.ok, r.recorded.miss] = counts;
        Inputs::new(&map, &[], &r, &cancel).unwrap()
    };
    let recording = "0|0|0|0,500|0|0|1,12|0|0|5,20|0|0|0,68|0|0|8,25|0|0|0,315|0|0|4,10|0|0|0,250|0|0|1,500|0|0|0,";
    let input = run(recording, [2, 1, 1]);
    assert!(input.checked && input.reference.is_some());
    assert_eq!(input.total, 5);
    assert_eq!(input.mean, Some(40. / 3.));
    assert!(input.missed_at(0, 1200.) && input.missed_at(3, 1200.));
    assert!(!input.missed_at(1, 1200.) && !input.missed_at(2, 1200.));
    let wrong = run(recording, [3, 0, 1]);
    assert!(!wrong.checked && wrong.missed.is_empty() && wrong.reference.is_none());
    let uncertain = run("0|0|0|0,500|0|0|3,1100|0|0|0,", [0, 0, 4]);
    assert!(!uncertain.checked);
    let ended = run("0|0|0|0,500|0|0|1,40|0|0|0,", [1, 0, 3]);
    assert!(!ended.checked);
}

#[test]
fn taiko_roll_swell_and_strong_hits_never_inflate_accuracy_or_combo_breaks() {
    use std::fmt::Write as _;
    // 由本机规则集核对过 1000–1500 的 5 个连打点和 3200–4271 的大连打。
    // OD 5 的两个转盘分别要求 4 次和 8 次交替击打，第二个不完成。
    let map=rosu_map::Beatmap::from_bytes(b"osu file format v14\n[General]\nMode:1\n[Difficulty]\nCircleSize:4\nOverallDifficulty:5\nSliderMultiplier:1.4\nSliderTickRate:1\n[TimingPoints]\n0,500,4,1,0,100,1,0\n3200,-150,4,1,0,100,0,0\n[HitObjects]\n256,192,500,1,4\n256,192,1000,2,0,L|456:192,1,140\n256,192,2200,8,0,2700\n256,192,3200,2,4,L|344:192,2,100\n256,192,5000,8,0,6000\n256,192,6850,1,0\n").unwrap();
    let mut frames = String::from("0|0|0|0,500|0|0|1,11|0|0|5,9|0|0|0,");
    let mut prev = 520;
    for (at, key) in [
        (1000, 1),
        (1020, 2),
        (1125, 4),
        (1250, 8),
        (1375, 2),
        (1500, 1),
        (2200, 1),
        (2220, 4),
        (2300, 2),
        (2400, 1),
        (2500, 8),
        (3200, 1),
        (3325, 2),
        (5000, 1),
        (5050, 4),
        (6850, 1),
    ] {
        write!(frames, "{}|0|0|{key},10|0|0|0,", at - prev).unwrap();
        prev = at + 10;
    }
    frames.push_str("300|0|0|0,");
    let mut r = recording(
        1,
        &frames,
        json!([]),
        json!({"great":2,"small_bonus":7,"large_bonus":4}),
    );
    let run = |r: &Replay| Inputs::new(&map, &[], r, &AtomicBool::new(false)).unwrap();
    let data = run(&r);
    assert!(data.checked && data.missed.is_empty());
    assert_eq!(data.progress(7200.), Some(([0, 2, 0, 0, 0, 0], 2)));
    assert_eq!(data.drums.through(510.), Some((0, 0)));
    assert_eq!(data.drums.through(511.), Some((0, 1)));
    assert_eq!(data.drums.through(2499.), Some((5, 1)));
    assert_eq!(data.drums.through(2500.), Some((5, 2)));
    assert_eq!(data.drums.through(7000.), Some((7, 4)));
    assert_eq!(data.drums.through(1100.), Some((1, 1)));
    assert!(!data.drums.at(1300.).unwrap().swell());
    assert!(data.drums.at(2400.).unwrap().swell());
    assert!(data.drums.at(4500.).is_none());
    assert_eq!(data.drums.at(3600.).unwrap().end, 4271.);
    assert_eq!(data.drums.visible(1500., 3350.).len(), 3);
    assert_eq!(
        data.lanes
            .iter()
            .map(|l| l.presses_between(1000., 1500.))
            .sum::<usize>(),
        6
    );
    r.recorded.large_bonus = 3;
    let no_bonus = run(&r);
    assert!(no_bonus.checked && no_bonus.drums.through(7000.).is_none());
    assert_eq!(no_bonus.lanes, data.lanes);
    r.recorded.great = 1;
    let no_hits = run(&r);
    assert!(!no_hits.checked && no_hits.drums.has_sections());
    assert_eq!(no_hits.lanes, data.lanes);
}

#[test]
fn taiko_ambiguous_section_keeps_only_the_map_span_and_input() {
    let map=rosu_map::Beatmap::from_bytes(b"osu file format v14\n[General]\nMode:1\n[Difficulty]\nOverallDifficulty:5\n[HitObjects]\n256,192,950,1,0\n256,192,1000,8,0,1500\n").unwrap();
    let r = recording(
        1,
        "0|0|0|0,950|0|0|1,200|0|0|0,500|0|0|0,",
        json!([]),
        json!({"great":1}),
    );
    let input = Inputs::new(&map, &[], &r, &AtomicBool::new(false)).unwrap();
    assert!(input.drums.has_sections());
    assert!(!input.checked);
    assert!(input.drums.through(1300.).is_none());
    assert_eq!(input.lanes[1].presses_between(1000., 1100.), 0);
}

#[test]
#[ignore = "合成连打区间压力、回拖和资源释放"]
fn local_taiko_rolls() {
    use std::{fmt::Write as _, sync::Arc};
    let mut raw=b"osu file format v14\n[General]\nMode:1\n[Difficulty]\nOverallDifficulty:5\nSliderMultiplier:1\nSliderTickRate:1\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n256,192,500,1,0\n".to_vec();
    let mut frames = String::from("0|0|0|0,500|0|0|1,10|0|0|0,");
    let mut last = 510;
    for i in 0..10000 {
        let start = 1000 + i * 1300;
        writeln!(raw, "256,192,{start},2,0,L|300:192,1,200").unwrap();
        for k in 0..9 {
            let at = start + k * 125;
            write!(frames, "{}|0|0|1,10|0|0|0,", at - last).unwrap();
            last = at + 10;
        }
    }
    let map = rosu_map::Beatmap::from_bytes(&raw).unwrap();
    let r = recording(
        1,
        &frames,
        json!([]),
        json!({"great":1,"small_bonus":90_000}),
    );
    let flag = AtomicBool::new(false);
    let start = std::time::Instant::now();
    for _ in 0..4 {
        let v = Arc::new(Inputs::new(&map, &raw, &r, &flag).unwrap());
        let weak = Arc::downgrade(&v);
        for n in (0..10000).rev() {
            let at = (n * 1300 + 1500) as f32;
            let s = v.drums.at(at).unwrap();
            assert_eq!(v.drums.through(at), Some((n * 9 + 5, 0)));
            assert_eq!(v.lanes[1].presses_between(s.start, at), 5);
        }
        drop(v);
        assert!(weak.upgrade().is_none());
    }
    println!(
        "90,000 hits, 10,000 backward seeks × 4 · {:?}",
        start.elapsed()
    );
}

#[test]
fn taiko_converted_slider_is_either_hits_or_one_roll() {
    // 本机规则集把 100 px 的滑条拆为首尾两个鼓点，300 px 的保留为 13 点连打。
    let raw=b"osu file format v14\n[General]\nMode:0\n[Difficulty]\nCircleSize:4\nOverallDifficulty:5\nSliderMultiplier:1\nSliderTickRate:1\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n256,192,500,1,0\n156,192,1000,2,0,L|256:192,1,100\n106,192,3000,2,0,L|406:192,1,300\n256,192,5000,1,2\n";
    let map = rosu_map::Beatmap::from_bytes(raw).unwrap();
    let r = recording(
        1,
        "0|0|0|0,500|0|0|1,25|0|0|0,475|0|0|1,25|0|0|0,475|0|0|1,25|0|0|0,1475|0|0|1,25|0|0|0,100|0|0|1,25|0|0|0,1850|0|0|2,200|0|0|0,",
        json!([]),
        json!({"great":4,"small_bonus":2}),
    );
    let data = Inputs::new(&map, raw, &r, &AtomicBool::new(false)).unwrap();
    assert!(data.converted && data.checked);
    assert!(data.drums.at(1200.).is_none());
    assert_eq!(data.drums.visible(0., 6000.).len(), 1);
    let roll = data.drums.at(3200.).unwrap();
    assert_eq!((roll.start, roll.end), (3000., 4500.));
    assert_eq!(data.drums.through(3500.), Some((2, 0)));
    assert_eq!(data.progress(2000.), Some(([0, 3, 0, 0, 0, 0], 4)));
}

#[test]
fn failure_stops_taiko_and_catch_but_keeps_animation_frames() {
    for mode in [1, 2] {
        let raw = format!(
            "osu file format v14\n[General]\nMode:{mode}\n[Difficulty]\nCircleSize:4\nOverallDifficulty:5\n[HitObjects]\n256,192,500,1,0\n256,192,1000,1,0\n256,192,1700,1,0\n"
        );
        let map = rosu_map::Beatmap::from_bytes(raw.as_bytes()).unwrap();
        let mut r = recording(
            mode,
            "0|256|0|0,500|256|0|1,50|256|0|0,150|256|0|0,300|256|0|1,50|256|0|0,650|256|0|1,500|256|0|0,",
            json!([]),
            json!({"great":1}),
        );
        r.health = vec![(0., 1.), (700., 0.)];
        // 只完成第一个物件，用整张图三枚物件的满分和权重作为分母。
        r.max_combo = 1;
        r.score = if mode == 1 { 319_736 } else { 278_943 };
        let run =
            |r: &Replay| Inputs::new(&map, raw.as_bytes(), r, &AtomicBool::new(false)).unwrap();
        let inputs = run(&r);
        assert!(inputs.checked && inputs.partial && inputs.missed.is_empty());
        assert_eq!(inputs.end_marker(), Some(700.));
        assert_eq!(inputs.score_at(499.), Some((0, 0)));
        assert_eq!(inputs.score_at(700.), Some((1, r.score as u32)));
        assert_eq!(inputs.score_at(2200.), inputs.score_at(700.));
        assert_eq!(inputs.progress(2200.), Some(([0, 1, 0, 0, 0, 0], 1)));
        assert_eq!(inputs.progress(499.), Some(([0; 6], 1)));
        if mode == 1 {
            assert_eq!(inputs.total, 3);
        } else {
            assert_eq!(inputs.targets.len(), 1);
        }
        r.mods = vec![json!({"acronym":"NF"})];
        assert!(!run(&r).checked);
        r.recorded.great = 3;
        let nofail = run(&r);
        assert!(nofail.checked && !nofail.partial);
        assert_eq!(nofail.end_marker(), None);
        assert_eq!(nofail.progress(2200.), Some(([0, 3, 0, 0, 0, 0], 3)));
    }
}

#[test]
fn failed_mania_keeps_the_resolved_head_without_inventing_a_release() {
    let raw=b"osu file format v14\n[General]\nMode:3\n[Difficulty]\nCircleSize:4\nOverallDifficulty:5\n[HitObjects]\n64,192,1000,128,0,2000:0:0:0:0:\n192,192,1300,1,0\n192,192,1700,1,0\n64,192,2500,128,0,2500:0:0:0:0:\n";
    let map = rosu_map::Beatmap::from_bytes(raw).unwrap();
    let run = |r: &Replay| Inputs::new(&map, raw, r, &AtomicBool::new(false)).unwrap();
    let mut r = Replay::test_mania_frames(&[
        (1000., 1.),
        (1100., 0.),
        (1300., 2.),
        (1400., 0.),
        (1700., 2.),
        (1800., 0.),
        (2500., 1.),
        (2501., 0.),
    ]);
    r.score = 155_963;
    r.max_combo = 1;
    r.recorded.perfect = 1;
    for (at, combo) in [(1060., 1), (1100., 0), (1301., 0)] {
        r.health = vec![(0., 1.), (at, 0.)];
        let data = run(&r);
        if at >= 1300. {
            assert!(!data.checked);
            continue;
        }
        assert!(data.partial && data.checked && data.missed.is_empty());
        assert_eq!(data.total, 4);
        assert_eq!(data.score_at(2600.), Some((combo, 155_963)));
        assert_eq!(data.progress(2501.), Some(([1, 0, 0, 0, 0, 0], 1)));
        assert_eq!(data.reference.unwrap().coverage, None);
    }
    r.health.clear();
    assert!(!run(&r).checked);
}

#[test]
fn empty_prefix_cannot_be_verified_by_an_empty_result() {
    for mode in [1, 2, 3] {
        let raw = format!(
            "osu file format v14\n[General]\nMode:{mode}\n[Difficulty]\nCircleSize:4\nOverallDifficulty:5\n[HitObjects]\n256,192,1500,1,0\n"
        );
        let map = rosu_map::Beatmap::from_bytes(raw.as_bytes()).unwrap();
        let mut r = recording(mode, "0|0|0|0,500|0|0|0,2000|0|0|0,", json!([]), json!({}));
        r.health = vec![(500., 0.)];
        let input = Inputs::new(&map, raw.as_bytes(), &r, &AtomicBool::new(false)).unwrap();
        assert!(!input.checked);
        assert!(input.progress(2000.).is_none());
    }
}

#[test]
fn native_time_ramps_keep_map_windows_and_measure_real_offsets() {
    for (name, initial, final_rate) in [("WU", 0.8, 1.5), ("WD", 1.5, 0.75)] {
        for (mode, frames, expected) in [
            (
                3,
                "0|0|0|0,1036|1|0|0,30|0|0|0,2970|2|0|0,30|0|0|0,1000|0|0|0,",
                json!({"great":2}),
            ),
            (
                1,
                "0|0|0|0,1036|0|0|1,30|0|0|0,2970|0|0|1,30|0|0|0,1000|0|0|0,",
                json!({"ok":2}),
            ),
            (
                2,
                "0|64|0|0,1000|64|0|0,3000|192|0|0,1000|192|0|0,",
                json!({"great":2}),
            ),
        ] {
            let raw = format!(
                "osu file format v14\n[General]\nMode:{mode}\n[Difficulty]\nCircleSize:4\nOverallDifficulty:5\n[HitObjects]\n64,192,1000,1,0\n192,192,4000,1,0\n"
            );
            let map = rosu_map::Beatmap::from_bytes(raw.as_bytes()).unwrap();
            let mut r = recording(
                mode,
                frames,
                json!([{"acronym":name,"settings":{"initial_rate":initial,"final_rate":final_rate}}]),
                expected,
            );
            let run =
                |r: &Replay| Inputs::new(&map, raw.as_bytes(), r, &AtomicBool::new(false)).unwrap();
            // 缺少整谱时钟拒绝仅拿初速代替时间曲线。
            assert!(!run(&r).checked);
            r.configure_ramp(1000., 4000.);
            let checked = run(&r);
            assert!(checked.checked, "{mode} {name}");
            assert_eq!(checked.progress(4000.).unwrap().1, 2);
            if mode == 2 {
                assert_eq!(checked.targets.len(), 2);
                continue;
            }
            let first = r.real_time(1036.) - r.real_time(1000.);
            let last = 36. / final_rate;
            assert!((first - 36. / initial).abs() > 0.01);
            assert!((f64::from(checked.mean.unwrap()) - (first + last) * 0.5).abs() < 0.0001);
        }
    }
}

#[test]
fn mania_ramp_and_constant_scroll_use_their_own_multipliers() {
    let raw=b"osu file format v14\n[General]\nMode:3\n[Difficulty]\nCircleSize:4\nOverallDifficulty:5\n[HitObjects]\n64,192,1000,1,0\n192,192,4000,1,0\n";
    let map = rosu_map::Beatmap::from_bytes(raw).unwrap();
    for (name, score) in [("WU", 500_000), ("WD", 500_000), ("CS", 900_000)] {
        let mut r = Replay::test_mania_frames(&[
            (1000., 1.),
            (1050., 0.),
            (4000., 2.),
            (4050., 0.),
            (4400., 0.),
        ]);
        r.mods = vec![json!({"acronym":name})];
        r.configure_ramp(1000., 4000.);
        r.recorded.perfect = 2;
        r.score = score;
        r.max_combo = 2;
        let data = Inputs::new(&map, raw, &r, &AtomicBool::new(false)).unwrap();
        assert_eq!(data.score_at(4100.), Some((2, score as u32)));
    }
}

fn adaptive_actions(mode: u8) -> (String, Replay) {
    let (notes, frames, statistics) = if mode == 3 {
        (
            "64,192,1000,128,0,1800:0:0:0:0:\n192,192,1300,1,0\n320,192,2000,1,0\n448,192,2600,1,0\n64,192,3000,128,0,3600:0:0:0:0:\n",
            "0|0|0|0,1000|1|0|0,285|3|0|0,25|1|0|0,510|0|0|0,169|4|0|0,16|0|0|0,732|0|0|0,223|1|0|0,670|0|0|0,670|0|0|0,",
            json!({"perfect":4,"great":2,"miss":1}),
        )
    } else {
        (
            "64,192,1000,1,4\n192,192,1300,1,0\n192,192,1700,2,0,L|292:192,1,100\n320,192,2600,1,0\n448,192,3000,1,0\n64,192,3600,1,0\n",
            "0|0|0|0,1000|0|0|5,50|0|0|0,235|0|0|1,20|0|0|0,395|0|0|1,10|0|0|0,240|0|0|1,10|0|0|0,240|0|0|1,10|0|0|0,379|0|0|1,10|0|0|0,481|0|0|0,550|0|0|1,10|0|0|0,660|0|0|0,",
            json!({"great":4,"miss":1}),
        )
    };
    let raw = format!(
        "osu file format v14\n[General]\nMode:{mode}\n[Difficulty]\nCircleSize:4\nOverallDifficulty:5\nSliderMultiplier:1\nSliderTickRate:1\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n{notes}"
    );
    let r = recording(
        mode,
        frames,
        json!([{"acronym":"AS","settings":{"adjust_pitch":false}}]),
        statistics,
    );
    (raw, r)
}

#[test]
fn adaptive_lanes_follow_head_tail_and_ignore_taiko_bonuses() {
    // 本机 osu!lazer 2026.1223.1 用相同判定事件每毫秒更新一次。
    for (mode, samples) in [
        (
            1,
            [1.00089213743, 1.00093984958, 1.00093984962, 1.00103783606],
        ),
        (
            3,
            [1.00089213743, 1.00213081362, 1.00213180858, 1.00430334299],
        ),
    ] {
        let (raw, mut r) = adaptive_actions(mode);
        let map = rosu_map::Beatmap::from_bytes(raw.as_bytes()).unwrap();
        let flag = AtomicBool::new(false);
        let data = Inputs::playable(&map, raw.as_bytes(), &mut r, None, &flag).unwrap();
        assert!(
            data.estimated_rate && data.checked && !data.map_clock(),
            "mode {mode}"
        );
        for (at, expected) in [1500., 2500., 2890., 4000.].into_iter().zip(samples) {
            assert!(
                (f64::from(r.rate_at(at)) - expected).abs() < 1e-6,
                "{mode} {at} {}",
                r.rate_at(at)
            );
        }
        assert_eq!(r.music_pitch(), Some(1.));
        let timing = if mode == 3 {
            [
                (1000., 1000.),
                (1285., 1300.),
                (1989., 2000.),
                (2960., 3000.),
            ]
        } else {
            [
                (1000., 1000.),
                (1285., 1300.),
                (2589., 2600.),
                (3630., 3600.),
            ]
        };
        let expected = timing
            .into_iter()
            .map(|(a, b)| r.real_time(a) - r.real_time(b))
            .sum::<f64>()
            / 4.;
        assert!((f64::from(data.mean.unwrap()) - expected).abs() < 1e-5);
        for ms in [0., 1., 2034., 1200., 3988., 4300.] {
            assert!((r.map_time(r.real_time(ms)) - ms).abs() < 1e-6);
        }
        let (raw, mut empty) = adaptive_actions(mode);
        empty.recorded = Default::default();
        let unknown = Inputs::playable(&map, raw.as_bytes(), &mut empty, None, &flag).unwrap();
        assert!(unknown.map_clock() && !unknown.checked && !empty.is_variable());
        assert!(unknown.missed.is_empty() && unknown.mean.is_none());
        assert_eq!(data.lanes, unknown.lanes);
    }
}

#[test]
fn peak_excludes_unreachable_preroll_but_counts_the_window_at_zero() {
    let r = recording(
        3,
        "-1500|15|0|0,20|0|0|0,980|3|0|0,10|0|0|0,1490|1|0|0,200|0|0|0,",
        json!([]),
        json!({}),
    );
    let raw=b"osu file format v14\n[General]\nMode:3\n[Difficulty]\nCircleSize:4\n[HitObjects]\n64,192,1000,1,0\n";
    let map = rosu_map::Beatmap::from_bytes(raw).unwrap();
    let input = Inputs::new(&map, raw, &r, &AtomicBool::new(false)).unwrap();
    assert_eq!(input.total, 7);
    assert_eq!(input.activity.peak.count, 2);
    assert_eq!(input.activity.peak.ms, 0.);
    assert_eq!(input.activity.peak, input.activity.point_at(0.));
}

#[test]
fn raw_peak_excludes_the_oldest_boundary_and_keeps_all_chord_changes() {
    let r = Replay::test_mania_frames(&[
        (100., 3.),
        (100., 0.),
        (100., 3.),
        (110., 0.),
        (1099., 4.),
        (1100., 0.),
        (1100., 15.),
        (1200., 0.),
    ]);
    let raw=b"osu file format v14\n[General]\nMode:3\n[Difficulty]\nCircleSize:4\n[HitObjects]\n64,192,100,1,0\n";
    let map = rosu_map::Beatmap::from_bytes(raw).unwrap();
    let input = Inputs::new(&map, raw, &r, &AtomicBool::new(false)).unwrap();
    assert_eq!(input.total, 9);
    assert_eq!(input.activity.peak.count, 5);
    // 1099 和 1100 都是 5 次，定位应指向首次达到峰值的那一帧。
    assert_eq!(input.activity.peak.ms, 1099.);
}

#[test]
#[ignore = "密集变速录像的按键峰值、分数、回拖与释放"]
fn local_adaptive_lanes() {
    use std::fmt::Write as _;
    let mut raw = String::from(
        "osu file format v14\n[General]\nMode:3\n[Difficulty]\nCircleSize:4\nOverallDifficulty:5\n[HitObjects]\n",
    );
    let mut states = Vec::new();
    let count = 45_000;
    for i in 0..count {
        let at = 1000 + 100 * i;
        let key = i % 4;
        writeln!(&mut raw, "{},192,{at},1,0", 64 + 128 * key).unwrap();
        let t = (at - 15 + i % 13) as f32;
        states.push((t, (1 << key) as f32));
        states.push((t + 40., 0.));
    }
    let map = rosu_map::Beatmap::from_bytes(raw.as_bytes()).unwrap();
    let mut r = Replay::test_mania_frames(&states);
    r.mods = vec![json!({"acronym":"AS"})];
    r.recorded.perfect = count;
    r.max_combo = count;
    r.score = 500_000;
    let start = std::time::Instant::now();
    let mut peak = 0;
    for _ in 0..4 {
        r.curve = None;
        let input =
            Inputs::playable(&map, raw.as_bytes(), &mut r, None, &AtomicBool::new(false)).unwrap();
        assert!(input.estimated_rate && input.checked);
        assert_eq!(input.score_at(r.last_ms), Some((count, 500_000)));
        let mut left = 0;
        let mut exact = 0;
        for i in 0..count as usize {
            let at = states[2 * i].0;
            let from = r.advance(at, -1000.);
            while states[left * 2].0 <= from {
                left += 1;
            }
            exact = exact.max(i - left + 1);
        }
        assert_eq!(input.activity.peak.count as usize, exact);
        for point in input.activity.bins.iter().filter(|p| p.count > 0) {
            let from = r.advance(point.ms, -1000.);
            let actual: usize = input.lanes.iter().map(|l| l.at(point.ms, from).2).sum();
            assert_eq!(actual, point.count as usize);
        }
        peak = exact;
        for i in (0..10_000).rev() {
            let target = i as f64 * 450.;
            assert!((r.map_time(r.real_time(target)) - target).abs() < 1e-5);
        }
    }
    println!(
        "4 x {count} mania AS, peak {peak}, elapsed {:?}",
        start.elapsed()
    );
}
