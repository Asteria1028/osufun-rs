//! 原生谱和转谱逐列核对。结算只供调用方在重演结束后比对，不能参与分配判定。
mod conversion;
pub(super) mod layout;
mod lazer;
mod score;
mod split;
use super::scoring::Timeline;
mod stable;
use super::{Audit, Held};
use crate::replay::Replay;
use anyhow::{Result, ensure};
pub(super) use conversion::convert;
use rosu_map::Beatmap;
use std::sync::atomic::{AtomicBool, Ordering};

const MISS: u8 = 5;

pub(super) struct RoundedTails {
    pub markers: Box<[(f32, u8)]>,
    pub combo: Box<[(f32, u32)]>,
}

/// 每次临界松键最多跨过一个档位分界。对比各分界两侧的累计数量，
/// 只用来排除无法由取整解释的情况，不据此选择或改写某一枚物件。
fn possibly_rounded(replay: &Replay, times: &super::GradeTimes, possible: &[[u32; 2]; 5]) -> bool {
    let r = &replay.recorded;
    let expected = [r.perfect, r.great, r.good, r.ok, r.meh, r.miss];
    let mut delta = 0_i64;
    for (i, (actual, orig)) in times.counts().into_iter().zip(expected).enumerate() {
        delta += i64::from(actual) - i64::from(orig);
        if let Some(limit) = possible.get(i)
            && !(-i64::from(limit[1])..=i64::from(limit[0])).contains(&delta)
        {
            return false;
        }
    }
    delta == 0
}

/// HO 把长按改成起点的单点；NR 保留头尾，只允许按住跨过尾部自动结算。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum HoldRule {
    Regular,
    Tap,
    Auto,
}

pub(super) fn hold_rule(replay: &Replay) -> Option<HoldRule> {
    let mut rule = HoldRule::Regular;
    for m in &replay.mods {
        let next = match m["acronym"].as_str() {
            Some("HO") => HoldRule::Tap,
            Some("NR") => HoldRule::Auto,
            _ => continue,
        };
        if !replay.is_lazer || rule != HoldRule::Regular {
            return None;
        }
        rule = next;
    }
    Some(rule)
}

// 对应 ppy/osu 的 ManiaHitWindows 和 IBeatmapDifficultyInfo.DifficultyRange。
// 保留先插值、再向下取整、最后加半毫秒的顺序，临界值按包含边界处理。
fn continuous_windows(od: f64, classic: bool, factor: f64) -> [f64; 6] {
    // ManiaHitWindows 的旧版窗口先限制反向 OD。新版 DA 允许向两端外推。
    let od = if classic { od.clamp(0., 10.) } else { od };
    let t = (od - 5.) / 5.;
    let perfect = if classic {
        16.
    } else if od > 5. {
        19.4 + (13.9 - 19.4) * t
    } else {
        19.4 + (19.4 - 22.4) * t
    };
    let other = |middle| {
        if classic {
            middle - 15. + 3. * (10. - od)
        } else {
            middle - 15. * t
        }
    };
    [
        perfect,
        other(49.),
        other(82.),
        other(112.),
        other(136.),
        other(173.),
    ]
    .map(|v| v * factor)
}

fn windows(od: f64, classic: bool, factor: f64) -> [f64; 6] {
    continuous_windows(od, classic, factor).map(|v| v.floor() + 0.5)
}

