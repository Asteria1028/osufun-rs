use super::*;
use crate::preview::Point2;
use crate::preview::recording::{layout, stack};
use anyhow::Context;
use serde_json::json;

#[cfg(all(lazer_calculator, windows))]
mod native_input;

#[test]
fn full_ruleset_budget_includes_unplayed_sliders_and_honours_cancellation() -> Result<()> {
    let cancel = AtomicBool::new(false);
    let bytes = b"osu file format v14\n[Difficulty]\nSliderMultiplier:1\nSliderTickRate:4\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n100,50,500,1,0\n180,120,6000,2,0,L|220:50,2000,8000\n";
    let mut map = crate::beatmap::decode::<Beatmap>(bytes, &cancel)?;
    assert!(!within_budget(&map, &cancel)?);
    map.hit_objects.truncate(1);
    assert!(within_budget(&map, &cancel)?);
    cancel.store(true, Ordering::Release);
    assert!(within_budget(&map, &cancel).is_err());
    Ok(())
}

fn run(bytes: &[u8], replay: &mut Replay) -> Result<(ScoreTimeline, Judgements)> {
    let (score, j, _) = evaluate(bytes, replay)?;
    Ok((score, j))
}

fn evaluate(bytes: &[u8], replay: &mut Replay) -> Result<(ScoreTimeline, Judgements, bool)> {
    evaluate_with_client(bytes, replay, None)
}

fn evaluate_with_client(
    bytes: &[u8],
    replay: &mut Replay,
    client: Option<&std::path::Path>,
) -> Result<(ScoreTimeline, Judgements, bool)> {
    let cancel = AtomicBool::new(false);
    let mut map = Beatmap::from_bytes(bytes)?;
    let base = Base::new(&map);
    let layout = layout(&replay.mods, &mut map);
    let mut chart = Chart::new(&mut map, Some(replay.last_ms), &cancel)?;
    stack::apply(
        &mut chart,
        &layout,
        map.format_version,
        map.stack_leniency,
        &cancel,
    )?;
    let (score, j) = crate::preview::recording::reconstruct(
        &map,
        &chart,
        layout.mods,
        replay,
        base,
        client.map(|exe| (bytes, exe)),
        &cancel,
    )?;
    // 旧版录像的提示文案不一定包含转盘差异，单独核对两档奖励次数。
    let bonus =
        spinner::Bonus::build(&map, &chart, replay, &cancel)?.is_some_and(|b| b.matches(replay));
    Ok((score, j, bonus))
}

#[test]
#[ignore = "只读最近 100 场本机录像及谱面，核验标准化分数。不读歌曲和音效，不启动游戏"]
fn local_standard_score_validation() -> Result<()> {
    let root = crate::lazer::Location::default().resolve()?;
    let (_, plays) = crate::lazer::scores::recent(&root, "", 0, None)?.context("没有本机成绩")?;
    let cancel = AtomicBool::new(false);
    let mut total = 0;
    let mut exact = 0;
    let mut spinner_differences = 0;
    let mut aligned = 0;
    let mut aligned_exact = 0;
    let mut skipped = 0;
    let mut errors = Vec::new();
    for local in plays
        .iter()
        .filter_map(|p| p.local.as_ref())
        .filter(|s| s.has_replay())
        .take(100)
    {
        let mut replay = Replay::parse(&local.replay_bytes(&cancel)?)?;
        let (score, j) = run(&local.bytes()?, &mut replay)?;
        let Some(value) = score.at(replay.last_ms) else {
            skipped += 1;
            continue;
        };
        let delta = value as i64 - replay.score as i64;

        total += 1;
        aligned += usize::from(j.aligned);
        exact += usize::from(delta == 0);
        spinner_differences +=
            usize::from(j.aligned && delta != 0 && score.note == Some(BONUS_DIFF));
        aligned_exact += usize::from(delta == 0 && j.aligned);
        errors.push(delta.unsigned_abs());
        assert_eq!(score.agrees(&replay), Some(delta == 0));
    }
    errors.sort_unstable();
    ensure!(total > 0, "缺少可核验的回放");
    println!(
        "末帧总分一致 {exact}/{total}，判定一致时总分也一致 {aligned_exact}/{aligned}，其中转盘奖励差异 {spinner_differences} 局。跳过 {skipped} 局。绝对误差中位数 {}，P95 {}，最大 {}",
        errors[total / 2],
        errors[total * 95 / 100],
        errors[total - 1]
    );
    Ok(())
}

fn fixture() -> Replay {
    Replay::parse(&crate::replay::test_osr("0123456789abcdef0123456789abcdef")).unwrap()
}

fn map(objects: &str) -> Vec<u8> {
    format!("osu file format v14\n[Difficulty]\nCircleSize:4\nHPDrainRate:5\nOverallDifficulty:5\nApproachRate:8\nSliderMultiplier:1\nSliderTickRate:2\n[TimingPoints]\n0,100,4,2,1,75,1,0\n[HitObjects]\n{objects}\n").into_bytes()
}

fn event(part: Part, result: Grade) -> Event {
    Event {
        ms: 0.,
        frame: 0,
        object: 0,
        part,
        result,
        sound: false,
        legacy_end_value: false,
        offset_ms: None,
        pos: Point2::default(),
        node: 0,
    }
}

