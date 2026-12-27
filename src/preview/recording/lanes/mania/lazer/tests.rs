use super::*;
use crate::preview::recording::lanes::Inputs;
use rosu_map::Beatmap;

const RAW:&[u8]=b"osu file format v14\n[General]\nMode:3\n[Metadata]\nArtist:Fixture\nTitle:Check\nVersion:Check\n[Difficulty]\nCircleSize:4\nOverallDifficulty:5\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n64,192,1000,128,0,2000:0:0:0:0:\n192,192,1300,1,0\n192,192,1700,1,0\n64,192,2500,128,0,2500:0:0:0:0:\n";

fn sample() -> Replay {
    let mut r = Replay::test_mania_frames(&[
        (1000., 1.),
        (1100., 0.),
        (1330., 2.),
        (1360., 0.),
        (1400., 1.),
        (1500., 0.),
        (1760., 2.),
        (1770., 0.),
        (1800., 1.),
        (2000., 0.),
        (2500., 1.),
        (2501., 0.),
    ]);
    r.recorded.perfect = 3;
    r.recorded.great = 1;
    r.recorded.good = 1;
    r.recorded.meh = 1;
    r.max_combo = 5;
    r.score = 485_200;
    r
}

#[test]
fn native_lazer_16_scores_complete_holds_without_overriding_the_recording() -> Result<()> {
    let map = Beatmap::from_bytes(RAW)?;
    let cancel = AtomicBool::new(false);
    let mut replay = sample();
    replay.version = 30_000_016;
    replay.original_hit_windows = true;
    replay.sparse_judgements = true;
    let run = |r: &Replay| Inputs::new(&map, RAW, r, &cancel);
    let first = run(&replay)?;
    assert_eq!(first.score_at(2501.), Some((5, 485_200)));
    assert_eq!(first.early_releases(), &[(1100., 0)]);
    replay.score += 1;
    assert!(run(&replay)?.score_at(2501.).is_none());
    replay.mods = vec![serde_json::json!({"acronym":"CL"})];
    assert_eq!(multiplier(&replay), 0.96);
    replay.version = 30_000_017;
    assert_eq!(multiplier(&replay), 1.);
    replay.version = 30_000_015;
    assert!(Builder::new(&replay, 4, 2).is_none());
    Ok(())
}

#[test]
fn automatic_miss_uses_an_adjacent_unchanged_frame_and_never_the_failure_animation() {
    let mut r = Replay::test_mania_frames(&[(1770., 0.), (1780., 0.), (1790., 2.), (1970., 2.)]);
    let at = |r: &Replay, deadline, end| Builder::new(r, 2, 1).unwrap().automatic_at(deadline, end);
    assert_eq!(at(&r, 1772., 2000.), 1780.);
    assert_eq!(at(&r, 1772., 1775.), 1772.);
    assert_eq!(at(&r, 1786., 2000.), 1786.);
    assert_eq!(at(&r, 1800., 2000.), 1800.);
    r.mods = vec![serde_json::json!({"acronym":"AS"})];
    assert_eq!(at(&r, 1772., 2000.), 1772.);
}

