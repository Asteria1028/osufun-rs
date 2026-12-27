//! 独立记录规则集从操作帧判出的逐圈奖励，只统计相对时间差，不使用结算反推。
use super::*;
use md5::{Digest, Md5};
use std::fmt::Write as _;

#[derive(Default)]
struct Timing {
    turns: usize,
    equal: usize,
    earlier: usize,
    later: usize,
    extra: usize,
    missing: usize,
}

impl Timing {
    fn inspect(&mut self, host: &Host, raw: &[u8], bytes: &[u8], sample: usize) -> Result<()> {
        let flag = AtomicBool::new(false);
        let mut input = read_replay(bytes, &flag)?;
        ensure!(
            input.is_lazer && input.mode == 0 && matches_chart(raw, &input.beatmap_md5),
            "需要同一标准谱的原生回放"
        );
        let mut map = crate::beatmap::decode::<Beatmap>(raw, &flag)?;
        ensure!(
            map.hit_objects.len() <= 16_000 && within_budget(&map, &flag)?,
            "核验谱面过大"
        );
        let _ = layout(&input.mods, &mut map);
        let chart = Chart::new(&mut map, Some(input.last_ms), &flag)?;
        input.configure_ramp(chart.notes[0].start, chart.notes.last().unwrap().latest_end);
        let observed = host.play(&input, raw, bytes)?;
        let points: Vec<_> = observed
            .iter()
            .filter(|p| {
                p.object.contains("Spinner") && p.object != "Spinner" && !p.kind.ends_with("Miss")
            })
            .collect();
        input.recorded = Default::default();
        input.max_combo = 0;
        input.score = 0;
        let ours = spinner::Bonus::build(&map, &chart, &input, &flag)?.context("转盘预算不足")?;
        let frames = input.frames();
        let index = |ms: f32| frames.partition_point(|f| f.ms < ms);
        println!(
            "sample {sample} : {}/{} rotations at {:.2}x, data {:?}",
            ours.points.len(),
            points.len(),
            input.clock_rate,
            points.first().map(|p| (&p.object, &p.kind))
        );
        let mut cur = 0;
        for (id, note) in chart.notes.iter().enumerate().filter(|(_, n)| n.spinner) {
            let start = points.partition_point(|p| p.time < note.start);
            let end = points.partition_point(|p| p.time < note.end);
            let ticks = &points[start..end];
            let begin = cur;
            while cur < ours.points.len() && ours.points[cur].object as usize == id {
                cur += 1;
            }
            let local = &ours.points[begin..cur];
            self.turns += ticks.len();
            self.extra += local.len().saturating_sub(ticks.len());
            self.missing += ticks.len().saturating_sub(local.len());
            for (n, (l, p)) in local.iter().zip(ticks).enumerate() {
                let a = index(l.ms);
                let b = index(p.time);
                if a == b {
                    self.equal += 1;
                    continue;
                }
                if a < b {
                    self.earlier += 1;
                } else {
                    self.later += 1;
                }
                let forced = |i: usize| {
                    i > 0
                        && i < frames.len()
                        && frames[i].forced_after(&frames[i - 1], input.rate_at(frames[i].ms))
                };
                if self.earlier + self.later <= 50 {
                    println!(
                        "  turn {}/{} : {:+.3} ms, frame {:+}, forced={} -> {}, client to next frame {:.2} ms",
                        n + 1,
                        ticks.len(),
                        l.ms - p.time,
                        a as i64 - b as i64,
                        forced(a),
                        forced(b),
                        frames.get(b).map_or(0., |f| f.ms - p.time)
                    );
                }
            }
        }
        Ok(())
    }

    fn report(&self) {
        println!(
            "turns {}, same frame {}, earlier {}, later {}, extra {}, missing {}",
            self.turns, self.equal, self.earlier, self.later, self.extra, self.missing
        );
    }
}

