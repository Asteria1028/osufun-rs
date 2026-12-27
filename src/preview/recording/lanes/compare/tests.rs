//! 合成的原生谱、转谱与输入帧。资源表只放一个 .osu，不需要音视频或已安装的客户端。
use super::*;
use crate::replay::test_modded_frames;
use md5::{Digest, Md5};
use serde_json::{Value, json};
use std::{collections::HashMap, fs};

struct Scene {
    dir: tempfile::TempDir,
    hash: String,
    raw: Vec<u8>,
    source: Resources,
}

impl Scene {
    fn new(mode: u8, notes: &str) -> Result<Self> {
        let raw = format!(
            "osu file format v14\n[General]\nMode:{mode}\nAudioFilename:absent.mp3\n\
             [Difficulty]\nCircleSize:4\nOverallDifficulty:5\nSliderMultiplier:1\nSliderTickRate:1\n\
             [TimingPoints]\n0,200,4,1,0,100,1,0\n[HitObjects]\n{notes}\n"
        ).into_bytes();
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("map.osu");
        fs::write(&path, &raw)?;
        let hash = format!("{:x}", Md5::digest(&raw));
        let source = Resources::Library(Arc::new(HashMap::from([(format!("{hash}.osu"), path)])));
        Ok(Self {
            dir,
            hash,
            raw,
            source,
        })
    }

    fn bytes(&self, mode: u8, frames: &str, mods: Value, stats: Value) -> Vec<u8> {
        let details = json!({"mods":mods,"statistics":stats});
        let mut bytes = test_modded_frames(&self.hash, frames, &details.to_string());
        bytes[0] = mode;
        bytes
    }

    fn primary(&self, bytes: &[u8], failure: Option<f32>) -> Result<(Replay, Inputs)> {
        let flag = AtomicBool::new(false);
        let mut replay = read_replay(bytes, &flag)?;
        if let Some(ms) = failure {
            replay.test_failure(ms);
        }
        let mut map = Beatmap::from_bytes(&self.raw)?;
        drop(timeline(&mut map, &mut replay, &flag)?);
        let input = Inputs::playable(&map, &self.raw, &mut replay, None, &flag)?;
        Ok((replay, input))
    }

    fn load(&self, main: &Replay, input: &Inputs, bytes: &[u8]) -> Result<Pair> {
        Pair::load(
            &self.source,
            main,
            input,
            bytes,
            None,
            &AtomicBool::new(false),
        )
    }
}

fn diff(ms: f32, lane: u8, primary_missed: bool) -> Difference {
    Difference {
        ms,
        lane,
        other_lane: lane,
        primary_missed,
    }
}

#[test]
fn lazer_accuracy_uses_mode_weights_and_distinguishes_no_hits_from_all_misses() {
    use super::super::scoring::native_accuracy;
    for mode in 1..=3 {
        assert_eq!(native_accuracy(mode, [0; 6]), None);
        assert_eq!(native_accuracy(mode, [0, 0, 0, 0, 0, 2]), Some(0.));
    }
    assert_eq!(native_accuracy(1, [0, 2, 0, 1, 0, 1]), Some(5. / 8.));
    assert_eq!(native_accuracy(2, [0, 2, 1, 1, 2, 2]), Some(5. / 8.));
    assert_eq!(native_accuracy(3, [1; 6]), Some(955. / 1830.));
    assert_eq!(native_accuracy(3, [0, 1, 0, 0, 0, 0]), Some(300. / 305.));
    assert_eq!(native_accuracy(3, [u32::MAX; 6]), Some(955. / 1830.));
    assert_eq!(native_accuracy(0, [1; 6]), None);
}