#[test]
fn body_only_breaks_once_and_zero_length_hold_still_has_two_ends() -> Result<()> {
    // osu!lazer 2026.1223.1 的 ManiaScoreProcessor 在这组独立事件上的结果。
    let map = Beatmap::from_bytes(RAW)?;
    let cancel = AtomicBool::new(false);
    let mut replay = sample();
    let input = Inputs::new(&map, RAW, &replay, &cancel)?;
    assert!(input.checked);
    assert_eq!(input.mania_result, Some((5, 485_200)));
    assert_eq!(input.early_releases(), &[(1100., 0)]);
    assert_eq!(input.releases_between(0., 1100_f32.next_down()), Some(0));
    assert_eq!(input.releases_between(1100., 1100.), Some(1));
    assert_eq!(input.releases_between(1100_f32.next_up(), 2501.), Some(0));
    assert_eq!(input.next_release(1050.), Some(1100.));
    assert_eq!(input.next_release(2200.), Some(1100.));
    for (at, combo, points) in [
        (2501., 5, 485_200),
        (2500., 4, 340_806),
        (2000., 3, 210_998),
        (1760., 2, 300_705),
        (1500., 1, 302_788),
        (1330., 1, 302_788),
        (1100., 0, 155_963),
        (1000., 1, 155_963),
        (999., 0, 0),
    ] {
        assert_eq!(input.score_at(at), Some((combo, points)), "t={at}");
    }
    replay.score += 1;
    let wrong = Inputs::new(&map, RAW, &replay, &cancel)?;
    assert!(wrong.checked && wrong.score_at(2501.).is_none());
    assert!(wrong.early_releases().is_empty());
    assert_eq!(wrong.releases_between(1000., 2000.), None);
    replay.recorded = Default::default();
    replay.score = 0;
    replay.max_combo = 0;
    let clean = Inputs::new(&map, RAW, &replay, &cancel)?;
    assert_eq!(input.mania_result, clean.mania_result);
    assert!(!clean.checked && clean.score_at(2501.).is_none());
    Ok(())
}

#[test]
fn next_hit_breaks_the_previous_note_after_its_own_combo_increment() -> Result<()> {
    let raw = b"osu file format v14\n[General]\nMode:3\n[Difficulty]\nCircleSize:4\nOverallDifficulty:8\n[HitObjects]\n64,192,500,1,0\n64,192,1000,1,0\n64,192,1100,1,0\n192,192,1100,1,0\n";
    let map = Beatmap::from_bytes(raw)?;
    let cancel = AtomicBool::new(false);
    // 1100 ms 的两个键分两帧到达。第一列命中后才清除该列 1000 ms
    // 尚未结算的单点。如果最后一次按下的是第二列，最终还留有 1 连。
    for (first, peak, last) in [(1., 2, 1), (2., 3, 0)] {
        let mut r = Replay::test_mania_frames(&[
            (500., 1.),
            (540., 0.),
            (1100., first),
            (1100., 3.),
            (1300., 0.),
        ]);
        r.recorded.perfect = 3;
        r.recorded.miss = 1;
        let data = Inputs::new(&map, raw, &r, &cancel)?;
        assert!(data.checked);
        assert_eq!(data.missed, [(1000., 0)]);
        let (highest, points) = data.mania_result.unwrap();
        assert_eq!(highest, peak);
        r.max_combo = highest;
        r.score = points.into();
        let verified = Inputs::new(&map, raw, &r, &cancel)?;
        assert_eq!(verified.score_at(1099.).unwrap().0, 1);
        assert_eq!(verified.score_at(1100.).unwrap().0, last);
    }
    Ok(())
}

#[test]
fn near_max_releases_allow_only_independently_checked_combo() -> Result<()> {
    let raw = b"osu file format v14\n[General]\nMode:3\n[Difficulty]\nCircleSize:4\nOverallDifficulty:8\n[HitObjects]\n192,192,500,128,0,1000:0:0:0:0:\n64,192,1200,128,0,1800:0:0:0:0:\n";
    let map = Beatmap::from_bytes(raw)?;
    let cancel = AtomicBool::new(false);
    let mut r = Replay::test_mania_frames(&[
        (500., 2.),
        (975., 0.),
        (1200., 1.),
        (1825., 0.),
        (2000., 0.),
    ]);
    r.has_statistics = true;
    r.max_combo = 4;
    r.recorded.perfect = 3;
    r.recorded.great = 1;
    let missing = std::path::Path::new("missing-osu-client");
    for client in [None, Some(missing)] {
        let data = Inputs::with_client(&map, raw, &r, client, &cancel)?;
        assert!(!data.checked && data.score_at(2000.).is_none());
        assert!(data.progress(2000.).is_none() && data.missed.is_empty());
        assert_eq!(&*data.borders, &[(975., 1), (1825., 0)]);
        assert_eq!(data.next_border(975.), Some(1825.));
        assert_eq!(data.next_border(1825.), Some(975.));
        for (ms, count) in [(2000., 4), (974., 1), (975., 2), (1200., 3), (499., 0)] {
            assert_eq!(data.verified_combo(ms), Some(count));
        }
        if client.is_some() {
            assert!(data.mania_result.is_none());
        }
    }
    r.max_combo = 3;
    let data = Inputs::new(&map, raw, &r, &cancel)?;
    assert!(data.verified_combo(975.).is_none());
    r.max_combo = 4;
    r.recorded.great = 0;
    r.recorded.miss = 1;
    let data = Inputs::new(&map, raw, &r, &cancel)?;
    assert!(data.borders.is_empty() && data.verified_combo(2000.).is_none());
    r.recorded.miss = 0;
    r.recorded.perfect = 2;
    r.recorded.great = 2;
    let data = Inputs::new(&map, raw, &r, &cancel)?;
    assert!(data.checked && data.borders.is_empty());
    Ok(())
}

