use super::*;
use crate::preview::recording::lanes::Inputs;
use std::fmt::Write;

const START: &str = "osu file format v14\n[General]\nMode:1\n[Difficulty]\nCircleSize:5\nHPDrainRate:5\nOverallDifficulty:5\nSliderMultiplier:1\nSliderTickRate:1\n[TimingPoints]\n0,400,4,1,0,100,1,0\n";

fn replay(keys: &[(i32, u8)], great: u32, max_combo: u32, score: u64) -> Replay {
    let mut frames = String::from("0|0|0|0,");
    let mut previous = 0;
    for &(at, buttons) in keys {
        write!(frames, "{}|0|0|{},", at - previous, buttons).unwrap();
        previous = at;
    }
    frames.push_str("1700|0|0|0,");
    let mut bytes = crate::replay::test_frames_osr(&"0".repeat(32), &frames);
    bytes[0] = 1;
    let mut r = crate::preview::recording::read_replay(&bytes, &AtomicBool::new(false)).unwrap();
    r.is_lazer = false;
    r.version = 20220829;
    r.recorded = Default::default();
    r.recorded.great = great;
    r.max_combo = max_combo;
    r.score = score;
    r
}

fn load(raw: &str, r: &Replay) -> Result<Inputs> {
    let map = Beatmap::from_bytes(raw.as_bytes())?;
    Inputs::new(&map, raw.as_bytes(), r, &AtomicBool::new(false))
}

#[test]
fn legacy_windows_include_the_last_integer_on_both_sides() -> Result<()> {
    // ppy/osu TestSceneLegacyReplayPlayback 的 5 组提前输入边界，再检查对称的晚按。
    // 这里列出每个等级能命中的最后一个整数毫秒，避免在测试里重复实现 OD 插值。
    for (id, od, great, ok) in [
        ("NM", "5", 34, 79),
        ("NM", "7.8", 25, 62),
        ("HR", "5", 28, 67),
        ("HR", "7.8", 19, 49),
        ("EZ", "5", 41, 99),
    ] {
        let map = format!(
            "{}[HitObjects]\n256,192,1000,1,0\n",
            START.replace("OverallDifficulty:5", &format!("OverallDifficulty:{od}"))
        );
        for edge in [great, ok] {
            for distance in edge - 1..=edge + 2 {
                let n300 = u32::from(distance <= great);
                let hit = u32::from(distance <= ok);
                let points = (hit + n300) * 150;
                for at in [1000 - distance, 1000 + distance] {
                    let mut r = replay(&[(at, 1), (at + 10, 0)], n300, hit, u64::from(points));
                    r.recorded.ok = hit - n300;
                    r.recorded.miss = 1 - hit;
                    if id != "NM" {
                        r.mods = vec![serde_json::json!({"acronym":id})];
                    }
                    let data = load(&map, &r)?;
                    assert!(data.checked, "{id} OD{od} at {at}");
                    assert_eq!(
                        data.score_at(r.last_ms),
                        Some((hit, points)),
                        "{id} OD{od} at {at}"
                    );
                }
            }
        }
    }
    Ok(())
}

#[test]
fn tenths_kiai_strong_bonus_and_missing_total_do_not_move_the_streak() -> Result<()> {
    // CS=2，HP=5，OD=5，密度封顶，旧版难度四星。前十击 300，
    // 第十一击是 Kiai 大鼓点，第二只手在 28 ms 后按下。
    let mut map =
        format!("{START}5000,-100,4,1,0,100,0,1\n5350,-100,4,1,0,100,0,0\n[HitObjects]\n");
    let mut keys = Vec::new();
    for i in 0..21 {
        let at = 1000 + i * 400;
        let sound = if i == 10 { 4 } else { 0 };
        writeln!(map, "256,192,{at},1,{sound}")?;
        keys.push((at, 1));
        if i == 10 {
            keys.push((at + 28, 5));
        }
        keys.push((at + 60, 0));
    }
    let mut r = replay(&keys, 21, 21, 7792);
    let input = load(&map, &r)?;
    assert!(input.checked);
    for (ms, want) in [
        (9000., (21, 7792)),
        (5028., (11, 3912)),
        (5027., (11, 3456)),
        (4999., (10, 3000)),
        (9000., (21, 7792)),
    ] {
        assert_eq!(input.score_at(ms), Some(want));
        assert!(input.verified_combo(ms).is_none());
    }
    r.score += 1;
    let bad = load(&map, &r)?;
    assert!(bad.checked && bad.score_at(9000.).is_none());
    assert_eq!(bad.verified_combo(5028.), Some(11));
    assert_eq!(bad.verified_combo(500.), Some(0));
    assert_eq!(bad.verified_combo(9000.), Some(21));
    r.max_combo = 22;
    let mismatch = load(&map, &r)?;
    assert!(mismatch.verified_combo(9000.).is_none());
    assert!(mismatch.score_at(9000.).is_none());
    Ok(())
}