#[test]
#[ignore = "本机客户端无界面重播静音合成谱，逐圈观察转盘奖励发生的录帧"]
fn replay_check_spinner_samples() -> Result<()> {
    let raw=b"osu file format v14\n[General]\nMode:0\n[Metadata]\nTitle:Test\nArtist:Test\nCreator:Test\nVersion:Demo\n[Difficulty]\nCircleSize:4\nOverallDifficulty:5\nApproachRate:7\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n256,192,500,8,0,3500\n";
    let hash = format!("{:x}", Md5::digest(raw));
    let host = Host::build()?;
    for (idx, (step, phase, mod_name)) in [
        (1, 0, ""),
        (17, 0, ""),
        (17, 9, ""),
        (25, 4, "DT"),
        (13, 0, "HT"),
        (17, 1, "SO"),
    ]
    .into_iter()
    .enumerate()
    {
        let mut frames = String::new();
        let mut last = 0;
        for ms in (phase..3800).step_by(step) {
            let t = ms as f64 * std::f64::consts::TAU / 211.6;
            let x = 256. + t.cos() * 96.;
            let y = 192. + t.sin() * 96.;
            write!(
                &mut frames,
                "{}|{x:.3}|{y:.3}|{},",
                ms - last,
                u32::from((350..3650).contains(&ms))
            )?;
            last = ms;
        }
        let mods = if mod_name.is_empty() {
            serde_json::json!([])
        } else {
            serde_json::json!([{"acronym": mod_name}])
        };
        let extra = serde_json::json!({"mods":mods,"statistics":{"great":1},"maximum_statistics":{"great":1},"pauses":[]});
        let bytes = crate::replay::test_modded_frames(&hash, &frames, &extra.to_string());
        let mut stats = Timing::default();
        stats.inspect(&host, raw, &bytes, idx)?;
        stats.report();
    }
    Ok(())
}

#[test]
#[ignore = "在本机 lazer 原生标准模式回放中抽取含转盘的样本，只读取谱面和输入"]
fn local_native_spinner_samples() -> Result<()> {
    let host = Host::build()?;
    let root = crate::lazer::Location::default().resolve()?;
    let flag = AtomicBool::new(false);
    let mut stats = Timing::default();
    let mut tested = 0;
    for play in crate::lazer::scores::regression_candidates::<1000>(&root)? {
        let Some(local) = play
            .local
            .as_ref()
            .filter(|l| !l.legacy && l.has_replay() && play.passed)
        else {
            continue;
        };
        let Ok(osr) = local.replay_bytes(&flag) else {
            continue;
        };
        let Ok(replay) = read_replay(&osr, &flag) else {
            continue;
        };
        if !replay.is_lazer
            || replay.recorded.small_bonus + replay.recorded.large_bonus == 0
            || replay.mods.iter().any(|m| m["acronym"] == "AS")
        {
            continue;
        }
        drop(replay);
        let Ok(raw) = local.bytes() else { continue };
        stats.inspect(&host, &raw, &osr, tested + 1)?;
        tested += 1;
        if tested >= 10 {
            break;
        }
    }
    stats.report();
    ensure!(tested > 0, "没有可核对的转盘");
    Ok(())
}