#[test]
fn legacy_score_v1_shows_only_an_independently_verified_timeline() {
    let raw = map("100,50,500,1,0\n180,120,800,1,0\n240,180,1200,1,0");
    let mut replay = fixture();
    replay.version = 20250101;
    replay.is_lazer = false;
    replay.recorded = crate::profile::Judgments {
        great: 3,
        ..Default::default()
    };
    replay.max_combo = 3;
    // 难度系数为 4。前两个圈都没有连击加成，第三个加 12 × 4。
    replay.score = 948;
    let (score, j) = run(&raw, &mut replay).unwrap();
    assert!(j.aligned);
    assert_eq!(score.agrees(&replay), Some(true));
    assert_eq!(score.at(1200.), Some(948));
    assert_eq!(score.at(799.), Some(300));
    assert_eq!(score.at(1199.), Some(600));
    replay.mods = vec![json!({"acronym":"HD"})];
    // 48 × 1.06 = 50.88，逐个物件截断而不是四舍五入。
    replay.score = 950;
    assert_eq!(run(&raw, &mut replay).unwrap().0.at(1200.), Some(950));
    replay.score = 951;
    let (hidden, unchanged) = run(&raw, &mut replay).unwrap();
    assert!(hidden.at(1200.).is_none());
    assert!(hidden.points.is_empty());
    assert_eq!(j.events, unchanged.events);
    replay.score = 950;
    replay.max_combo -= 1;
    assert!(run(&raw, &mut replay).unwrap().0.at(1200.).is_none());
    replay.max_combo += 1;
    replay.mods.push(json!({"acronym":"SV2"}));
    assert!(run(&raw, &mut replay).unwrap().0.at(1200.).is_none());
}

#[test]
fn stable_score_v2_scales_the_whole_play_and_requires_exact_totals() {
    let raw = map("100,50,500,1,0\n180,120,800,1,0\n240,180,1200,1,0");
    let mut r = fixture();
    r.version = 20250101;
    r.is_lazer = false;
    r.recorded = crate::profile::Judgments {
        great: 3,
        ..Default::default()
    };
    r.max_combo = 3;
    r.mods = vec![json!({"acronym":"SV2"}), json!({"acronym":"NF"})];
    r.score = 1_000_000;
    let (score, _) = run(&raw, &mut r).unwrap();
    // 3 个全 300 的物件按 11、12、13 加权。准度部分每个物件 10 万分。
    assert_eq!(score.at(1200.), Some(1_000_000));
    assert_eq!(score.at(1199.), Some(647_222));
    assert_eq!(score.at(799.), Some(313_889));
    assert_eq!(score.at(499.), Some(0));
    for (name, total) in [("HR", 1_100_000), ("DT", 1_200_000), ("HD", 1_060_000)] {
        r.mods = vec![json!({"acronym":"SV2"}), json!({"acronym":name})];
        r.score = total;
        let flipped = map("100,334,500,1,0\n180,264,800,1,0\n240,204,1200,1,0");
        let chart = if name == "HR" { &flipped } else { &raw };
        let (valid, first) = run(chart, &mut r).unwrap();
        assert_eq!(valid.at(1200.), Some(total));
        r.score -= 1;
        let (hidden, replayed) = run(chart, &mut r).unwrap();
        assert!(hidden.points.is_empty());
        assert_eq!(first.events, replayed.events);
    }
    r.score = 1_060_000;
    r.max_combo = 2;
    assert!(run(&raw, &mut r).unwrap().0.at(1200.).is_none());
}

#[test]
fn timeline_uses_whole_map_not_recorded_total_and_seeks_both_ways() {
    let mut replay = fixture();
    let chart = map("100,50,500,1,0\n180,120,800,1,0");
    let (score, _) = run(&chart, &mut replay).unwrap();
    assert_eq!(score.at(0.), Some(0));
    assert_eq!(score.at(499.), Some(0));
    // 一半的准确率进度和 1 / (1 + √2) 的连击进度。
    assert_eq!(score.at(500.), Some(457_107));
    assert_eq!(score.at(800.), Some(1_000_000));
    assert_eq!(score.at(700.), Some(457_107));
    assert_eq!(score.agrees(&replay), Some(false));
    replay.score = 1_000_000;
    replay.recorded.small_bonus = 88;
    let (changed, _) = run(&chart, &mut replay).unwrap();
    assert_eq!(changed.points, score.points);
    assert_eq!(changed.agrees(&replay), Some(true));
    let incomplete = map("100,50,500,1,0\n180,120,9000,1,0");
    let (score, _) = run(&incomplete, &mut replay).unwrap();
    assert_eq!(score.at(replay.last_ms), Some(457_107));
}

