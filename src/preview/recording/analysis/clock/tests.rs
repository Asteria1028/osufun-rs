use super::*;
use crate::preview::recording::{
    Recording,
    analysis::{Metric, Pressure},
    fixture,
};
use serde_json::json;
const SOURCE:&[u8]=b"osu file format v14\n[General]\nMode:0\n[Events]\n2,2450,3000\n[Difficulty]\nOverallDifficulty:5\nSliderMultiplier:1\nSliderTickRate:1\n[TimingPoints]\n0,500,4,1,0,100,1,0\n1100,-50,4,1,0,100,0,1\n2650,250,4,1,0,100,1,0\n[HitObjects]\n120,150,500,1,0\n140,140,1100,2,0,L|340:140,2,200\n130,110,3150,8,0,4550\n140,140,4750,2,0,L|340:140,1,200\n";

fn variable(name: &str, raw: &[u8]) -> Replay {
    let mut r = Replay::parse(raw).unwrap();
    r.mods = vec![json!({"acronym":name})];
    if name == "AS" {
        r.configure_adaptive(
            (0..30).map(|i| (1000. + i as f32 * 120., 120., (i % 4 != 0).then_some(-8.))),
        );
    } else {
        r.configure_ramp(500., 5250.);
    }
    r
}

#[test]
fn slider_spans_and_spinners_use_elapsed_time_and_preserve_geometry() -> Result<()> {
    let raw = crate::replay::test_osr(&"2".repeat(32));
    let cancel = AtomicBool::new(false);
    for name in ["WU", "WD", "AS"] {
        let r = variable(name, &raw);
        let original = Beatmap::from_bytes(SOURCE)?;
        let mut sample = original.clone();
        project(&mut sample, &r, &cancel)?;
        let mut buffers = CurveBuffers::default();
        let mut ends = Vec::new();
        for (idx, (before, after)) in original
            .hit_objects
            .iter()
            .zip(&sample.hit_objects)
            .enumerate()
        {
            assert_eq!(before.pos, after.pos);
            assert_eq!(after.start_time, r.real_time(before.start_time));
            let duration = match &after.kind {
                HitObjectKind::Slider(s) => {
                    assert_eq!(before.kind, after.kind);
                    crate::beatmap::slider_timing(
                        &sample,
                        sample.mode,
                        after.start_time,
                        s,
                        &mut buffers,
                    )
                    .duration
                }
                HitObjectKind::Spinner(s) => s.duration,
                _ => continue,
            };
            let end = r.map_time(after.start_time + duration);
            let expected = [0., 2100., 4550., 5250.][idx];
            assert!(
                (end - expected).abs() < 1e-5,
                "{name} object {idx}, {end} != {expected}"
            );
            ends.push(end);
        }
        assert_eq!(ends.len(), 3);
        assert_eq!(sample.breaks[0].start_time, r.real_time(2450.));
        assert_eq!(sample.breaks[0].end_time, r.real_time(3000.));
        assert!(project(&mut original.clone(), &r, &AtomicBool::new(true)).is_err());
    }
    Ok(())
}

#[test]
fn impossible_timing_does_not_clamp_or_modify_the_playback_map() -> Result<()> {
    let raw = crate::replay::test_osr(&"2".repeat(32));
    let r = variable("WU", &raw);
    let mut map = Beatmap::from_bytes(SOURCE)?;
    for t in &mut map.timing_points {
        t.beat_len = 6.;
    }
    let unchanged = map.clone();
    assert!(project(&mut map, &r, &AtomicBool::new(false)).is_err());
    assert_eq!(map, unchanged);
    Ok(())
}

#[test]
fn warped_peaks_seek_to_map_time_and_do_not_include_failure_animation() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let path = temp.path().join("sample.osz");
    let cancel = AtomicBool::new(false);
    let raw = fixture(&path);
    let recording = Recording::load(&raw, Default::default(), Some(&path), &cancel)?;
    let source = &recording.media.archive;
    let j = &recording.track().judgements;
    for name in ["WU", "WD", "AS"] {
        let mut r = variable(name, &raw);
        r.test_failure(3810.);
        let p = Pressure::build(source, &r, j, &cancel)?;
        assert_eq!(p.end, 3810.);
        assert_eq!(p.edges.len(), p.sections.len() + 1);
        assert!(p.edges.len() >= 5);
        for pair in p.edges.windows(2) {
            assert!((r.real_time(pair[1]) - r.real_time(pair[0]) - 400.).abs() < 1e-6);
        }
        for m in [Metric::AimPressure, Metric::SpeedPressure] {
            let peak = p.peak(m).unwrap();
            assert!((1180. ..=3810.).contains(&peak));
            assert_eq!(p.at(m, peak), Some(100.));
            assert_eq!(p.range_peak(m, 0., 5000.), Some(100.));
            assert!(p.at(m, 3811.).is_none());
            for i in (1180..=3810).rev() {
                let t = i as f32;
                let index = ((r.real_time(t.into()) - p.first_end) / 400.).ceil() as usize;
                assert_eq!(
                    p.at(m, t),
                    p.sections.get(index).map(|v| v[m.axis().unwrap()])
                );
            }
        }
    }
    Ok(())
}

#[test]
#[ignore = "1.6 万物件动态分段难度，多次定位、构建及释放"]
fn local_warp_pressure() -> Result<()> {
    use std::fmt::Write;
    let mut notes = String::from(
        "osu file format v14\n[Difficulty]\nCircleSize:5\nOverallDifficulty:5\nSliderMultiplier:1\n[TimingPoints]\n0,250,4,1,0,100,1,0\n[HitObjects]\n",
    );
    for i in 0..16_000 {
        let at = 500 + i * 150;
        if i % 5 == 0 {
            writeln!(notes, "140,140,{at},2,0,L|180:140,1,40")?;
        } else {
            writeln!(notes, "{},160,{at},1,0", 90 + i % 4 * 96)?;
        }
    }
    let map = Beatmap::from_bytes(notes.as_bytes())?;
    let raw = crate::replay::test_osr(&"2".repeat(32));
    for name in ["WU", "WD", "AS"] {
        let mut r = variable(name, &raw);
        r.last_ms = 2_400_500.;
        r.configure_ramp(500., r.last_ms);
        if name == "AS" {
            r.configure_adaptive(
                (0..16000).map(|i| (500. + i as f32 * 150., 150., (i % 4 != 0).then_some(-8.))),
            );
        }
        let started = std::time::Instant::now();
        let mut bytes = 0;
        for _ in 0..4 {
            let p = Pressure::calculate(map.clone(), &r, &AtomicBool::new(false))?;
            bytes = p.edges.capacity() * 8 + p.sections.capacity() * 8;
            assert!(p.sections.len() <= 9001);
            let m = Metric::SpeedPressure;
            assert_eq!(p.at(m, p.peak(m).unwrap()), Some(100.));
            for i in (0..10_000).rev() {
                std::hint::black_box(p.at(m, i as f32 * 240.));
            }
        }
        println!(
            "{name}: 4x builds + 40k seeks, {} KiB, {:?}",
            bytes.div_ceil(1024),
            started.elapsed()
        );
    }
    Ok(())
}
