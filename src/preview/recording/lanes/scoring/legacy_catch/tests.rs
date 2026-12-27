use super::*;
use serde_json::json;

fn setup() -> (Beatmap, Replay) {
    let map=Beatmap::from_bytes(b"osu file format v14\n[General]\nMode:2\n[Difficulty]\nCircleSize:5\nOverallDifficulty:5\nHPDrainRate:5\n[HitObjects]\n100,192,500,1,0\n").unwrap();
    let mut bytes = crate::replay::test_frames_osr(&"0".repeat(32), "0|100|0|0,500000|100|0|0,");
    bytes[0] = 2;
    let mut r = Replay::for_mode(&bytes, 2, &AtomicBool::new(false)).unwrap();
    r.is_lazer = false;
    r.version = 20220829;
    r.recorded = Default::default();
    r.has_statistics = false;
    (map, r)
}
fn pattern(n: usize) -> Vec<Event> {
    let cycle = [
        Kind::Fruit,
        Kind::Droplet,
        Kind::Tiny,
        Kind::TinyMiss,
        Kind::DropletMiss,
    ];
    (0..n)
        .map(|i| Event {
            at: i as f32,
            target: i as f32,
            kind: cycle[i % cycle.len()],
        })
        .collect()
}

#[test]
fn catcher_uses_its_own_mod_multipliers_and_only_fruits_gain_streak_credit() -> Result<()> {
    let (map, mut r) = setup();
    let flag = AtomicBool::new(false);
    let mut events = pattern(5);
    events[4].kind = Kind::Fruit;
    for (name, mult) in [
        ("HR", 1.12),
        ("HD", 1.06),
        ("DT", 1.06),
        ("NM", 1.),
        ("NF", 0.5),
        ("HT", 0.3),
    ] {
        r.mods = vec![json!({"acronym":name})];
        assert_eq!(multiplier(&r), Some(mult));
        let score = calculate(&map, &r, &events, &flag)?.unwrap();
        assert_eq!(score.at(2.), (2, 410));
        assert_eq!(score.at(3.), (2, 410));
        assert_eq!(score.at(4.), (3, 710 + (48. * mult) as u32));
    }
    r.mods = vec![json!({"acronym":"SV2"})];
    assert!(calculate(&map, &r, &events, &flag)?.is_none());
    r.mods.clear();
    events[3].kind = Kind::Banana;
    assert!(calculate(&map, &r, &events, &flag)?.is_none());
    Ok(())
}

#[test]
fn legacy_score_overflow_and_cancellation_never_produce_wrapped_points() -> Result<()> {
    let (map, r) = setup();
    let events = vec![
        Event {
            at: 10.,
            target: 10.,
            kind: Kind::Fruit
        };
        15_000
    ];
    assert!(calculate(&map, &r, &events, &AtomicBool::new(false))?.is_none());
    assert!(calculate(&map, &r, &events, &AtomicBool::new(true)).is_err());
    Ok(())
}

#[test]
#[ignore = "合成 20 万次接取判定，反复载入、回拖与释放"]
fn local_legacy_catch_memory() -> Result<()> {
    use std::{sync::Arc, time::Instant};
    let (map, r) = setup();
    let events = pattern(200_000);
    let now = Instant::now();
    for _ in 0..4 {
        let data = Arc::new(calculate(&map, &r, &events, &AtomicBool::new(false))?.unwrap());
        let weak = Arc::downgrade(&data);
        assert_eq!(data.max_combo, 2);
        assert_eq!(data.at(r.last_ms), (0, 16_400_000));
        for i in (0..10_000).rev() {
            assert_eq!(data.at((i * 20 + 3) as f32), (2, 410 * (i * 4 + 1)));
        }
        drop(data);
        assert!(weak.upgrade().is_none());
    }
    println!(
        "4 × 200,000 catch results + 10,000 reverse seeks {:?}",
        now.elapsed()
    );
    Ok(())
}