#[test]
fn slider_tail_accuracy_combo_and_classic_small_tick_are_distinct() {
    let mut normal = Running::default();
    normal.apply(&event(Part::Head, Grade::Great), false);
    normal.apply(&event(Part::Tail, Grade::Drop), false);
    assert_eq!(
        (normal.combo, normal.possible, normal.earned),
        (1, 450, 300)
    );
    assert_eq!(normal.portion, 300.);
    let mut classic = Running::default();
    classic.apply(&event(Part::Head, Grade::Hit), true);
    classic.apply(&event(Part::Tail, Grade::Drop), true);
    assert_eq!(
        (classic.combo, classic.possible, classic.earned),
        (1, 40, 30)
    );
    assert_eq!(classic.portion, 40.);
    classic.apply(&event(Part::Slider, Grade::Ok), true);
    assert_eq!(
        (classic.combo, classic.possible, classic.earned),
        (2, 340, 130)
    );
    assert_eq!(classic.portion, 40. + 300. * 2_f64.sqrt());
    classic.apply(&event(Part::Tick, Grade::Drop), true);
    assert_eq!(classic.combo, 0);
}

#[test]
fn strict_tracking_scores_once_at_the_first_loss_and_retains_later_ticks() -> Result<()> {
    let bytes = map("100,50,500,2,0,L|200:50,1,100");
    let frames = "0|0|0|0,500|100|50|1,20|120|50|0,10|130|50|1,20|150|50|1,14|164|50|1,36|200|50|1,200|200|50|0,";
    for (build, graded) in [
        ("2025.225.0-lazer", true),
        ("2025.702.0-tachyon", true),
        ("2025.710.0-lazer", false),
        ("2026.518.0-lazer", false),
    ] {
        let stats = if graded {
            json!({"great":1,"miss":1,"large_tick_hit":1})
        } else {
            json!({"great":1,"large_tick_hit":1,"large_tick_miss":1})
        };
        let extra = json!({"client_version":build,"mods":[{"acronym":"ST"}],"statistics":stats});
        let mut raw =
            crate::replay::test_modded_frames(&"a".repeat(32), frames, &extra.to_string());
        raw[1..5].copy_from_slice(&30_000_016i32.to_le_bytes());
        let mut r = Replay::parse(&raw)?;
        r.max_combo = 1;
        assert_eq!(r.graded_strict_tails, graded);
        let (score, j) = run(&bytes, &mut r)?;
        assert_eq!(
            j.events
                .iter()
                .map(|e| (e.part, e.result))
                .collect::<Vec<_>>(),
            [
                (Part::Head, Grade::Great),
                (Part::Tail, Grade::Drop),
                (Part::Tick, Grade::Hit)
            ],
            "{build}"
        );
        assert_eq!(j.events[1].ms, 520.);
        assert_eq!(j.objects, [Some(0)]);
        assert!(j.aligned && !j.events[1].sound);
        assert_eq!(j.at(519.).combo, 1);
        assert_eq!(j.at(520.).combo, 0);
        let last = j.at(800.);
        assert_eq!(
            (last.combo, last.max_combo, last.miss),
            (1, 1, u32::from(graded))
        );
        let tail = if graded { 300_f64 } else { 150. };
        let acc = 330. / (330. + tail);
        assert_eq!(last.accuracy, acc as f32);
        let ideal = 300. + 30. * 2_f64.sqrt() + tail * 3_f64.sqrt();
        let expected = (500_000. * (acc * 330. / ideal + acc.powi(5))).round_ties_even();
        assert_eq!(score.at(800.), Some(expected as u64));
        r.max_combo = 0;
        r.recorded = Default::default();
        let (blind, independent) = run(&bytes, &mut r)?;
        assert_eq!(j.events, independent.events);
        assert!(score.same_trace(&blind));
    }
    Ok(())
}

#[test]
#[ignore = "合成一万条滑条，比较 ST 与普通跟随的事件占用和倒序查询"]
fn strict_tracking_reuses_the_same_slider_and_timeline_storage() -> Result<()> {
    use std::{fmt::Write, time::Instant};
    const COUNT: usize = 10_000;
    let mut notes = String::new();
    let mut frames = String::from("0|0|0|0,");
    for i in 0..COUNT {
        writeln!(notes, "100,50,{},2,0,L|200:50,1,100", 500 + 500 * i)?;
        let delay = if i == 0 { 500 } else { 390 };
        write!(
            frames,
            "{delay}|100|50|1,20|120|50|0,10|130|50|1,20|150|50|1,14|164|50|1,36|200|50|1,10|200|50|0,"
        )?;
    }
    let bytes = map(&notes);
    let mut replay = Replay::parse(&crate::replay::test_frames_osr(&"a".repeat(32), &frames))?;
    let mut baseline = None;
    for strict in [false, true] {
        if strict {
            replay.mods.push(json!({"acronym":"ST"}));
        }
        let start = Instant::now();
        let (score, j) = run(&bytes, &mut replay)?;
        let build = start.elapsed();
        assert_eq!(j.events.len(), 3 * COUNT);
        assert_eq!(j.mistakes().len(), if strict { COUNT } else { 0 });
        let capacity = (
            j.events.capacity(),
            j.tracking.capacity(),
            score.points.capacity(),
        );
        assert_eq!(capacity, *baseline.get_or_insert(capacity));
        let start = Instant::now();
        for i in 0..100_000 {
            let index = COUNT - 1 - (i % COUNT);
            let ms = (500 * index + 525) as f32;
            assert_eq!(j.at(ms).combo == 0, strict);
            assert!(score.at(ms).is_some());
        }
        println!(
            "ST={strict}，重演 {build:?}，事件、跟随和分数容量 {capacity:?}，十万次倒序定位 {:?}",
            start.elapsed()
        );
    }
    Ok(())
}

