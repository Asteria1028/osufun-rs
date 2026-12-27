//! 独立静音操作，对照官方测试的判定预期。坐标平移到场地内。
//! [滑条输入测试](https://github.com/ppy/osu/blob/master/osu.Game.Rulesets.Osu.Tests/TestSceneSliderInput.cs)、
//! [跟随圈输入测试](https://github.com/ppy/osu/blob/master/osu.Game.Rulesets.Osu.Tests/TestSceneSliderFollowCircleInput.cs)。
use super::*;

type Sample = (i32, f32, f32, u8);

fn play(cs: u32, points: &str, notes: &str, frames: &[Sample]) -> Result<Judgements> {
    use std::fmt::Write;
    let mut input = String::from("0|220|280|0,");
    let mut prev = 0;
    for &(at, x, y, mask) in frames {
        write!(input, "{}|{}|{}|{mask},", at - prev, 120. + x, 128. + y)?;
        prev = at;
    }
    let (_, x, y, mask) = frames.last().unwrap();
    write!(input, "{}|{}|{}|{mask},", 5000 - prev, 120. + x, 128. + y)?;
    let raw = format!(
        "osu file format v14\n[Difficulty]\nOverallDifficulty:5\nCircleSize:{cs}\nSliderMultiplier:1\nSliderTickRate:1\n[TimingPoints]\n{points}\n[HitObjects]\n{notes}\n"
    );
    build(&recorded(&input), raw.as_bytes())
}

fn slow(frames: &[Sample]) -> Result<Judgements> {
    // 滑条从 1500 到 4000，球只移动 25 像素。固定指针时只改变按键顺序。
    play(
        5,
        "0,1000,4,1,0,100,1,0\n0,-1000,4,1,0,100,0,0",
        "120,128,1500,2,0,L|145:128,1,25",
        frames,
    )
}

fn tail(j: &Judgements) -> &Event {
    j.events.iter().find(|e| e.part == Part::Tail).unwrap()
}

#[test]
fn hand_off_requires_releasing_the_key_held_before_the_slider() -> Result<()> {
    for (base, other) in [(1, 2), (2, 1)] {
        let before = (250, 0., 0., base);
        let start = (1500, 0., 0., 3);
        let cases: &[(&[_], bool)] = &[
            (&[start, (2500, 0., 0., other)], true),
            (&[before, start, (2500, 0., 0., base)], false),
            (&[before, start, (2500, 0., 0., other)], true),
            (
                &[
                    (1500, 0., 0., base),
                    (2500, 0., 0., 3),
                    (3000, 0., 0., other),
                ],
                true,
            ),
            (
                &[
                    before,
                    start,
                    (2500, 0., 0., base),
                    (3000, 180., 180., base),
                    (3500, 0., 0., base),
                ],
                false,
            ),
            (
                &[before, start, (2500, 100., 100., 0), (3000, 0., 0., base)],
                true,
            ),
        ];
        for &(frames, expected) in cases {
            let j = slow(frames)?;
            assert_eq!(j.events[0].result, Grade::Great);
            assert_eq!(tail(&j).result.hit(), expected, "{frames:?}");
        }
    }
    Ok(())
}

#[test]
fn entering_the_inner_circle_can_recover_the_tail_even_with_a_missed_head() -> Result<()> {
    let still = slow(&[(250, 0., 0., 1)])?;
    assert_eq!(still.events[0].result, Grade::Miss);
    assert!(tail(&still).result.hit());
    for frames in [
        vec![
            (1500, 0., 0., 1),
            (2500, 150., 150., 1),
            (3000, 200., 200., 1),
            (3500, 0., 0., 1),
        ],
        vec![
            (2500, 150., 150., 1),
            (3000, 200., 200., 1),
            (3500, 0., 0., 1),
        ],
        vec![
            (1500, 0., 0., 1),
            (2500, 100., 100., 1),
            (3000, 100., 100., 0),
            (3500, 100., 100., 1),
            (3800, 0., 0., 1),
        ],
    ] {
        let j = slow(&frames)?;
        assert!(tail(&j).result.hit(), "{frames:?}");
        assert!(j.tracking.last().unwrap().1 >= 3000.);
    }
    Ok(())
}

#[test]
fn follow_ring_uses_the_larger_radius_only_after_entry() -> Result<()> {
    for (mid, end, hit) in [(1.19, 1.199, true), (1.21, 1.201, false)] {
        let j = slow(&[
            (1500, 0., 0., 1),
            (1750, 0., 64. * mid, 1),
            (4000, 25., 64. * end, 1),
        ])?;
        assert_eq!(tail(&j).result.hit(), hit);
        if hit {
            assert!(j.events.iter().all(|e| e.result.hit()));
        }
    }
    for cs in [0, 5, 10] {
        let radius = 32. * (1. - 0.7 * (cs as f32 - 5.) / 5.) * 1.00041;
        let length = radius * 1.2;
        for speed in [1., 5., 10.] {
            let timing = format!("0,1000,4,1,0,100,1,0\n0,{},4,1,0,100,0,0", -100. / speed);
            let j = play(
                cs,
                &timing,
                &format!("120,128,1000,2,0,L|200:128,1,{length}"),
                &[(1000, 1. - radius, 0., 1)],
            )?;
            assert!(
                j.events.iter().all(|e| e.result.hit()),
                "CS {cs}, SV {speed}"
            );
        }
    }
    Ok(())
}

#[test]
fn the_last_36_ms_allow_a_tail_and_the_next_circle_on_one_click() -> Result<()> {
    let j = play(
        5,
        "0,250,4,1,0,100,1,0",
        "120,128,1500,2,0,L|220:128,1,100\n260,128,1812,1,0",
        &[(1500, 0., 0., 1), (1734, 140., 0., 2)],
    )?;
    assert!(j.events.iter().all(|e| e.result.hit()));
    assert_eq!(j.at(2000.).max_combo, 3);
    Ok(())
}

#[test]
fn fast_turns_can_only_recover_the_tail_within_the_grace_period() -> Result<()> {
    // 官方的稀疏输入用例因采样精度不稳定而停用。这里改用明确的逐毫秒输入。
    // 末段每毫秒走 4 像素，1643 时球距末端 3 像素。x=-30 的光标此时
    // 仍在 32 像素的重新捕获圈外。只有到 1644 仍按着键才会重新接住。
    for (x, down, expected) in [
        (300., true, false),
        (200., true, true),
        (150., true, true),
        (120., true, true),
        (60., true, true),
        (10., true, true),
        (0., true, true),
        (-30., false, false),
        (-30., true, true),
        (-33., true, false),
    ] {
        let mut frames = vec![(1500, 0., 0., 3)];
        frames.extend((1520..=1644).map(|t| (t, x, 75., if t < 1644 || down { 3 } else { 0 })));
        let j = play(
            5,
            "0,250,4,1,0,100,1,0\n0,-10,4,1,0,100,0,0",
            "120,128,1500,2,0,L|370:128|370:203|120:203,1,575",
            &frames,
        )?;
        assert_eq!(tail(&j).result.hit(), expected, "end x={x} down={down}");
        assert_eq!(j.events[0].result, Grade::Great);
    }
    Ok(())
}
