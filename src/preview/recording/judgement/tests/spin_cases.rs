//! 参考官方断言，自行构造整坐标的静音原始帧，不读取外部谱面、皮肤或成绩。
//! [转盘输入测试](https://github.com/ppy/osu/blob/master/osu.Game.Rulesets.Osu.Tests/TestSceneSpinnerInput.cs#L61-L190)、
//! [转盘旋转测试](https://github.com/ppy/osu/blob/master/osu.Game.Rulesets.Osu.Tests/TestSceneSpinnerRotation.cs#L103-L191)。
use super::{
    AtomicBool, Beatmap, Chart, Grade, Judgements, Part, Replay, build, recorded, spinner_turns,
};
use crate::preview::recording::score::{Base, ScoreTimeline};
use std::fmt::Write as _;

const START: u32 = 1000;

// 首帧和按下帧重合，不把进场位移算成旋转。每步 40 ms，既无隐含的额外
// 判定帧，也不需在两帧间猜测长弧。末尾松键留在转盘结束之后。
fn input(positions: impl IntoIterator<Item = (u32, u32)>, rate: f32) -> Replay {
    let mut rows = String::new();
    for (i, (x, y)) in positions.into_iter().enumerate() {
        if i == 0 {
            write!(rows, "0|{x}|{y}|0,{START}|{x}|{y}|1,").unwrap();
        } else {
            write!(rows, "40|{x}|{y}|1,").unwrap();
        }
    }
    rows.push_str("5000|256|192|0,");
    let mut replay = recorded(&rows);
    replay.version = 30_000_017;
    replay.clock_rate = rate;
    if rate != 1. {
        replay.mods = vec![serde_json::json!({"acronym":"DT","settings":{"speed_change":rate}})];
    }
    replay
}

// 以四分之一圈为单位，正负号指定方向。只走四个轴向点，避免恰好过线时有三角函数舍入误差。
fn arc(legs: &[i32], rate: f32) -> Replay {
    const RING: [(u32, u32); 4] = [(352, 192), (256, 288), (160, 192), (256, 96)];
    let mut positions = vec![RING[0]];
    let mut at = 0i32;
    for &leg in legs {
        for _ in 0..leg.unsigned_abs() {
            at = (at + leg.signum()).rem_euclid(4);
            positions.push(RING[at as usize]);
        }
    }
    input(positions, rate)
}

// 走正式的重演和计分路径，分别断言实际跨圈时刻、物件结算和分数时间线。
fn spin(r: &Replay, duration: u32) -> (Vec<f32>, Judgements, ScoreTimeline) {
    let end = START + duration;
    let raw = format!(
        "osu file format v14\n[Difficulty]\nOverallDifficulty:5\n[HitObjects]\n256,192,{START},8,0,{end}\n"
    );
    let j = build(r, raw.as_bytes()).unwrap();
    let cancel = AtomicBool::new(false);
    let mut map = Beatmap::from_bytes(raw.as_bytes()).unwrap();
    let chart = Chart::new(&mut map, Some(r.last_ms), &cancel).unwrap();
    let mut times = Vec::new();
    spinner_turns(&chart.notes[0], r, &cancel, |ms| times.push(ms)).unwrap();
    let score = ScoreTimeline::build(&map, &chart, r, &j, &cancel, Base::new(&map)).unwrap();
    assert_eq!(j.events.len(), 1);
    assert_eq!(
        (j.events[0].part, j.events[0].ms),
        (Part::Spinner, end as f32)
    );
    assert_eq!(j.ur(r.last_ms), None);
    (times, j, score)
}