#[test]
#[ignore = "仅使用合成事件，测量长谱的连击索引及反向查询"]
fn rounded_releases_keep_a_bounded_combo_index() -> Result<()> {
    use std::time::Instant;
    let mut replay = Replay::test_mania_frames(&[(1., 1.), (2., 0.)]);
    replay.max_combo = MAX_STEPS as u32;
    let mut builder = Builder::new(&replay, MAX_STEPS, 0).unwrap();
    let cancel = AtomicBool::new(false);
    for key in 0..4 {
        for i in (key..MAX_STEPS).step_by(4) {
            builder.changes.push(Change {
                at: (i * 8) as f32,
                frame: i as u32,
                object: i as u32,
                column: key as u8,
                part: HEAD,
                grade: 0,
            });
        }
    }
    let start = Instant::now();
    let combo = builder.combo_only(&cancel)?;
    let elapsed = start.elapsed();
    assert_eq!(combo.len(), MAX_STEPS);
    let bytes = std::mem::size_of_val(&*combo);
    assert_eq!(bytes, MAX_STEPS * 8);
    drop(builder);
    let mut input = Inputs::capture(&replay, 4, &cancel)?;
    input.combo_only = combo;
    let start = Instant::now();
    for i in 0..100_000 {
        let pos = (i * 2749) % MAX_STEPS;
        assert_eq!(
            input.verified_combo((pos * 8) as f32),
            Some((pos + 1) as u32)
        );
    }
    println!(
        "事件 {MAX_STEPS}，连击 {bytes} B，排序建表 {elapsed:?}，回拖十万次 {:?}",
        start.elapsed()
    );
    cancel.store(true, Ordering::Relaxed);
    let mut builder = Builder::new(&replay, 1, 0).unwrap();
    assert!(builder.combo_only(&cancel).is_err());
    Ok(())
}

#[test]
fn rounded_expiry_requires_a_real_release_and_never_enables_combo() -> Result<()> {
    let raw = b"osu file format v14\n[General]\nMode:3\n[Difficulty]\nCircleSize:7\nOverallDifficulty:7\n[HitObjects]\n64,192,1000,128,0,1500:0:0:0:0:\n64,192,2000,128,0,2500:0:0:0:0:\n";
    let map = Beatmap::from_bytes(raw)?;
    let cancel = AtomicBool::new(false);
    // OD 7 的 MAX / 300 与 50 / Miss 两处分界分别在 26.25 和 195.75 ms。
    for (release, mask, marked) in [(2696., 0., true), (2696., 1., false), (2697., 0., false)] {
        let mut r =
            Replay::test_mania_frames(&[(1000., 1.), (1526., 0.), (2000., 1.), (release, mask)]);
        r.has_statistics = true;
        r.max_combo = 3;
        r.recorded.perfect = 2;
        r.recorded.great = 1;
        r.recorded.meh = 1;
        let input = Inputs::new(&map, raw, &r, &cancel)?;
        assert_eq!(input.mania_counts, Some([3, 0, 0, 0, 0, 1]));
        if marked {
            assert_eq!(&*input.borders, &[(1526., 0), (2696., 0)]);
        } else {
            assert!(input.borders.is_empty());
        }
        assert!(input.verified_combo(2696.).is_none() && !input.checked);
        assert!(input.score_at(2696.).is_none() && input.missed.is_empty());
        // 额外一次未知判定不能由跨档解释。
        r.recorded.great += 1;
        let input = Inputs::new(&map, raw, &r, &cancel)?;
        assert!(input.borders.is_empty());
    }
    Ok(())
}

