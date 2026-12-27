//! stable 的 ScoreV1 长按只有一个判定，按下和松开的绝对误差共同决定档位。
//! [mania 判定说明](https://osu.ppy.sh/wiki/en/Gameplay/Judgement/osu%21mania)。
//! 断按和重按的帧顺序另参考 [mania-judge 的说明](https://github.com/zzzzv/mania-judge/blob/main/doc/osu-v1.md)。
use super::{Held, MISS};
use crate::replay::Frame;

fn hold_grade(head: f64, tail: f64, windows: &[f64; 6]) -> u8 {
    let combined = head.abs() + tail.abs();
    for (i, factor) in [1.2, 1.1, 1., 1.].into_iter().enumerate() {
        let limit = windows[i].floor() * factor;
        if head.abs() <= limit && combined <= limit * 2. {
            return i as u8;
        }
    }
    4
}

/// 调用方已过滤前一物件的锁定区间和当前音符之前的无效按键。
pub(super) fn judge(
    note: Held,
    presses: &mut &[Held],
    w: &[f64; 6],
    frames: &[Frame],
    key: usize,
) -> (u8, Option<f64>) {
    let start = f64::from(note.from);
    let end = f64::from(note.to);
    let head = presses.first().copied().filter(|p| {
        // 每帧先处理到期，再分配新按键。单点的截止时刻可留给下一物件。
        if note.to == note.from {
            f64::from(p.from) < start + w[3].floor()
        } else {
            f64::from(p.from) <= start + w[3]
        }
    });
    let delta = head.map(|p| (f64::from(p.from) - start).round());
    if head.is_some() {
        *presses = &presses[1..];
    }
    if note.to == note.from {
        let grade = delta
            .and_then(|d| w.iter().position(|&limit| d.abs() <= limit))
            .map_or(MISS, |n| n as u8);
        return (grade, delta);
    }
    // 短长按的头部已经过期、尾部也已开放。如果有实际采样表明此时键仍
    // 未按下，不能把之后属于相邻物件的输入拉回本条。
    let is_up = |frame: &Frame| frame.x as u32 & (1 << key) == 0;
    if head.is_none()
        && end - start <= 2. * w[4]
        && let Some(press) = presses.first()
        && f64::from(press.from) > start + w[4]
    {
        let expired = frames.partition_point(|f| f64::from(f.ms) <= start + w[4]);
        if frames
            .get(expired)
            .is_some_and(|frame| frame.ms < press.from && is_up(frame))
        {
            return (MISS, None);
        }
    }
    let mut current = head;
    let mut broken = false;
    while let Some(press) = current {
        let error = (f64::from(press.from) - start).round();
        let tail = (f64::from(press.to) - end).round();
        // 超过 OK 仍在按住时按尾窗超时处理。由原局样本核对，不能用后续松键
        // 的任意长延迟反向改变这一个长按的结果。
        if tail >= -w[4] {
            // 到达尾部 100 窗的右边界时先处理超时。仍按住的长按由
            // 第一帧到达 50 窗边界的采样结算，实际帧有时会晚一两毫秒。
            let release = if tail >= w[3].floor() {
                let first = frames.partition_point(|f| f64::from(f.ms) < end + w[4].floor());
                frames
                    .get(first)
                    .map_or(w[4].floor(), |f| (f64::from(f.ms) - end).round())
            } else {
                tail
            };
            let raw = hold_grade(error, release, w);
            return (if broken { raw.max(2) } else { raw }, Some(error));
        }
        // stable 的松键帧和下一次空键更新可能跨过头部的截止时刻。
        // 只有在头部仍有效时松开，下一帧已过头窗但尚未进入尾窗，才允许
        // 后续按键补尾（最高 50）。这是对旧版录像的推断，不补造两帧间的状态。
        if tail >= -w[5] {
            let head_closes = start + w[4].floor();
            let tail_opens = end - w[4].floor();
            if f64::from(press.to) <= head_closes && head_closes < tail_opens {
                let next = frames.partition_point(|f| f.ms <= press.to);
                if frames.get(next).is_some_and(|f| {
                    let time = f64::from(f.ms);
                    head_closes < time && time < tail_opens && is_up(f)
                }) {
                    break;
                }
            }
            return (MISS, None);
        }
        let Some(&again) = presses.first() else {
            return (MISS, None);
        };
        // 短长按的头尾窗口有时重叠。如果尾部进入可判定区间时头部还没过期，
        // 且确有一帧记录了松开状态，当时已经漏接。不能把两个采样之间的空白
        // 当成一帧，也不提前消费后一个物件的按键。
        if end - start <= 2. * w[4] {
            let first = frames.partition_point(|f| f64::from(f.ms) < end - w[4].floor());
            if frames
                .get(first)
                .is_some_and(|f| f.ms < again.from && f64::from(f.ms) <= start + w[4] && is_up(f))
            {
                return (MISS, None);
            }
        }
        if f64::from(again.from) > start + w[3] {
            break;
        }
        // 仍在头部有效期内重新起按，以新按下时刻计算误差，断按后最高 200。
        broken = true;
        current = Some(again);
        *presses = &presses[1..];
    }
    // 头部已经过期，只有补救尾部的机会。
    while let Some(press) = presses
        .first()
        .filter(|p| f64::from(p.from) < end + w[3].floor())
    {
        *presses = &presses[1..];
        if f64::from(press.to) >= end - w[4] {
            return (4, None);
        }
    }
    (MISS, None)
}