#[test]
fn reversing_cancels_partial_turns_but_keeps_completed_turns() {
    // 从半圈向反方向转一圈，仍只走到相反的半圈。再转半圈才首次结算。
    // 已经完成的整圈则不能因反转被扣除，包括累计有向位移恰好归零的情况。
    let cases: &[(&[i32], &[f32])] = &[
        (&[2, -4], &[]),
        (&[2, -6], &[1320.]),
        (&[2, -10], &[1320., 1480.]),
        (&[4, -4], &[1160., 1320.]),
        (&[6, -6], &[1160., 1480.]),
    ];
    for &(legs, expected) in cases {
        for direction in [1, -1] {
            let route = legs.iter().map(|n| n * direction).collect::<Vec<_>>();
            let (times, j, score) = spin(&arc(&route, 1.), 4000);
            assert_eq!(times, expected, "route={route:?}");
            // OD 5、四秒需十圈，两圈以内只能拿到小奖，不能通过。
            assert_eq!(j.events[0].result, Grade::Miss);
            assert_eq!(score.at(4999.), Some(expected.len() as u64 * 10));
        }
    }
}

#[test]
fn straight_oscillation_does_not_accumulate_full_turns() {
    // 正中、偏心两种直线往复。官方 2× 精确穿心样本标为不稳定；
    // 这里偏离中心 1 px，消除恰好 180° 经翻倍达到整圈的采样歧义。
    for (y, rate) in [(192, 1.), (192, 1.5), (144, 1.), (191, 2.)] {
        let replay = input(
            (0..80).map(|i| (if i % 2 == 0 { 160 } else { 352 }, y)),
            rate,
        );
        let (times, j, score) = spin(&replay, 4000);
        assert!(times.is_empty(), "y={y}, rate={rate}");
        assert_eq!(j.events[0].result, Grade::Miss);
        assert_eq!(score.at(replay.last_ms), Some(0));
    }
}

#[test]
fn reversing_keeps_the_furthest_partial_progress_for_grading() {
    // https://github.com/ppy/osu/blob/master/osu.Game.Rulesets.Osu/Objects/Drawables/SpinnerSpinHistory.cs#L79-L101
    // OD 5、1.6 秒需四圈。退回第三圈时，评级仍依次取 75%、81.25%、93.75% 的峰值。
    for (extra, expected) in [(0, Grade::Miss), (1, Grade::Meh), (3, Grade::Ok)] {
        let (times, j, score) = spin(&arc(&[12 + extra, -extra], 1.), 1600);
        assert_eq!(times, [1160., 1320., 1480.]);
        assert_eq!(j.events[0].result, expected);
        assert_eq!(score.at(2599.), Some(30));
    }
}

#[test]
fn rate_scales_rotation_before_bonus_limits_and_rewind_restores_each_prefix() {
    // https://github.com/ppy/osu/blob/master/osu.Game.Rulesets.Osu/Objects/Spinner.cs#L61-L94
    // 一秒 OD 5 需 2 圈，前 4 圈每圈 10 分，之后 2 圈每圈 50 分。
    // 16 步的轨迹在原速、1.5× 和 2× 下分别产生 4、6、8 圈，奖励上限仍是 6 圈。
    let cases: &[(f32, &[f32])] = &[
        (1., &[1160., 1320., 1480., 1640.]),
        (1.5, &[1120., 1240., 1320., 1440., 1560., 1640.]),
        (
            2.,
            &[1080., 1160., 1240., 1320., 1400., 1480., 1560., 1640.],
        ),
    ];
    for &(rate, expected) in cases {
        let (times, j, score) = spin(&arc(&[16], rate), 1000);
        assert_eq!(times, expected, "rate={rate}");
        let scaled =
            |v: u32| Some((f64::from(v) * score.multiplier.unwrap()).round_ties_even() as u64);
        let bonus = [0, 10, 20, 30, 40, 90, 140, 140, 140];
        // 在已结算末帧与每个过线点前后来回跳。奖励不提前、不重复，也不改变连击。
        for (i, &ms) in expected.iter().enumerate().rev() {
            assert_eq!(score.at(2000.), scaled(1_000_000 + bonus[expected.len()]));
            assert_eq!(j.at(2000.).great, 1);
            assert_eq!(score.at(ms - 1.), scaled(bonus[i]));
            assert_eq!(score.at(ms), scaled(bonus[i + 1]));
            assert_eq!(j.at(ms).combo, 0);
            assert_eq!(score.at(0.), Some(0));
            assert_eq!(j.at(0.).great, 0);
        }
    }
}