#[test]
fn mania_chords_seek_by_column_and_count_adjacent_intervals_once() -> Result<()> {
    let chart = Scene::new(
        3,
        "64,192,500,1,0\n192,192,500,1,0\n320,192,1000,1,0\n448,192,1500,1,0",
    )?;
    let a = chart.bytes(
        3,
        "0|0|0|0,500|1|0|0,20|0|0|0,480|4|0|0,20|0|0|0,480|8|0|0,500|0|0|0,",
        json!([]),
        json!({"perfect":3,"miss":1}),
    );
    let b = chart.bytes(
        3,
        "250|0|0|0,250|2|0|0,20|0|0|0,980|8|0|0,",
        json!([{"acronym":"WU"}]),
        json!({"perfect":2,"miss":2}),
    );
    let (main, inputs) = chart.primary(&a, None)?;
    let pair = chart.load(&main, &inputs, &b)?;
    assert!(pair.comparable && !pair.inputs.partial);
    assert_eq!((pair.start, pair.end), (250., 1500.));
    assert_eq!(pair.mods_label, "WU");
    assert_eq!(pair.data.rate_at(1300.), 1.5);
    assert_eq!(
        pair.differences,
        [
            diff(500., 0, false),
            diff(500., 1, true),
            diff(1000., 2, false)
        ]
    );
    assert_eq!(&*pair.markers, &[0.25, 0.5]);
    assert_eq!(pair.adjacent(490., None, true), Some(0));
    assert_eq!(pair.adjacent(500., Some(0), true), Some(1));
    assert_eq!(pair.adjacent(500., Some(1), false), Some(0));
    assert_eq!(pair.adjacent(500., None, true), Some(2));
    assert_eq!(pair.adjacent(1000., Some(2), true), None);
    assert_eq!(pair.nearest(490., 10.), Some(0));
    assert_eq!(pair.nearest(490., 9.), None);
    let chord = Stats {
        presses: 1,
        counts: Some([1, 0, 0, 0, 0, 1]),
        ..Stats::default()
    };
    assert_eq!(pair.range(&inputs, 500., 1000.), Some([chord; 2]));
    assert_eq!(pair.accuracies(&inputs, [chord; 2]), [Some(0.5); 2]);
    assert_eq!(pair.progress(&inputs, 500.), Some([chord; 2]));
    let second = pair.range(&inputs, 1000., 1500.).unwrap();
    assert_eq!(pair.accuracies(&inputs, second), [Some(1.), Some(0.)]);
    assert_eq!(
        second[0],
        Stats {
            presses: 1,
            counts: Some([1, 0, 0, 0, 0, 0]),
            ..Stats::default()
        }
    );
    assert_eq!(
        second[1],
        Stats {
            presses: 0,
            counts: Some([0, 0, 0, 0, 0, 1]),
            ..Stats::default()
        }
    );
    let last = pair.progress(&inputs, 1500.).unwrap();
    assert_eq!(
        last[0],
        Stats {
            presses: 3,
            counts: Some([3, 0, 0, 0, 0, 1]),
            ..Stats::default()
        }
    );
    assert_eq!(
        last[1],
        Stats {
            presses: 2,
            counts: Some([2, 0, 0, 0, 0, 2]),
            ..Stats::default()
        }
    );
    assert_eq!(pair.progress(&inputs, 2000.), Some(last));
    assert_eq!(pair.range(&inputs, 1500., 1600.).unwrap()[1].presses, 1);
    assert_eq!(pair.range(&inputs, 0., 250.), None);
    assert_eq!(pair.range(&inputs, 1501., 1700.), None);
    assert_eq!(pair.range(&inputs, 750., 750.), None);
    assert_eq!(pair.range(&inputs, f32::NAN, 900.), None);
    assert_eq!(pair.progress(&inputs, 249.), None);
    let weak = Arc::downgrade(&pair.inputs);
    drop(pair);
    assert!(weak.upgrade().is_none());
    Ok(())
}