#[test]
fn long_streak_is_capped_and_missing_ordinary_note_breaks_combo() -> Result<()> {
    let mut map = format!("{START}[HitObjects]\n");
    let mut keys = Vec::new();
    for i in 0..114 {
        let at = 1000 + i * 240;
        writeln!(map, "256,192,{at},1,0")?;
        if i != 112 {
            keys.extend([(at, 1), (at + 20, 0)]);
        }
    }
    // 十档各 10 个，再 12 个封顶分，漏击后第一下回到 300。
    let first_hundred = 100 * 300 + 10 * 80 * 45;
    let all = first_hundred + 12 * 1100 + 300;
    let mut r = replay(&keys, 113, 112, all);
    r.recorded.miss = 1;
    let data = load(&map, &r)?;
    assert_eq!(
        data.score_at(1000. + 99. * 240.),
        Some((100, first_hundred as u32))
    );
    assert_eq!(
        data.score_at(1000. + 111. * 240.),
        Some((112, all as u32 - 300))
    );
    assert_eq!(
        data.score_at(1000. + 112. * 240. + 100.),
        Some((0, all as u32 - 300))
    );
    assert_eq!(data.score_at(r.last_ms), Some((1, all as u32)));
    Ok(())
}

#[test]
fn ordinary_hit_and_bonus_have_independent_windows() -> Result<()> {
    for (delay, points) in [(0, 600), (29, 600), (30, 300), (31, 300)] {
        let raw = format!("{START}[HitObjects]\n256,192,1000,1,4\n");
        let keys = [(1000, 1), (1000 + delay, 5), (1100, 0)];
        let r = replay(&keys, 1, 1, points);
        let input = load(&raw, &r)?;
        assert_eq!(input.score_at(1200.), Some((1, points as u32)), "{delay}");
    }
    Ok(())
}

#[test]
fn ordinary_and_strong_rolls_add_points_but_not_combo() -> Result<()> {
    for (sound, kiai, per_hit) in [(0, 0, 300), (0, 1, 360), (4, 0, 720), (4, 1, 864)] {
        let raw = format!(
            "{START}900,-100,4,1,0,100,0,{kiai}\n2000,-100,4,1,0,100,0,0\n[HitObjects]\n256,192,1000,2,{sound},L|456:192,1,200\n256,192,2500,1,0\n"
        );
        let mut keys = vec![];
        for at in (1000..=1800).step_by(100) {
            keys.extend([(at, 1), (at + 20, 0)]);
        }
        keys.extend([(2500, 1), (2510, 0)]);
        let r = replay(&keys, 1, 1, 9 * per_hit + 300);
        let input = load(&raw, &r)?;
        assert_eq!(input.score_at(1800.), Some((0, 9 * per_hit as u32)));
        assert_eq!(input.score_at(2500.), Some((1, r.score as u32)));
    }
    Ok(())
}

#[test]
fn ambiguous_roll_speed_does_not_fabricate_bonus_or_hide_valid_streaks() -> Result<()> {
    let raw = format!("{START}[HitObjects]\n256,192,1000,2,0,L|456:192,1,200\n256,192,2500,1,0\n");
    for (t, points) in [(1030, 600), (1600, 900)] {
        let r = replay(
            &[
                (1000, 1),
                (1010, 0),
                (t, 1),
                (t + 10, 0),
                (2500, 1),
                (2510, 0),
            ],
            1,
            1,
            points,
        );
        let input = load(&raw, &r)?;
        assert_eq!(input.score_at(r.last_ms), None);
        assert_eq!(input.verified_combo(2400.), Some(0));
        assert_eq!(input.verified_combo(2500.), Some(1));
    }
    Ok(())
}

