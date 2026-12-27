//! 旧版标准模式的本机回归。按版本与 Mods 汇总，不写入玩家标识、歌名或帧数据。
//! stable 没有单独的滑条判定数，因此分别比较四档计数和最大连击。
use super::*;
use std::collections::BTreeMap;

#[test]
fn end_tick_keeps_its_own_judgement_but_uses_the_last_due_node_value() -> Result<()> {
    // 第二个刻度在 600。长度 120 时尾判在 584，长度 140 时尾判在 604。
    // 第二种情况下只有实际输入帧相同才能按 30 分计，不能只按间距推测。
    for (length, late, bonus) in [(120, false, true), (140, true, true), (140, false, false)] {
        let gap = if late {
            "7|205|50|1,5|210|50|1,"
        } else {
            "2|200|50|1,10|210|50|1,"
        };
        let mut r = recorded(&format!(
            "0|0|0|0,500|100|50|1,30|130|50|1,20|150|50|1,21|171|50|1,13|184|50|1,14|198|50|1,{gap}10|220|50|1,20|240|50|1,80|240|50|0,"
        ));
        r.is_lazer = false;
        r.version = 20220829;
        r.recorded.great = 1;
        r.max_combo = 4;
        r.score = if bonus { 544 } else { 524 };
        let raw = format!(
            "osu file format v14\n[Difficulty]\nCircleSize:4\nOverallDifficulty:5\nHPDrainRate:5\nSliderMultiplier:1\nSliderTickRate:2\n[TimingPoints]\n0,100,4,2,1,75,1,0\n[HitObjects]\n100,50,500,2,0,L|240:50,1,{length}\n"
        );
        let map = Beatmap::from_bytes(raw.as_bytes())?;
        let j = build(&r, raw.as_bytes())?;
        let ticks = j
            .events
            .iter()
            .filter(|e| e.part == Part::Tick)
            .collect::<Vec<_>>();
        assert_eq!(ticks.len(), 2);
        assert!(!ticks[0].legacy_end_value);
        assert_eq!(ticks[1].legacy_end_value, bonus);
        assert_eq!(ticks[1].ms, 600.);
        let score =
            crate::preview::recording::score::verify_legacy(&map, &r, &j, &AtomicBool::new(false))?;
        assert_eq!(score.at(700.), Some(r.score));
        r.mods = vec![serde_json::json!({"acronym":"SV2"})];
        assert!(
            !build(&r, raw.as_bytes())?
                .events
                .iter()
                .any(|e| e.legacy_end_value)
        );
        r.mods.clear();
        r.is_lazer = true;
        assert!(
            !build(&r, raw.as_bytes())?
                .events
                .iter()
                .any(|e| e.legacy_end_value)
        );
    }
    Ok(())
}

#[test]
fn a_short_tail_waits_for_the_final_tick_and_never_counts_before_it() {
    let slider = "100,50,500,2,0,L|220:50,1,120";
    // 末刻度在 600 ms，尾部宽限起点在 584 ms。旧版先按节点顺序
    // 处理刻度，即使 584 ms 正好录过一帧，尾部也不能抢在它之前结算。
    for (button, result, combo, great) in [(1, Grade::Hit, 4, 1), (0, Grade::Drop, 0, 0)] {
        let mut r = recorded(&format!(
            "0|0|0|0,500|100|50|1,30|130|50|1,20|150|50|1,21|171|50|1,13|184|50|1,16|200|50|{button},20|220|50|0,200|240|50|0,"
        ));
        r.is_lazer = false;
        r.version = 20220829;
        let j = run(&r, slider);
        let nodes = j
            .events
            .iter()
            .filter(|e| e.ms == 600.)
            .map(|e| (e.part, e.result))
            .collect::<Vec<_>>();
        assert_eq!(nodes, [(Part::Tick, result), (Part::Tail, result)]);
        assert_eq!(j.at(599.).combo, 2);
        assert_eq!(j.at(600.).combo, combo);
        assert_eq!(j.at(620.).great, great);
        assert_eq!(j.at(584.).combo, 2);
    }
}

#[test]
fn stable_tail_is_sampled_once_and_never_before_the_midpoint() {
    // 长度 40 ms，旧版尾判在 520。松键后在 525 重新按下，不能补回旧版尾判。
    let short = "100,50,500,2,0,L|140:50,1,40";
    let mut r = recorded(
        "0|0|0|0,500|100|50|1,10|110|50|1,9|119|50|0,6|125|50|1,15|140|50|1,9|140|50|0,300|140|50|0,",
    );
    r.is_lazer = false;
    let stable = run(&r, short);
    let tail = stable.events.iter().find(|e| e.part == Part::Tail).unwrap();
    assert_eq!((tail.ms, tail.result), (520., Grade::Drop));
    assert_eq!(stable.at(600.).ok, 1);
    r.is_lazer = true;
    let lazer = run(&r, short);
    assert!(
        lazer
            .events
            .iter()
            .any(|e| e.part == Part::Tail && e.result == Grade::Hit)
    );
}