#[test]
fn failure_inside_a_chord_never_converts_a_pending_note_into_a_hit_or_miss() -> Result<()> {
    let chart = Scene::new(
        3,
        "64,192,500,1,0\n64,192,1000,1,0\n192,192,1000,1,0\n320,192,1500,1,0",
    )?;
    let a = chart.bytes(
        3,
        "0|0|0|0,500|1|0|0,20|0|0|0,480|1|0|0,20|0|0|0,480|4|0|0,500|0|0|0,",
        json!([]),
        json!({"perfect":2}),
    );
    let b = chart.bytes(
        3,
        "0|0|0|0,500|1|0|0,20|0|0|0,480|2|0|0,20|0|0|0,480|4|0|0,500|0|0|0,",
        json!([]),
        json!({"perfect":3,"miss":1}),
    );
    let (main, inputs) = chart.primary(&a, Some(1000.))?;
    let pair = chart.load(&main, &inputs, &b)?;
    assert!(inputs.partial && pair.comparable);
    assert_eq!(pair.end, 1000.);
    assert_eq!(pair.inputs.missed, [(1000., 0)]);
    assert!(pair.differences.is_empty() && pair.markers.is_empty());
    assert_eq!(pair.adjacent(0., None, true), None);
    let [primary, secondary] = pair.progress(&inputs, 2000.).unwrap();
    assert_eq!(
        primary,
        Stats {
            presses: 2,
            counts: Some([2, 0, 0, 0, 0, 0]),
            ..Stats::default()
        }
    );
    assert_eq!(
        secondary,
        Stats {
            presses: 2,
            counts: Some([2, 0, 0, 0, 0, 1]),
            ..Stats::default()
        }
    );
    Ok(())
}

#[test]
fn mania_mirror_matches_original_notes_but_unverified_columns_do_not() -> Result<()> {
    let chart = Scene::new(3, "64,192,500,1,0\n192,192,1000,1,0")?;
    let stats = json!({"perfect":1,"miss":1});
    let a = chart.bytes(
        3,
        "0|0|0|0,500|1|0|0,20|0|0|0,980|0|0|0,",
        json!([]),
        stats.clone(),
    );
    let (main, inputs) = chart.primary(&a, None)?;
    let b = chart.bytes(
        3,
        "0|0|0|0,500|8|0|0,20|0|0|0,980|0|0|0,",
        json!([{"acronym":"MR"}]),
        stats.clone(),
    );
    let mirror = chart.load(&main, &inputs, &b)?;
    assert!(mirror.inputs.checked && mirror.comparable);
    assert_eq!(inputs.missed, [(1000., 1)]);
    assert_eq!(mirror.inputs.missed, [(1000., 2)]);
    assert!(mirror.differences.is_empty());
    let b = chart.bytes(
        3,
        "0|0|0|0,500|16|0|0,20|0|0|0,980|0|0|0,",
        json!([{"acronym":"5K"}]),
        stats,
    );
    let more = chart.load(&main, &inputs, &b)?;
    assert_eq!(more.inputs.lanes.len(), 5);
    assert!(!more.comparable && more.differences.is_empty());
    let [a, b] = more.progress(&inputs, 1500.).unwrap();
    assert_eq!(a.counts, Some([1, 0, 0, 0, 0, 1]));
    assert_eq!(
        b,
        Stats {
            presses: 1,
            counts: None,
            ..Stats::default()
        }
    );
    Ok(())
}

#[test]
fn mania_mirror_and_seeded_random_match_each_note_in_a_chord() -> Result<()> {
    let chart = Scene::new(3, "64,192,500,1,0\n192,192,500,1,0\n320,192,500,1,0")?;
    // 原谱 K1 / K2 / K3 同时出现。本局镜像后只按 K4（原 K1），
    // 对照随机后只按 K2（原 K2）。原 K3 两边都漏，不能标成两处差异。
    let stats = json!({"perfect":1,"miss":2});
    let a = chart.bytes(
        3,
        "0|0|0|0,500|8|0|0,20|0|0|0,980|0|0|0,",
        json!([{"acronym":"MR"}]),
        stats.clone(),
    );
    let alternate = |mods| {
        chart.bytes(
            3,
            "0|0|0|0,500|2|0|0,20|0|0|0,980|0|0|0,",
            mods,
            stats.clone(),
        )
    };
    let b = alternate(json!([{"acronym":"RD","settings":{"seed":42}}]));
    let (main, inputs) = chart.primary(&a, None)?;
    let pair = chart.load(&main, &inputs, &b)?;
    assert!(pair.comparable);
    assert_eq!(
        pair.differences,
        [
            Difference {
                other_lane: 2,
                ..diff(500., 3, false)
            },
            Difference {
                other_lane: 1,
                ..diff(500., 2, true)
            },
        ]
    );
    assert_eq!(pair.adjacent(500., Some(0), true), Some(1));
    assert_eq!(pair.adjacent(500., Some(1), false), Some(0));
    let (other, secondary) = chart.primary(&b, None)?;
    let reversed = chart.load(&other, &secondary, &a)?;
    assert_eq!(
        reversed.differences,
        [
            Difference {
                other_lane: 3,
                ..diff(500., 2, true)
            },
            Difference {
                other_lane: 2,
                ..diff(500., 1, false)
            },
        ]
    );
    let missing_seed = alternate(json!([{"acronym":"RD"}]));
    let unverified = chart.load(&main, &inputs, &missing_seed)?;
    assert!(!unverified.comparable && unverified.differences.is_empty());
    assert_eq!(std::mem::size_of::<Difference>(), 8);
    Ok(())
}

