//! 端到端边界回归。合成原始 .osr 的增量帧，经实际解码、堆叠、判定和索引后核对，
//! 避免只测单个公式，漏掉同毫秒事件顺序和提前失败后的统计变化。
use super::{Grade, Part, recorded, recorded_with_health, run, scoring_end};
use serde_json::json;
use std::fmt::Write as _;

#[test]
fn lazer_window_revision_applies_to_early_late_and_slider_heads() {
    let objects = "100,50,500,1,0\n200,100,1000,2,0,L|250:100,1,50\n300,100,1500,1,0";
    let mut replay = recorded(
        "0|0|0|0,450|100|50|1,50|100|50|0,550|200|100|1,100|250|100|0,401|300|100|2,200|300|100|0,",
    );
    let current = run(&replay, objects);
    assert_eq!(current.windows, [49.5, 99.5, 149.5]);
    assert_eq!(current.at(1800.).great, 0);
    assert!(current.next_boundary(0.).is_none());
    replay.original_hit_windows = true;
    let earlier = run(&replay, objects);
    assert_eq!(earlier.windows, [50., 100., 150.]);
    assert_eq!(earlier.first_event(0).unwrap().result, Grade::Great);
    assert_eq!(earlier.first_event(1).unwrap().result, Grade::Great);
    assert_eq!(earlier.first_event(2).unwrap().result, Grade::Ok);
    assert_eq!(earlier.next_boundary(0.), Some((450., 2)));
    assert_eq!(earlier.next_boundary(450.), Some((1050., 2)));
    assert_eq!(earlier.next_boundary(1800.), Some((450., 2)));
    replay.recorded.great = 2;
    replay.recorded.ok = 1;
    assert!(run(&replay, objects).next_boundary(0.).is_none());
}

#[test]
fn recorded_da_changes_radius_and_hit_windows_beyond_ten() {
    let notes = "100,50,500,1,0\n200,100,1000,1,0";
    let mut replay = recorded("0|0|0|0,500|107|50|1,100|107|50|0,400|205|100|1,100|205|100|0,");
    let profile = |cs| json!({"acronym":"DA","settings":{"circle_size":cs,"overall_difficulty":11,"approach_rate":-10,"extended_limits":true}});
    replay.mods = vec![profile(11)];
    let j = run(&replay, notes);
    assert_eq!(j.windows, [13.5, 51.5, 89.5]);
    // CS 11 的半径约 5.12 px，7 px 在圈外，5 px 在圈内。
    assert_eq!(j.first_event(0).unwrap().result, Grade::Miss);
    assert_eq!(j.first_event(1).unwrap().result, Grade::Great);
    replay.mods = vec![profile(10)];
    assert_eq!(run(&replay, notes).at(1100.).great, 2);
}

#[test]
fn terminal_zero_health_keeps_the_last_hit_but_not_the_animation() {
    let notes = "100,50,500,1,0\n250,140,650,1,0\n420,100,760,1,0\n256,192,960,8,0,1460";
    let frames = "0|0|0|0,500|100|50|1,50|100|50|0,100|250|140|2,25|250|140|0,85|420|100|1,40|420|100|0,660|256|192|0,";
    // 血量保留小数时间，录帧为整数毫秒。最后一帧可能向上取整到 650。
    let mut r = recorded_with_health(frames, "0|1,649.8|0,");
    assert_eq!(scoring_end(&r), 650.);
    let j = run(&r, notes);
    assert_eq!(j.at(649.).great, 1);
    assert_eq!(j.at(650.).great, 2);
    let final_state = j.at(r.last_ms);
    assert_eq!((final_state.combo, final_state.miss), (2, 0));
    assert_eq!(j.objects, [Some(0), Some(1), None, None]);
    assert!(j.next_mistake(0., true, None).is_none());

    // NF 允许在血量归零后继续。历史上曾归零、结尾却已回复，也不是提前失败。
    r.mods = vec![json!({"acronym":"NF"})];
    for replay in [r, recorded_with_health(frames, "0|1,649.8|0,1100|0.2,")] {
        assert_eq!(scoring_end(&replay), replay.last_ms);
        let end = run(&replay, notes).at(replay.last_ms);
        assert_eq!((end.great, end.miss, end.max_combo), (3, 1, 3));
    }
}