pub(super) fn evaluate(
    map: &Beatmap,
    replay: &Replay,
    inputs: &super::Inputs,
    order: Option<&[Vec<u32>]>,
    client: Option<(&[u8], &std::path::Path)>,
    cancel: &AtomicBool,
) -> Result<Option<Audit>> {
    ensure!(!cancel.load(Ordering::Acquire), "已取消按键核对");
    if (replay.is_variable() && inputs.converted) || !(0.5..=2.).contains(&replay.clock_rate) {
        return Ok(None);
    }
    let mut classic = !replay.is_lazer;
    let mut score_v2 = false;
    let mut speed = f64::from(replay.clock_rate);
    let mut difficulty = None;
    let mut custom_od = None;
    for m in &replay.mods {
        match m["acronym"].as_str() {
            Some(name) if inputs.converted && conversion::key_mod(name) => {}
            // ModTimeRamp 不实现 IManiaRateAdjustmentMod。原谱随 WU / WD
            // 改变播放速度，但命中窗仍用谱面毫秒，不乘起始或瞬时倍率。
            Some("WU" | "WD") if replay.is_lazer && replay.is_variable() => speed = 1.,
            Some("AS") if replay.is_lazer && !inputs.converted => speed = 1.,
            Some("CS" | "HO" | "NR") if replay.is_lazer && !inputs.converted => {}
            Some("DT" | "NC" | "HT" | "DC") => {
                // 保留原始小数倍率，f32 再放大可能让向下取整的窗口偏移一毫秒。
                speed = m["settings"]["speed_change"].as_f64().unwrap_or(speed);
            }
            Some(name @ ("HR" | "EZ"))
                if !inputs.converted && difficulty.is_none() && custom_od.is_none() =>
            {
                difficulty = Some(if name == "HR" { 1.4 } else { 1. / 1.4 });
            }
            Some("DA") if replay.is_lazer && difficulty.is_none() && custom_od.is_none() => {
                let Some(od) = super::da_value(
                    &m["settings"],
                    "overall_difficulty",
                    map.overall_difficulty,
                    -15.0..=15.0,
                ) else {
                    return Ok(None);
                };
                custom_od = Some(od);
            }
            // 参考谱面的列已经按录像 Mod 顺序映射。按下时不再移动一次。
            Some("MR" | "RD") => {}
            Some("CL") => classic = true,
            Some("V2" | "SV2") => score_v2 = true,
            Some("NM" | "NF" | "HD" | "FI" | "FL" | "SD" | "PF") => {}
            _ => return Ok(None),
        }
    }
    let od = custom_od.unwrap_or(map.overall_difficulty);
    if !(0.0..=10.0).contains(&map.overall_difficulty) || !(0.5..=2.).contains(&speed) {
        return Ok(None);
    }
    // IManiaRateAdjustmentMod 保持现实时间下的判定窗口。先按速度和难度
    // 的比值缩放谱面窗口，再取整。统计按下误差时再换回真实毫秒。
    let factor = speed / difficulty.unwrap_or(1.);
    let hit = if inputs.converted && classic && !score_v2 {
        conversion::classic_windows(od, factor)
    } else if replay.is_lazer && replay.original_hit_windows && !classic {
        continuous_windows(od.into(), false, factor)
    } else {
        windows(od.into(), classic && !score_v2, factor)
    };
    let legacy = !replay.is_lazer && !score_v2;
    let timeline = if legacy {
        inputs
            .reference
            .as_ref()
            .and_then(|r| score::Builder::new(map, &r.columns, replay, order, cancel))
    } else {
        None
    };
    audit(
        inputs,
        replay,
        Rules {
            map,
            order,
            client,
            hit,
            legacy,
        },
        timeline,
        cancel,
    )
}

struct Rules<'a> {
    map: &'a Beatmap,
    order: Option<&'a [Vec<u32>]>,
    client: Option<(&'a [u8], &'a std::path::Path)>,
    hit: [f64; 6],
    legacy: bool,
}

