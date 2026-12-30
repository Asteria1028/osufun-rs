//! 对照官方两套输入锁定测试，独立构造静音谱面与按键帧。
//! [旧版锁定策略测试](https://github.com/ppy/osu/blob/master/osu.Game.Rulesets.Osu.Tests/TestSceneLegacyHitPolicy.cs)、
//! [按物件起始时间锁定的测试](https://github.com/ppy/osu/blob/master/osu.Game.Rulesets.Osu.Tests/TestSceneStartTimeOrderedHitPolicy.cs)。
//! 上游部分用例使用自定义超宽窗口。这里保留按键相对顺序，按实际 OD 5 判等级。
use super::{Event, Grade, Judgements, Part, build, recorded};
use serde_json::json;
use std::fmt::Write;

// 录帧在用例里按绝对毫秒写，避免调整一个边界时移动后面所有按键。
// 滑条速度 0.25 px/ms，每 200 ms 一个刻度。40 px 对应无刻度的 160 ms 滑条。
fn play(objects: &str, frames: &[(u32, u16, u16, u8)], classic: bool) -> Judgements {
    let map = format!(
        "osu file format v14\n[Difficulty]\nCircleSize:4\nOverallDifficulty:5\n\
         SliderMultiplier:1\nSliderTickRate:2\n[TimingPoints]\n0,400,4,2,1,75,1,0\n\
         [HitObjects]\n{objects}\n"
    );
    let mut raw = String::from("0|0|0|0,");
    let mut previous = 0;
    for &(ms, x, y, keys) in frames {
        write!(raw, "{}|{x}|{y}|{keys},", ms - previous).unwrap();
        previous = ms;
    }
    raw.push_str("500|0|0|0,");
    let mut replay = recorded(&raw);
    if classic {
        replay.mods = vec![json!({"acronym":"CL"})];
    }
    build(&replay, map.as_bytes()).unwrap()
}

fn event(j: &Judgements, object: usize, part: Part) -> &Event {
    j.events
        .iter()
        .find(|e| e.object == object && e.part == part)
        .unwrap_or_else(|| panic!("缺少物件 {object} 的 {part:?} 判定"))
}

#[test]
fn an_outside_press_survives_a_successful_retry_without_changing_the_judgement() {
    let j = play(
        "96,100,1000,1,0",
        &[
            (550, 210, 100, 1),
            (650, 210, 100, 0),
            (945, 210, 100, 3),
            (951, 210, 100, 0),
            (1000, 96, 100, 1),
        ],
        false,
    );
    assert_eq!(j.off_circle, [(0, 3)]);
    assert_eq!(j.events.len(), 1);
    assert_eq!(j.events[0].result, Grade::Great);
    assert_eq!(j.at(1000.).combo, 1);
    let expired = play("96,100,1000,1,0", &[(1220, 150, 100, 0)], false);
    assert!(expired.off_circle.is_empty());
}

#[test]
fn early_miss_window_distinguishes_ignored_and_consumed_presses() {
    // TestClickJustBefore/AfterHitWindowStart。窗口外的点击不消耗圆圈，
    // 进入 400 ms 窗口但早于 50 窗时，点击立即产生 Miss，不能再补打。
    for classic in [false, true] {
        for (ms, expected) in [(599, (1000., Grade::Great)), (601, (601., Grade::Miss))] {
            let frames = [(ms, 96, 100, 1), (620, 96, 100, 0), (1000, 96, 100, 2)];
            let j = play("96,100,1000,1,0", &frames, classic);
            let circle = event(&j, 0, Part::Circle);
            assert_eq!((circle.ms, circle.result), expected, "CL={classic} t={ms}");
        }
    }
}