#[test]
fn stable_body_can_be_held_before_the_head_times_out() {
    let mut r = recorded("0|0|0|0,500|100|50|0,48|148|50|1,16|164|50|1,36|200|50|0,400|200|50|0,");
    r.is_lazer = false;
    let j = run(&r, "100,50,500,2,0,L|200:50,1,100");
    assert_eq!(j.first_event(0).unwrap().part, Part::Head);
    let tail = j.events.iter().find(|e| e.part == Part::Tail).unwrap();
    assert_eq!((tail.ms, tail.result), (564., Grade::Hit));
    assert!(
        j.events
            .iter()
            .any(|e| e.part == Part::Head && e.result == Grade::Drop)
    );
    assert_eq!(j.at(999.).ok, 1);
}

#[test]
fn new_contact_after_the_fixed_tail_does_not_recover_a_miss() {
    let judge = |frames: &str| {
        let mut replay = recorded(frames);
        replay.is_lazer = false;
        let j = run(&replay, "100,50,500,2,0,L|200:50,1,100");
        j.events
            .iter()
            .find(|e| e.part == Part::Tail)
            .unwrap()
            .result
    };
    // 在 556 时尚未入圈，两帧之间的插值恰好穿入内圈。尾判在 564，
    // 首个有效接触在 565 或 572 时已经过了固定尾判。只有 564 尚可命中。
    for (t, grade) in [(572, Grade::Drop), (564, Grade::Hit), (565, Grade::Drop)] {
        let frames = format!(
            "0|0|0|0,500|100|50|0,56|100|50|1,{}|172|50|1,100|220|50|0,",
            t - 556
        );
        assert_eq!(judge(&frames), grade);
    }
}

#[test]
fn short_slider_releases_input_before_its_head_breaks_combo() {
    let notes = "100,50,500,2,0,L|200:50,1,100\n100,50,630,1,0";
    let play = |tail: &str| {
        let mut r = recorded(&format!(
            "0|0|0|0,500|100|50|0,48|148|50|1,16|164|50|1,36|200|50|0,30|100|50|2,{tail}"
        ));
        r.is_lazer = false;
        run(&r, notes)
    };
    let j = play("80|100|50|0,");
    assert_eq!(j.first_event(0).unwrap().ms, 650.);
    assert_eq!(j.first_event(1).unwrap().result, Grade::Great);
    assert_eq!(j.at(630.).combo, 3);
    assert_eq!(j.at(650.).combo, 0);
    assert_eq!(j.at(650.).max_combo, 3);
    let ended = play("10|100|50|0,");
    assert!(ended.events.iter().all(|e| e.ms <= 640.));
    assert_eq!(ended.at(640.).combo, 3);
}

#[test]
fn stable_score_v2_caps_the_slider_by_head_timing() {
    let mut r = recorded(
        "0|0|0|0,440|100|50|1,60|100|50|1,50|150|50|1,50|200|50|1,20|200|50|0,250|200|50|0,",
    );
    r.is_lazer = false;
    let slider = "100,50,500,2,0,L|200:50,1,100";
    let usual = run(&r, slider).at(800.);
    assert_eq!(usual.great, 1);
    for id in ["SV2", "V2"] {
        r.mods = vec![serde_json::json!({"acronym":id})];
        let score2 = run(&r, slider).at(800.);
        assert_eq!(
            (score2.great, score2.ok, score2.max_combo),
            (0, 1, usual.max_combo)
        );
    }
}

#[test]
fn early_head_cannot_be_taken_over_by_an_already_pressed_key() {
    let slider = "100,50,500,2,0,L|200:50,1,100";
    for old in [2, 1] {
        let replay = |fresh: bool| {
            let held = if fresh { 0 } else { old };
            let raw = format!(
                "0|0|0|0,430|300|200|{old},50|100|50|3,10|100|50|{old},2|100|50|{held},8|100|50|{old},30|130|50|{old},34|164|50|{old},36|200|50|0,200|200|50|0,"
            );
            let mut r = recorded(&raw);
            r.is_lazer = false;
            let j = run(&r, slider);
            assert_eq!(j.first_event(0).unwrap().result, Grade::Hit);
            j.at(800.)
        };
        // 这里还有一个 550 ms 小刻度，只接到头是 1/3，判 50。
        assert_eq!(replay(false).meh, 1);
        assert_eq!(replay(true).great, 1);
    }
}