#[test]
fn strict_tracking_release_after_a_verified_tail_preserves_the_award() -> Result<()> {
    let bytes = map("100,50,500,2,0,L|200:50,1,100");
    let frames =
        "0|0|0|0,500|100|50|1,50|150|50|1,14|164|50|1,17|181|50|0,19|200|50|0,100|200|50|0,";
    let mut r = Replay::parse(&crate::replay::test_modded_frames(
        &"a".repeat(32),
        frames,
        r#"{"mods":[{"acronym":"ST"}],"statistics":{"great":1,"large_tick_hit":1,"slider_tail_hit":1}}"#,
    ))?;
    r.max_combo = 3;
    let (score, j) = run(&bytes, &mut r)?;
    assert_eq!(j.events.len(), 3);
    assert!(j.aligned);
    assert_eq!(j.at(700.).combo, 3);
    assert_eq!(score.at(700.), Some(1_000_000));
    Ok(())
}

#[test]
fn multiplier_rounds_after_unmodded_score_and_handles_combinations() {
    let mut total = Running::default();
    let mut max = Ideal::default();
    max.add(300, true);
    total.apply(&event(Part::Circle, Grade::Great), false);
    total.bonus = 5;
    assert_eq!(total.value(&max, 0.5), 500_002);
    total.bonus = 15;
    assert_eq!(total.value(&max, 0.5), 500_008);
    let base = Base::new(&Beatmap::from_bytes(&map("100,50,500,1,0")).unwrap());
    let mut replay = fixture();
    let check = |replay: &Replay, expected: f64| {
        assert!((multiplier::calculate(replay, base).unwrap() - expected).abs() < 1e-10)
    };
    replay.mods = vec![json!({"acronym":"HD"}), json!({"acronym":"BL"})];
    check(&replay, 1.24);
    replay.mods = vec![
        json!({"acronym":"HD","settings":{"only_fade_approach_circles":true}}),
        json!({"acronym":"DF","settings":{"start_scale":3}}),
    ];
    check(&replay, 0.98);
    replay.mods = vec![json!({"acronym":"FL"}), json!({"acronym":"FR"})];
    check(&replay, 1.1);
    replay.mods = vec![json!({"acronym":"WU"})];
    check(&replay, 1.046);
    replay.mods = vec![json!({"acronym":"WD"})];
    check(&replay, 0.64);
    replay.mods = vec![json!({"acronym":"DT","settings":{"speed_change":1.29}})];
    check(&replay, 1.082);
    replay.mods =
        vec![json!({"acronym":"DA","settings":{"circle_size":4.5,"overall_difficulty":6}})];
    check(&replay, 0.375);
    replay.mods = vec![json!({"acronym":"CL"})];
    check(&replay, 0.985);
    replay.version = 30_000_016;
    check(&replay, 0.96);
    replay.mods = vec![json!({"acronym":"DT"})];
    check(&replay, 1.1);
    let ar = |v: f64| json!({"acronym":"DA","settings":{"approach_rate":v}});
    replay.mods = vec![ar(4.), ar(9.6)];
    check(&replay, 0.25);
    replay.version = multiplier::V2;
    assert!(multiplier::calculate(&replay, base).is_none());
    replay.version -= 1;
    for mods in [
        vec![ar(4.), ar(4.)],
        vec![ar(4.), ar(9.6), ar(8.)],
        vec![ar(4.), json!({"acronym":"DA"})],
        vec![json!({"acronym":"HD"}); 2],
    ] {
        replay.mods = mods;
        assert!(multiplier::calculate(&replay, base).is_none());
    }
}

#[test]
fn v16_container_and_newer_client_use_only_client_metadata_for_mods() -> Result<()> {
    let bytes = map("100,50,500,1,0\n180,120,800,1,0");
    for (id, expected) in [("HD", 1.04), ("HR", 1.09)] {
        let mut raw = crate::replay::test_modded_osr(
            &"a".repeat(32),
            &json!({"client_version":"2026.624.0-lazer-windows", "mods":[{"acronym":id}],
                "total_score_without_mods":1})
            .to_string(),
        );
        raw[1..5].copy_from_slice(&(multiplier::V2 - 1).to_le_bytes());
        let mut r = Replay::parse(&raw)?;
        let (first, _) = run(&bytes, &mut r)?;
        assert_eq!(first.multiplier, Some(expected));
        r.score = 0;
        r.recorded = Default::default();
        r.max_combo = 0;
        let (blank, _) = run(&bytes, &mut r)?;
        assert_eq!(first.points, blank.points);
    }
    Ok(())
}