/// 已知的逐毫秒输入在本机规则集上独立重播，再按照 ReplayRecorder 的限频条件
/// 生成第二份稀疏回放。客户端判定时刻仅用于决定需要保留哪些输入帧和事后核对。
#[test]
#[ignore = "用本机规则集先重放逐毫秒输入，然后按 60 Hz 及事件保帧条件抽样"]
fn replay_check_spinner_recorder() -> Result<()> {
    let host = Host::build()?;
    let raw=b"osu file format v14\n[General]\nMode:0\n[Metadata]\nTitle:Rotation\nArtist:Test\nCreator:Test\nVersion:Input\n[Difficulty]\nCircleSize:4\nOverallDifficulty:5\nApproachRate:7\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n256,192,500,8,0,3500\n256,192,4040,8,0,7040\n256,192,7580,8,0,10580\n";
    let hash = format!("{:x}", Md5::digest(raw));
    let flag = AtomicBool::new(false);
    let mut map = crate::beatmap::decode::<Beatmap>(raw, &flag)?;
    let chart = Chart::new(&mut map, Some(10800.), &flag)?;
    for name in ["NM", "DT", "HT", "WU", "WD", "SO"] {
        let mods = if name == "NM" {
            serde_json::json!([])
        } else {
            serde_json::json!([{"acronym":name}])
        };
        let extra=serde_json::json!({"mods":mods,"statistics":{"great":3},"maximum_statistics":{"great":3},"pauses":[]}).to_string();
        let mut dense = String::new();
        for t in 0..=10800 {
            let degrees = std::f64::consts::TAU * t as f64 / 219.37;
            let x = 256. + degrees.cos() * 95.;
            let y = 192. + degrees.sin() * 95.;
            let key =
                matches!(t, 360..=3660 | 4142..=7060 | 7580..=8323 | 8346..=10112 | 10143..=10579);
            write!(
                dense,
                "{}|{x:.3}|{y:.3}|{},",
                u8::from(t != 0),
                u8::from(key && name != "SO")
            )?;
        }
        let osr = crate::replay::test_modded_frames(&hash, &dense, &extra);
        let mut full = read_replay(&osr, &flag)?;
        full.configure_ramp(500., 10580.);
        let points = host.play(&full, raw, &osr)?;
        let ticks = points
            .iter()
            .filter(|p| matches!(p.kind.as_str(), "SmallBonus" | "LargeBonus"))
            .map(|p| p.time)
            .collect::<Vec<_>>();
        ensure!(ticks.len() > 6, "缺少逐圈奖励");
        let mut sparse = String::new();
        let mut previous = None;
        let mut at = 0;
        for frame in full.frames() {
            let event = points.get(at).is_some_and(|p| p.time <= frame.ms);
            while points.get(at).is_some_and(|p| p.time <= frame.ms) {
                at += 1;
            }
            let mut delta = 0.;
            if let Some((last, buttons)) = previous {
                delta = frame.ms - last;
                if !event
                    && frame.buttons == buttons
                    && delta < crate::replay::Frame::sample_interval(full.rate_at(frame.ms))
                {
                    continue;
                }
            }
            write!(sparse, "{delta}|{}|{}|{},", frame.x, frame.y, frame.buttons)?;
            previous = Some((frame.ms, frame.buttons));
        }
        let osr = crate::replay::test_modded_frames(&hash, &sparse, &extra);
        let mut limited = read_replay(&osr, &flag)?;
        limited.configure_ramp(500., 10580.);
        for (label, attempt) in [("source", &full), ("recorded", &limited)] {
            let reconstructed =
                spinner::Bonus::build(&map, &chart, attempt, &flag)?.context("无转盘记录")?;
            let frames = attempt.frames();
            let index = |ms: f32| frames.partition_point(|f| f.ms < ms);
            let mut shifts = Vec::new();
            let mut forced = 0;
            for (i, (local, &actual)) in reconstructed.points.iter().zip(&ticks).enumerate() {
                let k = index(actual);
                let evidence = k > 0
                    && frames
                        .get(k)
                        .is_some_and(|f| f.forced_after(&frames[k - 1], attempt.rate_at(f.ms)));
                if index(local.ms) != k {
                    shifts.push((i + 1, local.ms - actual, evidence));
                }
                forced += usize::from(evidence);
            }
            println!(
                "{name} {label} {} frames, {}/{} turns, {forced} forced, different {} {:?}",
                frames.len(),
                reconstructed.points.len(),
                ticks.len(),
                shifts.len(),
                &shifts[..shifts.len().min(6)]
            );
            ensure!(
                reconstructed.points.len() == ticks.len() && shifts.is_empty(),
                "{name} {label} 转盘奖励次数或所在录帧有差异"
            );
        }
    }
    Ok(())
}
