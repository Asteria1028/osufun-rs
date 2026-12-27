//! 送入完整输入帧，由客户端独立重放。用实际场地变速值对照回放时钟。
//! 与固定 1 ms 步长的公式测试分开，保留画面更新与判定回调先后造成的差异。
use super::*;
use md5::{Digest, Md5};
use std::fmt::Write;

fn scenario(name: &str) -> Result<(Vec<u8>, Vec<u8>)> {
    let mut raw = String::from(
        "osu file format v14\n[General]\nMode:0\n[Metadata]\nTitle:Clock\nArtist:Test\nCreator:Test\nVersion:Timing\n[Difficulty]\nCircleSize:4\nOverallDifficulty:5\nApproachRate:7\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n",
    );
    let mut frames = String::from("0|0|0|0,");
    let mut prev = 0;
    let n = 64;
    for i in 0..n {
        let x = 100 + i % 4 * 80;
        let y = 100 + i % 3 * 60;
        let start = 500 + i * 250;
        let delta = match i % 24 {
            0..=7 => -20 + i % 6,
            8..=15 => 15 + i % 8,
            _ => i % 15 - 7,
        };
        let hit = start + delta;
        writeln!(raw, "{x},{y},{start},1,0")?;
        while prev + 10 < hit {
            write!(frames, "10|{x}|{y}|0,")?;
            prev += 10;
        }
        write!(frames, "{}|{x}|{y}|1,10|{x}|{y}|0,", hit - prev)?;
        prev = hit + 10;
    }
    frames.push_str("500|256|192|0,-12345|0|0|42,");
    let extra = serde_json::json!({"mods":[{"acronym":name}],"statistics":{"great":n},"maximum_statistics":{"great":n},"pauses":[]});
    let hash = format!("{:x}", Md5::digest(raw.as_bytes()));
    Ok((
        raw.into_bytes(),
        crate::replay::test_modded_frames(&hash, &frames, &extra.to_string()),
    ))
}

#[test]
#[ignore = "启动无界面游戏，按 WU、WD 和非零击打偏差 AS 重播静音输入"]
fn replay_check_playfield_clock() -> Result<()> {
    let host = Host::build()?;
    for name in ["WU", "WD", "AS"] {
        let (raw, osr) = scenario(name)?;
        let mut r = Replay::parse(&osr)?;
        r.score = 0;
        r.max_combo = 0;
        r.recorded = Default::default();
        let (score, j) = run(&raw, &mut r)?;
        let rows = host.play(&r, &raw, &osr)?;
        ensure!(rows.len() == 64 && r.is_variable(), "变速输入不完整");
        let mut sum = 0.;
        let mut max = 0f32;
        let mut low = f32::INFINITY;
        let mut high = 0f32;
        for p in &rows {
            let rate = p.rate.context("客户端未启用变速")?;
            ensure!(rate.is_finite() && rate > 0., "场地速率无效");
            let delta = (rate - r.rate_at(p.time)).abs();
            sum += delta;
            max = max.max(delta);
            low = low.min(rate);
            high = high.max(rate);
            assert_eq!(p.kind, "Great");
            assert_eq!(Some(p.score), score.at(p.time));
            assert_eq!(p.combo, j.at(p.time).combo);
        }
        println!(
            "{name} {} hits: rate {low}..{high} max gap {max:.6} mean {:.6}",
            rows.len(),
            sum / rows.len() as f32
        );
        assert!(high - low > 0.01);
        // WU / WD 在整数档位切换，回调可能正好位于换档的前一帧。
        // AS 的目标倍率随反馈连续变化，给实际的调度步长留出容差。
        assert!(max <= if name == "AS" { 0.005 } else { 0.01001 });
    }
    Ok(())
}

#[test]
#[ignore = "用非整数毫秒的滑条节点对照本机客户端，静音合成输入"]
fn replay_check_fractional_slider() -> Result<()> {
    let host = Host::build()?;
    for (held, beat) in [(false, 480.25), (true, 480.25), (true, 480.0000001)] {
        let (raw, input) = fractional_slider(held, beat)?;
        let mut r = Replay::parse(&input)?;
        r.score = 0;
        r.max_combo = 0;
        r.recorded = Default::default();
        let (score, j) = run(&raw, &mut r)?;
        let rows = host.play(&r, &raw, &input)?;
        let mut remaining = rows.iter().peekable();
        let mut last = (0, 0);
        for frame in r.frames() {
            while let Some(p) = remaining.next_if(|p| p.time <= frame.ms) {
                last = (p.score, p.combo);
            }
            assert_eq!(
                (score.at(frame.ms).unwrap(), j.at(frame.ms).combo),
                last,
                "{} ms held={held}",
                frame.ms
            );
        }
        println!(
            "fractional slider held={held}, beat={beat}, {} frames matched",
            r.frame_count()
        );
    }
    Ok(())
}

#[test]
#[ignore = "用常规采样间隔的滑条尾对照本机客户端，不依赖玩家记录"]
fn replay_check_unforced_slider_tail() -> Result<()> {
    let (raw, input) = sampled_slider();
    let mut r = Replay::parse(&input)?;
    let host = Host::build()?;
    let rows = host.play(&r, raw, &input)?;
    let end = rows.last().context("缺少滑条结算")?;
    assert_eq!((end.score, end.combo), (1_000_000, 3));
    r.score = 0;
    r.recorded = Default::default();
    r.max_combo = 0;
    let (score, j) = run(raw, &mut r)?;
    for f in r.frames() {
        let expected = rows
            .iter()
            .rev()
            .find(|e| e.time <= f.ms)
            .map_or((0, 0), |e| (e.score, e.combo));
        assert_eq!(
            (score.at(f.ms).unwrap_or(0), j.at(f.ms).combo),
            expected,
            "{} ms",
            f.ms
        );
    }
    Ok(())
}