/// 按列消费已建好的按住区间。同一毫秒的松开和再次按下是两个区间，
/// 不再展开新帧表，也不需要另建全图判定数组。
fn audit(
    inputs: &super::Inputs,
    replay: &Replay,
    rules: Rules<'_>,
    mut timeline: Option<score::Builder<'_>>,
    cancel: &AtomicBool,
) -> Result<Option<Audit>> {
    let Some(reference) = &inputs.reference else {
        return Ok(None);
    };
    let Some(hold_rule) = hold_rule(replay) else {
        return Ok(None);
    };
    if !(1..=crate::replay::MAX_COLUMNS).contains(&inputs.lanes.len()) {
        return Ok(None);
    }
    let Rules {
        map,
        order,
        client,
        hit,
        legacy,
    } = rules;
    let mut modern = if inputs.converted || order.is_none() || !replay.is_lazer {
        None
    } else {
        let holds = if hold_rule == HoldRule::Tap {
            0
        } else {
            map.hit_objects
                .iter()
                .filter(|o| {
                    matches!(
                        o.kind,
                        rosu_map::section::hit_objects::HitObjectKind::Hold(_)
                    )
                })
                .count()
        };
        lazer::Builder::new(replay, map.hit_objects.len(), holds)
    };
    let mut times = super::GradeTimes::default();
    let mut feedback = super::adaptive::Feedback::new(replay);
    let mut misses = Vec::new();
    let mut rounded = Vec::new();
    let mut possible = [[0; 2]; 5];
    let mut sum = 0.;
    let mut samples = 0;
    let last = inputs.until;
    let frames = replay.frames();
    let cutoff = frames.partition_point(|f| f.ms <= last);
    let stop = split::End {
        no_release: hold_rule == HoldRule::Auto,
        at: last,
        held: frames[..cutoff].last().map_or(0, |f| f.x as u32),
        failed: last < replay.last_ms
            || (replay.is_lazer
                && replay
                    .health()
                    .last()
                    .is_some_and(|&(ms, hp)| hp == 0. && ms > 0. && ms <= last)
                && !replay.mods.iter().any(|m| m["acronym"] == "NF")),
    };
    for (key, (column, lane)) in reference.columns.iter().zip(&inputs.lanes).enumerate() {
        let mut presses = &lane.spans[..lane.spans.partition_point(|p| p.from <= last)];
        for (i, &note) in column.iter().enumerate() {
            if i.is_multiple_of(1024) {
                ensure!(!cancel.load(Ordering::Relaxed), "已取消按键核对");
            }
            let next = column.get(i + 1).map_or(f32::INFINITY, |n| n.from);
            if next <= note.from {
                return Ok(None);
            }
            // 输入和目标都按时间排序。从这一列不再可能有有效的提前按键起，
            // 所有后续物件均为未游玩。无须为动画期间的帧逐个补 Miss。
            if f64::from(note.from - last) > hit[5] {
                break;
            }
            if stop.failed
                && f64::from(last - note.from) <= hit[4]
                && next > last
                && presses
                    .last()
                    .is_none_or(|p| f64::from(p.from - note.from) < -hit[5])
            {
                break;
            }
            let index = order.and_then(|cols| cols.get(key)?.get(i)).copied();
            let hold = note.to > note.from
                || (hold_rule != HoldRule::Tap
                    && !inputs.converted
                    && index.is_some_and(|id| {
                        matches!(
                            map.hit_objects[id as usize].kind,
                            rosu_map::section::hit_objects::HitObjectKind::Hold(_)
                        )
                    }));
            // ScoreV2 的判定窗口宽度与新版相近，单点的晚按截止规则仍沿用 stable。
            let (head, delta, tail) = if legacy || (!replay.is_lazer && !hold) {
                if i > 0 {
                    // 前一个物件虽已提早判定，但在它的起点之前同列仍被锁定。
                    let from = column[i - 1].from;
                    while presses.first().is_some_and(|p| p.from < from) {
                        presses = &presses[1..];
                    }
                }
                // 在判定消耗区间前记录切片边界。计分只看这次实际消费的按键，
                // 保证不重复分配，也不复制录像帧或整列按住区间。
                let lower = note.from as f64 - hit[5];
                while presses.first().is_some_and(|p| f64::from(p.from) < lower) {
                    presses = &presses[1..];
                }
                let before = presses;
                let (result, delta) = stable::judge(note, &mut presses, &hit, replay.frames(), key);
                let used = &before[..before.len() - presses.len()];
                if let Some(builder) = &mut timeline
                    && builder
                        .add_note(note, (key, i), &lane.spans, used, result, &hit)
                        .is_none()
                {
                    timeline = None;
                }
                // 区间末端可能是录像截断时刻，不能拿它当成松键。
                if note.to > last
                    || ((note.to > note.from || result == MISS)
                        && f64::from(last - note.to) <= hit[3])
                {
                    return Ok(None);
                }
                (result, delta, None)
            } else {
                let Some(event) = split::judge(note, next, hold, &mut presses, &hit, stop, key)
                else {
                    return Ok(None);
                };
                if let (Some(builder), Some(id)) = (&mut modern, index)
                    && builder.add(id, key, event, stop.at).is_none()
                {
                    modern = None;
                }
                if hold
                    && modern.is_some()
                    && !replay.original_hit_windows
                    && let Some((mark, border)) = event.release_boundary(note.to, &hit)
                {
                    rounded.push((mark.at, key as u8));
                    possible[border][usize::from(mark.grade as usize > border)] += 1;
                }
                if feedback.enabled() {
                    // 长按头尾分别影响准度。中段断连不参与速度反馈。
                    let mut add = |target, mark: split::Mark, tail: bool| {
                        let Some(order) = mark.order(frames, key, !tail) else {
                            feedback = super::adaptive::Feedback::default();
                            return;
                        };
                        feedback.add(target, mark.at, order, mark.grade == MISS, tail);
                    };
                    add(note.from, event.head, false);
                    if let Some(tail) = event.tail {
                        add(note.to, tail, true);
                    }
                }
                (event.head.grade, event.delta, event.tail.map(|t| t.grade))
            };
            // 旧版长按只有一个合并结果，拖动到长按中间时尚不能算作完成。
            times.add(head, if legacy { note.to } else { note.from });
            if head == MISS {
                misses.push((note.from, key as u8));
            } else if let Some(delta) = delta {
                // 尾判会影响准确率，但不能把松键误差混进按下误差。
                let target = f64::from(note.from);
                sum += replay.real_time(target + delta) - replay.real_time(target);
                samples += 1;
            }
            if let Some(tail) = tail {
                times.add(tail, note.to);
                if tail == MISS {
                    misses.push((note.to, key as u8));
                }
            }
        }
    }
    if times.0.iter().all(Vec::is_empty) {
        return Ok(None);
    }
    ensure!(!cancel.load(Ordering::Relaxed), "已取消按键核对");
    let mut audit = Audit {
        feedback,
        times,
        misses,
        mean_error: (samples > 0).then(|| (sum / f64::from(samples)) as f32),
        ..Default::default()
    };
    // 到这里每个按键和物件的归属已独立确定。六档不符不启动规则集。
    // 只有临界松键都不涉及 Miss 时，才对已经排定的按键单独核对连击。
    // 只有纯 Rust 的盲测需要保留清空结算后的重算结果，用来检查判定的独立性。
    let blind_test = cfg!(test) && client.is_none();
    if !audit.matches(replay) {
        if replay.has_statistics
            && !rounded.is_empty()
            && !audit.feedback.enabled()
            && possibly_rounded(replay, &audit.times, &possible)
            && let Some(builder) = modern.as_mut()
        {
            rounded.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            audit.rounded_tails = Some(RoundedTails {
                markers: rounded.into_boxed_slice(),
                combo: if possible[4] == [0, 0] {
                    builder.combo_only(cancel)?
                } else {
                    Box::default()
                },
            });
        }
        if !blind_test {
            return Ok(audit.rounded_tails.is_some().then_some(audit));
        }
    }
    audit
        .misses
        .sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    // 同一档的结果来自多列，不可直接在逐列写入的时间上二分。
    for row in &mut audit.times.0 {
        ensure!(!cancel.load(Ordering::Relaxed), "已取消按键核对");
        row.sort_unstable_by(f32::total_cmp);
    }
    audit.timeline = if let Some(modern) = modern {
        Some(modern.finish(client, cancel)?)
    } else {
        timeline.and_then(score::Builder::finish)
    };
    ensure!(!cancel.load(Ordering::Relaxed), "已取消按键核对");
    Ok(Some(audit))
}

