use super::*;
use crate::preview::recording::{layout, stack};
use anyhow::Context;

mod boundaries;
mod hand_off;
mod hit_policy;
mod legacy;
mod segment;
mod slider_cases;
mod spin_cases;

fn fixture() -> Replay {
    Replay::parse(&crate::replay::test_osr("0123456789abcdef0123456789abcdef")).unwrap()
}

// 不依赖用户文件，构造仅有标准 .osr 头和输入帧的最小 lazer 录像。
pub(super) fn recorded(frames: &str) -> Replay {
    recorded_with_health(frames, "")
}

fn recorded_with_health(frames: &str, health: &str) -> Replay {
    use lzma_rust2::{LzmaOptions, LzmaWriter};
    use std::io::Write;
    let mut encoded = LzmaWriter::new_use_header(
        Vec::new(),
        &LzmaOptions::with_preset(0),
        Some(frames.len() as u64),
    )
    .unwrap();
    encoded.write_all(frames.as_bytes()).unwrap();
    let compressed = encoded.finish().unwrap();
    let mut bytes = vec![0];
    bytes.extend(30_000_000i32.to_le_bytes());
    bytes.extend([11, 32]);
    bytes.extend([b'0'; 32]);
    // 两个空字符串、六项判定、分数、连击、完美、Mods。
    bytes.extend([0; 2 + 12 + 4 + 2 + 1 + 4]);
    // 本测试的血量记录都足够短，长度能用单字节 ULEB128 表示。
    if health.is_empty() {
        bytes.push(0);
    } else {
        assert!(health.len() < 128);
        bytes.extend([11, health.len() as u8]);
        bytes.extend_from_slice(health.as_bytes());
    }
    bytes.extend([0; 8]); // 时间戳
    bytes.extend((compressed.len() as i32).to_le_bytes());
    bytes.extend(compressed);
    bytes.extend([0; 8]);
    Replay::parse(&bytes).unwrap()
}

pub(super) fn run(r: &Replay, objects: &str) -> Judgements {
    build(r, test_chart(objects).as_bytes()).unwrap()
}

fn test_chart(objects: &str) -> String {
    format!(
        "osu file format v14\n[Difficulty]\nCircleSize:4\nOverallDifficulty:5\nSliderMultiplier:1\nSliderTickRate:2\n[TimingPoints]\n0,100,4,2,1,75,1,0\n[HitObjects]\n{objects}\n"
    )
}

fn build(r: &Replay, bytes: &[u8]) -> Result<Judgements> {
    let cancel = AtomicBool::new(false);
    let mut map = crate::beatmap::decode::<Beatmap>(bytes, &cancel)?;
    let layout = layout(&r.mods, &mut map);
    let mut chart = Chart::new(&mut map, Some(r.last_ms), &cancel)?;
    stack::apply(
        &mut chart,
        &layout,
        map.format_version,
        map.stack_leniency,
        &cancel,
    )?;
    Judgements::build(&map, &chart, layout.mods, r, &cancel)
}

#[test]
fn timing_grades_misses_and_seeking_use_prefixes() {
    let mut replay = fixture();
    assert_eq!(replay.recorded.great, 100);
    let circles =
        "100,50,451,1,0\n180,120,850,1,0\n240,180,1100,1,0\n15,20,1400,1,0\n10,20,5100,1,0";
    let j = run(&replay, circles);
    assert!(!j.aligned);
    let s = j.at(5000.);
    assert_eq!((s.great, s.ok, s.meh, s.miss), (1, 1, 1, 1));
    assert_eq!((s.combo, s.max_combo), (0, 3));
    assert!((s.accuracy - 0.375).abs() < 1e-6);
    assert_eq!(j.at(499.).combo, 0);
    assert_eq!(j.at(500.).combo, 1);
    assert_eq!(j.at(800.).combo, 2);
    assert!(j.first_event(4).is_none());
    assert_eq!(j.first_event(1).unwrap().offset_ms, Some(-50.));
    assert!(j.ur(500.).is_none());
    assert!((j.ur(800.).unwrap() - 495.).abs() < 0.01);
    assert_eq!(j.events[j.next_mistake(0., true, None).unwrap()].object, 3);
    assert_eq!(
        j.events[j.next_mistake(2000., false, None).unwrap()].object,
        3
    );
    assert!(j.next_mistake(2000., true, None).is_none());
    replay.recorded.great = 1;
    replay.recorded.ok = 1;
    replay.recorded.meh = 1;
    replay.recorded.miss = 1;
    replay.max_combo = 3;
    assert!(run(&replay, circles).aligned);
    replay.clock_rate = 2.;
    let faster = run(&replay, circles);
    assert!((faster.ur(800.).unwrap() - 247.5).abs() < 0.01);
    assert_eq!(faster.at(800.).combo, 2);
}