#[test]
fn stable_follow_uses_recorded_positions_and_first_frame_on_the_gate() {
    let slider = "100,50,500,2,0,L|200:50,1,100";
    let play = |frames: &str| {
        let mut r = recorded(frames);
        r.is_lazer = false;
        run(&r, slider).at(800.)
    };
    // 光标在两次采样之间越过内圈，实际录制的位置始终相距 40 px。
    let no_contact = play(
        "0|0|0|0,480|100|50|1,20|60|50|1,16|156|50|1,16|172|50|1,16|188|50|1,16|204|50|1,40|200|50|0,200|200|50|0,",
    );
    assert_eq!(no_contact.meh, 1);
    let held_first = play("0|0|0|0,500|100|50|1,50|150|50|1,14|164|50|1,0|164|50|0,300|180|50|0,");
    let up_first = play("0|0|0|0,500|100|50|1,50|150|50|1,14|164|50|0,0|164|50|1,300|180|50|0,");
    assert_eq!(held_first.great, 1);
    assert_eq!(up_first.ok, 1);
    // 下一帧已经晚于整个滑条的结束，不能拿它撤销尾判之前的跟随。
    assert_eq!(
        play("0|0|0|0,500|100|50|1,60|160|50|1,60|400|50|0,250|400|50|0,").great,
        1
    );
}

#[test]
fn duplicate_spinner_position_at_the_same_time_is_not_an_idle_frame() {
    use std::fmt::Write;
    let spin = |duplicate: Option<(u32, u8)>| {
        let mut frames = String::from("0|0|0|0,500|256|192|0,");
        let mut step = 16;
        for i in 1..=15 {
            let angle = i as f64 * std::f64::consts::TAU / 12.;
            let x = 256. + angle.cos() * 100.;
            let y = 192. + angle.sin() * 100.;
            write!(frames, "{step}|{x}|{y}|1,").unwrap();
            step = 16;
            if i == 7
                && let Some((dt, keys)) = duplicate
            {
                write!(frames, "{dt}|{x}|{y}|{keys},").unwrap();
                step -= dt;
            }
        }
        frames.push_str("100|256|192|0,");
        let mut r = recorded(&frames);
        r.is_lazer = false;
        r.version = 20240513;
        if let Some((0, keys)) = duplicate {
            assert!(r.frames().iter().any(|f| f.ms == 612. && f.buttons == keys));
        }
        let j = run(&r, "256,192,500,8,0,748");
        (j.events[0].result, j.legacy_bonus)
    };
    let uninterrupted = spin(None);
    assert_eq!(uninterrupted, (Grade::Great, vec![(740., 100)]));
    for keys in [1, 2, 0] {
        assert_eq!(spin(Some((0, keys))), uninterrupted);
    }
    // 时间确实向前走了，停在原位就应计入一次减速。
    assert!(spin(Some((1, 1))).1.is_empty());
}

#[test]
fn spinner_version_boundary_does_not_reinterpret_older_results() {
    let raw=b"osu file format v14\n[Difficulty]\nOverallDifficulty:5\n[HitObjects]\n256,192,500,8,0,540\n";
    let cancel = AtomicBool::new(false);
    let map = Beatmap::from_bytes(raw).unwrap();
    for (version, points) in [(20190509, 50), (20190510, 300)] {
        let mut r = recorded("0|0|0|0,500|256|192|0,20|256|192|0,20|256|192|0,600|256|192|0,");
        r.is_lazer = false;
        r.version = version;
        r.max_combo = 1;
        r.score = points;
        r.recorded = Default::default();
        r.recorded.meh = u32::from(points == 50);
        r.recorded.great = u32::from(points == 300);
        let j = build(&r, raw).unwrap();
        assert!(j.aligned);
        let check = |r: &Replay| {
            crate::preview::recording::score::verify_legacy(&map, r, &j, &cancel)
                .unwrap()
                .at(r.last_ms)
        };
        assert_eq!(check(&r), Some(points));
        r.score += 1;
        assert_eq!(check(&r), None);
    }
}

/// 离线核对的分差分组。这里只记录差值是否落在观察区间，不用它推断原局转了几圈。
#[derive(Default)]
struct ScoreChecks {
    checked: usize,
    below: usize,
    above: usize,
    small: usize,
    hundreds: usize,
    bonus_size: usize,
    bonus_incompatible: usize,
    unavailable: usize,
}