#[test]
fn strict_tracking_can_break_before_a_repeat_even_in_a_truncated_replay() {
    let chart = "100,50,500,2,0,L|200:50,2,100";
    let mut r = recorded_with_health(
        "0|0|0|0,500|100|50|1,35|135|50|0,15|150|50|1,50|200|50|1,100|100|50|1,",
        "0|1,535|0,",
    );
    r.mods = vec![json!({"acronym":"ST"})];
    let strict = run(&r, chart);
    assert_eq!(strict.events.len(), 2);
    assert_eq!(
        (
            strict.events[1].ms,
            strict.events[1].part,
            strict.events[1].result
        ),
        (535., Part::Tail, Grade::Drop)
    );
    assert_eq!(strict.at(600.).combo, 0);
    r.mods.clear();
    let normal = run(&r, chart);
    assert_eq!(normal.events.len(), 1);
    assert_eq!(normal.at(600.).combo, 1);
}

#[test]
fn failure_during_slider_never_completes_an_unplayed_repeat_or_classic_grade() {
    let mut r = recorded_with_health(
        "0|0|0|0,500|100|50|1,50|150|50|1,50|200|50|1,50|250|50|1,50|300|50|1,200|100|50|0,",
        "0|1,600|0,",
    );
    for classic in [false, true] {
        if classic {
            r.mods = vec![json!({"acronym":"CL"})];
        }
        let j = run(&r, "100,50,500,2,0,L|300:50,2,200");
        let parts: Vec<_> = j.events.iter().map(|e| (e.part, e.ms)).collect();
        assert_eq!(
            parts,
            [(Part::Head, 500.), (Part::Tick, 550.), (Part::Tick, 600.)]
        );
        assert_eq!(j.objects[0], (!classic).then_some(0));
        assert!(j.tracking(0, 600.));
        assert!(!j.tracking(0, 601.));
        assert_eq!(j.at(599.).combo, 2);
        assert_eq!(j.at(r.last_ms).combo, 3);
        assert!(j.mistakes().is_empty());
    }
}

#[test]
fn grade_boundaries_use_signed_offsets_in_map_time() {
    use Grade::{Great, Meh, Miss, Ok as Good};
    // OsuHitWindows 在 OD 5 下的单侧窗口为 49.5 / 99.5 / 149.5 ms。
    // 两侧各取边界内外一个整数，含自动超时与最后一次输入恰好同帧的情形。
    let cases = [
        (-150, Miss),
        (-149, Meh),
        (-100, Meh),
        (-99, Good),
        (-50, Good),
        (-49, Great),
        (0, Great),
        (49, Great),
        (50, Good),
        (99, Good),
        (100, Meh),
        (149, Meh),
        (150, Miss),
    ];
    // 命中的偏移关于 0 对称，因此真值可由平方均值直接求得。
    let sum_squares: f32 = cases
        .iter()
        .filter(|(_, grade)| *grade != Miss)
        .map(|(offset, _)| (offset * offset) as f32)
        .sum();
    let expected_ur = (sum_squares / 11.).sqrt() * 10.;
    let mut notes = String::new();
    let mut frames = String::from("0|0|0|0,");
    let mut previous = 0;
    for (i, (offset, _)) in cases.iter().enumerate() {
        // 同位置物件间隔要超过 AR 5 默认的 840 ms 叠打阈值，避免测试到空间偏移。
        let start = 1000 + i as i32 * 1000;
        writeln!(notes, "100,50,{start},1,0").unwrap();
        let t = start + offset;
        write!(frames, "{}|100|50|1,10|100|50|0,", t - previous).unwrap();
        previous = t + 10;
    }
    let mut r = recorded(&frames);
    for rate in [1., 1.5] {
        r.clock_rate = rate;
        let j = run(&r, &notes);
        assert_eq!(j.windows, [49.5, 99.5, 149.5]);
        assert_eq!(j.events.len(), cases.len());
        for (i, (offset, expected)) in cases.into_iter().enumerate() {
            let event = j.first_event(i).unwrap();
            assert_eq!(event.result, expected, "offset={offset} rate={rate}");
            assert_eq!(event.offset_ms, (expected != Miss).then_some(offset as f32));
            assert_eq!(event.sound, expected != Miss);
        }
        assert_eq!(j.mistakes(), &[0, 12]);
        assert!((j.ur(r.last_ms).unwrap() * rate - expected_ur).abs() < 0.01);
    }
}