#[test]
fn default_unlocks_the_next_circle_exactly_at_the_previous_start() {
    // TestClickSecondCircleBefore/At/AfterFirstCircleTime。点的是第二个圆。
    // 普通模式从第一拍中心起可跳过它，CL 则要等第一拍判完。
    let objects = "96,100,1000,1,0\n256,100,1040,1,0";
    for classic in [false, true] {
        for ms in [999, 1000, 1001] {
            let frames = [(ms, 256, 100, 1), (1010, 256, 100, 0)];
            let j = play(objects, &frames, classic);
            let a = event(&j, 0, Part::Circle);
            let b = event(&j, 1, Part::Circle);
            assert_eq!(a.result, Grade::Miss);
            if classic || ms < 1000 {
                assert_eq!((a.ms, b.ms, b.result), (1150., 1190., Grade::Miss));
            } else {
                assert_eq!((a.ms, b.ms, b.result), (ms as f32, ms as f32, Grade::Great));
            }
        }
    }
}

#[test]
fn an_early_judged_circle_releases_the_next_before_either_start() {
    // TestClickSecondCircleBeforeFirstCircleTimeWithFirstCircleJudged。
    // 两击都提前 120 ms，第二击发生时第一拍也还没到，但已判过。
    let frames = [(880, 96, 100, 1), (920, 256, 100, 2), (940, 256, 100, 0)];
    for classic in [false, true] {
        let j = play("96,100,1000,1,0\n256,100,1040,1,0", &frames, classic);
        for i in 0..2 {
            let circle = event(&j, i, Part::Circle);
            assert_eq!((circle.result, circle.offset_ms), (Grade::Meh, Some(-120.)));
        }
    }
}

#[test]
fn an_early_slider_press_cannot_bypass_a_future_circle() {
    // TestHitSliderHeadBeforeHitCircle。首次点击距滑条头仅 120 ms，
    // 若前一圆圈没有阻挡，滑条头就会被提前消耗。
    let objects = "256,100,1000,1,0\n96,100,1080,2,0,L|136:100,1,40";
    let frames = [
        (960, 96, 100, 1),
        (1000, 256, 100, 2),
        (1080, 96, 100, 1),
        (1204, 127, 100, 1),
        (1240, 136, 100, 1),
    ];
    for classic in [false, true] {
        let j = play(objects, &frames, classic);
        assert_eq!(event(&j, 0, Part::Circle).result, Grade::Great);
        assert_eq!(event(&j, 1, Part::Head).offset_ms, Some(0.));
        assert_eq!(event(&j, 1, Part::Tail).result, Grade::Hit);
    }
}

#[test]
fn hitting_a_circle_before_an_overlapping_head_only_skips_the_head_by_default() {
    // TestHitCircleBeforeSliderHead / TestMissSliderHeadAndHitAllSliderTicks。
    // CL 允许交叠的圆圈先判，再打头。默认模式强制漏头，但仍可接刻度和尾。
    let objects = "96,100,1000,2,0,L|186:100,1,90\n256,100,1010,1,0";
    let frames = [
        (1000, 256, 100, 1),
        (1010, 96, 100, 2),
        (1100, 121, 100, 2),
        (1200, 146, 100, 2),
        (1324, 177, 100, 2),
        (1360, 186, 100, 2),
    ];
    for classic in [false, true] {
        let j = play(objects, &frames, classic);
        let head = event(&j, 0, Part::Head);
        if classic {
            assert_eq!((head.ms, head.result), (1010., Grade::Hit));
            assert_eq!(event(&j, 0, Part::Slider).result, Grade::Great);
        } else {
            assert_eq!((head.ms, head.result), (1000., Grade::Miss));
        }
        assert_eq!(event(&j, 1, Part::Circle).result, Grade::Great);
        assert_eq!(event(&j, 0, Part::Tick).result, Grade::Hit);
        assert_eq!(event(&j, 0, Part::Tail).result, Grade::Hit);
    }
}

#[test]
fn a_slider_tick_cannot_force_an_earlier_circle_to_miss() {
    // TestHitSliderTicksBeforeCircle。刻度不是按键目标。1200 的刻度
    // 经过时，1120 的圆圈仍可以在 1210 由另一只手打出 100。
    let objects = "96,100,1000,2,0,L|186:100,1,90\n146,150,1120,1,0";
    let frames = [
        (1000, 96, 100, 1),
        (1200, 146, 100, 1),
        (1210, 146, 150, 3),
        (1220, 151, 100, 1),
        (1324, 177, 100, 1),
        (1360, 186, 100, 1),
    ];
    for classic in [false, true] {
        let j = play(objects, &frames, classic);
        assert_eq!(event(&j, 0, Part::Tick).result, Grade::Hit);
        let circle = event(&j, 1, Part::Circle);
        assert_eq!((circle.result, circle.offset_ms), (Grade::Ok, Some(90.)));
    }
}