impl ScoreChecks {
    fn observe_difference(&mut self, predicted: u64, original: u64, v2: bool, multiplier: f64) {
        let diff = predicted.abs_diff(original);
        self.below += usize::from(predicted < original);
        self.above += usize::from(predicted > original);
        self.small += usize::from(diff < 10);
        self.hundreds += usize::from(diff.is_multiple_of(100));
        self.bonus_size += usize::from(diff == if v2 { 500 } else { 1100 });
        // 这只是必要条件。旧版普通奖励与额外奖励的差只能是 100 的倍数，
        // V2 还要乘总倍率。两次独立取整最多相差 1 分，吻合也不能证明原因。
        let step = if v2 { 100. * multiplier } else { 100. };
        let remainder = diff as f64 % step;
        let tolerance = if v2 { 1.000_001 } else { 0. };
        self.bonus_incompatible += usize::from(remainder.min(step - remainder) > tolerance);
    }
}

#[test]
fn bonus_spacing_accounts_for_mods_and_final_rounding() {
    let mut summary = ScoreChecks::default();
    summary.observe_difference(3300, 2200, false, 1.12);
    summary.observe_difference(550, 20, true, 1.06);
    summary.observe_difference(20, 147, true, 1.272);
    summary.observe_difference(20, 148, true, 1.272);
    assert_eq!(summary.bonus_incompatible, 0);
    summary.observe_difference(3301, 2200, false, 1.12);
    summary.observe_difference(520, 20, true, 1.06);
    assert_eq!(summary.bonus_incompatible, 2);
}

#[derive(Default)]
struct Counts {
    checked: usize,
    totals: usize,
    grades: usize,
    combo: usize,
    both: usize,
    diff: [i64; 5],
}

impl Counts {
    fn add(&mut self, d: [i64; 5]) {
        self.checked += 1;
        self.totals += usize::from(d[..4].iter().sum::<i64>() == 0);
        self.grades += usize::from(d[..4] == [0; 4]);
        self.combo += usize::from(d[4] == 0);
        self.both += usize::from(d == [0; 5]);
        for (a, n) in self.diff.iter_mut().zip(d) {
            *a += n.abs();
        }
    }
    fn print(&self, group: &str) {
        println!(
            "{group} · {} 局，物件数 {}，四档 {}，最高连击 {}，都吻合 {}，绝对差和 {:?}",
            self.checked, self.totals, self.grades, self.combo, self.both, self.diff
        );
    }
}

#[test]
#[ignore = "只读前 1200 条标准模式记录中的 stable 成绩及谱面，不读取歌曲"]
fn local_legacy_sample() -> Result<()> {
    compare::<1200>(false)
}

#[test]
#[ignore = "只读本机已保存的 stable 标准模式录像，清除内存副本的结算再独立比对"]
fn local_legacy_history() -> Result<()> {
    compare::<12000>(true)
}

