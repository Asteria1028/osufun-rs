//! 只给客户端输入坐标和按键。用相同的无音频合成谱交叉检查奖励，不用原局分数决定落点。
use super::*;
use md5::{Digest, Md5};
use std::fmt::Write as _;

fn play(host: &Host, mode: u8, objects: &str, presses: &[(i32, u8)], stats: &str) -> Result<()> {
    let raw = format!(
        "osu file format v14\n[General]\nMode:{mode}\n[Metadata]\nTitle:Bonus\nArtist:Test\nCreator:Test\nVersion:Check\n[Difficulty]\nCircleSize:5\nOverallDifficulty:5\nSliderMultiplier:1.4\nSliderTickRate:1\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n{objects}\n"
    );
    let raw = raw.as_bytes();
    let x = if mode == 2 { 106 } else { 0 };
    let mut frames = String::new();
    for t in (0..=3500).step_by(5) {
        let state = presses
            .iter()
            .find(|&&(at, _)| (at..at + 10).contains(&t))
            .map_or(0, |p| p.1);
        write!(frames, "{}|{x}|0|{state},", t.min(5))?;
    }
    let extra =
        format!(r#"{{"mods":[],"statistics":{stats},"maximum_statistics":{stats},"pauses":[]}}"#);
    let mut bytes =
        crate::replay::test_modded_frames(&format!("{:x}", Md5::digest(raw)), &frames, &extra);
    bytes[0] = mode;
    let cancel = AtomicBool::new(false);
    let mut replay = read_replay(&bytes, &cancel)?;
    let points = host.play(&replay, raw, &bytes)?;
    let mut map = crate::beatmap::decode::<Beatmap>(raw, &cancel)?;
    lanes::timeline(&mut map, &mut replay, &cancel)?;
    replay.score = points.last().unwrap().score;
    replay.max_combo = points.iter().map(|p| p.combo).max().unwrap();
    let input = lanes::Inputs::playable(&map, raw, &mut replay, None, &cancel)?;
    let comparison = compare_frames(&replay, &points, |at| match input.score_at(at) {
        Some((c, s)) => (Some(u64::from(s)), Some(c)),
        None => (None, None),
    });
    let mut events = points.iter().peekable();
    let (mut small, mut large) = (0_u32, 0_u32);
    for frame in replay.frames() {
        while let Some(p) = events.next_if(|p| p.time <= frame.ms) {
            small += u32::from(p.kind == "SmallBonus");
            large += u32::from(p.kind == "LargeBonus");
        }
        if mode == 1 {
            assert_eq!(input.drums.through(frame.ms), Some((small, large)));
        } else {
            let hits = input.bananas_between(0., frame.ms).unwrap();
            assert_eq!(hits.len() as u32, large);
        }
    }
    println!(
        "模式 {mode} 判定已核对 {} · 小加分 {small}，大加分 {large} · 一致帧数 {}/{}",
        input.checked,
        comparison.matched,
        replay.frame_count()
    );
    ensure!(
        comparison.matched == replay.frame_count(),
        "奖励计分与独立重播不符"
    );
    Ok(())
}

#[test]
#[ignore = "本机无界面重播，独立核对原生接水果香蕉雨的接取和计分"]
fn replay_check_native_shower() -> Result<()> {
    play(
        &Host::build()?,
        2,
        "106,192,500,1,0\n256,192,1000,8,0,1300\n106,192,3200,1,0",
        &[],
        r#"{"great":2,"large_bonus":2}"#,
    )
}

#[test]
#[ignore = "本机无界面重播，独立核对原生太鼓连打和转盘的计分"]
fn replay_check_native_drum() -> Result<()> {
    let host = Host::build()?;
    for (key, bonus) in [(2, 1), (4, 0)] {
        // 1、4 都是鼓面。转盘要交替颜色；同色连敲不应获得完成奖励。
        play(
            &host,
            1,
            "256,192,500,1,0\n256,192,1000,2,0,L|456:192,1,140\n256,192,2200,8,0,2700\n256,192,3200,1,0",
            &[
                (500, 1),
                (1000, 1),
                (1125, 4),
                (1250, 8),
                (1375, 2),
                (1500, 1),
                (2200, 1),
                (2300, key),
                (2400, 1),
                (2500, key),
                (3200, 1),
            ],
            &format!(r#"{{"great":2,"small_bonus":5,"large_bonus":{bonus}}}"#),
        )?;
    }
    Ok(())
}