#[test]
fn fractional_deltas_round_individually_before_judging_or_unlocking() {
    // 900.5 + 50.5 逐段取偶数是 950，并非 951。松键仍在 950，下一击在 952。
    let r = recorded("0|0|0|0,900.5|100|50|0,50.5|100|50|1,0.5|100|50|0,1.5|180|50|2,50|180|50|0,");
    let j = run(&r, "100,50,1000,1,0\n180,50,1001,1,0");
    let [a, b] = j.events.as_slice() else {
        panic!("应恰好命中两次")
    };
    assert_eq!(
        (a.ms, a.frame, a.result, a.offset_ms),
        (950., 2, Grade::Ok, Some(-50.))
    );
    assert_eq!(
        (b.ms, b.frame, b.result, b.offset_ms),
        (952., 4, Grade::Great, Some(-49.))
    );
    assert_eq!((j.at(951.).combo, j.at(952.).combo), (1, 2));
}

#[test]
fn equal_start_times_allow_either_hit_order_without_skipping_the_other() {
    // StartTimeOrderedHitPolicy 枚举到严格早于目标的物件，同起点不互相强制漏击。
    let r = recorded("0|0|0|0,980|380|120|1,20|380|120|0,20|60|120|2,50|60|120|0,");
    let j = run(&r, "60,120,1000,1,0\n380,120,1000,1,0");
    assert_eq!(j.objects, [Some(1), Some(0)]);
    assert_eq!(j.first_event(0).unwrap().offset_ms, Some(20.));
    assert_eq!(j.first_event(1).unwrap().offset_ms, Some(-20.));
    assert_eq!(j.at(1000.).combo, 1);
    assert_eq!(j.at(1020.).combo, 2);
    assert!(j.mistakes().is_empty());
}

#[test]
fn classic_autopilot_uses_the_narrower_early_click_range() {
    let note = "100,50,1000,1,0";
    for early in [199, 200, 201] {
        let mut r = recorded(&format!(
            "0|0|0|0,{}|100|50|1,10|100|50|0,{}|100|50|2,300|100|50|0,",
            1000 - early,
            early - 10
        ));
        r.mods = vec![json!({"acronym":"CL"})];
        assert_eq!(run(&r, note).first_event(0).unwrap().result, Grade::Miss);
        r.mods.push(json!({"acronym":"AP"}));
        let expected = if early >= 200 {
            Grade::Great
        } else {
            Grade::Miss
        };
        assert_eq!(
            run(&r, note).first_event(0).unwrap().result,
            expected,
            "early {early}"
        );
        r.mods[0]["settings"] = json!({"classic_note_lock":false});
        assert_eq!(run(&r, note).first_event(0).unwrap().result, Grade::Miss);
    }
}

#[test]
fn classic_positive_stack_requires_the_previous_circle_to_be_judged() {
    let notes = "100,50,1000,1,0\n100,50,1002,1,0";
    // x=135 只落在右下方的第二个圆内。第一个尚未判定时应忽略它。
    let mut r = recorded(
        "0|0|0|0,1002|135|50|1,8|135|50|0,10|100|50|2,5|100|50|0,5|135|50|1,400|135|50|0,",
    );
    r.mods = vec![json!({"acronym":"CL"})];
    let events = run(&r, notes);
    assert_eq!(events.first_event(0).unwrap().ms, 1020.);
    assert_eq!(events.first_event(1).unwrap().ms, 1030.);
    assert_eq!(events.at(1400.).great, 2);
}