fn compare<const ROWS: usize>(clear: bool) -> Result<()> {
    let cancel = AtomicBool::new(false);
    let root = crate::lazer::Location::default().resolve()?;
    let candidates = crate::lazer::scores::regression_candidates::<ROWS>(&root)?;
    let mut versions = BTreeMap::<i32, Counts>::new();
    let mut mods = BTreeMap::<String, Counts>::new();
    let mut scoring = BTreeMap::<(bool, &'static str, &'static str), ScoreChecks>::new();
    let mut delta = BTreeMap::<[i64; 4], usize>::new();
    let mut total = Counts::default();
    let mut failures = Counts::default();
    let (mut verified, mut without_spinner, mut simple_verified) = (0, 0, 0);
    let (mut v2_total, mut v2_aligned, mut v2_verified, mut v2_without, mut v2_simple) =
        (0, 0, 0, 0, 0);
    let (mut other, mut missing, mut unsupported) = (0, 0, 0);
    for play in &candidates {
        let Some(local) = play.local.as_ref().filter(|s| s.has_replay()) else {
            missing += 1;
            continue;
        };
        let (Ok(bytes), Ok(raw)) = (local.bytes(), local.replay_bytes(&cancel)) else {
            missing += 1;
            continue;
        };
        let Ok(mut r) = Replay::parse(&raw) else {
            unsupported += 1;
            continue;
        };
        if r.is_lazer {
            other += 1;
            continue;
        }
        let Ok(j) = build(&r, &bytes) else {
            unsupported += 1;
            continue;
        };
        let s = j.at(r.last_ms);
        let actual = [s.great, s.ok, s.meh, s.miss, s.max_combo];
        let a = &r.recorded;
        let want = [a.great, a.ok, a.meh, a.miss, r.max_combo];
        let d = std::array::from_fn(|i| i64::from(actual[i]) - i64::from(want[i]));
        assert_eq!(j.aligned, d == [0; 5] && want[..4].iter().sum::<u32>() > 0);
        let changed: [i64; 4] = d[..4].try_into().unwrap();
        if changed != [0; 4] {
            *delta.entry(changed).or_default() += 1;
        }
        total.add(d);
        let v2 = r
            .mods
            .iter()
            .any(|m| matches!(m["acronym"].as_str(), Some("SV2" | "V2")));
        v2_total += usize::from(v2);
        if j.aligned {
            let map = crate::beatmap::decode::<Beatmap>(&bytes, &cancel)?;
            let score = crate::preview::recording::score::verify_legacy(&map, &r, &j, &cancel)?;
            let exact = score.agrees(&r);
            ensure!(exact != Some(false), "未经核对的旧版分数不应显示");
            verified += usize::from(exact == Some(true));
            // 只在离线回归中观察未通过门禁的分差。按类累计，不保留单局分数、曲名和时刻。
            let spins = j.events.iter().filter(|e| e.part == Part::Spinner).count();
            let simple = spins == 0;
            let kind = match spins {
                0 => "无",
                1 => "一个",
                _ => "多个",
            };
            let rate = if r.clock_rate == 1. {
                "原速"
            } else if r.clock_rate > 1. {
                "加速"
            } else {
                "减速"
            };
            let row = scoring.entry((v2, kind, rate)).or_default();
            row.checked += 1;
            if exact != Some(true) {
                let estimates = crate::preview::recording::score::legacy_sample(
                    &map,
                    &r.mods,
                    &j.events,
                    &j.legacy_bonus,
                    &cancel,
                )?;
                if let Some((predicted, multiplier)) =
                    estimates.and_then(|s| s.at(r.last_ms).zip(s.multiplier))
                {
                    row.observe_difference(predicted, r.score, v2, multiplier);
                } else {
                    row.unavailable += 1;
                }
            }
            if v2 {
                v2_aligned += 1;
                v2_verified += usize::from(exact == Some(true));
                v2_without += usize::from(simple);
                v2_simple += usize::from(simple && exact == Some(true));
            } else if simple {
                without_spinner += 1;
                simple_verified += usize::from(exact == Some(true));
            }
        }
        if !play.passed {
            failures.add(d);
        }
        versions.entry(r.version).or_default().add(d);
        let names = r
            .mods
            .iter()
            .filter_map(|m| m["acronym"].as_str())
            .collect::<Vec<_>>()
            .join(" ");
        mods.entry(if names.is_empty() { "NM".into() } else { names })
            .or_default()
            .add(d);
        if clear {
            r.score = 0;
            r.recorded = Default::default();
            r.max_combo = 0;
            let independent = build(&r, &bytes)?;
            ensure!(
                j.events == independent.events
                    && j.tracking == independent.tracking
                    && j.legacy_bonus == independent.legacy_bonus,
                "清除结算后重演发生变化"
            );
        }
        if total.checked.is_multiple_of(1000) {
            total.print("进度");
        }
    }
    ensure!(total.checked > 0, "没有可核对的 stable 录像");
    assert_eq!(
        total.checked + other + missing + unsupported,
        candidates.len()
    );
    println!("lazer {other}，缺文件 {missing}，无法读取或重演 {unsupported}");
    total.print("合计");
    failures.print("未通过");
    println!("可显示旧版分数 {verified}，其中无转盘 ScoreV1 {simple_verified}/{without_spinner}");
    println!(
        "ScoreV2 共 {v2_total}，判定和最高连击 {v2_aligned}，可显示分数 {v2_verified}，其中无转盘 {v2_simple}/{v2_without}"
    );
    for ((v2, kind, rate), row) in scoring {
        let version = if v2 { 2 } else { 1 };
        let base_bonus = if v2 { 500 } else { 1100 };
        println!(
            "V{version} {kind}转盘 {rate} 核对 {}，偏低 {}，偏高 {}，相差不足 10 分 {}，整百差 {}，相差 {base_bonus} 分 {}，仅奖励变化无法解释 {}，未生成 {}",
            row.checked,
            row.below,
            row.above,
            row.small,
            row.hundreds,
            row.bonus_size,
            row.bonus_incompatible,
            row.unavailable
        );
    }
    for (v, c) in versions {
        c.print(&v.to_string());
    }
    for (name, c) in mods {
        c.print(&name);
    }
    let mut common = delta.into_iter().collect::<Vec<_>>();
    common.sort_unstable_by_key(|&(_, n)| std::cmp::Reverse(n));
    println!("最常见四档差异 {:?}", &common[..common.len().min(12)]);
    Ok(())
}