#[test]
fn skipping_an_overdue_circle_is_distinct_from_classic_lock() {
    let mut replay = fixture();
    let circles = "20,20,430,1,0\n100,50,500,1,0";
    let j = run(&replay, circles);
    assert_eq!(j.first_event(0).unwrap().ms, 500.);
    assert_eq!(j.first_event(1).unwrap().result, Grade::Great);
    replay.mods = vec![serde_json::json!({"acronym":"CL"})];
    let j = run(&replay, circles);
    assert_eq!(j.at(1000.).miss, 2);
}

#[test]
fn slider_ticks_repeat_tail_and_classic_summary_are_separate() {
    let mut replay = fixture();
    let slider = "100,50,500,2,0,L|220:50,2,120";
    let j = run(&replay, slider);
    let parts = j.events.iter().map(|e| e.part).collect::<Vec<_>>();
    assert_eq!(
        parts,
        [
            Part::Head,
            Part::Tick,
            Part::Tick,
            Part::Repeat(1),
            Part::Tick,
            Part::Tick,
            Part::Tail
        ]
    );
    assert!(j.tracking(0, 550.));
    assert!(!j.tracking(0, 700.));
    assert!(!j.tracking(1, 550.));
    let interval = j.last_tracking(0, 550.).unwrap();
    assert!(interval.0 <= 550. && interval.1 > 550.);
    assert_eq!(j.last_tracking(0, 700.), Some(interval));
    assert!(j.last_tracking(0, interval.0.next_down()).is_none());
    assert!(j.last_tracking(1, 550.).is_none());
    assert_eq!(j.first_event(0).unwrap().result, Grade::Great);
    assert_eq!(j.events.last().unwrap().node, 2);
    assert_eq!(j.events.last().unwrap().result, Grade::Drop);
    assert_eq!(j.at(800.).combo, 6);
    replay.mods = vec![serde_json::json!({"acronym":"CL"})];
    let j = run(&replay, slider);
    assert_eq!(j.first_event(0).unwrap().result, Grade::Hit);
    assert_eq!(j.objects[0], Some(7));
    assert_eq!(j.events.last().unwrap().part, Part::Slider);
    assert_eq!(j.events.last().unwrap().result, Grade::Ok);
    assert!(!j.events.last().unwrap().sound);
}

#[test]
fn duplicate_frame_before_release_counts_even_at_the_same_millisecond() {
    let slider = "100,50,500,2,0,L|200:50,1,100";
    let first = "0|0|0|0,500|100|50|1,17|117|50|1,17|134|50|1,16|150|50|1,";
    let last = "17|181|50|0,17|198|50|0,2|200|50|0,200|200|50|0,";
    let earlier = recorded(&format!("{first}14|164|50|1,0|164|50|0,{last}"));
    let j = run(&earlier, slider);
    assert!(!j.tracking(0, 564.));
    let tail = j.events.last().unwrap();
    assert_eq!(
        (tail.part, tail.result, tail.ms),
        (Part::Tail, Grade::Hit, 564.)
    );
    let released = recorded(&format!("{first}14|164|50|0,{last}"));
    let j = run(&released, slider);
    let tail = j.events.last().unwrap();
    assert_eq!(
        (tail.part, tail.result, tail.ms),
        (Part::Tail, Grade::Drop, 600.)
    );
}