#[test]
fn next_single_can_claim_a_regrab_but_an_open_head_has_priority() -> Result<()> {
    // https://github.com/ppy/osu/blob/master/osu.Game.Rulesets.Mania.Tests/TestSceneHoldNoteInput.cs
    let cancel = AtomicBool::new(false);
    for (end, next, down, up, expected) in [
        (4000, 4050, 3990., 4000., [0, 0, 1, 0, 0, 2]),
        (4000, 4050, 4010., 4020., [0, 1, 0, 0, 0, 2]),
        (1550, 1560, 1550., 1560., [1, 0, 1, 0, 0, 1]),
    ] {
        let raw = format!(
            "osu file format v14\n[General]\nMode:3\n[Difficulty]\nCircleSize:4\nOverallDifficulty:5\n[HitObjects]\n64,192,1500,128,0,{end}:0:0:0:0:\n64,192,{next},1,0\n"
        );
        let map = Beatmap::from_bytes(raw.as_bytes())?;
        let mut r = Replay::test_mania_frames(&[(down, 1.), (up, 0.), (5000., 0.)]);
        [
            r.recorded.perfect,
            r.recorded.great,
            r.recorded.good,
            r.recorded.ok,
            r.recorded.meh,
            r.recorded.miss,
        ] = expected;
        let data = Inputs::new(&map, raw.as_bytes(), &r, &cancel)?;
        assert_eq!(data.progress(5000.), Some((expected, 3)));
    }
    Ok(())
}

#[test]
fn real_release_at_last_frame_is_distinct_from_an_unfinished_hold() -> Result<()> {
    let map=Beatmap::from_bytes(b"osu file format v14\n[General]\nMode:3\n[Difficulty]\nCircleSize:4\nOverallDifficulty:5\n[HitObjects]\n64,192,1000,128,0,2000:0:0:0:0:\n")?;
    for mask in [0., 1.] {
        let mut r = Replay::test_mania_frames(&[(1000., 1.), (2000., mask)]);
        r.recorded.perfect = 2;
        r.max_combo = 2;
        r.score = 1_000_000;
        let data = Inputs::new(&map, &[], &r, &AtomicBool::new(false))?;
        assert_eq!(data.checked, mask == 0.);
        assert_eq!(data.score_at(2000.), (mask == 0.).then_some((2, 1_000_000)));
    }
    Ok(())
}

#[test]
fn absent_client_does_not_change_the_input_or_the_score() -> Result<()> {
    let missing = std::path::Path::new("missing-osu-client");
    let map = Beatmap::from_bytes(RAW)?;
    let input = Inputs::with_client(&map, RAW, &sample(), Some(missing), &AtomicBool::new(false))?;
    assert_eq!(input.score_at(2501.), Some((5, 485_200)));
    Ok(())
}

#[test]
fn mismatched_grades_skip_scoring_but_keep_inputs_and_blind_reconstruction() -> Result<()> {
    let map = Beatmap::from_bytes(RAW)?;
    let cancel = AtomicBool::new(false);
    let mut r = sample();
    // 判定总数、连击和总分都没变，只有一个 MAX 被改成了 300。
    r.recorded.perfect -= 1;
    r.recorded.great += 1;
    let missing = std::path::Path::new("missing-osu-client");
    let input = Inputs::with_client(&map, RAW, &r, Some(missing), &cancel)?;
    // 如果仍调用计分，找不到客户端时会回退到 Rust 并留下 mania_result。
    assert_eq!(input.mania_result, None);
    assert!(input.reference.is_some() && !input.checked);
    assert!(input.missed.is_empty() && input.score_at(r.last_ms).is_none());
    assert!(input.progress(r.last_ms).is_none());
    r.recorded = Default::default();
    r.score = 0;
    r.max_combo = 0;
    let blind = Inputs::new(&map, RAW, &r, &cancel)?;
    assert_eq!(blind.mania_result, Some((5, 485_200)));
    assert_eq!(input.lanes, blind.lanes);
    assert_eq!(input.activity, blind.activity);
    assert_eq!(input.total, blind.total);
    Ok(())
}

