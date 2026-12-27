use super::*;
use crate::preview::recording::judgement::segment::Segment;

fn chart(objects: &str) -> Chart {
    let cancel = AtomicBool::new(false);
    let mut map =
        crate::beatmap::decode::<Beatmap>(test_chart(objects).as_bytes(), &cancel).unwrap();
    Chart::new(&mut map, None, &cancel).unwrap()
}

#[test]
fn segment_pairs_early_and_late_hits_across_edges_by_object() {
    let objects = "100,50,500,1,0\n180,120,800,1,0\n240,180,1100,1,0\n10,10,1500,1,0";
    let chart = chart(objects);
    let a = recorded(
        "0|0|0|0,470|100|50|1,20|100|50|0,330|180|120|2,20|180|120|0,320|240|180|1,30|240|180|0,1300|1|1|0,",
    );
    let mut b = recorded("0|0|0|0,530|100|50|1,20|100|50|0,220|180|120|2,20|180|120|0,1610|1|1|0,");
    b.clock_rate = 1.5;
    let first = run(&a, objects);
    let second = run(&b, objects);
    let compare = |range| Segment::build(&chart, (&a, &first), (&b, &second), range);
    let r = compare((500., 1100.));
    assert_eq!((r.shared, r.total, r.timed), (2, 2, 2));
    assert_eq!(r.left.grades, [2, 0, 0, 0]);
    assert_eq!(r.right.grades, r.left.grades);
    assert_eq!(r.left.mean_ms, Some(-5.));
    assert_eq!(r.right.mean_ms, Some(0.));
    assert_eq!(r.left.ur, Some(250.));
    assert_eq!(r.right.ur, Some(200.));
    let r = compare((800., 1400.));
    assert_eq!((r.shared, r.total, r.timed), (2, 2, 1));
    assert_eq!(r.left.grades, [1, 1, 0, 0]);
    assert_eq!(r.right.grades, [1, 0, 0, 1]);
    assert_eq!(r.left.mean_ms, Some(20.));
    assert_eq!(r.right.mean_ms, Some(-20.));
    assert_eq!(r.left.ur, None);
    assert_eq!(r.right.ur, None);
    assert_eq!(compare((600., 800.)).total, 0);
    assert_eq!(compare((500., 600.)).timed, 1);
}

#[test]
fn segment_counts_complete_sliders_and_reuses_lazer_node_weights() {
    let objects = "100,50,500,2,0,L|220:50,2,120";
    let chart = chart(objects);
    let a = fixture();
    let mut b = fixture();
    b.mods = vec![serde_json::json!({"acronym":"CL"})];
    let first = run(&a, objects);
    let second = run(&b, objects);
    let compare = |range| Segment::build(&chart, (&a, &first), (&b, &second), range);
    let r = compare((500., 740.));
    assert!(r.has_sliders && r.different_rules);
    assert_eq!((r.shared, r.total, r.timed), (1, 1, 1));
    assert_eq!(r.left.lost_tails, 1);
    assert_eq!(r.right.lost_tails, 1);
    assert_eq!(r.left.grades, [1, 0, 0, 0]);
    assert_eq!(r.right.grades, [0, 1, 0, 0]);
    assert_eq!(r.left.accuracy, first.at(5000.).accuracy);
    assert_eq!(r.right.accuracy, second.at(5000.).accuracy);
    assert_eq!(compare((501., 900.)).shared, 0);
    assert_eq!(compare((400., 739.)).shared, 0);
}

#[test]
fn different_trailing_frames_do_not_mark_a_finished_section_as_failed() {
    let notes = "100,50,500,1,0\n180,120,800,1,0";
    let chart = chart(notes);
    let a = fixture();
    let b = recorded("0|0|0|0,500|100|50|1,20|100|50|0,280|180|120|2,400|180|120|0,");
    let (left, right) = (run(&a, notes), run(&b, notes));
    assert!(a.last_ms > b.last_ms);
    let data = Segment::build(&chart, (&a, &left), (&b, &right), (0., a.last_ms));
    assert_eq!((data.shared, data.total), (2, 2));
    assert!(!data.cut_short);
}