#[test]
fn head_timeout_precedes_nested_updates_but_does_not_clear_held_tracking() {
    let slider = "100,50,500,2,0,L|300:50,1,200";
    // 入场时在起点按住，头部到时与滑条球相距 60px。一直保持跟随，
    // 但没有新的按键上升沿，所以头未打到。后面的节点要到下一帧才可判。
    let first = "0|100|50|1,460|100|50|1,40|160|50|1,50|210|50|1,50|260|50|1,50|310|50|1,";
    let held = recorded(&format!(
        "{first}1|311|50|1,14|325|50|1,17|342|50|1,18|360|50|1,100|360|50|0,"
    ));
    let j = run(&held, slider);
    assert!(!j.tracking(0, 499.));
    assert!(j.tracking(0, 500.));
    assert_eq!(j.events[0].result, Grade::Miss);
    assert_eq!(j.events[0].ms, 650.);
    assert!(
        j.events[1..4]
            .iter()
            .all(|e| e.result == Grade::Hit && e.ms == 651.)
    );
    assert_eq!(j.events[4].result, Grade::Hit);
    let released = recorded(&format!(
        "{first}1|311|50|0,14|325|50|0,17|342|50|0,18|360|50|0,100|360|50|0,"
    ));
    let j = run(&released, slider);
    assert!(j.events[1..].iter().all(|e| e.result == Grade::Drop));
}

#[test]
fn fractional_tail_keeps_double_precision_until_replay_rounding() {
    // 尾部容错窗口始于 654.50001905 ms。先转 f32 会变成 654.5，
    // 按最近偶数取整后误用 654 ms 仍按住的帧。
    let map=b"osu file format v14\n[Difficulty]\nCircleSize:4\nOverallDifficulty:5\nSliderMultiplier:1\nSliderTickRate:2\n[TimingPoints]\n0,100.00001,4,2,1,75,1,0\n[HitObjects]\n100,50,500,2,0,L|291:50,1,190.5\n";
    let replay = recorded(
        "0|0|0|0,500|100|50|1,50|150|50|1,50|200|50|1,50|250|50|1,4|254|50|1,1|255|50|0,17|272|50|0,19|291|50|0,100|300|50|0,",
    );
    let j = build(&replay, map).unwrap();
    let tail = j.events.last().unwrap();
    assert_eq!(
        (tail.part, tail.result, tail.ms),
        (Part::Tail, Grade::Drop, 691.)
    );
}

#[test]
fn late_slider_head_checks_all_elapsed_nodes_together() {
    // 晚打头部时球已折返。第一个 tick 够得着，折返点超出跟随半径，
    // 两个已过时间的节点均应失去。
    let replay = recorded(
        "0|0|0|0,630|100|50|1,4|150|50|1,14|136|50|1,17|119|50|1,19|100|50|0,100|100|50|0,",
    );
    let j = run(&replay, "100,50,500,2,0,L|192:50,2,92");
    assert_eq!(j.events[0].result, Grade::Meh);
    assert_eq!(j.events[1].part, Part::Tick);
    assert_eq!(j.events[2].part, Part::Repeat(1));
    assert!(
        j.events[1..=2]
            .iter()
            .all(|e| e.ms == 630. && e.result == Grade::Drop)
    );
}

