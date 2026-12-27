//! 对照 ppy/osu 的判定断言，用自制静音谱和增量输入帧验证 lazer。
//! [早按测试](https://github.com/ppy/osu/blob/master/osu.Game.Rulesets.Osu.Tests/TestSceneSliderEarlyHitJudgement.cs#L37-L94)、
//! [晚按测试](https://github.com/ppy/osu/blob/master/osu.Game.Rulesets.Osu.Tests/TestSceneSliderLateHitJudgement.cs#L46-L350)、
//! [补判逻辑](https://github.com/ppy/osu/blob/master/osu.Game.Rulesets.Osu/Objects/Drawables/SliderInputManager.cs#L71-L126)。
//! 普通模式的滑条本体不另计分。逐项核对头、刻度、折返和尾，漏尾在此记为 Drop。

use super::{
    Grade::{self, Drop, Hit, Meh, Miss, Ok as Good},
    Judgements,
    Part::{self, Head, Repeat, Tail, Tick},
    Replay, build, recorded,
};
use serde_json::json;
use std::fmt::Write as _;

const LINE: &str = "128,160,800,2,0,L|328:160,1,200";

// 每拍 100 px。CS 5 的滑条球半径约 32 px，已跟随时可移动到约 76.8 px。
fn play(r: &Replay, objects: &str, beat_ms: u16, tick_rate: u8, od: u8) -> Judgements {
    let map = format!(
        "osu file format v14\n[Difficulty]\nCircleSize:5\nOverallDifficulty:{od}\nSliderMultiplier:1\nSliderTickRate:{tick_rate}\n[TimingPoints]\n0,{beat_ms},4,1,0,100,1,0\n[HitObjects]\n{objects}\n"
    );
    build(r, map.as_bytes()).unwrap()
}

fn parts(j: &Judgements) -> Vec<(Part, Grade)> {
    j.events.iter().map(|e| (e.part, e.result)).collect()
}

fn early(y: u16, held: u8, pressed: u8) -> Replay {
    // 640 ms 打头，680 ms 移到偏离轨迹的位置。720 和 760 ms 分别控制松开和重按，
    // 此后光标与球同步平移，避免在途中偶然重新进入内圈。
    recorded(&format!(
        "0|128|160|0,640|128|160|1,40|128|{y}|1,40|128|{y}|{held},40|128|{y}|{pressed},\
         40|128|{y}|{pressed},400|228|{y}|{pressed},364|319|{y}|{pressed},36|328|{y}|{pressed},100|328|{y}|0,"
    ))
}

#[test]
fn early_release_and_repress_need_a_fresh_contact_with_the_ball() {
    // 早按用例 37–94 行。OD 0 提前 160 ms 为 50。偏离 48 px 时可以维持跟随，
    // 但按键一旦松开就必须回到内圈。偏离 92 px 连续按住也会失去跟随。
    for (y, held, pressed, expected) in [
        (208, 1, 1, Hit),
        (208, 0, 0, Drop),
        (208, 0, 1, Drop),
        (252, 1, 1, Drop),
        (184, 0, 1, Hit), // 正对照，重新按下时偏离 24 px，球仍在光标下。
    ] {
        let mut r = early(y, held, pressed);
        for od in [0, 5] {
            if od == 5 {
                // DA 覆盖到相同的 OD 0，提前命中和跟随状态应与原谱 OD 0 一致。
                r.mods = vec![json!({"acronym":"DA","settings":{"overall_difficulty":0}})];
            }
            let j = play(&r, LINE, 400, 1, od);
            assert_eq!(
                parts(&j),
                [(Head, Meh), (Tick, expected), (Tail, expected)],
                "y={y}, held={held}, pressed={pressed}, od={od}"
            );
            assert_eq!(j.events[0].offset_ms, Some(-160.));
            assert_eq!(j.tracking(0, 1200.), expected == Hit);
            if expected == Drop {
                assert_eq!(j.mistakes(), &[1, 2]);
            } else {
                assert!(j.mistakes().is_empty());
            }
        }
    }
}

#[test]
fn early_held_contact_respects_adjusted_follow_radius() {
    // 与早按移出跟随圈的用例等价。仅将 CS 改为 8，外圈半径缩到约 44.6 px。
    let mut r = early(208, 1, 1);
    r.mods = vec![json!({"acronym":"DA","settings":{"circle_size":8}})];
    let j = play(&r, LINE, 400, 1, 0);
    assert_eq!(parts(&j), [(Head, Meh), (Tick, Drop), (Tail, Drop)]);
}

#[test]
fn late_heads_catch_elapsed_ticks_only_within_the_expanded_follow_area() {
    // 晚按用例 46–120 行。相同的光标路线，在每拍 250 ms 时球只领先 38 或 56 px，
    // 每拍 100 ms 时已领先 95 或 140 px，且后续越离越远。两张谱均每 25 px 一刻度。
    for (press, head) in [(895, Good), (940, Meh)] {
        let r = recorded(&format!(
            "0|128|160|0,{press}|128|160|1,500|328|160|1,80|328|160|0,"
        ));
        for (beat, expected) in [(250, Hit), (100, Drop)] {
            let j = play(&r, LINE, beat, 4, 5);
            assert_eq!((j.events[0].part, j.events[0].result), (Head, head));
            assert_eq!(j.events.len(), 9);
            assert!(
                j.events[1..8]
                    .iter()
                    .all(|e| e.part == Tick && e.result == expected)
            );
            assert_eq!((j.events[8].part, j.events[8].result), (Tail, expected));
            // 只补判按下前已经到期的刻度。尚未经过的刻度不提前计入。
            let elapsed = (press - 800) * 4 / i32::from(beat);
            assert_eq!(
                j.events.iter().filter(|e| e.ms == press as f32).count(),
                1 + elapsed as usize
            );
        }
    }
}