#[cfg(lazer_calculator)]
#[test]
#[ignore = "使用本机 mania 规则集逐步核验独立的静音长按样本"]
fn local_mania_score_processor() -> Result<()> {
    use anyhow::Context;
    let exe = crate::platform::default_client().context("未找到 osu!lazer")?;
    let cancel = AtomicBool::new(false);
    let r = sample();
    let mut builder = Builder::new(&r, 4, 2).unwrap();
    for (object, column, at, part, grade) in [
        (0, 0, 1000., HEAD, 0),
        (0, 0, 1100., BODY, 5),
        (1, 1, 1330., HEAD, 1),
        (2, 1, 1760., HEAD, 2),
        (0, 0, 2000., TAIL, 4),
        (3, 0, 2500., HEAD, 0),
        (3, 0, 2501., TAIL, 0),
    ] {
        builder.changes.push(Change {
            object,
            column,
            at,
            frame: 0,
            part,
            grade,
        });
    }
    let (official, version) = official::calculate(&builder, RAW, &exe, &cancel)?;
    let local = builder.calculate(&cancel)?;
    assert!(official.matches(&r));
    assert_eq!(local.max_combo, official.max_combo);
    for c in &builder.changes {
        assert_eq!(local.at(c.at), official.at(c.at));
    }
    println!("mania {version}, checked {} changes", builder.changes.len());
    // 在首次断按时失败。原谱未打的部分必须仍参与满分分母，不能把当前进度
    // 当作完整谱面，也不能主动补齐后续音符。
    builder.changes.truncate(2);
    let (short, _) = official::calculate(&builder, RAW, &exe, &cancel)?;
    assert_eq!(short.at(1100.), (0, 155_963));
    assert_eq!(short.at(1100.), builder.calculate(&cancel)?.at(1100.));
    Ok(())
}

#[test]
#[ignore = "合成四列长按，反复生成分数、回拖、释放"]
fn local_lazer_mania_pressure() -> Result<()> {
    use std::fmt::Write;
    let mut raw = String::from(
        "osu file format v14\n[General]\nMode:3\n[Difficulty]\nCircleSize:4\nOverallDifficulty:5\n[HitObjects]\n",
    );
    let mut frames = Vec::new();
    let count = 16_000;
    for i in 0..count / 4 {
        let at = 500 + i * 750;
        for x in [64, 192, 320, 448] {
            writeln!(&mut raw, "{x},192,{at},128,0,{}:0:0:0:0:", at + 500)?;
        }
        frames.push((at as f32, 15.));
        frames.push(((at + 500) as f32, 0.));
    }
    let map = Beatmap::from_bytes(raw.as_bytes())?;
    let mut r = Replay::test_mania_frames(&frames);
    r.recorded.perfect = count * 2;
    r.max_combo = count * 2;
    r.score = 1_000_000;
    drop((frames, raw));
    let now = std::time::Instant::now();
    for _ in 0..4 {
        let inputs = Inputs::new(&map, &[], &r, &AtomicBool::new(false))?;
        let h = inputs.timeline.as_ref().unwrap();
        assert_eq!(h.at(r.last_ms), (count * 2, 1_000_000));
        assert_eq!(h.points.len(), count as usize / 2);
        assert!(h.points.capacity() <= h.points.len() * 2);
        for i in (0..10_000).rev() {
            assert!(h.at(i as f32 * 300.).0 <= count * 2);
        }
    }
    println!(
        "4 x 16k lazer holds, 32k judgements and 10k seeks in {:?}",
        now.elapsed()
    );
    Ok(())
}