#[test]
fn mania_column_maps_round_trip_supported_sizes() {
    let mut replay = Replay::parse(&crate::replay::test_osr(&"a".repeat(32))).unwrap();
    for n in (1..=10).chain([12, 14, 16, 18]) {
        for seed in [-10, 0, 42, 98, i32::MAX] {
            replay.mods = vec![
                json!({"acronym":"RD","settings":{"seed":seed}}),
                json!({"acronym":"MR"}),
            ];
            let columns = Columns::new(mania::layout::order(n, &replay).unwrap());
            for i in 0..n {
                let played = columns.played[i];
                assert!(usize::from(played) < n);
                assert_eq!(columns.original[played as usize] as usize, i);
            }
        }
    }
}

#[test]
fn taiko_uses_colour_once_per_hit_even_when_either_hand_can_press() -> Result<()> {
    let chart = Scene::new(1, "64,192,500,1,0\n64,192,800,1,2\n64,192,1100,1,0")?;
    let stats = json!({"great":2,"miss":1});
    let a = chart.bytes(
        1,
        "0|0|0|0,500|0|0|1,40|0|0|0,260|0|0|1,40|0|0|0,260|0|0|4,400|0|0|0,",
        json!([]),
        stats.clone(),
    );
    let b = chart.bytes(
        1,
        "0|0|0|0,500|0|0|2,40|0|0|0,260|0|0|8,40|0|0|0,260|0|0|4,400|0|0|0,",
        json!([{"acronym":"DT"}]),
        stats,
    );
    let (main, inputs) = chart.primary(&a, None)?;
    let pair = chart.load(&main, &inputs, &b)?;
    assert!(pair.comparable);
    assert_eq!(pair.data.clock_rate, 1.5);
    let first = pair.range(&inputs, 500., 800.).unwrap();
    let last = pair.progress(&inputs, 1100.).unwrap();
    assert_eq!(pair.accuracies(&inputs, first), [Some(1.), Some(0.)]);
    assert_eq!(pair.accuracies(&inputs, last), [Some(2. / 3.); 2]);
    assert_eq!(
        pair.differences,
        [diff(500., 1, false), diff(800., 0, true)]
    );
    assert_eq!(
        pair.progress(&inputs, 1100.),
        Some(
            [Stats {
                presses: 3,
                counts: Some([0, 2, 0, 0, 0, 1]),
                ..Stats::default()
            }; 2]
        )
    );
    Ok(())
}

#[test]
fn drum_pair_counts_awards_once_and_distinguishes_unverified_from_zero() -> Result<()> {
    let chart = Scene::new(1, "64,192,500,1,0\n256,192,1000,2,4,L|356:192,1,100")?;
    let a = chart.bytes(
        1,
        "0|0|0|0,500|0|0|1,10|0|0|0,490|0|0|1,10|0|0|0,40|0|0|4,10|0|0|0,900|0|0|0,",
        json!([]),
        json!({"great":1,"small_bonus":2,"large_bonus":2}),
    );
    let (main, inputs) = chart.primary(&a, None)?;
    assert!(inputs.checked);
    assert_eq!(inputs.drums.through(1900.), Some((2, 2)));
    for (recorded, expected) in [(0, Some([0, 0])), (1, None)] {
        let b = chart.bytes(
            1,
            "0|0|0|0,500|0|0|1,10|0|0|0,1450|0|0|0,",
            json!([]),
            json!({"great":1,"small_bonus":recorded}),
        );
        let pair = chart.load(&main, &inputs, &b)?;
        assert!(pair.differences.is_empty());
        let [a, b] = pair.range(&inputs, 1000., 1050.).unwrap();
        assert_eq!(a.drum_bonus, Some([1, 1]));
        assert_eq!(pair.accuracies(&inputs, [a, b]), [None; 2]);
        assert_eq!(b.drum_bonus, expected);
        assert_eq!(a.counts, Some([0; 6]));
        let [second, _] = pair.range(&inputs, 1050., 1500.).unwrap();
        assert_eq!(second.drum_bonus, Some([1, 1]));
        assert_eq!(
            pair.progress(&inputs, 1050.).unwrap()[0].drum_bonus,
            Some([2, 2])
        );
    }
    Ok(())
}