fn rank(error: f64, hit: &[f64; 6]) -> u8 {
    hit.iter()
        .position(|&limit| error.abs() <= limit)
        .map_or(MISS, |i| i as u8)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn chart(notes: &str) -> Beatmap {
        Beatmap::from_bytes(format!(
            "osu file format v14\n[General]\nMode:3\n[Difficulty]\nCircleSize:4\nOverallDifficulty:5\n[HitObjects]\n{notes}\n"
        ).as_bytes()).unwrap()
    }

    fn simulate(notes: &str, frames: &[(f32, f32)]) -> Option<Audit> {
        let map = chart(notes);
        let cancel = AtomicBool::new(false);
        let r = Replay::test_mania_frames(frames);
        let inputs = super::super::Inputs::new(&map, &[], &r, &cancel).unwrap();
        evaluate(&map, &r, &inputs, None, None, &cancel).unwrap()
    }

    #[test]
    fn chord_progress_tracks_map_time_and_rewinds_without_recounting() {
        // 第一列中的尾判晚于第二列的单点。相同时刻的和弦应一起出现。
        let map = chart("64,192,1000,128,0,1800:0:0:0:0:\n192,192,1000,1,0\n192,192,1400,1,0");
        let cancel = AtomicBool::new(false);
        for (legacy, total) in [(false, 4), (true, 3)] {
            let mut r = Replay::test_mania_frames(&[
                (1000., 3.),
                (1040., 1.),
                (1400., 3.),
                (1450., 1.),
                (1800., 0.),
                (2200., 0.),
            ]);
            r.is_lazer = !legacy;
            r.recorded.perfect = total;
            let input = super::super::Inputs::new(&map, &[], &r, &cancel).unwrap();
            let count = |t| {
                let (bins, all) = input.progress(t).unwrap();
                assert_eq!(all, total);
                bins[0]
            };
            assert_eq!(count(999.), 0);
            assert_eq!(count(1000.), total - 2);
            assert_eq!(count(1800.), total);
            assert_eq!(count(1520.), total - 1);
            assert_eq!(count(1200.), total - 2);
            r.recorded.perfect = 0;
            let unverified = super::super::Inputs::new(&map, &[], &r, &cancel).unwrap();
            assert!(unverified.progress(2000.).is_none());
        }
    }

    #[test]
    fn dual_stage_layout_only_labels_known_native_columns() {
        let mut map = chart("511,192,1000,1,0");
        let flag = AtomicBool::new(false);
        for (cs, keys, known) in [
            (4.5, 4, true),
            (10., 10, true),
            (11., 11, false),
            (12., 12, true),
            (17., 17, false),
            (18., 18, true),
            (20., 20, false),
            (4., 6, false),
        ] {
            map.circle_size = cs;
            let key = (1u32 << (keys - 1)) as f32;
            let mut r = Replay::test_mania_frames(&[(1000., key), (1100., 0.), (1300., 0.)]);
            r.recorded.perfect = 1;
            let input = super::super::Inputs::new(&map, &[], &r, &flag).unwrap();
            assert_eq!(input.lanes.len(), keys);
            assert!(input.lanes[keys - 1].at(1010., 0.).0);
            assert_eq!(input.reference.is_some(), known, "CS {cs}");
            assert_eq!(input.checked, known);
        }
    }

    #[test]
    fn mapped_columns_change_the_reference_but_not_the_original_keys() {
        let map = chart("64,192,1000,128,0,1500:0:0:0:0:\n448,192,1800,1,0");
        let flag = AtomicBool::new(false);
        for (setting, a, b) in [
            (json!({"acronym":"MR"}), 3usize, 0usize),
            (json!({"acronym":"RD","settings":{"seed":42}}), 2, 0),
        ] {
            let mut r = Replay::test_mania_frames(&[
                (1000., (1u32 << a) as f32),
                (1500., 0.),
                (1800., (1u32 << b) as f32),
                (2100., 0.),
            ]);
            r.recorded.perfect = 3;
            r.mods = vec![setting];
            let input = super::super::Inputs::new(&map, &[], &r, &flag).unwrap();
            assert!(input.checked);
            assert!(input.lanes[a].at(1200., 0.).0);
            assert!(input.lanes[b].at(1800., 0.).0);
            assert_eq!(input.reference.as_ref().unwrap().coverage, Some(100.));
            r.mods = vec![json!({"acronym":"RD"})];
            let unknown = super::super::Inputs::new(&map, &[], &r, &flag).unwrap();
            assert_eq!(unknown.lanes, input.lanes);
            assert!(unknown.reference.is_none() && !unknown.checked);
        }
    }

    #[test]
    fn mania_difficulty_adjust_uses_its_own_extended_range() {
        assert_eq!(
            windows(15., false, 1.),
            [8.5, 19.5, 52.5, 82.5, 106.5, 143.5]
        );
        assert_eq!(
            windows(-15., false, 1.),
            [31.5, 109.5, 142.5, 172.5, 196.5, 233.5]
        );
        assert_eq!(windows(15., true, 1.), windows(10., true, 1.));
        let map = chart("64,192,1000,1,0");
        let flag = AtomicBool::new(false);
        let mut r = Replay::test_mania_frames(&[(1010., 1.), (1070., 0.), (1300., 0.)]);
        r.mods = vec![
            json!({"acronym":"DA","settings":{"extended_limits":true,"overall_difficulty":15}}),
        ];
        r.recorded.great = 1;
        assert!(
            super::super::Inputs::new(&map, &[], &r, &flag)
                .unwrap()
                .checked
        );
        r.mods[0]["settings"]["extended_limits"] = json!(false);
        assert!(
            !super::super::Inputs::new(&map, &[], &r, &flag)
                .unwrap()
                .checked
        );
    }

    #[test]
    fn inclusive_windows_and_classic_max() {
        assert_eq!(
            windows(5., false, 1.),
            [19.5, 49.5, 82.5, 112.5, 136.5, 173.5]
        );
        assert_eq!(
            windows(10., true, 1.),
            [16.5, 34.5, 67.5, 97.5, 121.5, 158.5]
        );
        for (rank, delta) in [19., -20., 50., -83., 113., -137.].into_iter().enumerate() {
            let result = simulate("64,192,1000,1,0", &[(1000. + delta, 1.)]).unwrap();
            assert_eq!(result.times.counts()[rank], 1);
            assert_eq!(result.mean_error, (rank < 5).then_some(delta));
        }
    }

    #[test]
    fn clock_and_difficulty_mods_scale_before_rounding_but_display_real_milliseconds() {
        let map = chart("64,192,1000,128,0,2000:0:0:0:0:");
        let flag = AtomicBool::new(false);
        for (name, speed, delta) in [
            ("DT", 1.5, 29.),
            ("NC", 1.5, 29.),
            ("HT", 0.75, 14.),
            ("DC", 0.75, 14.),
            ("HR", 1., 13.),
            ("EZ", 1., 27.),
        ] {
            let mut r =
                Replay::test_mania_frames(&[(1000. + delta, 1.), (2000. + delta, 0.), (2500., 0.)]);
            r.clock_rate = speed;
            r.mods = vec![serde_json::json!({"acronym":name})];
            r.recorded.perfect = 2;
            let result = super::super::Inputs::new(&map, &[], &r, &flag).unwrap();
            assert!(result.checked, "{name}");
            assert!((result.mean.unwrap() - delta / speed).abs() < 1e-4);
        }
        let mut r = Replay::test_mania_frames(&[(1020., 1.), (2000., 0.), (2500., 0.)]);
        r.mods = vec![serde_json::json!({"acronym":"WU"})];
        r.recorded.great = 1;
        r.recorded.perfect = 1;
        assert!(
            !super::super::Inputs::new(&map, &[], &r, &flag)
                .unwrap()
                .checked
        );
    }

    #[test]
    fn stable_single_boundaries_apply_difficulty_mods_and_exclude_late_ok() {
        // 对照 ppy/osu 的 TestSceneLegacyReplayPlayback，包括未通过
        // lazer 回放兼容层覆盖的 stable 晚按右开边界。
        // https://github.com/ppy/osu/blob/master/osu.Game.Rulesets.Mania.Tests/TestSceneLegacyReplayPlayback.cs
        let mut map = chart("64,192,1000,1,0");
        let cancel = AtomicBool::new(false);
        for (name, od, rate, limits) in [
            ("HR", 5., 1., [11, 35, 58, 80, 97]),
            ("HR", 9.3, 1., [11, 25, 49, 70, 87]),
            ("EZ", 5., 1., [22, 68, 114, 156, 190]),
            ("SV2", 5., 1., [19, 49, 82, 112, 136]),
            ("SV2", 9.3, 1., [14, 36, 69, 99, 123]),
            ("DT", 5., 1.5, [24, 73, 123, 168, 204]),
            ("HT", 5., 0.75, [12, 36, 61, 84, 102]),
        ] {
            map.overall_difficulty = od;
            let grade = |delta: i32| {
                let at = (1000 + delta) as f32;
                let mut r = Replay::test_mania_frames(&[(at, 1.), (at + 20., 0.), (1700., 0.)]);
                r.is_lazer = false;
                r.clock_rate = rate;
                r.mods = vec![json!({"acronym":name})];
                let input = super::super::Inputs::new(&map, &[], &r, &cancel).unwrap();
                let a = evaluate(&map, &r, &input, None, None, &cancel)
                    .unwrap()
                    .unwrap();
                a.times
                    .counts()
                    .iter()
                    .position(|&count| count == 1)
                    .unwrap()
            };
            for (i, &limit) in limits.iter().enumerate() {
                assert_eq!(grade(-limit), i, "{name} at -{limit}");
                assert_eq!(grade(-limit - 1), i + 1, "{name} before -{limit}");
            }
            assert_eq!(grade(limits[3] - 1), 3);
            assert_eq!(grade(limits[3]), 5);
            assert_eq!(grade(limits[3] + 1), 5);
        }
    }

    #[test]
    fn early_classic_hit_locks_only_the_same_column_until_its_start() {
        let map = chart("64,192,1000,1,0\n512,192,1000,1,0\n64,192,1060,1,0");
        let cancel = AtomicBool::new(false);
        let mut replay = Replay::test_mania_frames(&[
            (970., 1.),
            (975., 0.),
            (980., 9.),
            (995., 8.),
            (1060., 9.),
            (1300., 0.),
        ]);
        replay.is_lazer = false;
        let inputs = super::super::Inputs::new(&map, &[], &replay, &cancel).unwrap();
        let result = evaluate(&map, &replay, &inputs, None, None, &cancel)
            .unwrap()
            .unwrap();
        assert_eq!(result.times.counts(), [1, 2, 0, 0, 0, 0]);
    }

    #[test]
    fn independent_chords_note_lock_and_held_keys() {
        let notes = "64,192,1000,1,0\n512,192,1000,1,0\n64,192,1080,1,0\n64,192,1190,1,0";
        let result =
            simulate(notes, &[(1000., 8.), (1080., 9.), (1190., 9.), (1400., 0.)]).unwrap();
        assert_eq!(result.times.counts(), [2, 0, 0, 0, 0, 2]);
        assert_eq!(result.misses, [(1000., 0), (1190., 0)]);
        assert_eq!(result.mean_error, Some(0.));
        let repeated = simulate(
            "64,192,1000,1,0\n64,192,1080,1,0",
            &[(1000., 1.), (1000., 0.), (1000., 1.)],
        )
        .unwrap();
        assert_eq!(repeated.times.counts(), [1, 0, 1, 0, 0, 0]);
    }

    #[test]
    fn lazer_hold_counts_both_ends_and_only_measures_press_offset() {
        let note = "64,192,1000,128,0,2000:0:0:0:0:";
        for (delay, rank) in [
            (29., 0),
            (30., 1),
            (74., 1),
            (75., 2),
            (169., 4),
            (204., 4),
            (205., 5),
        ] {
            let a = simulate(note, &[(1005., 1.), (2000. + delay, 0.), (2500., 0.)]).unwrap();
            let mut expected = [0; 6];
            expected[0] += 1;
            expected[rank] += 1;
            assert_eq!(a.times.counts(), expected, "delay={delay}");
            assert_eq!(a.mean_error, Some(5.));
            assert_eq!(a.misses.contains(&(2000., 0)), rank == 5);
        }
        assert!(simulate(note, &[(1000., 1.), (2050., 1.)]).is_none());
        let overheld = simulate(note, &[(1000., 1.), (2500., 1.)]).unwrap();
        assert_eq!(overheld.misses, [(2000., 0)]);
    }

    #[test]
    fn lazer_hold_body_break_or_missing_head_caps_the_tail_without_a_fake_miss() {
        let note = "64,192,1000,128,0,2000:0:0:0:0:";
        let broken = simulate(
            note,
            &[
                (1000., 1.),
                (1300., 0.),
                (1700., 1.),
                (2000., 0.),
                (2500., 0.),
            ],
        )
        .unwrap();
        assert_eq!(broken.times.counts(), [1, 0, 0, 0, 1, 0]);
        assert!(broken.misses.is_empty());
        let late = simulate(note, &[(1650., 1.), (2000., 0.), (2500., 0.)]).unwrap();
        assert_eq!(late.times.counts(), [0, 0, 0, 0, 1, 1]);
        assert_eq!(late.misses, [(1000., 0)]);
        assert_eq!(late.mean_error, None);
        let early = simulate(
            note,
            &[
                (1000., 1.),
                (1770., 0.),
                (1950., 1.),
                (2000., 0.),
                (2500., 0.),
            ],
        )
        .unwrap();
        assert_eq!(early.times.counts(), [1, 0, 0, 0, 0, 1]);
        assert_eq!(early.misses, [(2000., 0)]);
        let overlap = format!("{note}\n64,192,2050,1,0");
        let prior = simulate(
            &overlap,
            &[
                (1000., 1.),
                (1500., 0.),
                (1920., 1.),
                (2000., 0.),
                (2500., 0.),
            ],
        )
        .unwrap();
        assert_eq!(prior.times.counts(), [1, 0, 0, 0, 1, 1]);
        assert_eq!(prior.misses, [(2000., 0)]);
    }

    #[test]
    fn unplayed_tail_holds_foreign_columns_and_cancel_are_unknown() {
        let note = "64,192,1000,1,0";
        assert!(simulate(note, &[(980., 0.)]).is_none());
        assert!(simulate(note, &[(1000., 16.)]).is_none());
        assert!(simulate("64,192,1000,128,0,1100:0:0:0:0:", &[(1000., 1.)]).is_none());
        let r = Replay::test_mania_frames(&[(980., 0.)]);
        assert!(super::super::Inputs::new(&chart(note), &[], &r, &AtomicBool::new(true)).is_err());
    }
}