#[test]
fn segment_failure_keeps_common_notes_and_excludes_the_animation() {
    let objects = "100,50,451,1,0\n180,120,850,1,0\n240,180,1100,1,0\n15,20,1400,1,0";
    let chart = chart(objects);
    let a = fixture();
    let mut b = fixture();
    b.test_failure(805.);
    let first = run(&a, objects);
    let second = run(&b, objects);
    let compare = |range| Segment::build(&chart, (&a, &first), (&b, &second), range);
    let r = compare((0., 2000.));
    assert!(r.cut_short);
    assert_eq!((r.shared, r.total, r.timed), (1, 4, 1));
    assert_eq!(r.left, r.right);
    assert_eq!(r.right.grades, [1, 0, 0, 0]);
    assert_eq!(compare((900., 1700.)).shared, 0);
    let key = crate::preview::recording::clips::ChartKey::paired(b"played", &b).unwrap();
    let late = crate::preview::recording::clips::Clip::new(key, 900., 1700.).unwrap();
    assert!(late.within(scoring_end(&b)).is_none());
    assert!(late.within(b.last_ms).is_some());
}

#[test]
fn saved_fractional_edges_preserve_the_same_objects_and_slider_tail() {
    use crate::preview::recording::clips::{ChartKey, Clip, Clips};
    let notes = "100,50,500,1,0\n15,15,1000,1,0\n240,180,1200,2,0,L|340:180,1,100.45";
    let chart = chart(notes);
    let replay = fixture();
    let j = run(&replay, notes);
    let key = ChartKey::paired(notes.as_bytes(), &replay).unwrap();
    let edge = chart.notes[2].end;
    let compare = |range| Segment::build(&chart, (&replay, &j), (&replay, &j), range);
    for (a, b) in [(500.4, 1000.4), (1100., edge), (1100., edge.next_down())] {
        let clip = Clip::new(key, a, b).unwrap();
        let encoded = serde_json::to_vec(&Clips::from(vec![clip])).unwrap();
        let restored: Clips = serde_json::from_slice(&encoded).unwrap();
        let range = restored.for_chart(key)[0].within(replay.last_ms).unwrap();
        assert_eq!(range, (a, b));
        assert_eq!(compare((a, b)), compare(range));
    }
    assert_eq!(compare((500.4, 1000.4)).left.grades, [0, 0, 0, 1]);
    assert_eq!(compare((1100., edge)).shared, 1);
    assert_eq!(compare((1100., edge.next_down())).shared, 0);
}

#[test]
fn segment_uses_original_ramp_clock_for_both_ends_of_an_offset() {
    let objects = "100,50,530,1,0\n180,120,810,1,0";
    let chart = chart(objects);
    let a = fixture();
    let mut b = fixture();
    b.mods = vec![serde_json::json!({"acronym":"WU"})];
    b.configure_ramp(0., 1000.);
    let first = run(&a, objects);
    let second = run(&b, objects);
    let r = Segment::build(&chart, (&a, &first), (&b, &second), (400., 1000.));
    assert_eq!(r.timed, 2);
    assert_eq!(r.left.mean_ms, Some(-20.));
    let l = b.real_time(500.) - b.real_time(530.);
    let k = b.real_time(800.) - b.real_time(810.);
    assert!(((l + k) * 0.5 - f64::from(r.right.mean_ms.unwrap())).abs() < 0.001);
    assert!((5. * (l - k).abs() - f64::from(r.right.ur.unwrap())).abs() < 0.001);
    assert_ne!(r.left.mean_ms, r.right.mean_ms);
}

#[test]
#[ignore = "双局区间分析压力测试，合成十万物件带滑条的谱面，无用户文件"]
fn segment_cache_cost() {
    use std::{fmt::Write, hint::black_box, mem::size_of, time::Instant};
    const COUNT: usize = 100_000;
    let mut objects = String::new();
    for i in 0..COUNT {
        let start = 1000 + 100 * i;
        if i % 10 == 0 {
            writeln!(&mut objects, "100,50,{start},2,0,L|180:50,1,80").unwrap();
        } else {
            writeln!(&mut objects, "100,50,{start},1,0").unwrap();
        }
    }
    let chart = chart(&objects);
    drop(objects);
    let mut replay = fixture();
    replay.last_ms = 10_001_000.;
    let make = || {
        let mut j = Judgements::default();
        for (i, note) in chart.notes.iter().enumerate() {
            let slider = !note.path.is_empty();
            let event = Event {
                ms: note.start + 2.,
                frame: i as u32,
                object: i,
                part: if slider { Part::Head } else { Part::Circle },
                result: Grade::Great,
                sound: false,
                legacy_end_value: false,
                offset_ms: Some(2.),
                pos: note.pos,
                node: 0,
            };
            j.first.push(j.events.len() as u32);
            j.objects.push(Some(j.events.len()));
            j.events.push(event);
            if slider {
                for (part, ms) in [(Part::Tick, note.start + 50.), (Part::Tail, note.end)] {
                    j.events.push(Event {
                        ms,
                        part,
                        result: Grade::Hit,
                        offset_ms: None,
                        ..event
                    });
                }
            }
        }
        j
    };
    let a = make();
    let b = make();
    let measure = |range| Segment::build(black_box(&chart), (&replay, &a), (&replay, &b), range);
    let mut total = std::time::Duration::ZERO;
    for _ in 0..16 {
        let now = Instant::now();
        let r = measure((0., replay.last_ms));
        total += now.elapsed();
        assert_eq!(r.shared, COUNT as u32);
        assert_eq!(r.left.accuracy, 1.);
        assert_eq!(r.left, r.right);
    }
    let now = Instant::now();
    for n in 0..100 {
        let t = 1000. + n as f32 * 1000.;
        let r = measure((t, t + 5000.));
        assert_eq!(r.shared, 50);
    }
    println!(
        "100k notes, 120k events per side, full mean {:?}, 5s mean {:?}, cached summary {} B",
        total / 16,
        now.elapsed() / 100,
        size_of::<Segment>()
    );
}