#[cfg(test)]
mod tests {
    use super::super::windows;
    use super::*;

    fn rank(presses: &[(f32, f32)]) -> u8 {
        let down: Vec<_> = presses
            .iter()
            .map(|&(from, to)| Held { from, to })
            .collect();
        judge(
            Held {
                from: 1000.,
                to: 2000.,
            },
            &mut down.as_slice(),
            &windows(5., true, 1.),
            &[],
            0,
        )
        .0
    }

    #[test]
    fn late_single_uses_the_next_note_but_early_limit_is_inclusive() {
        let windows = windows(10., true, 1.);
        let note = |from| Held { from, to: from };
        for (offset, expected) in [(-97., 3), (96., 3), (97., MISS)] {
            let keys = [Held {
                from: 1000. + offset,
                to: 1200.,
            }];
            let mut down = keys.as_slice();
            assert_eq!(judge(note(1000.), &mut down, &windows, &[], 0).0, expected);
            if expected == MISS {
                // 同列的下一音符允许提前按下。
                assert_eq!(
                    judge(note(1165.), &mut down, &windows, &[], 0),
                    (3, Some(-68.))
                );
            }
        }
    }

    #[test]
    fn tail_timeout_uses_recorded_frame_at_or_after_boundary() {
        let w = windows(10., true, 1.);
        let note = Held {
            from: 1000.,
            to: 1600.,
        };
        let run = |x: f32, up: f32, expire: f32| {
            let down = [Held {
                from: 1000. + x,
                to: 1600. + up,
            }];
            let r = crate::replay::Replay::test_mania_frames(&[
                (1000. + x, 1.),
                (1600. + up, 0.),
                (1720., 0.),
                (1600. + expire, 0.),
                (1800., 0.),
            ]);
            judge(note, &mut down.as_slice(), &w, r.frames(), 0).0
        };
        assert_eq!(run(24., 96., 121.), 2);
        assert_eq!(run(24., 97., 121.), 3);
        assert_eq!(run(13., 101., 121.), 2);
        assert_eq!(run(13., 101., 122.), 3);
        assert_eq!(run(-73., 106., 122.), 4);
    }

    #[test]
    fn missed_short_hold_leaves_next_press_available() {
        let w = windows(10., true, 1.);
        let note = Held {
            from: 1000.,
            to: 1164.,
        };
        let pressed = [Held {
            from: 1245.,
            to: 1369.,
        }];
        let mut down = pressed.as_slice();
        let r = crate::replay::Replay::test_mania_frames(&[
            (1000., 0.),
            (1122., 0.),
            (1245., 1.),
            (1369., 0.),
        ]);
        assert_eq!(judge(note, &mut down, &w, r.frames(), 0).0, MISS);
        assert_eq!(down.len(), 1);
        let no_update =
            crate::replay::Replay::test_mania_frames(&[(1000., 0.), (1245., 1.), (1369., 0.)]);
        assert_eq!(judge(note, &mut down, &w, no_update.frames(), 0).0, 4);
        assert!(down.is_empty());
    }

    #[test]
    fn head_and_tail_use_absolute_errors_not_signed_cancellation() {
        assert_eq!(rank(&[(981., 2019.)]), 0);
        assert_eq!(rank(&[(980., 2018.)]), 1);
        assert_eq!(rank(&[(950., 2058.)]), 2);
        assert_eq!(rank(&[(915., 2000.)]), 3);
        assert_eq!(rank(&[(890., 2110.)]), 3);
        assert_eq!(rank(&[(889., 1864.)]), 4);
        assert_eq!(rank(&[(1000., 1863.)]), MISS);
    }