#[test]
fn unsupported_versions_mods_and_cancellation_dont_invent_points() {
    let mut replay = fixture();
    let chart = map("100,50,500,1,0");
    replay.mods = vec![json!({"acronym":"UNKNOWN"})];
    let (score, _) = run(&chart, &mut replay).unwrap();
    assert!(score.note.is_some() && score.at(800.).is_none());
    replay.mods.clear();
    replay.is_lazer = false;
    let (score, _) = run(&chart, &mut replay).unwrap();
    assert!(score.agrees(&replay).is_none());
    let mut map = Beatmap::from_bytes(&chart).unwrap();
    let chart = Chart::new(&mut map, None, &AtomicBool::new(false)).unwrap();
    assert!(
        ScoreTimeline::build(
            &map,
            &chart,
            &replay,
            &Judgements::default(),
            &AtomicBool::new(true),
            Base::new(&map)
        )
        .is_err()
    );
}

#[test]
fn spun_out_awards_ticks_over_time_not_as_a_final_lump() {
    let mut replay = fixture();
    replay.mods = vec![json!({"acronym":"SO"})];
    let chart = map("256,192,400,8,0,1600");
    let (score, _) = run(&chart, &mut replay).unwrap();
    assert_eq!(score.at(450.), Some(0));
    assert_eq!(score.at(800.), Some(10));
    assert_eq!(score.at(1200.), Some(19));
    assert_eq!(score.at(1600.), Some(950_028));
}

#[test]
fn simultaneous_input_precedes_slider_tail_and_uses_only_last_frame_score() {
    let mut replay = fixture();
    let cancel = AtomicBool::new(false);
    let mut map =
        Beatmap::from_bytes(&map("100,50,500,2,0,L|130:50,1,30\n180,120,530,1,0")).unwrap();
    let chart = Chart::new(&mut map, Some(replay.last_ms), &cancel).unwrap();
    let mut j = Judgements::default();
    let mut head = event(Part::Head, Grade::Great);
    head.ms = 500.;
    let mut tail = event(Part::Tail, Grade::Hit);
    tail.ms = 530.;
    let mut hit = event(Part::Circle, Grade::Great);
    hit.ms = 530.;
    hit.object = 1;
    hit.offset_ms = Some(0.);
    j.events = vec![head, tail, hit];
    j.order_events();
    assert_eq!(j.events[1].part, Part::Circle);
    let score = ScoreTimeline::build(&map, &chart, &replay, &j, &cancel, Base::new(&map)).unwrap();
    let max = 300. + 150. * 2_f64.sqrt() + 300. * 3_f64.sqrt();
    let actual = 300. + 300. * 2_f64.sqrt() + 150. * 3_f64.sqrt();
    let expected = (500_000. + 500_000. * actual / max).round_ties_even() as u64;
    assert_eq!(score.points.len(), 2);
    assert_eq!(score.at(530.), Some(expected));
    assert_ne!(expected, 1_000_000);
    // 更改末帧和录制的奖励统计，不会改变任何时间点的估算值。
    replay.score = expected;
    replay.recorded.large_bonus = 40;
    let changed =
        ScoreTimeline::build(&map, &chart, &replay, &j, &cancel, Base::new(&map)).unwrap();
    assert_eq!(changed.points, score.points);
}

#[test]
fn loss_of_accuracy_can_reduce_the_score() {
    let mut total = Running::default();
    let mut max = Ideal::default();
    max.add(300, true);
    max.add(300, true);
    total.apply(&event(Part::Circle, Grade::Great), false);
    let first = total.value(&max, 1.);
    total.apply(&event(Part::Circle, Grade::Ok), false);
    let second = total.value(&max, 1.);
    assert_eq!((first, second), (457_107, 399_177));
}

#[test]
fn classic_slider_denominator_includes_its_final_grade() {
    let mut map = Beatmap::from_bytes(&map("100,50,500,2,0,L|220:50,2,120")).unwrap();
    let cancel = AtomicBool::new(false);
    let chart = Chart::new(&mut map, None, &cancel).unwrap();
    let classic = Ideal::build(&map, &chart, true, Strict::Off, &cancel)
        .unwrap()
        .unwrap();
    let normal = Ideal::build(&map, &chart, false, Strict::Off, &cancel)
        .unwrap()
        .unwrap();
    assert_eq!((classic.count, classic.combo), (8, 7));
    assert_eq!((normal.count, normal.combo), (7, 7));
    let mut total = Running::default();
    for part in [
        Part::Head,
        Part::Tick,
        Part::Tick,
        Part::Repeat(1),
        Part::Tick,
        Part::Tick,
        Part::Tail,
    ] {
        total.apply(&event(part, Grade::Hit), true);
    }
    total.apply(&event(Part::Slider, Grade::Great), true);
    assert_eq!(total.value(&classic, 0.985), 985_000);
}

#[test]
#[ignore = "只读本机最近 400 条标准模式成绩，按时间分组复核，不读取音乐"]
fn local_regression_groups() -> Result<()> {
    check_local_groups::<400>(false, None)
}

#[test]
#[ignore = "扩展复核本机 1000 条标准模式成绩，按时间分组，不读取音乐"]
fn local_extended_regression() -> Result<()> {
    check_local_groups::<1000>(true, None)
}

#[test]
#[ignore = "大样本离线核验。最多检查 12000 条本机标准模式记录，按时间和客户端分类，不读取歌曲"]
fn local_history_regression() -> Result<()> {
    check_local_groups::<12_000>(true, None)
}