#[test]
#[ignore = "只读检查本机 lazer 原生标准模式同谱对比和片段准确率，不读取音视频"]
fn local_lazer_segment_accuracy() -> Result<()> {
    use crate::preview::recording::{reconstruct, score::Base};
    use std::collections::BTreeMap;
    let root = crate::lazer::Location::default().resolve()?;
    let cancel = AtomicBool::new(false);
    let records = crate::lazer::scores::regression_candidates::<1000>(&root)?;
    let mut groups = BTreeMap::<_, Vec<_>>::new();
    for play in &records {
        if let Some(local) = play.local.as_ref().filter(|l| !l.legacy && l.has_replay()) {
            groups.entry(&local.hash).or_default().push((local, play));
        }
    }
    let (mut singles, mut pairs, mut partial, mut covered) = (0, 0, 0, 0);
    let mut max_delta = 0_f64;
    for runs in groups.values() {
        let Some(raw) = runs.iter().find_map(|(l, _)| l.bytes().ok()) else {
            continue;
        };
        let mut prior = None;
        for &(local, play) in runs {
            let Ok(osr) = local.replay_bytes(&cancel) else {
                continue;
            };
            let Ok(mut input) = Replay::parse(&osr) else {
                continue;
            };
            if !input.is_lazer {
                continue;
            }
            let mut map = crate::beatmap::decode::<Beatmap>(&raw, &cancel)?;
            let base = Base::new(&map);
            let config = layout(&input.mods, &mut map);
            let mut chart = Chart::new(&mut map, Some(input.last_ms), &cancel)?;
            stack::apply(
                &mut chart,
                &config,
                map.format_version,
                map.stack_leniency,
                &cancel,
            )?;
            let (_, j) = reconstruct(&map, &chart, config.mods, &mut input, base, None, &cancel)?;
            let self_check =
                Segment::build(&chart, (&input, &j), (&input, &j), (0., input.last_ms));
            assert_eq!(self_check.left, self_check.right);
            if self_check.shared as usize == chart.notes.len() && j.aligned && play.passed {
                let diff = (f64::from(self_check.left.accuracy) - play.accuracy).abs();
                max_delta = max_delta.max(diff);
                singles += 1;
                if diff > 0.00001 {
                    println!(
                        "sample {singles}: diff {diff}, CL {}, counts {:?}",
                        j.classic, self_check.left.grades
                    );
                }
            }
            if let Some((other, old)) = &prior {
                let stats = Segment::build(&chart, (&input, &j), (other, old), (0., input.last_ms));
                let reverse =
                    Segment::build(&chart, (other, old), (&input, &j), (0., input.last_ms));
                assert_eq!(stats.left, reverse.right);
                assert_eq!(stats.right, reverse.left);
                assert_eq!(stats.shared, stats.left.grades.iter().sum::<u32>());
                assert_eq!(stats.shared, stats.right.grades.iter().sum::<u32>());
                assert!(stats.timed <= stats.shared && stats.shared <= stats.total);
                assert!(!stats.cut_short || stats.shared < stats.total);
                pairs += 1;
                partial += usize::from(stats.cut_short);
                covered += u64::from(stats.shared);
            }
            prior = Some((input, j));
        }
    }
    println!(
        "verified {singles} complete lazer plays, max acc delta {max_delta:.9}. {pairs} pairs, {partial} cut short, {covered} paired notes."
    );
    assert!(singles > 0 && pairs > 0 && max_delta < 0.00001);
    Ok(())
}