#[test]
fn nested_count_matches_slider_events_and_spinner_callbacks_follow_turns() {
    use rosu_map::section::hit_objects::CurveBuffers;
    let bytes=b"osu file format v14\n[Difficulty]\nSliderMultiplier:1\nSliderTickRate:2\n[TimingPoints]\n0,100,4,2,1,75,1,0\n[HitObjects]\n256,192,500,8,0,1500\n100,50,1800,2,0,L|220:50,2,120\n";
    let mut map = Beatmap::from_bytes(bytes).unwrap();
    let mut scratch = CurveBuffers::default();
    assert_eq!(nested_count(&map, 0, &mut scratch).unwrap(), 0);
    assert_eq!(nested_count(&map, 1, &mut scratch).unwrap(), 5);
    assert!(nested_count(&map, 2, &mut scratch).is_err());
    let cancel = AtomicBool::new(false);
    let chart = Chart::new(&mut map, None, &cancel).unwrap();
    let replay = recorded(
        "0|356|192|0,500|356|192|1,100|256|292|1,100|156|192|1,100|256|92|1,100|356|192|1,100|256|292|1,100|156|192|1,100|256|92|1,100|356|192|1,200|356|192|0,",
    );
    let mut turns = vec![];
    spinner_turns(&chart.notes[0], &replay, &cancel, |t| turns.push(t)).unwrap();
    assert_eq!(turns, [900., 1300.]);
}

#[test]
fn spinner_requires_turns_and_has_no_timing_offset() {
    let mut replay = fixture();
    let spinner = "256,192,1800,8,0,3800";
    assert_eq!(run(&replay, spinner).at(4000.).miss, 1);
    replay.mods = vec![serde_json::json!({"acronym":"SO"})];
    let j = run(&replay, spinner);
    assert_eq!(j.at(3799.).great, 0);
    assert_eq!(j.at(3800.).great, 1);
    assert_eq!(j.ur(4000.), None);
}

#[test]
fn early_lazer_without_extended_counts_only_checks_available_statistics() {
    // 30_000_000 的固定头没有滑条字段。缺失和明确记录了零次命中含义不同。
    let mut replay = recorded("0|100|50|0,500|100|50|1,50|150|50|1,50|200|50|1,400|200|50|0,");
    assert!(replay.is_lazer && !replay.has_statistics);
    replay.recorded.great = 1;
    replay.max_combo = 3;
    let slider = "100,50,500,2,0,L|200:50,1,100";
    let primary = run(&replay, slider);
    assert_eq!(primary.sliders_aligned(), None);
    assert!(primary.aligned);

    replay.recorded.great = 2;
    assert!(!run(&replay, slider).aligned);
    replay.recorded.great = 1;
    replay.has_statistics = true;
    let with_details = run(&replay, slider);
    assert_eq!(with_details.sliders_aligned(), Some(false));
    assert!(!with_details.aligned);
    assert_eq!(primary.events, with_details.events);
}

#[test]
fn late_hits_and_releases_do_not_manufacture_tail_combo() {
    let mut r = fixture();
    let slider = "100,50,500,2,0,L|220:50,2,120";
    let j = run(&r, slider);
    let s = j.at(r.last_ms);
    // 头 300，四个 tick 加一个折返各 30，未命中的尾仍使满分增加 150。
    assert!((s.accuracy - 0.75).abs() < 1e-6);
    assert_eq!(s.combo, 6);
    r.recorded.great = 1;
    r.max_combo = 6;
    let mismatch = run(&r, slider);
    assert_eq!(mismatch.sliders_aligned(), Some(false));
    assert_eq!(
        mismatch.slider_differences.unwrap(),
        vec![("大刻度命中", 0, 5)]
    );
    assert!(!run(&r, slider).aligned);
    r.recorded.large_tick_hit = 5;
    assert_eq!(run(&r, slider).sliders_aligned(), Some(true));
    assert!(run(&r, slider).aligned);
    r.is_lazer = false;
    assert_eq!(run(&r, slider).sliders_aligned(), None);
    let s = run(&r, slider).at(r.last_ms);
    assert_eq!(s.combo, 6);
    assert_eq!(s.ok, 1);
    assert!((s.accuracy - 1. / 3.).abs() < 1e-6);
}

