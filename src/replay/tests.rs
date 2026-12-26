//! 测试只生成虚构的输入帧，不含真实玩家录像或歌曲。
use super::{Replay, decode::FIRST_LAZER};
use lzma_rust2::{LzmaOptions, LzmaWriter};
use std::{io::Write, sync::atomic::AtomicBool};

const MAP: &str = "0123456789abcdef0123456789abcdef";
const STABLE: i32 = 20210101;
const LAZER: i32 = 30_000_019;

fn encode(text: &str, known: bool) -> Vec<u8> {
    let mut w = LzmaWriter::new_use_header(
        Vec::new(),
        &LzmaOptions::with_preset(0),
        known.then_some(text.len() as u64),
    )
    .unwrap();
    w.write_all(text.as_bytes()).unwrap();
    w.finish().unwrap()
}

fn fixture(hash: &str, version: i32, bits: u32, frames: &str, extra: &str) -> Vec<u8> {
    let mut data = vec![0];
    data.extend(version.to_le_bytes());
    for value in [hash, "Player 测试", MAP] {
        assert!(value.len() < 128);
        data.extend([11, value.len() as u8]);
        data.extend(value.as_bytes());
    }
    data.extend([0; 12]);
    data.extend(990_123u32.to_le_bytes());
    data.extend(321u16.to_le_bytes());
    data.push(1);
    data.extend(bits.to_le_bytes());
    data.extend([0; 9]);
    let packed = encode(frames, version >= FIRST_LAZER);
    data.extend((packed.len() as i32).to_le_bytes());
    data.extend(packed);
    if version >= 20140721 {
        data.extend([0; 8]);
    } else if version >= 20121008 {
        data.extend([0; 4]);
    }
    if version > FIRST_LAZER {
        let packed = encode(extra, true);
        data.extend((packed.len() as i32).to_le_bytes());
        data.extend(packed);
    }
    data
}