#[test]
fn expired_head_cannot_start_tracking_from_the_outer_ring() {
    // 晚按用例 126–143 行。OD 5 头已在 950 ms 超时。又过 5 ms 才按下时，
    // 球与光标相距 62 px，无法借已错过的头判定扩大起跟半径。
    let r = recorded("0|128|160|0,950|128|160|0,5|128|160|1,500|328|160|1,80|328|160|0,");
    let j = play(&r, LINE, 250, 2, 5);
    assert_eq!(
        parts(&j),
        [
            (Head, Miss),
            (Tick, Drop),
            (Tick, Drop),
            (Tick, Drop),
            (Tail, Drop)
        ]
    );
    assert_eq!(j.events[0].offset_ms, None);
    assert_eq!(j.at(r.last_ms).max_combo, 0);
}

#[test]
fn late_hit_after_a_short_return_can_settle_the_entire_slider_at_once() {
    // 晚按用例 149–170 行。两段各长 50 ms，最远只有 40 px。
    // 按下时整条滑条已经走完，往返刻度、折返和尾都应随头补判。
    let r = recorded("0|128|160|0,940|128|160|1,200|128|160|0,");
    let j = play(&r, "128,160,800,2,0,L|168:160,2,40", 125, 4, 5);
    assert_eq!(
        parts(&j),
        [
            (Head, Meh),
            (Tick, Hit),
            (Repeat(1), Hit),
            (Tick, Hit),
            (Tail, Hit)
        ]
    );
    assert_eq!(j.at(939.).combo, 0);
    assert_eq!(j.at(940.).combo, 5);
    assert!(j.events.iter().all(|e| e.ms == 940.));
}

#[test]
fn late_hit_during_return_only_settles_the_repeat_so_far() {
    // 晚按用例 177–197 行。920 ms 走到 60 px 处折返，940 ms 才打头，
    // 折返点和当前球都在外圈内。尾尚未到期，继续按住才会拿到。
    for (held, tail) in [(1, Hit), (0, Drop)] {
        let r = recorded(&format!(
            "0|128|160|0,940|128|160|1,10|128|160|{held},90|128|160|{held},100|128|160|0,"
        ));
        let j = play(&r, "128,160,800,2,0,L|188:160,2,60", 200, 1, 5);
        assert_eq!(parts(&j), [(Head, Meh), (Repeat(1), Hit), (Tail, tail)]);
        assert_eq!(j.events[1].ms, 940.);
        assert!(j.events[2].ms > 940.);
    }
}

#[test]
fn an_unreachable_tick_breaks_backfill_and_requires_inner_reentry_for_the_tail() {
    // 晚按用例 204–314 行。用折线回到起点附近。打头时已经过 50、100 px 两个刻度，
    // 第二个在外圈之外，两者都漏。950 ms 的第三个刻度已回到外圈，但还未进入内圈。
    // 尾位于 x=148，光标在中心时能追回，向左移 15 px 后仍能打头却无法重新跟随。
    for (x, tail) in [(128, Hit), (113, Drop)] {
        let r = recorded(&format!(
            "0|{x}|160|0,940|{x}|160|1,10|{x}|160|1,20|{x}|160|1,10|{x}|160|1,100|{x}|160|0,"
        ));
        let j = play(&r, "128,160,800,2,0,L|228:160|148:160,1,180", 100, 2, 5);
        assert_eq!(
            parts(&j),
            [
                (Head, Meh),
                (Tick, Drop),
                (Tick, Drop),
                (Tick, Drop),
                (Tail, tail)
            ]
        );
        assert_eq!(j.events[1].ms, 940.);
        assert_eq!(j.events[2].ms, 940.);
        assert!(!j.tracking(0, 950.));
        assert_eq!(j.tracking(0, 970.), tail == Hit);
        assert_eq!(j.events[j.next_mistake(940., true, None).unwrap()].ms, 950.);
    }
}

#[test]
fn alternating_late_hits_across_short_sliders_keep_one_head_per_press() {
    // 晚按用例 320–350 行。每次输入都恰在下一条的起点时刻，
    // 仍应由前一条未判定的头接收，不能跳过它把下一条判成 300。
    let mut objects = String::new();
    let mut frames = String::from("0|128|160|0,");
    for i in 0..8 {
        writeln!(objects, "128,160,{},2,0,L|148:160,1,20", 800 + i * 80).unwrap();
        let delta = if i == 0 { 880 } else { 40 };
        write!(frames, "{delta}|128|160|{},40|128|160|0,", 1 + i % 2).unwrap();
    }
    let j = play(&recorded(&frames), &objects, 100, 1, 5);
    for i in 0..8 {
        let e = j.first_event(i).unwrap();
        assert_eq!((e.part, e.result, e.offset_ms), (Head, Good, Some(80.)));
    }
}