#[test]
fn vertical_flip_and_difficulty_adjust_change_circle_judgements() {
    let mut r = fixture();
    let circle = "100,334,455,1,0";
    assert_eq!(run(&r, circle).at(1200.).miss, 1);
    r.mods = vec![serde_json::json!({"acronym":"HR"})];
    let j = run(&r, circle);
    assert_eq!(j.events[0].pos, Point2(100., 50.));
    assert_eq!(j.events[0].result, Grade::Ok);
    r.mods = vec![serde_json::json!({"acronym":"DA", "settings":{"overall_difficulty": 8}})];
    let j = run(&r, "100,50,455,1,0");
    assert_eq!(j.events[0].result, Grade::Ok);
}

#[test]
fn late_appearance_or_early_end_cannot_extend_the_replay() {
    let r = fixture();
    let j = run(&r, "100,50,5100,1,0\n256,192,6000,8,0,7100");
    assert!(j.events.is_empty());
    assert!(j.objects.iter().all(Option::is_none));
    assert_eq!(j.at(10000.).accuracy, 1.);
    assert!(!j.aligned);
}

#[test]
#[ignore = "只读本机保存的标准模式回放和难度文件，不读音频或启动游戏"]
fn local_replay_judgements() -> Result<()> {
    let cancel = AtomicBool::new(false);
    let root = crate::lazer::Location::default().resolve()?;
    let (_, plays) = crate::lazer::scores::recent(&root, "", 0, None)?.context("no scores")?;
    let (mut checked, mut primary, mut combo, mut full) = (0, 0, 0, 0);
    let replays = plays
        .iter()
        .filter(|p| p.local.as_ref().is_some_and(|s| s.has_replay()));
    for play in replays.take(100) {
        let local = play.local.as_ref().unwrap();
        let replay = Replay::parse(&local.replay_bytes(&cancel)?)?;
        let j = build(&replay, &local.bytes()?)?;
        let s = j.at(replay.last_ms);
        let orig = &play.statistics;
        let grades_match =
            (s.great, s.ok, s.meh, s.miss) == (orig.great, orig.ok, orig.meh, orig.miss);
        let combo_match = s.max_combo == play.max_combo;
        checked += 1;
        primary += u32::from(grades_match);
        combo += u32::from(combo_match);
        full += u32::from(j.aligned && grades_match && combo_match);
    }
    ensure!(checked > 0, "no saved replays");
    println!(
        "基础判定 {primary}/{checked}，最高连击 {combo}/{checked}，含滑条明细 {full}/{checked}"
    );
    Ok(())
}

#[test]
fn millisecond_tie_needs_unambiguous_timeout_frame_to_override_click() {
    // OD 5：第一个圆圈最早在 1080 ms 超时。第二个圆圈中心恰好在 1000 ms。
    let circles = "40,60,930,1,0\n150,120,1000,1,0\n310,200,1100,1,0";
    let test = |at: u32, state: u8| {
        recorded(&format!(
            "0|0|0|0,1000|310|200|1,{at}|310|200|1,{}|310|200|{state},5|310|200|0,15|310|200|2,100|310|200|0,",
            80 - at
        ))
    };
    // 两次相同输入仅隔 8 ms，且恰好是第一物件的超时帧。
    let r = test(72, 1);
    let timed = run(&r, circles);
    assert_eq!(timed.first_event(0).unwrap().ms, 1080.);
    assert_eq!(timed.first_event(2).unwrap().result, Grade::Great);
    // 17 ms 普通帧、烟雾动作变化都不能证明当时发生了判定。
    for replay in [test(63, 1), test(72, 17)] {
        let j = run(&replay, circles);
        assert_eq!(j.first_event(2).unwrap().result, Grade::Meh);
        assert_eq!(j.first_event(2).unwrap().ms, 1000.);
    }
    // 不能借用转盘或其它滑条可能触发的录帧作为证据。
    let overlap = run(&r, &format!("256,192,0,8,0,1080\n{circles}"));
    assert_eq!(overlap.first_event(3).unwrap().ms, 1000.);
}