pub fn test_osr(beatmap_md5: &str) -> Vec<u8> {
    test_modded_osr(beatmap_md5, r#"{"mods":[],"statistics":{"great":100}}"#)
}

pub fn test_modded_osr(beatmap_md5: &str, extra: &str) -> Vec<u8> {
    fixture(
        beatmap_md5,
        LAZER,
        0,
        concat!(
            "0|0|0|0,500|100|50|1,200|180|120|0,100|180|120|2,200|200|160|0,",
            "200|240|180|1,200|250|190|0,100|256|192|3,200|256|192|0,",
            "3300|400|100|0,-12345|0|0|42,"
        ),
        extra,
    )
}

#[test]
fn cursor_interpolates_but_keys_do_not_and_seeking_is_stateless() {
    let r = Replay::parse(&super::test_osr(&MAP.to_ascii_uppercase())).unwrap();
    assert!(r.is_lazer && r.mods.is_empty());
    assert_eq!(r.version, LAZER);
    assert_eq!(r.beatmap_md5, MAP);
    assert_eq!(r.player, "Player 测试");
    assert_eq!((r.score, r.max_combo), (990_123, 321));
    assert_eq!((r.first_ms, r.last_ms, r.frame_count()), (0., 5000., 10));
    assert_eq!(r.cursor(-2.), (0., 0.));
    assert_eq!(r.cursor(5500.), (400., 100.));
    let mid = r.sample(250.);
    assert_eq!((mid.x, mid.y), (50., 25.));
    assert!(!mid.left && !mid.right);
    let both = r.sample(1500.);
    assert!(both.left && both.right);
    assert_eq!(r.key_counts(1500.), (3, 2));
    assert_eq!(r.key_counts(1499.), (2, 1));
    assert_eq!(r.key_counts(200.), (0, 0));
    assert_eq!((both.press_count, both.kps, both.frame_index), (5, 4, 7));
    assert_eq!(r.presses()[1].interval_ms, Some(300.));
    assert!(r.presses()[0].left && !r.presses()[1].left);
    assert_eq!(r.presses()[4].interval_ms, Some(0.));
    assert_eq!(r.sample(1000.).kps, 2);
    assert_eq!(r.sample(2500.).kps, 0);
    assert_eq!(r.step(0., false), 0.);
    assert_eq!(r.step(5000., true), 5000.);
    assert_eq!(r.step(1499., true), 1500.);
    assert_eq!(r.step(1500., false), 1400.);
}

#[test]
fn custom_speed_overrides_legacy_bits_and_changes_the_real_second() {
    let extra = r#"{"mods":[{"acronym":"DT","settings":{"speed_change":1.25,"adjust_pitch":false}},{"acronym":"HD"}]}"#;
    let r = Replay::parse(&fixture(
        MAP,
        LAZER,
        64,
        "0|0|0|1,500|0|0|0,500|1|1|2,400|0|0|0,",
        extra,
    ))
    .unwrap();
    assert_eq!(r.clock_rate, 1.25);
    assert_eq!(r.mods[1]["acronym"], "HD");
    assert_eq!(r.presses()[1].interval_ms, Some(800.));
    assert_eq!(r.sample(1249.).kps, 2);
    assert_eq!(r.sample(1250.).kps, 1);
}

#[test]
fn stable_skip_markers_negative_deltas_and_duplicate_keys() {
    let raw = "0|256|-500|0,100|256|-500|0,-30|10|10|0,30|30|10|5,0|30|10|4,-5|0|0|0,15|35|10|1,40|55|10|10,-12345|0|0|123,";
    for version in [20120101, 20130101, STABLE] {
        let r = Replay::parse(&fixture(MAP, version, 64 | 512 | 8, raw, "")).unwrap();
        assert!(!r.is_lazer);
        assert_eq!(r.mods.len(), 2);
        assert!(r.mods.iter().any(|m| m["acronym"] == "NC"));
        assert_eq!(r.clock_rate, 1.5);
        assert_eq!((r.first_ms, r.last_ms), (70., 150.));
        assert_eq!(r.step(10., false), 0.);
        assert_eq!(r.step(0., true), 70.);
        assert_eq!(r.step(100., true), 110.);
        assert_eq!(r.step(100., false), 70.);
        assert_eq!(r.presses().len(), 2);
        assert!(r.sample(100.).left);
        assert!(r.sample(150.).right);
        assert!(!r.sample(151.).right);
    }
}

#[test]
fn parse_old_fractional_deltas_individually_and_skip_seed() {
    let r = Replay::parse(&fixture(
        MAP,
        FIRST_LAZER,
        256,
        "0|1|2|0,2.5|3|4|1,3.5|1|2|0,-12345|0|0|0,",
        "",
    ))
    .unwrap();
    assert_eq!(r.clock_rate, 0.75);
    assert_eq!(r.step(0., true), 2.);
    assert_eq!(r.last_ms, 6.);
}

#[test]
fn invalid_payloads_and_cancel_are_reported() {
    let mut data = test_osr(MAP);
    assert!(Replay::parse_with_cancel(&data, &AtomicBool::new(true)).is_err());
    for n in [0, 1, 7, data.len() / 2, data.len() - 1] {
        assert!(Replay::parse(&data[..n]).is_err());
    }
    data[0] = 3;
    assert!(Replay::parse(&data).is_err());
    assert!(Replay::parse(&test_osr("../not-a-checksum")).is_err());
    for raw in [
        "",
        "-12345|0|0|1,",
        "1|NaN|2|1,",
        "0|1|inf|1,",
        "1|0|0|invalid,",
        "2|1",
        "100000000|1|0|0,",
    ] {
        assert!(
            Replay::parse(&fixture(MAP, STABLE, 0, raw, "")).is_err(),
            "{raw}"
        );
    }
    for extra in [
        "bad json",
        r#"{"mods":[{"acronym":"DT","settings":{"speed_change":0}}]}"#,
        r#"{"mods":[{"acronym":"WU","settings":{"final_rate":0}}]}"#,
        r#"{"mods":[{"acronym":"DT"},{"acronym":"HT"}]}"#,
    ] {
        assert!(Replay::parse(&fixture(MAP, LAZER, 0, "0|0|0|0,", extra)).is_err());
    }
}

#[test]
fn rejects_oversized_records_dictionary_and_declared_output() {
    let mut data = fixture(MAP, STABLE, 0, "0|0|0|0,", "");
    let start = data.len() - 8 - encode("0|0|0|0,", false).len();
    data[start + 5..start + 13].copy_from_slice(&(100u64 << 20).to_le_bytes());
    assert!(Replay::parse(&data).is_err());
    data[start + 5..start + 13].fill(255);
    data[start + 1..start + 5].copy_from_slice(&(128u32 << 20).to_le_bytes());
    assert!(Replay::parse(&data).is_err());
    let too_long = format!("0|0|{}|0,", "0".repeat(300));
    assert!(Replay::parse(&fixture(MAP, STABLE, 0, &too_long, "")).is_err());
}

#[test]
fn ramp_and_adaptive_rates_survive_reverse_seeking() {
    let recording = |json: &str| {
        Replay::parse(&fixture(
            MAP,
            LAZER,
            0,
            "0|0|0|1,300|0|0|0,1200|1|1|2,500|0|0|0,1000|0|0|1,1500|0|0|0,",
            json,
        ))
        .unwrap()
    };
    for (json, initial, final_rate) in [
        (r#"{"mods":[{"acronym":"WU"}]}"#, 1., 1.5),
        (r#"{"mods":[{"acronym":"WD"}]}"#, 1., 0.75),
        (
            r#"{"mods":[{"acronym":"WU","settings":{"initial_rate":0.7,"final_rate":1.9}}]}"#,
            0.7,
            1.9,
        ),
    ] {
        let mut r = recording(json);
        r.configure_ramp(500., 4500.);
        assert_eq!(r.rate_at(200.), initial);
        assert_eq!(r.rate_at(3500.), final_rate);
        assert!((r.rate_at(2000.) - (initial + final_rate) * 0.5).abs() < 0.006);
        for ms in [4500., 1600., 40., 3100., 2000.] {
            assert!((r.map_ms(r.real_ms(ms)) - ms).abs() < 0.001);
            assert!((r.advance(r.advance(ms, 512.), -512.) - ms).abs() < 0.001);
        }
        let interval = r.real_ms(3000.) - r.real_ms(1500.);
        assert!((r.presses()[2].interval_ms.unwrap() - interval).abs() < 0.001);
        assert_eq!(
            r.sample(r.advance(1500., 999.)).kps,
            if interval > 999. { 1 } else { 2 }
        );
    }
    let mut r = recording(r#"{"mods":[{"acronym":"AS"}]}"#);
    r.configure_adaptive((1..=10).map(|i| (i as f32 * 250., 250., Some(-20.))));
    assert_eq!(r.rate_at(200.), 1.);
    assert!(r.rate_at(3100.) > 1.05);
    assert!((r.map_ms(r.real_ms(2600.)) - 2600.).abs() < 0.001);
    r.configure_adaptive((1..=10).map(|i| (i as f32 * 250., 250., None)));
    assert!(r.rate_at(3100.) < 0.99);
}