#[test]
fn incomplete_swell_only_rewards_alternating_colours() -> Result<()> {
    let raw = format!("{START}[HitObjects]\n256,192,500,1,0\n256,192,1000,8,0,3000\n");
    let r = replay(
        &[
            (500, 1),
            (510, 0),
            (1100, 1),
            (1110, 0),
            (1300, 4),
            (1310, 0),
            (1500, 2),
            (1510, 0),
            (1800, 1),
            (1810, 0),
        ],
        1,
        1,
        1200,
    );
    let input = load(&raw, &r)?;
    assert_eq!(input.score_at(1400.), Some((1, 600)));
    assert_eq!(input.score_at(1550.), Some((1, 900)));
    assert_eq!(input.score_at(3000.), Some((1, 1200)));
    Ok(())
}

#[test]
#[ignore = "只读本机最近 100 条太鼓成绩中的旧版录像，按原始鼓键核对，不读取歌曲"]
fn local_taiko_score_v1() -> Result<()> {
    use anyhow::Context;
    let cancel = AtomicBool::new(false);
    let root = crate::lazer::Location::default().resolve()?;
    let (_, plays) = crate::lazer::scores::recent(&root, "", 1, None)?.context("没有太鼓成绩")?;
    let (mut total, mut judged, mut verified, mut combos) = (0, 0, 0, 0);
    for p in plays {
        let Some(s) = p.local.as_ref().filter(|v| v.has_replay()) else {
            continue;
        };
        let osr = s.replay_bytes(&cancel)?;
        let r = crate::preview::recording::read_replay(&osr, &cancel)?;
        if r.is_lazer
            || r.mods
                .iter()
                .any(|m| matches!(m["acronym"].as_str(), Some("V2" | "SV2")))
        {
            continue;
        }
        let raw = s.bytes()?;
        ensure!(
            crate::preview::recording::matches_chart(&raw, &r.beatmap_md5),
            "太鼓原谱已更改"
        );
        let map = crate::beatmap::decode::<Beatmap>(&raw, &cancel)?;
        let input = Inputs::new(&map, &raw, &r, &cancel)?;
        total += 1;
        judged += usize::from(input.checked);
        if let Some(score) = input.score_at(r.last_ms) {
            assert_eq!(u64::from(score.1), r.score);
            verified += 1;
            combos += 1;
        } else if input.verified_combo(r.last_ms).is_some() {
            ensure!(input.checked, "未核验的判定不能给出连击");
            ensure!(
                input.combo_only.iter().map(|p| p.1).max() == Some(r.max_combo),
                "连击不符"
            );
            let mut changed = crate::preview::recording::read_replay(&osr, &cancel)?;
            changed.score = 0;
            let again = Inputs::new(&map, &raw, &changed, &cancel)?;
            ensure!(again.combo_only == input.combo_only, "总分不同不应影响连击");
            combos += 1;
        }
    }
    println!(
        "旧版太鼓 {total} 局，判定核对 {judged} 局，连击可见 {combos} 局，最高连击与分数均吻合 {verified} 局"
    );
    ensure!(total > 0, "本机没有旧版太鼓录像");
    Ok(())
}

#[test]
#[ignore = "旧版太鼓一万段连打，9 万次击打和一万次回拖，独立核对分数及关闭释放"]
fn local_legacy_taiko_memory() -> Result<()> {
    use std::{sync::Arc, time::Instant};
    let mut raw = format!("{START}[HitObjects]\n256,192,500,1,0\n");
    let mut keys = vec![(500, 1), (510, 0)];
    for i in 0..10_000 {
        let start = 1000 + i * 1200;
        writeln!(raw, "256,192,{start},2,0,L|456:192,1,200")?;
        for k in 0..=8 {
            let t = start + k * 100;
            keys.extend([(t, 1), (t + 10, 0)]);
        }
    }
    let r = replay(&keys, 1, 1, 27_000_300);
    drop(keys);
    let map = Beatmap::from_bytes(raw.as_bytes())?;
    let flag = AtomicBool::new(false);
    let now = Instant::now();
    for _ in 0..4 {
        let data = Arc::new(Inputs::new(&map, raw.as_bytes(), &r, &flag)?);
        let released = Arc::downgrade(&data);
        assert_eq!(data.score_at(r.last_ms), Some((1, 27_000_300)));
        for i in (0..10_000).rev() {
            let t = (1400 + i * 1200) as f32;
            assert_eq!(data.score_at(t), Some((1, 300 + (9 * i + 5) * 300)));
            assert_eq!(data.verified_combo(t), None);
        }
        drop(data);
        assert!(released.upgrade().is_none());
    }
    println!("4 × 90,000 hits + 10,000 seeks {:?}", now.elapsed());
    Ok(())
}