#[test]
#[ignore = "用当前已安装的 mania 规则集逐步核对不同 Mods 下的加分和断连"]
#[cfg(lazer_calculator)]
fn local_mania_long_comparison() -> Result<()> {
    use anyhow::Context;
    use std::fmt::Write;
    let exe = crate::platform::default_client().context("未找到 osu!lazer")?;
    let cancel = AtomicBool::new(false);
    for (name, count) in [
        ("NM", 16_000u32),
        ("HT", 1024),
        ("EZ", 1024),
        ("NF", 1024),
        ("DT", 1024),
        ("HR", 1024),
        ("MR", 1024),
        ("DA", 1024),
        ("CS", 1024),
        ("NR", 1024),
        ("WU", 1024),
        ("WD", 1024),
        ("AS", 1024),
    ] {
        let mut raw = String::from(
            "osu file format v14\n[General]\nMode:3\n[Metadata]\nTitle:Test\nArtist:Fixture\nCreator:Test\nVersion:Study\n[Difficulty]\nCircleSize:4\nOverallDifficulty:5\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n",
        );
        let mut r = Replay::test_mania_frames(&[(100., 1.), (200., 0.)]);
        if name != "NM" {
            r.mods = vec![serde_json::json!({"acronym":name})];
        }
        r.clock_rate = match name {
            "HT" => 0.75,
            "DT" => 1.5,
            _ => 1.,
        };
        let mut b = Builder::new(&r, count as usize, count as usize).unwrap();
        for i in 0..count {
            let start = 500 + i * 700;
            let end = start + 535;
            let x = 64 + (i % 4) * 128;
            writeln!(&mut raw, "{x},192,{start},128,0,{end}:0:0:0:0:")?;
            let col = (i % 4) as u8;
            let column = if name == "MR" { 3 - col } else { col };
            let mut add = |at: u32, part: u8, grade: u8| {
                b.changes.push(Change {
                    object: i,
                    at: at as f32,
                    frame: 0,
                    column,
                    part,
                    grade,
                });
            };
            let head = if i % 503 < 460 { (i % 5) as u8 } else { 5 };
            add(start, HEAD, head);
            let broken = i % 601 == 500;
            if broken {
                add(start + 100, BODY, MISS);
            }
            add(
                end,
                TAIL,
                if broken || head == MISS {
                    4
                } else {
                    ((3 * i + 1) % 5) as u8
                },
            );
        }
        let now = std::time::Instant::now();
        let local = b.calculate(&cancel)?;
        let elapsed = now.elapsed();
        let (official, version) = official::calculate(&b, raw.as_bytes(), &exe, &cancel)?;
        assert_eq!(local.max_combo, official.max_combo);
        let mut different = 0;
        for c in &b.changes {
            different += usize::from(local.at(c.at) != official.at(c.at));
        }
        println!(
            "{version} {name} events {} different {different} Rust {:?} both {:?}",
            b.changes.len(),
            elapsed,
            now.elapsed()
        );
        assert_eq!(different, 0, "{name}");
    }
    Ok(())
}