#[test]
fn slider_vertex_and_reverse_are_independent_of_drawing_sample_budget() {
    let mut r = fixture();
    // 折点恰在首个 tick，但不是画布 21 段等距采样中的任何一点。
    let line = "100,50,500,2,0,L|150:50|150:101,2,101";
    let j = run(&r, line);
    let tick = j.events.iter().find(|e| e.part == Part::Tick).unwrap();
    assert_eq!(tick.pos, Point2(150., 50.));
    assert_eq!(
        j.events
            .iter()
            .find(|e| e.part == Part::Repeat(1))
            .unwrap()
            .pos,
        Point2(150., 101.)
    );
    let tail = j.events.iter().find(|e| e.part == Part::Tail).unwrap();
    assert_eq!(tail.pos, Point2(100., 50.));
    r.mods = vec![serde_json::json!({"acronym":"MR","settings":{"reflection":"both"}})];
    let j = run(&r, line);
    assert_eq!(
        j.events
            .iter()
            .find(|e| e.part == Part::Repeat(1))
            .unwrap()
            .pos,
        Point2(362., 283.)
    );
}

#[test]
fn classic_slider_head_intercepts_a_note_below_it_until_completion() {
    let mut r =
        recorded("0|80|70|0,500|80|70|1,20|80|70|0,80|80|70|2,27|80|70|0,230|80|70|1,200|80|70|0,");
    let objects = "80,70,500,2,0,L|280:70,1,200\n80,70,600,1,0\n80,70,857,1,0";
    let normal = run(&r, objects);
    assert_eq!(normal.first_event(1).unwrap().result, Grade::Great);
    r.mods = vec![serde_json::json!({"acronym":"CL"})];
    let classic = run(&r, objects);
    assert_eq!(classic.first_event(1).unwrap().result, Grade::Miss);
    assert_eq!(classic.first_event(2).unwrap().result, Grade::Great);
    r.mods = vec![serde_json::json!({"acronym":"CL","settings":{"classic_note_lock":false}})];
    assert_eq!(
        run(&r, objects).first_event(1).unwrap().result,
        Grade::Great
    );
}

#[test]
fn key_edge_precedes_expiry_in_same_update() {
    let r = recorded("0|100|60|0,649|100|60|0,1|100|60|1,10|100|60|0,340|100|60|0,");
    let j = run(&r, "100,60,500,1,0\n100,60,650,1,0");
    assert_eq!(j.first_event(0).unwrap().result, Grade::Miss);
    // 650 的新按键已经由第一个圆圈消耗，不能再次命中第二个。
    assert_eq!(j.first_event(1).unwrap().result, Grade::Miss);
}

#[test]
fn two_presses_can_disambiguate_the_lock_at_a_rounded_circle_centre() {
    let circles = "40,60,1000,1,0\n120,60,1110,1,0";
    let pair = |first: u32, middle: u32, second: u8| {
        recorded(&format!(
            "0|0|0|0,983|60|60|0,{}|90|60|1,17|95|60|1,17|100|60|1,17|{middle}|60|1,17|110|60|1,17|115|60|1,17|120|60|1,8|120|60|{second},80|120|60|0,",
            first - 983
        ))
    };
    let r = pair(1000, 105, 3);
    let j = run(&r, circles);
    assert_eq!(j.events[0].result, Grade::Miss);
    assert_eq!((j.events[1].ms, j.events[1].result), (1110., Grade::Great));
    // 原始输入已经过线、途中离圈或没有换指，都不能延后首击。
    for replay in [pair(1001, 105, 3), pair(1000, 200, 3), pair(1000, 105, 1)] {
        assert_eq!(
            run(&replay, circles).first_event(1).unwrap().result,
            Grade::Meh
        );
    }
    // 后一键也能分给第三个圆圈时，保留原来的按键顺序。
    let overlap = run(&r, &format!("{circles}\n140,60,1200,1,0"));
    assert_eq!(overlap.first_event(1).unwrap().result, Grade::Meh);
    let mut ramp = r;
    ramp.mods = vec![serde_json::json!({"acronym":"WU"})];
    ramp.configure_ramp(500., 180_500.);
    assert_eq!(
        run(&ramp, circles).first_event(1).unwrap().result,
        Grade::Great
    );
    ramp.configure_ramp(1000., 1350.);
    assert_eq!(
        run(&ramp, circles).first_event(1).unwrap().result,
        Grade::Meh
    );
}