    #[test]
    fn a_second_press_can_replace_an_incomplete_head_but_not_a_mature_hold() {
        assert_eq!(rank(&[(895., 940.), (1002., 2005.)]), 2);
        assert_eq!(rank(&[(895., 940.), (1100., 2010.)]), 3);
        assert_eq!(rank(&[(895., 940.), (1113., 2010.)]), 4);
        // 两次按下属于同一物件，未覆盖下一音符的按键。
        let hits = [
            Held {
                from: 895.,
                to: 940.,
            },
            Held {
                from: 1002.,
                to: 2005.,
            },
            Held {
                from: 2100.,
                to: 2170.,
            },
        ];
        let mut held = hits.as_slice();
        assert_eq!(
            judge(
                Held {
                    from: 1000.,
                    to: 2000.
                },
                &mut held,
                &windows(5., true, 1.),
                &[],
                0,
            ),
            (2, Some(2.))
        );
        assert_eq!(held, &hits[2..]);
    }

    #[test]
    fn an_observed_key_up_in_the_overlap_is_not_an_inferred_frame() {
        let keys = [
            Held {
                from: 950.,
                to: 980.,
            },
            Held {
                from: 1080.,
                to: 1190.,
            },
        ];
        let note = Held {
            from: 1000.,
            to: 1200.,
        };
        let w = windows(5., true, 1.);
        let mut seq = vec![(950., 1.), (980., 0.), (1080., 1.), (1190., 0.)];
        let replay = crate::replay::Replay::test_mania_frames(&seq);
        assert_eq!(
            judge(note, &mut keys.as_slice(), &w, replay.frames(), 0).0,
            2
        );
        seq.insert(2, (1065., 0.));
        let recorded = crate::replay::Replay::test_mania_frames(&seq);
        assert_eq!(
            judge(note, &mut keys.as_slice(), &w, recorded.frames(), 0).0,
            MISS
        );
    }

    #[test]
    fn release_inside_early_miss_window_consumes_the_tail_once() {
        assert_eq!(rank(&[(1000., 1826.), (1950., 2000.)]), 4);
        assert_eq!(rank(&[(1000., 1827.), (1950., 2000.)]), MISS);
        assert_eq!(rank(&[(1000., 1863.), (1950., 2000.)]), MISS);
        assert_eq!(rank(&[(1000., 1864.), (1950., 2000.)]), 2);
    }

    #[test]
    fn recovery_requires_the_first_idle_update_between_the_two_windows() {
        let w = windows(10., true, 1.);
        // 头部到 1121 ms，尾部从 1149 ms 起可判 50，早 Miss 从 1112 ms 开始。
        let grade = |release, idle| {
            let note = Held {
                from: 1000.,
                to: 1270.,
            };
            let keys = [
                Held {
                    from: 960.,
                    to: release,
                },
                Held {
                    from: 1190.,
                    to: 1270.,
                },
            ];
            let mut samples = vec![(960., 1.), (release, 0.)];
            if let Some(t) = idle {
                samples.push((t, 0.));
            }
            samples.extend([(1190., 1.), (1270., 0.)]);
            let r = crate::replay::Replay::test_mania_frames(&samples);
            judge(note, &mut keys.as_slice(), &w, r.frames(), 0).0
        };
        assert_eq!(grade(1115., Some(1121.)), MISS);
        assert_eq!(grade(1115., Some(1122.)), 4);
        assert_eq!(grade(1115., Some(1149.)), MISS);
        assert_eq!(grade(1115., None), MISS);
        assert_eq!(grade(1121., Some(1130.)), 4);
        assert_eq!(grade(1123., Some(1130.)), MISS);
        assert_eq!(grade(1123., None), MISS);
    }

    #[test]
    fn regrab_is_capped_and_late_release_does_not_extend_the_window() {
        assert_eq!(rank(&[(1000., 1300.), (1700., 2000.)]), 4);
        assert_eq!(rank(&[(1000., 1300.), (2300., 2400.)]), MISS);
        assert_eq!(rank(&[(1000., 2260.)]), 2);
        assert_eq!(rank(&[(1000., 3200.)]), rank(&[(1000., 2260.)]));
        let w = windows(5., true, 1.);
        let mut presses = [Held {
            from: 1120.,
            to: 1180.,
        }]
        .as_slice();
        assert_eq!(
            judge(
                Held {
                    from: 1000.,
                    to: 1000.
                },
                &mut presses,
                &w,
                &[],
                0,
            )
            .0,
            MISS
        );
        assert_eq!(
            judge(
                Held {
                    from: 1120.,
                    to: 1120.
                },
                &mut presses,
                &w,
                &[],
                0,
            )
            .0,
            0
        );
    }
}
