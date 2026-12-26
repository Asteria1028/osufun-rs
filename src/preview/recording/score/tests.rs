use super::*;
use crate::preview::Point2;
use crate::preview::recording::{layout, stack};
use anyhow::Context;
use serde_json::json;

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
        offset_ms: None,
        pos: Point2::default(),
        node: 0,
    }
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
    let classic = Ideal::build(&map, &chart, true, &cancel).unwrap().unwrap();
    let normal = Ideal::build(&map, &chart, false, &cancel).unwrap().unwrap();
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
    for version in [30_000_016, 30_000_019] {
        let mut r = fixture();
        r.version = version;
        r.mods = vec![json!({"acronym":"HD"})];
        let (native, _) = run(&bytes, &mut r)?;
        let (score, actual, _) = evaluate_with_client(&bytes, &mut r, Some(&exe))?;
        ensure!(score.ruleset_version.is_some(), "未使用官方计分");
        assert_eq!(score.points, native.points);
        assert_eq!(score.multiplier, native.multiplier);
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