#[cfg(lazer_calculator)]
#[test]
#[ignore = "最多检查 12000 条本机标准模式记录，逐局核对可用的客户端规则集"]
fn local_history_ruleset() -> Result<()> {
    let exe = crate::platform::default_client().context("未找到客户端")?;
    check_local_groups::<12_000>(false, Some(&exe))
}

#[cfg(lazer_calculator)]
#[test]
#[ignore = "逐局调用本机规则集，核对最近 1000 条标准模式记录，不读取歌曲和音效"]
fn local_ruleset_replays() -> Result<()> {
    let exe = crate::platform::default_client().context("未找到客户端")?;
    check_local_groups::<1000>(false, Some(&exe))
}

fn check_local_groups<const ROWS: usize>(
    verify_inputs: bool,
    client: Option<&std::path::Path>,
) -> Result<()> {
    let root = crate::lazer::Location::default().resolve()?;
    let candidates = crate::lazer::scores::regression_candidates::<ROWS>(&root)?;
    let cancel = AtomicBool::new(false);
    let mut tested = 0;
    let mut aligned = 0;
    let mut bonuses = 0;
    let mut official = 0;
    for (group, scores) in candidates.chunks(100).enumerate() {
        let (mut n, mut basic, mut combo, mut detailed, mut exact, mut both) = (0, 0, 0, 0, 0, 0);
        let (mut missing, mut invalid, mut legacy, mut unsupported) = (0, 0, 0, 0);
        for play in scores {
            let Some(local) = play.local.as_ref().filter(|s| s.has_replay()) else {
                missing += 1;
                continue;
            };
            // 本组仅复核原生 lazer。已知是导入成绩时不再打开录像和难度文件。
            if local.legacy {
                legacy += 1;
                continue;
            }
            let (Ok(bytes), Ok(recording)) = (local.bytes(), local.replay_bytes(&cancel)) else {
                missing += 1;
                continue;
            };
            let Ok(mut replay) = Replay::parse(&recording) else {
                invalid += 1;
                continue;
            };
            if !replay.is_lazer {
                legacy += 1;
                continue;
            }
            let (score, j, bonus_matches) = evaluate_with_client(&bytes, &mut replay, client)?;
            official += usize::from(score.ruleset_version.is_some());
            let Some(value) = score.at(replay.last_ms) else {
                unsupported += 1;
                continue;
            };
            let s = j.at(replay.last_ms);
            let a = &replay.recorded;
            let grades_match = (s.great, s.ok, s.meh, s.miss) == (a.great, a.ok, a.meh, a.miss);
            n += 1;
            basic += u32::from(grades_match);
            combo += u32::from(s.max_combo == replay.max_combo);
            detailed += u32::from(j.aligned);
            exact += u32::from(value == replay.score);
            bonuses += u32::from(bonus_matches);
            both += u32::from(j.aligned && bonus_matches && value == replay.score);
            // 同一时刻反复跳转应得到相同结果，不依赖之前查询过的帧。
            let mid = replay.last_ms * 0.5;
            let at_mid = score.at(mid);
            assert_eq!(score.at(replay.last_ms), Some(value));
            assert_eq!(score.at(mid), at_mid);
            if verify_inputs {
                // 重新解析以排除前一次重演的缓存。只清空内存中的结算字段，
                // 对比每个物件、跟随区间、分数变化点，绝不回写原始录像。
                let mut blind = Replay::parse(&recording)?;
                blind.score = 0;
                blind.max_combo = 0;
                blind.recorded = Default::default();
                let (other, events) = run(&bytes, &mut blind)?;
                ensure!(
                    events.events == j.events
                        && events.tracking == j.tracking
                        && other.points == score.points,
                    "第 {} 组第 {n} 局清空结算字段后重演结果改变",
                    group + 1
                );
            }
        }
        tested += n;
        aligned += both;
        assert_eq!(n + missing + invalid + legacy + unsupported, scores.len());
        println!(
            "第 {} 组 · 可核验 {n}，缺文件或无录像 {missing}，解析失败 {invalid}，stable {legacy}，计分不支持 {unsupported}。吻合局数 · 四档 {basic}，最高连击 {combo}，含细项 {detailed}，末帧分数 {exact}，全部 {both}",
            group + 1
        );
    }
    ensure!(tested > 0, "没有可复算的本机回放");
    if client.is_some() {
        println!("本机规则集实际计分 {official}/{tested}");
        ensure!(official > 0, "本机规则集未被调用");
    }
    println!("转盘奖励次数吻合 {bonuses}/{tested}");
    if verify_inputs {
        println!("清空结算字段后，判定事件、跟随区间和分数时间线逐项相同 {tested}/{tested}");
    }
    println!(
        "共检查 {} 条记录，可核验 {tested}，全部吻合 {aligned}",
        candidates.len()
    );
    Ok(())
}