#[test]
fn catch_does_not_assign_simultaneous_misses_or_compare_converted_objects() -> Result<()> {
    for mode in [2, 0] {
        let chart = Scene::new(
            mode,
            "100,192,500,1,0\n250,192,1000,1,0\n100,192,1500,1,0\n250,192,1500,1,0",
        )?;
        let a = chart.bytes(
            2,
            "0|100|0|0,500|100|0|1,500|100|0|0,500|100|0|1,500|100|0|0,",
            json!([]),
            json!({"great":2,"miss":2}),
        );
        let b = chart.bytes(
            2,
            "0|250|0|0,500|250|0|0,500|250|0|1,500|400|0|0,500|400|0|0,",
            json!([]),
            json!({"great":1,"miss":3}),
        );
        let (main, inputs) = chart.primary(&a, None)?;
        let pair = chart.load(&main, &inputs, &b)?;
        assert!(inputs.checked && pair.inputs.checked && !pair.tiny);
        assert_eq!(pair.comparable, mode == 2);
        if mode == 2 {
            assert_eq!(
                pair.differences,
                [diff(500., 0, false), diff(1000., 0, true)]
            );
        } else {
            assert!(pair.differences.is_empty() && pair.markers.is_empty());
        }
        let [left, right] = pair.progress(&inputs, 2000.).unwrap();
        assert_eq!(
            pair.accuracies(&inputs, [left, right]),
            [Some(0.5), Some(0.25)]
        );
        assert_eq!(
            left,
            Stats {
                presses: 2,
                counts: Some([0, 2, 0, 0, 0, 2]),
                ..Stats::default()
            }
        );
        assert_eq!(
            right,
            Stats {
                presses: 1,
                counts: Some([0, 1, 0, 0, 0, 3]),
                ..Stats::default()
            }
        );
    }
    Ok(())
}

#[test]
fn tiny_droplets_are_visible_only_when_both_sides_verified_them() -> Result<()> {
    let chart = Scene::new(2, "100,192,1000,2,0,L|300:192,1,200")?;
    let stats = json!({"great":1,"miss":1,"large_tick_miss":1,
                       "small_tick_hit":1,"small_tick_miss":1});
    let a = chart.bytes(2, "0|100|0|0,2000|100|0|0,", json!([]), stats.clone());
    let (main, input) = chart.primary(&a, None)?;
    for both in [true, false] {
        let recorded = if both {
            stats.clone()
        } else {
            json!({"great":1,"miss":1,"large_tick_miss":1})
        };
        let b = chart.bytes(
            2,
            "0|100|0|0,500|100|0|1,1500|100|0|0,",
            json!([]),
            recorded,
        );
        let pair = chart.load(&main, &input, &b)?;
        assert_eq!(pair.tiny, both);
        let all = pair.progress(&input, 2000.).unwrap();
        assert_eq!(pair.accuracies(&input, all), [both.then_some(2. / 5.); 2]);
        assert_eq!(
            pair.inputs.accuracy(all[1].counts.unwrap()),
            both.then_some(2. / 5.)
        );
        let tiny = u32::from(both);
        for side in pair.progress(&input, 2000.).unwrap() {
            assert_eq!(side.counts, Some([0, 1, tiny, 0, tiny, 2]));
        }
        assert!(pair.comparable && pair.differences.is_empty());
    }
    Ok(())
}