#[test]
fn classic_note_lock_allows_three_milliseconds_of_unsnapped_overlap() {
    // LegacyHitPolicy 对上个物件结束到下个物件起点间的偏差保留 3 ms 容差。
    let mut r = recorded("0|0|0|0,1003|300|60|1,10|300|60|0,250|300|60|0,");
    let three = "40,60,1000,1,0\n300,60,1003,1,0";
    let four = "40,60,1000,1,0\n300,60,1004,1,0";
    let normal = run(&r, four);
    assert_eq!(normal.first_event(0).unwrap().ms, 1003.);
    assert_eq!(normal.first_event(1).unwrap().result, Grade::Great);
    r.mods = vec![json!({"acronym":"CL","settings":{"no_slider_head_accuracy":false}})];
    let classic = run(&r, three);
    assert_eq!(classic.first_event(1).unwrap().result, Grade::Great);
    assert_eq!(classic.first_event(0).unwrap().ms, 1150.);
    assert_eq!(run(&r, four).at(r.last_ms).miss, 2);
}

#[test]
fn missing_samples_and_non_play_actions_cannot_create_a_new_press() {
    // 中段缺帧，只有移动、烟雾键和同一侧键鼠标记切换。整段左键始终按住。
    let r = recorded(
        "0|0|0|0,500|100|50|1,300|200|100|17,300|380|200|5,300|380|200|0,200|100|50|2,20|100|50|0,",
    );
    let j = run(
        &r,
        "100,50,500,1,0\n200,100,800,1,0\n380,200,1100,1,0\n100,50,1600,1,0",
    );
    let events: Vec<_> = j.events.iter().map(|e| (e.ms, e.result)).collect();
    assert_eq!(
        events,
        [
            (500., Grade::Great),
            (950., Grade::Miss),
            (1250., Grade::Miss),
            (1600., Grade::Great)
        ]
    );
    assert_eq!(j.at(949.).combo, 1);
    assert_eq!(j.at(950.).combo, 0);
    assert_eq!(j.at(1600.).combo, 1);
    assert_eq!(
        j.events[j.next_mistake(950., true, None).unwrap()].object,
        2
    );
    assert_eq!(
        j.events[j.next_mistake(1250., false, None).unwrap()].object,
        1
    );
}

#[test]
fn failure_animation_without_health_uses_elapsed_time_at_the_original_rate() {
    // 对 2.5 秒内由 1 线性降至 0 的频率积分，按 60 Hz 合成轨迹。
    // 不写任何血量或最终统计，原速和 DT 都应保留失败瞬间的最后一击。
    for rate in [1., 1.5, 0.75] {
        let mut frames = String::from("0|0|0|0,4000|100|50|1,");
        let mut last = 0;
        for i in 1..=150 {
            let t = f64::from(i) / 60.;
            let elapsed = ((t - t * t / 5.) * 1000. * f64::from(rate)).round_ties_even() as i32;
            write!(frames, "{}|100|50|1,", elapsed - last).unwrap();
            last = elapsed;
        }
        let mut r = recorded(&frames);
        r.clock_rate = rate;
        assert!((scoring_end(&r) - 4000.).abs() <= 0.5, "rate={rate}");
        // 0.75 倍下的动画末帧为半毫秒，无法仅从录像精确区分起点的两侧。
        if rate >= 1. {
            let j = run(&r, "100,50,4000,1,0\n350,150,4500,1,0");
            assert_eq!(j.objects, [Some(0), None]);
            assert_eq!(j.at(r.last_ms).great, 1);
        }
        r.mods = vec![json!({"acronym":"NF"})];
        assert_eq!(scoring_end(&r), r.last_ms);
    }
}

#[test]
fn a_single_extra_judgement_frame_at_the_fade_boundary_keeps_the_last_miss() {
    // 1.5x 下相邻轨迹帧至少间隔 25 ms。4020 ms 的额外录帧正好
    // 对应 OD5 最后一枚圆圈的到期时刻，动画结束时估算的起点却在 4000 ms。
    for (key, sparse, keep) in [(0, false, true), (1, false, false), (0, true, false)] {
        let mut frames = format!("0|0|0|0,3900|0|0|1,97|0|0|0,23|0|0|{key},");
        let mut last = 20;
        for i in 2..=150 {
            let t = f64::from(i) / 60.;
            let elapsed = ((t - t * t / 5.) * 1500.).round_ties_even() as i32;
            write!(frames, "{}|0|0|{key},", elapsed - last).unwrap();
            last = elapsed;
        }
        let mut r = recorded(&frames);
        r.clock_rate = 1.5;
        r.sparse_judgements = sparse;
        assert_eq!(scoring_end(&r), if keep { 4020. } else { 4000. });
        let j = run(&r, "256,192,3870,1,0\n256,192,4000,1,0");
        assert_eq!(j.at(r.last_ms).miss, u32::from(keep));
        assert!(j.objects[1].is_none());
    }
}