#[test]
fn missing_client_uses_the_unmodified_rust_trace() -> Result<()> {
    let bytes = map("100,50,500,1,0\n180,120,800,1,0");
    let dir = tempfile::tempdir()?;
    let missing = dir.path().join("missing-client");
    let (native, original) = run(&bytes, &mut fixture())?;
    let (auto, actual, _) = evaluate_with_client(&bytes, &mut fixture(), Some(&missing))?;
    assert!(auto.ruleset_version.is_none());
    assert!(!auto.points.is_empty());
    assert_eq!(auto.points, native.points);
    assert_eq!(actual.events, original.events);
    let mut stable = fixture();
    stable.is_lazer = false;
    let (unsupported, _, _) = evaluate_with_client(&bytes, &mut stable, Some(&missing))?;
    assert!(unsupported.ruleset_version.is_none());
    assert!(unsupported.at(stable.last_ms).is_none());
    Ok(())
}

#[cfg(lazer_calculator)]
#[test]
#[ignore = "直接验证本机规则集、历史计分倍率与回放头部数据隔离"]
fn local_replay_ruleset_contract() -> Result<()> {
    let exe = crate::platform::default_client().context("未找到 osu!lazer")?;
    let bytes = map("100,50,500,1,0\n180,120,800,1,0");
    for (version, newer) in [(30_000_016, false), (30_000_019, false), (30_000_016, true)] {
        let mut r = if newer {
            let mut input = crate::replay::test_modded_osr(
                &"b".repeat(32),
                r#"{"mods":[{"acronym":"HD"}],"client_version":"2026.726.0-lazer-windows"}"#,
            );
            input[1..5].copy_from_slice(&30_000_016i32.to_le_bytes());
            Replay::parse(&input)?
        } else {
            fixture()
        };
        r.version = version;
        r.mods = vec![json!({"acronym":"HD"})];
        let (native, _) = run(&bytes, &mut r)?;
        let (score, actual, _) = evaluate_with_client(&bytes, &mut r, Some(&exe))?;
        ensure!(score.ruleset_version.is_some(), "未使用官方计分");
        assert_eq!(score.points, native.points);
        assert_eq!(score.multiplier, native.multiplier);
        assert_eq!(
            score.multiplier,
            Some(if newer || version >= multiplier::V2 {
                1.04
            } else {
                1.06
            })
        );
        r.score = 123;
        r.max_combo = 123;
        r.recorded = Default::default();
        let (again, other, _) = evaluate_with_client(&bytes, &mut r, Some(&exe))?;
        assert_eq!(again.ruleset_version, score.ruleset_version);
        assert_eq!(again.points, score.points);
        assert_eq!(other.events, actual.events);
    }
    let mut r = fixture();
    let mut parsed = Beatmap::from_bytes(&bytes)?;
    let chart = Chart::new(&mut parsed, Some(r.last_ms), &AtomicBool::new(false))?;
    let mut e = event(Part::Circle, Grade::Meh);
    // 故意给错 Rust 档位，检查游戏组件确实按输入时刻重算命中窗口。
    e.ms = 500.;
    let (timeline, states) = official::calculate(
        &parsed,
        &chart,
        &r,
        &[e],
        &bytes,
        &exe,
        &AtomicBool::new(false),
    )?;
    assert!(timeline.ruleset_version.is_some());
    assert_eq!(states[0].grade, Grade::Great);
    assert_eq!(states[0].combo, 1);
    assert_eq!(states[0].accuracy, 1.);
    // 模拟两个解析器对物件数的理解不同。实际子进程应拒绝本次请求，
    // 父进程保留整套原生结果，而不是部分套用外部结果。
    let (native, original) = run(&bytes, &mut r)?;
    let different = map("100,50,500,1,0");
    let (fallback, rebuilt) = crate::preview::recording::reconstruct(
        &parsed,
        &chart,
        crate::preview::Mods::default(),
        &mut r,
        Base::new(&parsed),
        Some((&different, &exe)),
        &AtomicBool::new(false),
    )?;
    assert!(fallback.ruleset_version.is_none());
    assert_eq!(fallback.points, native.points);
    assert_eq!(rebuilt.events, original.events);
    for mods in [
        vec![],
        vec![json!({"acronym":"CL"})],
        vec![json!({"acronym":"SO"})],
    ] {
        let mixed = map("100,50,500,2,0,L|200:50,2,100\n180,120,800,1,0\n256,192,1300,8,0,3400");
        r.mods = mods;
        let (reference, _) = run(&mixed, &mut r)?;
        let (timeline, _, _) = evaluate_with_client(&mixed, &mut r, Some(&exe))?;
        ensure!(timeline.ruleset_version.is_some(), "滑条或转盘未调用规则集");
        assert_eq!(timeline.points, reference.points);
    }
    // 让适配进程拒绝未知的 Mod。既不能将失败当成官方成功，也不能拿原局分数填充。
    r.mods = vec![json!({"acronym":"ZZZZZZ"})];
    let (unknown, _, _) = evaluate_with_client(&bytes, &mut r, Some(&exe))?;
    assert!(unknown.ruleset_version.is_none());
    assert!(unknown.at(r.last_ms).is_none());
    Ok(())
}

