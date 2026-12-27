//! 旧版满分对照。客户端只能看到静音谱面，两边各自计算连击与每一分。
//! 不用满分模拟器推断未满连的实战输入。
use super::*;
use std::fmt::Write as _;

#[derive(serde::Deserialize)]
struct Ideal {
    combo: u32,
    score: u64,
}

fn ideal(host: &Host, mode: u8, raw: &[u8]) -> Result<Ideal> {
    let tmp = host.invoke(mode, raw, None)?;
    let json = fs::read(tmp.path().join("ideal.json"))?;
    ensure!(json.len() <= 1024, "满分记录过大");
    Ok(serde_json::from_slice(&json)?)
}

fn legacy(mode: u8, frames: &str) -> Result<Replay> {
    let mut bytes = crate::replay::test_frames_osr(&"0".repeat(32), frames);
    bytes[0] = mode;
    let mut r = read_replay(&bytes, &AtomicBool::new(false))?;
    r.is_lazer = false;
    r.version = 20220829;
    r.has_statistics = false;
    r.recorded = Default::default();
    Ok(r)
}

#[test]
#[ignore = "只用合成静音谱，独立核对旧版太鼓的 100 连击上限、双打、连打和 Kiai 加成"]
fn replay_check_legacy_taiko_perfect() -> Result<()> {
    let host = Host::build()?;
    let cancel = AtomicBool::new(false);
    for (cs, hp, od, beat, spacing, big, kiai) in [
        (5, 5, 5, 400, 100, false, false),
        (2, 0, 2, 500, 1000, false, false),
        (9, 9, 9, 500, 250, true, true),
        (3, 3, 5, 320, 200, false, true),
    ] {
        let mut raw = format!(
            "osu file format v14\n[General]\nMode:1\n[Difficulty]\nCircleSize:{cs}\nHPDrainRate:{hp}\nOverallDifficulty:{od}\nSliderMultiplier:1\nSliderTickRate:1\n[TimingPoints]\n0,{beat},4,1,0,100,1,0\n"
        );
        if kiai {
            raw.push_str("1050,-100,4,1,0,100,0,1\n5000,-100,4,1,0,100,0,0\n");
        }
        raw.push_str("[HitObjects]\n");
        let mut frames = String::from("0|0|0|0,");
        let mut last = 0;
        let mut press = |at, mask| -> Result<()> {
            write!(frames, "{}|0|0|{mask},10|0|0|0,", at - last)?;
            last = at + 10;
            Ok(())
        };
        if beat == 400 || beat == 320 {
            writeln!(
                raw,
                "256,192,1200,2,{},L|456:192,1,200",
                if kiai { 4 } else { 0 }
            )?;
            for k in 0..=8 {
                press(1200 + k * (beat / 4), 1)?;
            }
        }
        for i in 0..121 {
            let at = 3000 + i * spacing;
            let double = big && i % 4 == 0;
            writeln!(raw, "256,192,{at},1,{}", if double { 4 } else { 0 })?;
            press(at, if double { 5 } else { 1 })?;
        }
        frames.push_str("1200|0|0|0,");
        let mut r = legacy(1, &frames)?;
        let map = crate::beatmap::decode::<Beatmap>(raw.as_bytes(), &cancel)?;
        let expected = ideal(&host, 1, raw.as_bytes())?;
        assert_eq!(expected.combo, 121);
        r.recorded.great = 121;
        r.score = expected.score;
        r.max_combo = expected.combo;
        let data = lanes::Inputs::new(&map, raw.as_bytes(), &r, &cancel)?;
        assert_eq!(
            data.score_at(r.last_ms),
            Some((121, expected.score as u32)),
            "CS {cs} OD {od} beat {beat}"
        );
        r.score += 1;
        let other = lanes::Inputs::new(&map, raw.as_bytes(), &r, &cancel)?;
        assert!(other.score_at(r.last_ms).is_none());
        assert_eq!(other.verified_combo(r.last_ms), Some(121));
        println!(
            "taiko ideal validated cs={cs}, od={od}, score {}",
            expected.score
        );
    }
    Ok(())
}

#[test]
#[ignore = "只用合成接水果原谱和转谱，对照本机旧版满分、连击和小水滴"]
fn replay_check_legacy_catch_perfect() -> Result<()> {
    let host = Host::build()?;
    let cancel = AtomicBool::new(false);
    for (mode, cs, od, streams) in [(2, 5, 5, 12), (0, 4, 8, 12), (2, 3, 2, 1), (2, 6, 8, 80)] {
        let mut raw = format!(
            "osu file format v14\n[General]\nMode:{mode}\n[Difficulty]\nCircleSize:{cs}\nHPDrainRate:5\nOverallDifficulty:{od}\nSliderMultiplier:1\nSliderTickRate:1\n[TimingPoints]\n0,200,4,1,0,100,1,0\n[HitObjects]\n256,192,500,1,0\n"
        );
        for i in 0..streams {
            writeln!(raw, "256,50,{},2,0,L|256:250,1,200", 1000 + i * 1000)?;
        }
        let last = 1000 + streams * 1000;
        writeln!(raw, "256,192,{last},1,0")?;
        let mut r = legacy(2, &format!("0|256|0|0,{}|256|0|0,", last + 500))?;
        let map = crate::beatmap::decode::<Beatmap>(raw.as_bytes(), &cancel)?;
        let expected = ideal(&host, 2, raw.as_bytes())?;
        assert_eq!(expected.combo, 2 + 3 * streams);
        r.recorded.great = 2 + 2 * streams;
        r.recorded.ok = streams;
        r.recorded.meh = 2 * streams;
        r.score = expected.score;
        r.max_combo = expected.combo;
        let data = lanes::Inputs::new(&map, raw.as_bytes(), &r, &cancel)?;
        assert!(data.checked);
        assert_eq!(
            data.score_at(r.last_ms),
            Some((r.max_combo, expected.score as u32)),
            "mode={mode}, cs={cs}, od={od}"
        );
        assert_eq!(data.score_at(1100.), Some((2, 610)));
        assert_eq!(data.score_at(1200.), Some((3, 710)));
        r.score += 1;
        let bad = lanes::Inputs::new(&map, raw.as_bytes(), &r, &cancel)?;
        assert!(bad.score_at(1200.).is_none());
        assert_eq!(bad.verified_combo(1200.), Some(3));
        println!(
            "catch mode={mode} cs={cs} perfect {} / {}",
            expected.score, expected.combo
        );
    }
    Ok(())
}