#[test]
fn only_classic_blocks_input_under_an_active_slider_head() {
    // TestInputDoesNotFallThroughOverlappingSliders / TestInputFallsThroughJudgedSliders。
    // 两个头相距 48 px，点击中点同时在两个头内。第一条尚未结束，
    // CL 的已判头仍拦截按键。移出第一个头后，第二个头可以照常接收输入。
    let objects = "96,100,1000,2,0,L|136:100,1,40\n96,148,1100,2,0,L|136:148,1,40";
    let frames = [
        (1000, 96, 124, 1),
        (1070, 96, 124, 2),
        (1080, 96, 124, 0),
        (1100, 96, 148, 1),
        (1260, 136, 148, 1),
    ];
    for classic in [false, true] {
        let j = play(objects, &frames, classic);
        assert_eq!(event(&j, 0, Part::Head).offset_ms, Some(0.));
        let second = event(&j, 1, Part::Head);
        assert_eq!(second.offset_ms, Some(if classic { 0. } else { -30. }));
    }
    let blocked = play(objects, &frames[..3], true);
    let second = event(&blocked, 1, Part::Head);
    assert_eq!((second.ms, second.result), (1250., Grade::Drop));
    assert_eq!(event(&blocked, 1, Part::Slider).result, Grade::Miss);
}

#[test]
fn fully_judged_classic_slider_no_longer_covers_the_next_head() {
    // TestOverlappingSlidersDontBlockEachOtherWhenFullyJudged。两次都点在
    // 两个头的重叠处，并在尾判前松开，因此两条都只有头命中。
    let objects = "96,100,1000,2,0,L|136:100,1,40\n96,148,1300,2,0,L|136:148,1,40";
    let frames = [
        (1000, 96, 124, 1),
        (1010, 96, 124, 0),
        (1160, 96, 124, 0),
        (1350, 96, 124, 2),
        (1360, 96, 124, 0),
    ];
    let j = play(objects, &frames, true);
    assert_eq!(event(&j, 1, Part::Head).offset_ms, Some(50.));
    for i in 0..2 {
        assert_eq!(event(&j, i, Part::Slider).result, Grade::Ok);
    }
}

#[test]
fn early_tail_hit_does_not_move_the_classic_three_ms_boundary() {
    // https://github.com/ppy/osu/blob/master/osu.Game.Rulesets.Osu/UI/LegacyHitPolicy.cs
    // https://github.com/ppy/osu/blob/master/osu.Game.Rulesets.Osu/Objects/Drawables/DrawableSlider.cs
    // 尾在 1124 已命中，整条仍等到 1160。1140 的按键在尾判宽限区间内，
    // CL 应按真实结束点允许接 1163 那一拍，1164 则需等到滑条离场后补按。
    let frames = [
        (1000, 96, 100, 1),
        (1124, 127, 100, 1),
        (1140, 256, 100, 2),
        (1160, 256, 100, 0),
        (1161, 256, 100, 1),
    ];
    for next in [1163, 1164] {
        let objects = format!("96,100,1000,2,0,L|136:100,1,40\n256,100,{next},1,0");
        for classic in [false, true] {
            let j = play(&objects, &frames, classic);
            let tail = event(&j, 0, Part::Tail);
            assert_eq!((tail.ms, tail.result), (1124., Grade::Hit));
            if classic {
                assert_eq!(event(&j, 0, Part::Slider).ms, 1160.);
            }
            let expected = if classic && next == 1164 {
                1161.
            } else {
                1140.
            };
            assert_eq!(event(&j, 1, Part::Circle).ms, expected);
        }
    }
}