#[test]
fn validates_replay_identity_version_map_and_cancellation_before_comparing() -> Result<()> {
    let chart = Scene::new(1, "64,192,500,1,0")?;
    let frames = "0|0|0|0,500|0|0|1,500|0|0|0,";
    let a = chart.bytes(1, frames, json!([]), json!({"great":1}));
    let (mut main, mut inputs) = chart.primary(&a, None)?;
    let b = chart.bytes(1, frames, json!([{"acronym":"HD"}]), json!({"great":1}));
    let reexport = chart.bytes(1, frames, json!([]), json!({}));
    assert!(chart.load(&main, &inputs, &a).is_err());
    assert!(chart.load(&main, &inputs, &reexport).is_err());
    let mut invalid = b.clone();
    invalid[0] = 3;
    assert!(chart.load(&main, &inputs, &invalid).is_err());
    // 只改合成容器的版本头，保证副局也校验来源。
    let mut invalid = b.clone();
    invalid[1..5].copy_from_slice(&29_999_999_i32.to_le_bytes());
    assert!(chart.load(&main, &inputs, &invalid).is_err());
    let mut invalid = b.clone();
    invalid[7] = if invalid[7] == b'a' { b'b' } else { b'a' };
    assert!(chart.load(&main, &inputs, &invalid).is_err());
    main.is_lazer = false;
    assert!(chart.load(&main, &inputs, &b).is_err());
    main.is_lazer = true;
    inputs.input_only = true;
    assert!(chart.load(&main, &inputs, &b).is_err());
    inputs.input_only = false;
    assert!(
        Pair::load(
            &chart.source,
            &main,
            &inputs,
            &b,
            None,
            &AtomicBool::new(true)
        )
        .is_err()
    );
    assert!(chart.load(&main, &inputs, &b)?.comparable);
    fs::write(chart.dir.path().join("map.osu"), b"changed")?;
    assert!(chart.load(&main, &inputs, &b).is_err());
    Ok(())
}

#[test]
#[ignore = "合成十二万太鼓音符，核对十万次回拖、区间计数和标记占用"]
fn dense_pair_seeks_keep_all_differences_but_only_bounded_visible_markers() -> Result<()> {
    use std::{fmt::Write, time::Instant};
    let mut objects = String::new();
    let mut frames = String::from("0|0|0|0,100|0|0|1,");
    for i in 1..=MAX_OBJECTS {
        writeln!(objects, "64,192,{},1,0", 100 * i)?;
        if i > 1 {
            frames.push_str("10|0|0|0,90|0|0|1,");
        }
    }
    frames.push_str("100|0|0|0,");
    let chart = Scene::new(1, &objects)?;
    let a = chart.bytes(
        1,
        &format!("0|0|0|0,{}|0|0|0,", 100 * (MAX_OBJECTS + 1)),
        json!([]),
        json!({"miss":MAX_OBJECTS}),
    );
    let b = chart.bytes(1, &frames, json!([]), json!({"great":MAX_OBJECTS}));
    let (main, inputs) = chart.primary(&a, None)?;
    let start = Instant::now();
    let pair = chart.load(&main, &inputs, &b)?;
    let load = start.elapsed();
    assert_eq!(pair.differences.len(), MAX_OBJECTS);
    assert!(pair.markers.len() <= BINS);
    let start = Instant::now();
    for i in 0..100_000u64 {
        let hits = (i * 27_449 % MAX_OBJECTS as u64 + 1) as u32;
        let t = hits as f32 * 100.;
        let [a, b] = pair.progress(&inputs, t).unwrap();
        assert_eq!(pair.accuracies(&inputs, [a, b]), [Some(0.), Some(1.)]);
        assert_eq!(a.counts.unwrap()[5], hits);
        assert_eq!(b.counts.unwrap()[1], hits);
        assert_eq!(b.presses, hits as usize);
        assert_eq!(pair.nearest(t, 0.), Some(hits as usize - 1));
    }
    println!(
        "load {load:?}, 100k seeks {:?}, differences {} bytes, markers {} bytes",
        start.elapsed(),
        pair.differences.capacity() * size_of::<Difference>(),
        std::mem::size_of_val(&*pair.markers)
    );
    Ok(())
}