#[test]
fn rounded_final_frames_preserve_the_measured_slowdown() {
    let mut frames = String::from("0|0|0|0,4000|100|50|1,");
    let mut last = 0;
    for i in 1..=150 {
        let t = f64::from(i) / 60.;
        let elapsed = ((t - t * t / 5.) * 1000.).round_ties_even() as i32;
        write!(frames, "{}|100|50|1,", elapsed - last).unwrap();
        last = elapsed;
    }
    frames.push_str(&"0|100|50|1,".repeat(9));
    let r = recorded(&frames);
    assert!(
        r.frames()
            .last_chunk::<10>()
            .unwrap()
            .iter()
            .all(|f| f.ms == r.last_ms)
    );
    assert_eq!(scoring_end(&r), 4000.);
    let j = run(&r, "100,50,4000,1,0\n350,150,4500,1,0");
    assert_eq!(j.objects, [Some(0), None]);

    frames.push_str("0|100|50|0,0|100|50|1,");
    let changed = recorded(&frames);
    assert_eq!(scoring_end(&changed), changed.last_ms);
}

#[test]
fn duplicate_or_dense_constant_rate_frames_are_not_a_failure_animation() {
    // 前 20 帧为正常轨迹，之后是同毫秒或等间隔的换键。只有一次突变，没有持续减速。
    for delta in [0, 1] {
        let mut frames = String::from("0|0|0|0,3000|300|100|0,");
        for _ in 0..20 {
            frames.push_str("17|300|100|0,");
        }
        for i in 0..20 {
            write!(frames, "{delta}|300|100|{},", 1 - i % 2).unwrap();
        }
        let r = recorded(&frames);
        assert_eq!(scoring_end(&r), r.last_ms);
        let j = run(&r, "300,100,3340,1,0");
        assert_eq!(j.at(r.last_ms).great, 1);
    }
}

#[test]
fn confirmed_or_long_expired_circle_does_not_steal_a_new_click() {
    let notes = "100,50,500,1,0\n100,50,651,1,0";
    let mut capture = recorded("0|0|0|0,649|100|50|0,2|100|50|1,20|100|50|0,200|100|50|0,");
    // 明确录到 650 的超时帧后，下一次输入应命中后一个圆圈。缺大段输入
    // 和 stable 同样不能假设只隔一次更新，要保留先前的超时处理。
    capture.is_lazer = false;
    for replay in [
        recorded("0|0|0|0,649|100|50|0,1|100|50|0,1|100|50|1,20|100|50|0,200|100|50|0,"),
        recorded("0|0|0|0,651|100|50|1,20|100|50|0,200|100|50|0,"),
        capture,
    ] {
        let j = run(&replay, notes);
        assert_eq!(j.first_event(0).unwrap().ms, 650.);
        assert_eq!(j.first_event(1).unwrap().result, Grade::Great);
    }
}

#[test]
fn unrelated_press_on_the_deadline_cannot_hit_a_slider_head_from_afar() {
    // 650 时光标在滑条球上，距头 150 px，按下另一键也没有打到头。
    // 头部在帧尾自动超时，已过的刻度要在下一帧 651 一起处理。
    let slider = "100,50,500,2,0,L|300:50,1,200";
    for key in [1, 3] {
        let r = recorded(&format!(
            "0|100|50|1,500|100|50|1,149|249|50|1,1|250|50|{key},1|251|50|{key},13|264|50|{key},36|300|50|{key},100|300|50|0,"
        ));
        let j = run(&r, slider);
        let head = &j.events[0];
        assert_eq!((head.ms, head.frame, head.result), (650., 3, Grade::Miss));
        assert_eq!(j.at(650.).combo, 0);
        assert_eq!(j.at(651.).combo, 3);
        assert!(
            j.events[1..4]
                .iter()
                .all(|e| e.ms == 651. && e.frame == 4 && e.part == Part::Tick)
        );
    }
}