fn fractional_slider(held: bool, beat: f64) -> Result<(Vec<u8>, Vec<u8>)> {
    use md5::{Digest, Md5};
    use std::fmt::Write;
    let raw = format!("osu file format v14\n[General]\nMode:0\n[Metadata]\nTitle:Clock\nArtist:Test\nCreator:Test\nVersion:Silence\n[Difficulty]\nCircleSize:4\nOverallDifficulty:5\nSliderMultiplier:1\nSliderTickRate:2\n[TimingPoints]\n0,{beat},4,1,0,100,1,0\n[HitObjects]\n100,100,500,2,0,L|200:100,2,100\n").into_bytes();
    let mut frames = String::from("0|100|100|0,500|100|100|1,");
    for t in 1..=985 {
        let span = t as f64 / beat;
        let x = 100. + 100. * (1. - (span - 1.).abs()).max(0.);
        let keys = u8::from(held || t < 800);
        write!(frames, "1|{x}|100|{keys},")?;
    }
    frames.push_str("10|100|100|0,500|100|100|0,-12345|0|0|42,");
    let extra = json!({
        "mods":[],
        "statistics":{"great":1,"large_tick_hit":3,"slider_tail_hit":u32::from(held)},
        "maximum_statistics":{"great":1,"large_tick_hit":3,"slider_tail_hit":1},
        "pauses":[]
    })
    .to_string();
    let hash = format!("{:x}", Md5::digest(&raw));
    let input = crate::replay::test_modded_frames(&hash, &frames, &extra);

    Ok((raw, input))
}

#[test]
fn fractional_nodes_apply_on_time_without_changing_the_recorded_tracking_frame() -> Result<()> {
    for held in [false, true] {
        let (raw, input) = fractional_slider(held, 480.25)?;
        let mut r = Replay::parse(&input)?;
        r.score = 0;
        r.max_combo = 0;
        r.recorded = Default::default();
        let (score, j) = run(&raw, &mut r)?;
        let tail = if held { 1424.5 } else { 1460.5 };
        let times = [500., 740.125, 980.25, 1220.375, tail];
        assert_eq!(j.events.len(), times.len());
        // 两个整数采样之间的计分时刻由谱面给出，不能因回拖顺序而改变。
        for (i, (&ms, e)) in times.iter().zip(&j.events).enumerate().rev() {
            assert_eq!(e.ms, ms);
            assert_eq!(r.frames()[e.frame as usize].ms, ms.floor());
            assert_eq!(j.at(ms.next_down()).combo, i as u32);
            if i != 4 || held {
                assert_eq!(j.at(ms).combo, i as u32 + 1);
                assert_ne!(score.at(ms.next_down()), score.at(ms));
            }
        }
        assert_eq!(
            j.events[4].result,
            if held { Grade::Hit } else { Grade::Drop }
        );
        if held {
            assert_eq!(score.at(1425.), Some(1_000_000));
        }
    }
    Ok(())
}

#[test]
fn slider_threshold_just_after_an_integer_does_not_round_back() -> Result<()> {
    let (raw, input) = fractional_slider(true, 480.0000001)?;
    let mut r = Replay::parse(&input)?;
    let (score, j) = run(&raw, &mut r)?;
    for (i, at) in [740f32, 980., 1220., 1424.].into_iter().enumerate() {
        assert_eq!(j.events[i + 1].ms, at.next_up());
        assert_eq!(j.at(at).combo, i as u32 + 1);
        assert_ne!(score.at(at), score.at(at.next_up()));
    }
    Ok(())
}

// 静音直线滑条。尾判门槛 622 ms，常规采样在 608、625、642、659 ms。
// 按键始终按住。光标从距离球心 70 px 落后到 76 px，全程仍在跟随圈内。
fn sampled_slider() -> (&'static [u8], Vec<u8>) {
    use md5::{Digest, Md5};
    const RAW: &[u8] = b"osu file format v14\n[General]\nMode:0\n[Metadata]\nTitle:Window\nArtist:Test\nCreator:Test\nVersion:Silence\n[Difficulty]\nCircleSize:4\nOverallDifficulty:5\nSliderMultiplier:1\nSliderTickRate:1\n[TimingPoints]\n0,100,4,1,0,100,1,0\n[HitObjects]\n100,50,500,2,0,L|258:50,1,158\n";
    let raw = crate::replay::test_modded_frames(
        &format!("{:x}", Md5::digest(RAW)),
        "0|100|50|0,500|100|50|1,15|115|50|1,17|132|50|1,18|150|50|1,20|145|50|1,21|140|50|1,17|138|50|1,17|149|50|1,17|165|50|1,17|182|50|1,17|202|50|0,600|220|50|0,-12345|0|0|42,",
        r#"{"mods":[],"statistics":{"great":1,"large_tick_hit":1,"slider_tail_hit":1},"maximum_statistics":{"great":1,"large_tick_hit":1,"slider_tail_hit":1},"pauses":[]}"#,
    );
    (RAW, raw)
}

#[test]
fn regular_frame_spacing_is_not_enough_to_infer_a_slider_break() -> Result<()> {
    let (raw, osr) = sampled_slider();
    let mut r = Replay::parse(&osr)?;
    r.recorded = Default::default();
    r.score = 0;
    r.max_combo = 0;
    let (score, j) = run(raw, &mut r)?;
    assert_eq!(j.at(608.).combo, 2);
    assert_eq!(j.at(625.).combo, 3);
    assert_eq!(score.at(659.), Some(1_000_000));
    assert_eq!(j.at(608.).combo, 2);
    Ok(())
}