#[test]
fn separate_frames_with_equal_time_keep_result_before_next_click() {
    let r = recorded(
        "0|100|50|1,500|100|50|1,50|150|50|1,50|200|50|1,50|200|50|1,1|200|50|1,0|200|50|3,50|200|50|0,",
    );
    let j = run(&r, "100,50,500,2,0,L|200:50,1,100\n200,50,700,1,0");
    // 漏头后第一个 651 ms 帧补判刻度和尾，第二个 651 ms 帧才按下另一键。
    let parts: Vec<_> = j
        .events
        .iter()
        .filter(|e| e.ms == 651.)
        .map(|e| e.part)
        .collect();
    assert_eq!(parts, [Part::Tick, Part::Tail, Part::Circle]);
    assert_eq!(j.at(650.).combo, 0);
    assert_eq!(j.at(651.).combo, 3);
}

#[test]
fn lock_tie_distinguishes_a_key_handoff_from_a_held_second_button() {
    let circles = "40,60,1000,1,0\n120,60,1110,1,0";
    let pair = |release: u32| {
        recorded(&format!(
            "0|0|0|1,983|60|60|1,17|90|60|3,{release}|95|60|2,{}|100|60|2,17|110|60|2,17|110|60|2,17|115|60|2,17|120|60|2,17|120|60|3,30|120|60|0,",
            25 - release
        ))
    };
    assert_eq!(
        run(&pair(8), circles).first_event(1).unwrap().result,
        Grade::Great
    );
    assert_eq!(
        run(&pair(19), circles).first_event(1).unwrap().result,
        Grade::Meh
    );
}

#[test]
fn early_tail_evidence_needs_a_plausible_reentry_and_a_continuous_key() {
    let slider = "100,50,500,2,0,L|200:50,1,100";
    let trace = |x: u8, key: u8| {
        recorded(&format!(
            "0|100|50|0,500|100|50|1,17|20|50|1,13|80|50|1,4|{x}|50|1,1|{x}|50|1,15|100|50|{key},14|105|50|{key},17|110|50|{key},17|120|50|{key},2|130|50|{key},10|130|50|0,"
        ))
    };
    let r = run(&trace(97, 1), slider);
    assert!(!r.tracking(0, 517.));
    assert!(r.tracking(0, 550.));
    assert_eq!(r.events[2].result, Grade::Hit);
    for uncertain in [trace(94, 1), trace(97, 2)] {
        assert_eq!(run(&uncertain, slider).events[2].result, Grade::Drop);
    }
}

#[test]
fn automatic_miss_keeps_the_timeout_frame_even_with_a_same_ms_press() {
    let r = recorded("0|100|50|0,633|100|50|0,17|200|50|0,0|200|50|1,40|200|50|0,");
    let j = run(&r, "100,50,500,1,0\n200,50,690,1,0");
    let miss = j.first_event(0).unwrap();
    let hit = j.first_event(1).unwrap();
    assert_eq!((miss.ms, hit.ms), (650., 650.));
    assert_eq!((miss.result, hit.result), (Grade::Miss, Grade::Great));
    assert!(miss.frame < hit.frame);
}

#[test]
fn regular_sample_before_a_fractional_tail_cannot_outrun_a_release() {
    let r = recorded(
        "0|0|0|0,500|100|50|1,17|100|50|1,17|100|50|1,16|100|50|1,17|100|50|1,0|100|50|0,17|100|50|0,17|100|50|0,3|100|50|0,",
    );
    let j = run(&r, "100,50,500,2,0,L|210:50,1,103.25");
    // 窗口从 567.25 开始。567 的普通轨迹帧和松键同位置，不能据此提前计尾。
    let tail = j.events.last().unwrap();
    assert_eq!((tail.part, tail.result), (Part::Tail, Grade::Drop));
}