#[test]
fn no_release_auto_tail_preserves_early_release_and_regrabs() -> Result<()> {
    // https://github.com/ppy/osu/blob/master/osu.Game.Rulesets.Mania/Mods/ManiaModNoRelease.cs
    let raw=b"osu file format v14\n[General]\nMode:3\n[Difficulty]\nCircleSize:4\nOverallDifficulty:5\n[HitObjects]\n64,192,1000,128,0,2000:0:0:0:0:\n";
    let map = Beatmap::from_bytes(raw)?;
    let run = |frames: &[(f32, f32)], perfect, great, meh, miss| {
        let mut r = Replay::test_mania_frames(frames);
        r.recorded.perfect = perfect;
        r.recorded.great = great;
        r.recorded.meh = meh;
        r.recorded.miss = miss;
        r.mods = vec![serde_json::json!({"acronym":"NR"})];
        r.max_combo = 2;
        r.score = 900_000;
        Inputs::new(&map, raw, &r, &AtomicBool::new(false)).unwrap()
    };
    for at in [2000., 2280., 2400.] {
        let held = run(&[(1000., 1.), (at, 1.)], 2, 0, 0, 0);
        assert_eq!(held.score_at(2000.), Some((2, 900_000)));
        assert_eq!(held.score_at(1999.).unwrap().0, 1);
    }
    let early = run(&[(1000., 1.), (1950., 0.), (2500., 0.)], 1, 1, 0, 0);
    assert!(early.checked);
    let broken = run(
        &[(1000., 1.), (1200., 0.), (1820., 1.), (2450., 1.)],
        1,
        0,
        1,
        0,
    );
    assert!(broken.checked && broken.missed.is_empty());
    let missed = run(&[(1000., 1.), (1200., 0.), (2400., 0.)], 1, 0, 0, 1);
    assert!(missed.missed_at(0, 2000.));
    Ok(())
}

const TAPS:&[u8]=b"osu file format v14\n[General]\nMode:3\n[Metadata]\nTitle:Fixture\nArtist:Test\nVersion:Check\n[Difficulty]\nCircleSize:4\nOverallDifficulty:5\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n64,192,1000,128,0,2000:0:0:0:0:\n192,192,1000,1,0\n320,192,4000,128,0,5000:0:0:0:0:\n";

#[test]
fn hold_off_shortens_ramp_and_does_not_invent_releases() -> Result<()> {
    use crate::preview::recording::lanes::timeline;
    let mut map = Beatmap::from_bytes(TAPS)?;
    let mut r = Replay::test_mania_frames(&[
        (1000., 3.),
        (1030., 0.),
        (4000., 4.),
        (4030., 0.),
        (5500., 0.),
    ]);
    r.mods = vec![
        serde_json::json!({"acronym":"WU"}),
        serde_json::json!({"acronym":"HO"}),
    ];
    r.recorded.perfect = 3;
    r.score = 450_000;
    r.max_combo = 3;
    let cancel = AtomicBool::new(false);
    timeline(&mut map, &mut r, &cancel)?;
    assert_eq!(r.rate_at(2000.), 1.22);
    assert_eq!(r.rate_at(3500.), 1.5);
    let tap = Inputs::new(&map, TAPS, &r, &cancel)?;
    assert_eq!(tap.score_at(4000.), Some((3, 450_000)));
    assert!(tap.reference.unwrap().coverage.is_none());
    r.mods.push(serde_json::json!({"acronym":"NR"}));
    let unknown = Inputs::new(&map, TAPS, &r, &cancel)?;
    assert!(!unknown.checked && unknown.reference.is_none());
    Ok(())
}

#[cfg(lazer_calculator)]
#[test]
#[ignore = "本机规则集的 HO 同帧单点重排与变速倍率"]
fn local_mania_hold_off() -> Result<()> {
    use anyhow::Context;
    let cancel = AtomicBool::new(false);
    let exe = crate::platform::default_client().context("未找到 osu!lazer")?;
    let mut r = sample();
    r.mods = vec![
        serde_json::json!({"acronym":"WU"}),
        serde_json::json!({"acronym":"HO"}),
    ];
    let mut b = Builder::new(&r, 3, 0).unwrap();
    for (object, column, at) in [(0, 0, 1000.), (1, 1, 1000.), (2, 2, 4000.)] {
        b.changes.push(Change {
            at,
            frame: 0,
            object,
            column,
            part: HEAD,
            grade: 0,
        });
    }
    let (actual, version) = official::calculate(&b, TAPS, &exe, &cancel)?;
    let local = b.calculate(&cancel)?;
    for t in [500., 1000., 2000., 4000.] {
        assert_eq!(local.at(t), actual.at(t));
    }
    assert_eq!(actual.at(4000.), (3, 450_000));
    println!("mania {version} HO + WU three hits, full score 450000");
    Ok(())
}
