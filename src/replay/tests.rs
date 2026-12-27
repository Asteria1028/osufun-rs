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
    with_health(hash, version, bits, frames, extra, "")
}

fn with_health(
    hash: &str,
    version: i32,
    bits: u32,
    frames: &str,
    extra: &str,
    health: &str,
) -> Vec<u8> {
    with_result(hash, version, bits, frames, extra, health, (990_123, 321))
}

fn with_result(
    hash: &str,
    version: i32,
    bits: u32,
    frames: &str,
    extra: &str,
    health: &str,
    (score, combo): (u32, u16),
) -> Vec<u8> {
    let mut data = vec![0];
    data.extend(version.to_le_bytes());
    for value in [hash, "Player 测试", MAP] {
        assert!(value.len() < 128);
        data.extend([11, value.len() as u8]);
        data.extend(value.as_bytes());
    }
    data.extend([0; 12]);
    data.extend(score.to_le_bytes());
    data.extend(combo.to_le_bytes());
    data.push(1);
    data.extend(bits.to_le_bytes());
    if health.is_empty() {
        data.push(0);
    } else {
        assert!(health.len() < 128);
        data.extend([11, health.len() as u8]);
        data.extend(health.as_bytes());
    }
    data.extend([0; 8]);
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

#[cfg(feature = "ui-tests")]
pub(crate) fn test_health_osr(hash: &str, nf: bool) -> Vec<u8> {
    let extra = if nf {
        r#"{"mods":[{"acronym":"NF"}]}"#
    } else {
        r#"{"mods":[]}"#
    };
    with_health(
        hash,
        LAZER,
        0,
        "0|0|0|0,500|100|50|1,200|180|120|0,800|256|192|3,200|256|192|0,3300|400|100|0,",
        extra,
        "0|1,1800|0.15,2900|0,",
    )
}

#[test]
fn health_at_uses_only_samples_up_to_the_requested_time() {
    let r = Replay::parse(&with_health(
        MAP,
        LAZER,
        0,
        "0|0|0|0,1000|256|192|1,",
        r#"{"mods":[]}"#,
        "100|0.5,400|1,800|0,",
    ))
    .unwrap();
    assert_eq!(r.health_at(0.), None);
    assert_eq!(r.health_at(100.), Some(0.5));
    assert_eq!(r.health_at(1000.), Some(0.));
    assert_eq!(r.health_at(799.), Some(1.));
    assert_eq!(r.health_at(50.), None);
    let no_samples = Replay::parse(&test_osr(MAP)).unwrap();
    assert_eq!(no_samples.health_at(5000.), None);
}

#[test]
fn client_build_only_corrects_the_known_rebalance_header_conflict() {
    use super::MOD_REBALANCE as NEW;
    for (header, client, expected) in [
        (NEW - 1, "2025.1218.0-lazer-windows", NEW - 1),
        (NEW - 1, "2026.518.0-lazer", NEW - 1),
        (NEW - 1, "2026.619.9-lazer-linux", NEW - 1),
        (NEW - 1, "2026.620.0-lazer", NEW),
        (NEW - 1, "2026.624.0-lazer-windows", NEW),
        (NEW - 1, "2026.1117.0-lazer-linux", NEW),
        (NEW - 1, "2026.821.0-tachyon-windows", NEW),
        (NEW - 1, "2026.618.0-tachyon-windows", NEW),
        (NEW - 1, "2026.610.0-tachyon-windows", NEW - 1),
        (NEW - 1, "2026.911.0-tachyon-windows", NEW),
        (NEW - 1, "2026.821.0-tachyon", NEW),
        (NEW - 1, "2026.518.0-tachyon", NEW - 1),
        (NEW - 1, "2026.821.0-tachyonish", NEW - 1),
        (NEW - 1, "2026.821.0-tachyon--windows", NEW - 1),
        (NEW - 1, "2026.821.0-tachyon-", NEW - 1),
        (NEW - 1, "2026.1332.0-lazer-windows", NEW - 1),
        (NEW - 1, "2026.624.0-unknown", NEW - 1),
        (NEW - 1, "2026.620.-lazer", NEW - 1),
        (NEW - 1, "", NEW - 1),
        (NEW - 2, "2026.624.0-lazer", NEW - 2),
        (NEW + 2, "2026.518.0-lazer", NEW + 2),
    ] {
        let extra = serde_json::json!({"mods":[],"client_version":client});
        let mut raw = fixture(MAP, header, 0, "0|0|0|0,200|0|0|1,", &extra.to_string());
        for mode in 0..4 {
            raw[0] = mode;
            let r = Replay::for_mode(&raw, mode, &AtomicBool::new(false)).unwrap();
            assert_eq!(r.version, header);
            assert_eq!(r.multiplier_version(), expected, "{client}");
        }
    }
}

pub(crate) fn test_frames_osr(hash: &str, frames: &str) -> Vec<u8> {
    test_modded_frames(hash, frames, r#"{"mods":[]}"#)
}

pub(crate) fn test_stable_spinner(hash: &str, frames: &str, v2: bool) -> Vec<u8> {
    let spun_out = 1 << 12;
    let score_v2 = 1 << 29;
    fixture(
        hash,
        STABLE,
        spun_out | if v2 { score_v2 } else { 0 },
        frames,
        "",
    )
}

pub(crate) fn test_modded_frames(hash: &str, frames: &str, extra: &str) -> Vec<u8> {
    fixture(hash, LAZER, 0, frames, extra)
}

impl Replay {
    /// 合成已确认的失败时刻，录像后续的输入帧保持不变。
    pub(crate) fn test_failure(&mut self, at: f32) {
        self.health = vec![(0., 1.), (at, 0.)];
    }

    /// 生成只含按键变更的 mania 录像，仍经由正式解码路径读取。
    pub(crate) fn test_mania_frames(frames: &[(f32, f32)]) -> Self {
        use std::fmt::Write;
        let mut input = String::from("0|0|0|0,");
        let mut prev = 0.;
        for &(ms, mask) in frames {
            write!(&mut input, "{}|{mask}|0|0,", ms - prev).unwrap();
            prev = ms;
        }
        let mut bytes = fixture(MAP, LAZER, 0, &input, r#"{"mods":[]}"#);
        bytes[0] = 3;
        Self::for_mode(&bytes, 3, &AtomicBool::new(false)).unwrap()
    }
}

#[cfg(feature = "ui-tests")]
pub(crate) fn test_mania_rounded_releases(hash: &str) -> Vec<u8> {
    let mut raw = with_result(
        hash,
        LAZER,
        0,
        "0|0|0|0,500|2|0|0,475|0|0|0,225|1|0|0,625|0|0|0,175|0|0|0,",
        r#"{"mods":[],"statistics":{"perfect":3,"great":1}}"#,
        "",
        (995000, 4),
    );
    raw[0] = 3;
    raw
}

#[cfg(feature = "ui-tests")]
pub(crate) fn test_mania_regrab(hash: &str, release: u32) -> Vec<u8> {
    // 与 mania/lazer/tests 中核对过的头尾和重按序列一致，只改变首次断按时刻。
    let mut raw = with_result(
        hash,
        LAZER,
        0,
        &format!(
            "0|0|0|0,1000|1|0|0,{release}|0|0|0,{}|2|0|0,30|0|0|0,40|1|0|0,100|0|0|0,260|2|0|0,10|0|0|0,30|1|0|0,200|0|0|0,500|1|0|0,1|0|0|0,",
            330 - release
        ),
        r#"{"mods":[],"statistics":{"perfect":3,"great":1,"good":1,"meh":1}}"#,
        "",
        (485_200, 5),
    );
    raw[0] = 3;
    raw
}

#[cfg(feature = "ui-tests")]
pub(crate) fn test_input_osr(hash: &str, mode: u8, verified: bool) -> Vec<u8> {
    let frames = match mode {
        1 => {
            "0|0|0|0,500|0|0|2,40|0|0|0,260|0|0|1,40|0|0|0,260|0|0|4,40|0|0|0,260|0|0|8,40|0|0|0,560|0|0|0,"
        }
        2 => "0|120|0|0,500|180|0|1,200|260|0|0,1100|420|0|1,200|360|0|0,",
        _ => {
            "0|0|0|0,500|1|0|0,40|0|0|0,260|2|0|0,40|0|0|0,260|4|0|0,40|0|0|0,260|8|0|0,40|0|0|0,560|0|0|0,"
        }
    };
    let extra = if mode == 3 && verified {
        r#"{"mods":[],"statistics":{"perfect":4}}"#
    } else if mode == 1 && verified {
        r#"{"mods":[],"statistics":{"great":2,"miss":2}}"#
    } else if mode == 2 && verified {
        r#"{"mods":[],"statistics":{"great":1,"miss":3}}"#
    } else {
        r#"{"mods":[],"statistics":{"great":3,"miss":1}}"#
    };
    let mut raw = fixture(hash, LAZER, 0, frames, extra);
    raw[0] = mode;
    raw
}

pub fn test_modded_osr(beatmap_md5: &str, extra: &str) -> Vec<u8> {
    test_modded_frames(
        beatmap_md5,
        concat!(
            "0|0|0|0,500|100|50|1,200|180|120|0,100|180|120|2,200|200|160|0,",
            "200|240|180|1,200|250|190|0,100|256|192|3,200|256|192|0,",
            "3300|400|100|0,-12345|0|0|42,"
        ),
        extra,
    )
}

#[test]
fn stable_hold_marks_only_the_missing_column_and_requires_all_six_totals() {
    use crate::preview::recording::lanes::Inputs;
    let map = rosu_map::Beatmap::from_bytes(
        b"osu file format v14\n[General]\nMode:3\n[Difficulty]\nCircleSize:4\nOverallDifficulty:5\n[HitObjects]\n64,192,500,128,0,1000:0:0:0:0:\n192,192,500,1,0\n320,192,1500,1,0\n"
    ).unwrap();
    let mut bytes = fixture(
        MAP,
        STABLE,
        0,
        "0|0|0|0,500|1|0|0,500|0|0|0,510|4|0|0,50|0|0|0,600|0|0|0,",
        "",
    );
    bytes[0] = 3;
    let cancel = AtomicBool::new(false);
    let mut replay = Replay::for_mode(&bytes, 3, &cancel).unwrap();
    replay.recorded.perfect = 2;
    replay.recorded.miss = 1;
    let input = Inputs::new(&map, &[], &replay, &cancel).unwrap();
    assert!(input.checked);
    assert_eq!(input.mean, Some(5.));
    assert!(!input.missed_at(0, 500.));
    assert!(input.missed_at(1, 500.));
    assert_eq!(input.missed, [(500., 1)]);
    assert_eq!(input.reference.as_ref().unwrap().coverage, Some(100.));
    replay.recorded.perfect -= 1;
    replay.recorded.great += 1;
    let unchecked = Inputs::new(&map, &[], &replay, &cancel).unwrap();
    assert!(!unchecked.checked);
    assert!(unchecked.missed.is_empty() && unchecked.mean.is_none());
    assert_eq!(unchecked.reference.unwrap().coverage, Some(100.));
    replay.last_ms = 950.;
    let truncated = Inputs::new(&map, &[], &replay, &cancel).unwrap();
    assert!(!truncated.checked && truncated.missed.is_empty());
}

#[test]
fn nonstandard_legacy_counts_follow_each_ruleset() {
    use crate::preview::recording::lanes::catch_statistics;
    let mut raw = fixture(MAP, STABLE, 0, "0|128|0|0,1000|128|0|0,", "");
    let pos = 5 + 2 * (2 + MAP.len()) + 2 + "Player 测试".len();
    for (chunk, count) in raw[pos..pos + 12]
        .as_chunks_mut::<2>()
        .0
        .iter_mut()
        .zip([8u16, 5, 3, 2, 1, 4])
    {
        chunk.copy_from_slice(&count.to_le_bytes());
    }
    let cancel = AtomicBool::new(false);
    raw[0] = 1;
    let t = Replay::for_mode(&raw, 1, &cancel).unwrap().recorded;
    assert_eq!(
        [
            t.great,
            t.ok,
            t.meh,
            t.perfect,
            t.good,
            t.miss,
            t.large_bonus
        ],
        [8, 5, 0, 0, 0, 4, 3]
    );
    raw[0] = 2;
    let c = catch_statistics(&Replay::for_mode(&raw, 2, &cancel).unwrap());
    assert_eq!(
        [c.fruits, c.droplets, c.tiny, c.tiny_missed, c.missed],
        [8, 5, 3, 1, 4]
    );
}

#[test]
fn extended_nonstandard_counts_can_be_entirely_ticks_or_bonus() {
    use crate::preview::recording::lanes::catch_statistics;
    let replay = |mode, extra| {
        let mut bytes = fixture(MAP, LAZER, 0, "0|128|0|0,1000|128|0|0,", extra);
        bytes[0] = mode;
        Replay::for_mode(&bytes, mode, &AtomicBool::new(false)).unwrap()
    };
    let catch = replay(
        2,
        r#"{"mods":[],"statistics":{"large_tick_hit":2,"large_tick_miss":1,"small_tick_hit":8,"small_tick_miss":3}}"#,
    );
    let counts = catch_statistics(&catch);
    assert_eq!(
        [
            counts.fruits,
            counts.droplets,
            counts.missed,
            counts.tiny,
            counts.tiny_missed
        ],
        [0, 2, 1, 8, 3]
    );
    let taiko = replay(
        1,
        r#"{"mods":[],"statistics":{"small_bonus":4,"large_bonus":1}}"#,
    );
    assert_eq!(
        (taiko.recorded.small_bonus, taiko.recorded.large_bonus),
        (4, 1)
    );
}

mod lanes;

#[test]
fn smoke_overlay_is_independent_of_the_two_hit_counters() {
    let frames = "0|0|0|0,100|10|10|17,12|11|12|17,1|12|13|1,20|0|0|0,100|0|0|16,10|0|0|0,";
    let r = Replay::parse(&test_frames_osr(MAP, frames)).unwrap();
    assert_eq!(r.smoke_at(&r.sample(243.)), (false, 2));
    assert_eq!(r.smoke_at(&r.sample(112.)), (true, 1));
    assert_eq!(r.smoke_at(&r.sample(113.)), (false, 1));
    assert_eq!(r.smoke_at(&r.sample(99.)), (false, 0));
    assert_eq!(r.key_counts(243.), (1, 0));
    assert_eq!(r.sample(243.).kps, 1);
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
    assert_eq!((both.press_count(), both.kps), (5, 4));
    assert_eq!(both.ms, 1500.);
    assert_eq!(r.frame_number(r.first_ms - 1.), 0);
    assert_eq!(r.frame_number(both.ms), 8);
    assert_eq!(r.frame_number(r.last_ms + 1.), r.frame_count());
    for ms in [1500., 0., 5000., 1499., -10., 1500.] {
        let sample = r.sample(ms);
        assert_eq!(sample.key_counts, r.key_counts(ms));
        assert_eq!(
            sample.press_count(),
            r.presses().partition_point(|p| p.ms <= ms)
        );
    }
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
fn dual_stage_mania_extracts_up_to_twenty_columns_without_relaxing_cursor_limits() {
    let cancel = AtomicBool::new(false);
    let read = |value: &str, mode| {
        let mut raw = fixture(
            MAP,
            LAZER,
            0,
            &format!("0|0|0|0,500|{value}|0|0,50|0|0|0,500|0|0|0,"),
            r#"{"mods":[{"acronym":"9K"},{"acronym":"DS"}]}"#,
        );
        raw[0] = mode;
        crate::preview::recording::Recording::inputs_only(&raw, &cancel)
    };
    for (value, columns) in [("1", 18), ("131073", 18), ("524289", 20)] {
        let rec = read(value, 3).unwrap();
        let input = rec.track().lanes.as_ref().unwrap();
        assert_eq!(input.lanes.len(), columns);
        assert!(input.lanes[0].at(520., 0.).0);
        assert_eq!(input.lanes[columns - 1].at(520., 0.).0, value != "1");
    }
    for invalid in ["1048576", "524288.001", "NaN", "-1"] {
        assert!(read(invalid, 3).is_err());
    }
    for other in 0..=2 {
        assert!(read("131073", other).is_err());
    }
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
fn ramp_sample_evidence_is_confined_to_a_single_rounded_step() {
    let mut ramp = Replay::parse(&test_modded_osr(
        MAP,
        r#"{"mods":[{"acronym":"WU","settings":{"initial_rate":1.0,"final_rate":1.5}}]}"#,
    ))
    .unwrap();
    ramp.configure_ramp(0., 40000.);
    for i in 0..=30000 {
        let rate = (1. + 0.5 * (f64::from(i) / 30000.)) * 100.;
        assert_eq!(
            ramp.rate_at(i as f32),
            (rate.round_ties_even() / 100.) as f32,
            "at {i}"
        );
    }
    assert_eq!(ramp.constant_rate_between(305., 490.), Some(1.01));
    assert_eq!(ramp.constant_rate_between(255., 340.), None);
    assert_eq!(ramp.constant_rate_between(300., 325.), None);
    assert_eq!(ramp.constant_rate_between(30200., 39000.), Some(1.5));
    ramp.mods[0]["acronym"] = serde_json::json!("WD");
    ramp.mods[0]["settings"]["final_rate"] = serde_json::json!(0.75);
    ramp.configure_ramp(0., 40000.);
    for i in 0..=30000 {
        let rate = (1. - 0.25 * (f64::from(i) / 30000.)) * 100.;
        assert_eq!(
            ramp.rate_at(i as f32),
            (rate.round_ties_even() / 100.) as f32,
            "at {i}"
        );
    }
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
