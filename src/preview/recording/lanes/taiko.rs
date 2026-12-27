//! 鼓面与鼓边各对应左右两只手。核对的是大、小鼓点的准确率判定，
//! 不从末尾成绩倒推敲击时间，也不把双打加分算成第二个判定。
mod legacy;
mod rolls;
use super::scoring::{Kind, Trace};
use super::{Audit, Beatmap, Held, Inputs, Reference, Replay, converted_chart, mask};
use anyhow::{Result, ensure};
pub(crate) use rolls::Drums;
use rosu_map::section::hit_objects::{HitObjectKind, hit_samples::HitSoundType};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Copy)]
struct Hit {
    // 转谱生成的鼓点会有小数毫秒，判定后再收窄到 UI 时间轴使用的 f32。
    at: f64,
    rim: bool,
    strong: bool,
}

impl Hit {
    fn new(time: f64, sound: HitSoundType) -> Self {
        Self {
            at: time,
            rim: sound.has_flag(HitSoundType::CLAP | HitSoundType::WHISTLE),
            strong: sound.has_flag(HitSoundType::FINISH),
        }
    }
    fn lane(self) -> u8 {
        u8::from(!self.rim)
    }
}

// 大鼓面的第二击和大鼓边的第二击各自独立。即使两击之间还有别的鼓点，
// 资格也只取决于第一只手是否一直按住、另一只手是否在 30 ms 内击打。
#[derive(Clone, Copy)]
struct Strong {
    at: f32,
    target: f32,
    first: u32,
    released: bool,
}

// ppy/osu TaikoHitWindows 与标准模式同时改为向下取整后减半毫秒。
fn windows(od: f64, continuous: bool) -> [f64; 3] {
    let ok = if od <= 5. {
        120. - 8. * od
    } else {
        110. - 6. * od
    };
    let miss = if od <= 5. {
        135. - 8. * od
    } else {
        120. - 5. * od
    };
    [50. - 3. * od, ok, miss].map(|v| if continuous { v } else { v.floor() - 0.5 })
}

fn difficulty(od: f32, replay: &Replay) -> Option<f64> {
    if !(0.0..=10.).contains(&od) || !(0.5..=2.).contains(&replay.clock_rate) {
        return None;
    }
    let mut adjusted = None;
    for m in &replay.mods {
        let value = match m["acronym"].as_str()? {
            "WU" | "WD" if replay.is_lazer && replay.is_variable() => continue,
            "AS" if replay.is_lazer => continue,
            "CL" | "NM" | "NF" | "HD" | "FL" | "SD" | "PF" | "HT" | "DC" | "DT" | "NC" => continue,
            "HR" => (od * 1.4).min(10.),
            "EZ" => od * 0.5,
            "DA" if replay.is_lazer => {
                super::da_value(&m["settings"], "overall_difficulty", od, 0.0..=11.0)?
            }
            _ => return None,
        };
        if adjusted.replace(value).is_some() {
            return None;
        }
    }
    Some(adjusted.unwrap_or(od).into())
}

fn notes(
    map: &Beatmap,
    raw: &[u8],
    replay: &Replay,
    cancel: &AtomicBool,
) -> Option<(Vec<Hit>, Drums)> {
    let mut hits = Vec::new();
    let converted = match map.mode as u8 {
        0 => Some(converted_chart(raw, replay, cancel)?),
        1 => None,
        _ => return None,
    };
    let drums = Drums::new(map, converted.as_ref(), cancel)?;
    if let Some(chart) = converted {
        for (i, (obj, sound)) in chart.hit_objects.iter().zip(&chart.hit_sounds).enumerate() {
            if i.is_multiple_of(2048) && cancel.load(Ordering::Relaxed) {
                return None;
            }
            if obj.is_circle() {
                hits.push(Hit::new(obj.start_time, *sound));
            }
        }
    } else {
        for (i, obj) in map.hit_objects.iter().enumerate() {
            if i.is_multiple_of(2048) && cancel.load(Ordering::Relaxed) {
                return None;
            }
            if matches!(obj.kind, HitObjectKind::Circle(_)) {
                hits.push(Hit::new(
                    obj.start_time,
                    HitSoundType::from(obj.samples.as_slice()),
                ));
            }
        }
    }
    if hits.iter().any(|h| !h.at.is_finite()) || hits.windows(2).any(|p| p[0].at >= p[1].at) {
        return None;
    }
    Some((hits, drums))
}

/// 同一毫秒只能分发一次普通鼓点输入。前一鼓点的成功窗口已经完全
/// 结束时，它的超时先于后一鼓点的命中。其他同毫秒混合结果保留未知。
fn ordered_combo(notes: &[super::scoring::Event], ok: f64) -> bool {
    notes.windows(2).all(|pair| {
        let [a, b] = [pair[0], pair[1]];
        a.at != b.at
            || (a.kind == Kind::TaikoMiss) == (b.kind == Kind::TaikoMiss)
            || a.kind == Kind::TaikoMiss
                && a.target < b.target
                && f64::from(a.at - a.target) - 0.5 > ok
    })
}

pub(super) fn evaluate(
    map: &Beatmap,
    raw: &[u8],
    replay: &Replay,
    input: &mut Inputs,
    cancel: &AtomicBool,
) -> Result<Option<Audit>> {
    ensure!(!cancel.load(Ordering::Acquire), "已取消鼓点核对");
    if input.converted && (replay.is_variable() || replay.mods.iter().any(|m| m["acronym"] == "AS"))
    {
        return Ok(None);
    }
    let Some(od) = difficulty(map.overall_difficulty, replay) else {
        return Ok(None);
    };
    let Some((hits, drums)) = notes(map, raw, replay, cancel) else {
        ensure!(!cancel.load(Ordering::Relaxed), "已取消鼓点核对");
        return Ok(None);
    };
    input.drums = drums;
    let until = input.until;
    if hits.is_empty() && (!replay.is_lazer || !input.drums.complete_by(until)) {
        return Ok(None);
    }
    // 太鼓的判定和双打窗口均在谱面时间内运算，只有显示给玩家的偏差才换算倍速。
    let continuous = replay.is_lazer && replay.original_hit_windows;
    let [great, ok, miss] = windows(od, continuous);
    if !input.drums.can_route(&hits, ok, miss, replay.is_lazer) {
        return Ok(None);
    }
    // 分母始终使用整张图的普通鼓点数。提前结束只截断事件，不截断谱面。
    let trace = if !replay.is_lazer {
        Some(Trace::new(hits.len()))
    } else if !input.converted && super::scoring::supports_native(replay) {
        let nodes =
            hits.len() + hits.iter().filter(|h| h.strong).count() + input.drums.expanded_nodes();
        Some(Trace::new(hits.len()).with_nodes(nodes))
    } else {
        None
    };
    let mut rolls = rolls::Tracker::new(trace);
    let mut audit = Audit {
        feedback: super::adaptive::Feedback::new(replay),
        ..Default::default()
    };
    let mut sum = 0.;
    let mut next = 0;
    let mut previous = 0;
    let mut handled = None;
    let mut borders = Vec::new();
    // 分别统计可能从 300 降为 150、从 150 升为 300 的临界敲击。
    let mut ambiguous_grades = [0_i64; 2];
    let mut ambiguous_combo = false;
    let mut pending: [Option<Strong>; 2] = [None, None];
    let hit_miss =
        |audit: &mut Audit, rolls: &mut rolls::Tracker, hit: Hit, at: Option<(f32, u32)>| {
            audit.times.add(5, hit.at as f32);
            let deadline = (hit.at + ok).floor() as f32 + 1.;
            let (ms, frame) = at.unwrap_or((deadline, 0));
            // frame=0 表示自动漏击。AS 仍按到期时刻反馈，计分优先用到期后实际录制的
            // 首帧；帧间隔过大时不能把一次超时拖到数秒后的下一次操作。
            let automatic = frame == 0;
            audit.feedback.add(
                hit.at as f32,
                if automatic { deadline } else { ms },
                frame,
                true,
                false,
            );
            let time = if automatic && (replay.sparse_judgements || ms - deadline > 21.) {
                deadline
            } else {
                ms
            };
            rolls.event(time.min(until), hit.at as f32, Kind::TaikoMiss);
            audit.misses.push((hit.at as f32, hit.lane()));
        };
    for (i, f) in replay.frames().iter().enumerate() {
        if f.ms > until {
            break;
        }
        if i.is_multiple_of(2048) {
            ensure!(!cancel.load(Ordering::Relaxed), "已取消鼓点核对");
        }
        let state = mask(f, 1)?;
        let down = state & !previous;
        let released = previous & !state;
        previous = state;
        if released != 0 {
            for entry in pending.iter_mut().flatten() {
                entry.released |= released & entry.first != 0;
            }
        }
        let now = f64::from(f.ms);
        while let Some(hit) = hits.get(next).filter(|hit| now - hit.at > ok) {
            if continuous && down != 0 && now - hit.at - ok < 0.5 {
                ambiguous_combo = true;
            }
            if next.is_multiple_of(2048) {
                ensure!(!cancel.load(Ordering::Relaxed), "已取消鼓点核对");
            }
            hit_miss(&mut audit, &mut rolls, *hit, Some((f.ms, 0)));
            next += 1;
        }
        if down == 0 {
            continue;
        }
        let rim = down & 0b1001 != 0;
        let center = down & 0b0110 != 0;
        // 旧版在 can_route 中已排除与普通判定窗重叠的区间。连打和转盘另按旧版时钟计算。
        let route = if replay.is_lazer {
            rolls.press(&input.drums, f.ms, rim, center)
        } else {
            rolls::Route::Free
        };
        if route != rolls::Route::Free {
            // 两个起始色的模拟若对按键归属有分歧，或同一帧可能还有第二键传给普通鼓点，
            // 此时仅凭总数不能确认具体漏击位置。
            if (route == rolls::Route::Unclear || down.count_ones() > 1)
                && hits.get(next).is_some_and(|hit| hit.at - now <= miss)
            {
                return Ok(None);
            }
            continue;
        }
        let strong = &mut pending[usize::from(rim)];
        if let Some(entry) = *strong
            && f.ms - entry.at <= 30.
            && down == (if rim { 9 } else { 6 }) ^ entry.first
        {
            // DrawableHit.StrongNestedHit：30 ms 边界包含在内，第一击松开即失效。
            // 旧版的松键及取整顺序无法从 .osr 判断，若可能改变下一判定则退回输入图。
            if !replay.is_lazer
                && (entry.released || f.ms - entry.at == 30.)
                && hits
                    .get(next)
                    .is_some_and(|h| h.at - f64::from(f.ms) <= miss)
            {
                return Ok(None);
            }
            *strong = None;
            if !entry.released && (replay.is_lazer || f.ms - entry.at < 30.) {
                rolls.large(f.ms, entry.target, Kind::StrongHit);
                continue;
            }
        }
        if handled == Some(f.ms) {
            continue;
        }
        if let Some(hit) = hits.get(next) {
            let offset = now - hit.at;
            // 原谱的击打时间是整数毫秒，早期连续窗口的实际判定可能在取整的另一侧。
            // 仅标实际敲击的键，不猜同帧双手的顺序，也不将它作为漏击。
            if continuous && !input.converted {
                let grade_edge = hit.rim == rim && (offset.abs() - great).abs() < 0.5;
                let at_miss = (offset + miss).abs() < 0.5;
                let at_ok = (offset.abs() - ok).abs() < 0.5;
                // 早按且敲错颜色时，150 窗内外都是一次漏击。晚按跨过到期线，
                // 前一个目标可能已经超时，此时按键归属仍会影响连击。
                ambiguous_combo |=
                    at_miss || at_ok && (hit.rim == rim || offset > 0.) || down.count_ones() != 1;
                if down.count_ones() == 1 && (at_miss || grade_edge || hit.rim == rim && at_ok) {
                    borders.push((f.ms, down.trailing_zeros() as u8));
                    if grade_edge {
                        ambiguous_grades[usize::from(offset.abs() > great)] += 1;
                    }
                }
            }
            if offset < -miss {
                continue;
            }
            // lazer 的 HitObjectContainer 按起始时间顺序分发，前一鼓点的有效窗口
            // 不会被后一鼓点截断。对旧版重叠窗口及同帧异色不猜测先后。
            if (rim && center)
                || (!replay.is_lazer && hits.get(next + 1).is_some_and(|h| h.at <= f64::from(f.ms)))
            {
                return Ok(None);
            }
            next += 1;
            if hit.rim != rim || offset.abs() > ok {
                hit_miss(&mut audit, &mut rolls, *hit, Some((f.ms, i as u32 + 1)));
            } else {
                audit
                    .feedback
                    .add(hit.at as f32, f.ms, i as u32 + 1, false, false);
                let (grade, kind) = if offset.abs() <= great {
                    (1, Kind::TaikoGreat)
                } else {
                    (3, Kind::TaikoOk)
                };
                audit.times.add(grade, hit.at as f32);
                rolls.event(f.ms, hit.at as f32, kind);
                // 按谱面时间判定。实际经过的时间可能跨越多个倍率档位。
                sum += replay.real_time(now) - replay.real_time(hit.at);
                if hit.strong && down.count_ones() == 2 {
                    rolls.large(f.ms, hit.at as f32, Kind::StrongHit);
                } else if hit.strong {
                    *strong = Some(Strong {
                        at: f.ms,
                        target: hit.at as f32,
                        first: down,
                        released: false,
                    });
                }
            }
            handled = Some(f.ms);
        }
    }
    for (i, hit) in hits[next..].iter().enumerate() {
        if i.is_multiple_of(2048) {
            ensure!(!cancel.load(Ordering::Relaxed), "已取消鼓点核对");
        }
        if f64::from(until) - hit.at <= ok {
            // 未到截止窗口的鼓点仍在等待按键，不计作 Miss。
            break;
        }
        hit_miss(&mut audit, &mut rolls, *hit, None);
    }
    let counts = audit.times.counts();
    let played = counts[1] + counts[3];
    audit.mean_error = (played > 0).then(|| (sum / f64::from(played)) as f32);
    if !audit.matches(replay) {
        // 即使档位不能逐点还原，原生谱面的鼓点位置仍然是确定的。
        // 只在普通鼓点的差异局限于两种成功判定时独立核对连击。
        // 一旦存在可能跨 Miss 的情况，哪怕最高连击碰巧相同也不展示。
        if !borders.is_empty() && replay.has_statistics {
            let r = &replay.recorded;
            let delta = i64::from(counts[1]) - i64::from(r.great);
            if !ambiguous_combo
                && !input.drums.has_sections()
                && !audit.feedback.enabled()
                && !hits.iter().any(|hit| hit.strong)
                && r.miss == counts[5]
                && r.perfect | r.good | r.meh | r.small_bonus | r.large_bonus == 0
                && delta != 0
                && delta == i64::from(r.ok) - i64::from(counts[3])
                && (-ambiguous_grades[1]..=ambiguous_grades[0]).contains(&delta)
                && let Some(notes) = rolls.into_notes()
                && ordered_combo(&notes, ok)
            {
                let changes = notes.iter().map(|n| (n.at, n.kind != Kind::TaikoMiss));
                input.combo_only =
                    super::scoring::collect_combo(changes, replay.max_combo, true, cancel)?;
            }
            input.borders = borders.into_boxed_slice();
            input.reference = Some(reference(hits, cancel)?);
        }
        return Ok(None);
    }
    if replay.is_lazer {
        audit.score_events = input.drums.finish(rolls, replay);
    } else if let Some(notes) = rolls.into_notes() {
        audit.timeline = legacy::calculate(map, replay, &hits, &input.drums, &notes, cancel)?
            .filter(|history| history.matches(replay));
        if audit.timeline.is_none() {
            let changes = notes.iter().filter_map(|e| match e.kind {
                Kind::TaikoGreat | Kind::TaikoOk => Some((e.at, true)),
                Kind::TaikoMiss => Some((e.at, false)),
                _ => None,
            });
            input.combo_only = super::scoring::checked_combo(changes, replay.max_combo, cancel)?;
        }
    }
    if hits.is_empty() {
        // 纯连打和转盘没有 300/150，必须另有实际奖励可核对，不能凭全零判定认定吻合。
        return Ok(input.drums.through(until).map(|_| audit));
    }
    if played == 0 && counts[5] == 0 {
        return Ok(None);
    }
    input.reference = Some(reference(hits, cancel)?);
    Ok(Some(audit))
}

fn reference(hits: Vec<Hit>, cancel: &AtomicBool) -> Result<Reference> {
    let mut columns = vec![Vec::new(); 4];
    for (i, note) in hits.into_iter().enumerate() {
        if i.is_multiple_of(2048) {
            ensure!(!cancel.load(Ordering::Relaxed), "已取消鼓点核对");
        }
        let lane = usize::from(note.lane());
        let tap = Held {
            from: note.at as f32,
            to: note.at as f32,
        };
        columns[lane].push(tap);
        columns[3 - lane].push(tap);
    }
    Ok(Reference {
        columns,
        holds: 0,
        coverage: None,
        largest: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(
        notes: &str,
        frames: &str,
        [great, ok, small, large]: [u32; 4],
        lazer: bool,
    ) -> (String, Replay) {
        let raw = format!(
            "osu file format v14\n[General]\nMode:1\n[Difficulty]\nOverallDifficulty:5\nSliderMultiplier:1\nSliderTickRate:1\n[TimingPoints]\n0,1000,4,1,0,100,1,0\n[HitObjects]\n{notes}\n"
        );
        let mut bytes = crate::replay::test_frames_osr(&"b".repeat(32), frames);
        bytes[0] = 1;
        let flag = AtomicBool::new(false);
        let mut replay = Replay::for_mode(&bytes, 1, &flag).unwrap();
        replay.is_lazer = lazer;
        replay.recorded.great = great;
        replay.recorded.ok = ok;
        replay.recorded.small_bonus = small;
        replay.recorded.large_bonus = large;
        (raw, replay)
    }

    fn sample(notes: &str, frames: &str, counts: [u32; 4], lazer: bool) -> Inputs {
        let (raw, replay) = fixture(notes, frames, counts, lazer);
        let map = Beatmap::from_bytes(raw.as_bytes()).unwrap();
        Inputs::new(&map, raw.as_bytes(), &replay, &AtomicBool::new(false)).unwrap()
    }

    fn audit(raw: &str, replay: &Replay) -> Option<Audit> {
        let flag = AtomicBool::new(false);
        let map = Beatmap::from_bytes(raw.as_bytes()).unwrap();
        let mut input = Inputs::capture(replay, 4, &flag).unwrap();
        input.converted = map.mode as u8 != replay.mode;
        evaluate(&map, raw.as_bytes(), replay, &mut input, &flag).unwrap()
    }

    #[test]
    fn uncertain_success_grades_can_keep_combo_but_a_miss_boundary_cannot() {
        let notes = "256,192,500,1,0\n256,192,1000,1,2";
        // OD5 连续窗口。第一击早 35 ms，第二击分别晚 35 和 80 ms。
        for (gap, count, peak, eligible) in [
            (550, [1, 1, 0, 0], 2, true),
            (550, [1, 1, 0, 0], 1, false),
            (595, [0, 2, 0, 0], 2, false),
            (550, [1, 1, 1, 0], 2, false),
            (550, [0, 1, 0, 0], 2, false),
        ] {
            let (raw, mut r) = fixture(
                notes,
                &format!("0|0|0|0,465|0|0|1,20|0|0|0,{gap}|0|0|8,30|0|0|0,500|0|0|0,"),
                count,
                true,
            );
            r.version = 30_000_016;
            r.original_hit_windows = true;
            r.sparse_judgements = true;
            r.has_statistics = true;
            r.max_combo = peak;
            let map = Beatmap::from_bytes(raw.as_bytes()).unwrap();
            let data = Inputs::new(&map, raw.as_bytes(), &r, &AtomicBool::new(false)).unwrap();
            assert_eq!(data.borders.len(), 2);
            assert!(!data.checked && data.progress(1600.).is_none() && data.missed.is_empty());
            assert!(data.score_at(1600.).is_none());
            for (at, combo) in [(1600., 2), (464., 0), (465., 1), (1034., 1), (1035., 2)] {
                assert_eq!(
                    data.verified_combo(at),
                    eligible.then_some(combo),
                    "{gap} {count:?} {peak}"
                );
            }
        }
    }

    #[test]
    fn wrong_colour_at_the_early_ok_edge_is_a_miss_on_either_side() {
        for (time, safe) in [(920, true), (1080, false)] {
            let (raw, mut r) = fixture(
                "256,192,500,1,0\n256,192,1000,1,2",
                &format!(
                    "0|0|0|0,465|0|0|1,20|0|0|0,{}|0|0|1,20|0|0|0,500|0|0|0,",
                    time - 485
                ),
                [0, 1, 0, 0],
                true,
            );
            r.version = 30_000_016;
            r.original_hit_windows = true;
            r.sparse_judgements = true;
            r.has_statistics = true;
            r.max_combo = 1;
            r.recorded.miss = 1;
            let map = Beatmap::from_bytes(raw.as_bytes()).unwrap();
            let data = Inputs::new(&map, raw.as_bytes(), &r, &AtomicBool::new(false)).unwrap();
            assert_eq!(data.verified_combo(700.), safe.then_some(1));
            assert_eq!(data.verified_combo(1300.), safe.then_some(0));
            assert!(!data.checked && data.score_at(1300.).is_none());
        }
    }

    #[test]
    fn expired_note_precedes_a_hit_on_the_same_recorded_millisecond() {
        let (raw, mut r) = fixture(
            "256,192,500,1,0\n256,192,1000,1,0\n256,192,1081,1,2",
            "0|0|0|0,465|0|0|1,20|0|0|0,596|0|0|8,30|0|0|0,500|0|0|0,",
            [1, 1, 0, 0],
            true,
        );
        r.version = 30_000_016;
        r.original_hit_windows = true;
        r.sparse_judgements = true;
        r.has_statistics = true;
        r.max_combo = 1;
        r.recorded.miss = 1;
        let map = Beatmap::from_bytes(raw.as_bytes()).unwrap();
        let data = Inputs::new(&map, raw.as_bytes(), &r, &AtomicBool::new(false)).unwrap();
        assert_eq!(data.verified_combo(1080.), Some(1));
        assert_eq!(data.verified_combo(1081.), Some(1));
        assert!(!data.checked && data.score_at(1081.).is_none());
        use super::super::scoring::Event;
        let miss = Event {
            at: 1081.,
            target: 1000.,
            kind: Kind::TaikoMiss,
        };
        let hit = Event {
            at: 1081.,
            target: 1081.,
            kind: Kind::TaikoGreat,
        };
        assert!(ordered_combo(&[miss, hit], 80.));
        assert!(!ordered_combo(&[hit, miss], 80.));
        assert!(!ordered_combo(&[miss, hit], 80.75));
    }

    #[test]
    fn score_events_preserve_input_time_target_and_same_frame_order() {
        use std::fmt::Write;
        let mut frames = String::new();
        let mut previous = 0;
        for (time, keys) in [
            (0, 0),
            (545, 1),
            (550, 0),
            (780, 1),
            (802, 5),
            (810, 0),
            (1000, 10),
            (1010, 0),
            (1240, 2),
            (1250, 0),
            (1579, 0),
            (1583, 0),
            (2009, 1),
            (2010, 0),
            (2490, 4),
            (2500, 0),
            (4020, 1),
            (4030, 0),
            (4135, 2),
            (4150, 0),
            (4500, 0),
        ] {
            write!(frames, "{}|0|0|{keys},", time - previous).unwrap();
            previous = time;
        }
        let notes = concat!(
            "256,192,500,1,0\n256,192,800,1,4\n256,192,1000,1,6\n",
            "256,192,1250,1,0\n256,192,1500,1,2\n",
            "256,192,2000,2,4,L|356:192,1,100\n",
            "256,192,4000,8,0,4250\n256,192,5000,1,0"
        );
        let (raw, mut replay) = fixture(notes, &frames, [2, 1, 2, 5], true);
        replay.recorded.miss = 2;
        let result = audit(&raw, &replay).unwrap();
        assert_eq!(result.misses, [(1250., 1), (1500., 0)]);
        let trace = result.score_events.unwrap();
        let events: Vec<_> = trace
            .events
            .iter()
            .map(|e| (e.at, e.target, e.kind))
            .collect();
        assert_eq!(
            events,
            [
                (545., 500., Kind::TaikoOk),
                (780., 800., Kind::TaikoGreat),
                (802., 800., Kind::StrongHit),
                (1000., 1000., Kind::TaikoGreat),
                (1000., 1000., Kind::StrongHit),
                (1240., 1250., Kind::TaikoMiss),
                (1583., 1500., Kind::TaikoMiss),
                (2009., 2000., Kind::DrumTick),
                (2009., 2000., Kind::StrongTick),
                (2490., 2500., Kind::DrumTick),
                (2490., 2500., Kind::StrongTick),
                (4135., 4000., Kind::Swell),
            ]
        );
        // 最后一枚普通鼓点还没游玩，不可补成 Miss；奖励数错误只撤掉计分。
        replay.recorded.small_bonus = 1;
        let basic = audit(&raw, &replay).unwrap();
        assert!(basic.score_events.is_none());
        assert_eq!(basic.times.counts(), result.times.counts());
    }

    #[test]
    fn score_events_require_native_lazer_and_trustworthy_bonus_counts() {
        let (raw, mut replay) = fixture(
            "256,192,500,1,0\n256,192,1000,1,0",
            "0|0|0|0,500|0|0|1,5|0|0|0,1095|0|0|0,",
            [1, 0, 0, 0],
            true,
        );
        replay.recorded.miss = 1;
        replay.version = 30_000_017;
        let trace = audit(&raw, &replay).unwrap().score_events.unwrap();
        assert_eq!(trace.events.len(), 2);
        assert_eq!(trace.events[1].at, 1080.);
        assert_eq!(trace.events[1].kind, Kind::TaikoMiss);
        assert!(
            audit(&raw.replace("Mode:1", "Mode:0"), &replay)
                .unwrap()
                .score_events
                .is_none()
        );
        replay.version -= 1;
        assert!(audit(&raw, &replay).unwrap().score_events.is_some());
        replay.version -= 1;
        assert!(audit(&raw, &replay).unwrap().score_events.is_none());
        replay.version += 2;
        replay.is_lazer = false;
        assert!(audit(&raw, &replay).unwrap().score_events.is_none());
        let (raw, replay) = fixture(
            "256,192,1000,8,0,1300\n256,192,1500,1,0",
            "0|0|0|0,1000|0|0|3,10|0|0|0,280|0|0|1,10|0|0|0,200|0|0|1,150|0|0|0,",
            [1, 0, 0, 0],
            true,
        );
        assert!(audit(&raw, &replay).unwrap().score_events.is_none());
        let (raw, replay) = fixture(
            "256,192,1000,2,0,L|356:192,1,100",
            "0|0|0|0,1005|0|0|1,1000|0|0|0,",
            [0, 0, 1, 0],
            true,
        );
        let trace = audit(&raw, &replay).unwrap().score_events.unwrap();
        assert_eq!(trace.events.len(), 1);
        assert_eq!(trace.events[0].kind, Kind::DrumTick);
    }

    // https://github.com/ppy/osu/blob/master/osu.Game.Rulesets.Taiko.Tests/Judgements/TestSceneSwellJudgements.cs#L196-L264
    #[test]
    fn hit_or_missed_swell_does_not_block_the_following_hit() {
        let notes = "256,192,1000,8,0,1100\n256,192,1150,1,0";
        let completed = "0|0|0|0,1000|0|0|2,150|0|0|4,200|0|0|0,";
        let hit = sample(notes, completed, [1, 0, 0, 1], true);
        assert!(hit.checked && hit.missed.is_empty());
        assert_eq!(hit.mean, Some(0.));
        assert_eq!(hit.drums.through(1000.), Some((0, 1)));
        let missed = sample(notes, "0|0|0|0,1150|0|0|4,200|0|0|0,", [1, 0, 0, 0], true);
        assert!(missed.checked && missed.missed.is_empty());
        assert_eq!(missed.mean, Some(0.));
        assert!(missed.drums.through(1150.).is_none());
        // 1080ms 还在转盘区间内。已完成则交给普通音符，未完成则先消耗在转盘上。
        let early = sample(
            notes,
            "0|0|0|0,1000|0|0|2,80|0|0|4,300|0|0|0,",
            [0, 1, 0, 1],
            true,
        );
        assert!(early.checked);
        assert_eq!(early.mean, Some(-70.));
        let busy = sample(
            notes,
            "0|0|0|0,1080|0|0|2,70|0|0|4,200|0|0|0,",
            [1, 0, 0, 1],
            true,
        );
        assert!(busy.checked);
        assert_eq!(busy.mean, Some(0.));
        assert_eq!(busy.drums.through(1080.), Some((0, 1)));
        assert!(!sample(notes, completed, [1, 0, 0, 1], false).checked);
    }

    #[test]
    fn ambiguous_swell_changes_neither_recorded_keys_nor_next_hit() {
        let frames = "0|0|0|0,1000|0|0|3,10|0|0|0,280|0|0|1,10|0|0|0,50|0|0|1,150|0|0|0,";
        let data = sample(
            "256,192,1000,8,0,1300\n256,192,1350,1,0",
            frames,
            [1, 0, 0, 1],
            true,
        );
        assert_eq!(data.total, 4);
        assert!(!data.checked && data.reference.is_none() && data.missed.is_empty());
        assert!(data.drums.has_sections() && data.drums.through(1500.).is_none());
        // 后一个鼓点远离转盘时，颜色不明仅影响奖励，普通鼓点仍可核对。
        let separate = sample(
            "256,192,1000,8,0,1300\n256,192,1500,1,0",
            "0|0|0|0,1000|0|0|3,10|0|0|0,280|0|0|1,10|0|0|0,200|0|0|1,150|0|0|0,",
            [1, 0, 0, 1],
            true,
        );
        assert!(separate.checked && separate.drums.through(1500.).is_none());
    }

    // https://github.com/ppy/osu/blob/master/osu.Game.Rulesets.Taiko.Tests/Judgements/TestSceneDrumRollJudgements.cs#L125-L204
    #[test]
    fn strong_roll_needs_only_one_hand_and_nonempty_verified_bonuses() {
        let roll = "256,192,1000,2,4,L|356:192,1,100";
        for key in [1, 5] {
            let frames = format!(
                "0|0|0|0,1000|0|0|{key},1|0|0|0,{}",
                format!("249|0|0|{key},1|0|0|0,").repeat(4)
            );
            let data = sample(roll, &frames, [0, 0, 5, 5], true);
            assert!(data.checked && data.missed.is_empty() && data.mean.is_none());
            assert_eq!(data.drums.through(2000.), Some((5, 5)));
            assert_eq!(data.drums.through(1249.), Some((1, 1)));
            assert!(!sample(roll, &frames, [0, 0, 5, 4], true).checked);
        }
        assert!(!sample(roll, "0|0|0|0,2200|0|0|0,", [0; 4], true).checked);
        let partial = sample(roll, "0|0|0|0,1000|0|0|1,1|0|0|0,", [0, 0, 1, 1], true);
        assert!(!partial.checked && partial.drums.through(1200.).is_none());
    }

    // https://github.com/ppy/osu/blob/master/osu.Game.Rulesets.Taiko/Objects/Drawables/DrawableDrumRollTick.cs#L54-L67
    #[test]
    fn only_an_unjudged_roll_tick_can_consume_the_following_early_hit() {
        let map = "256,192,1000,2,0,L|356:192,1,100\n256,192,2150,1,0";
        // 尾刻度的有效区间是 1875–2125 ms，2100 同时也在后续鼓点的 150 窗内。
        let free = sample(
            map,
            "0|0|0|0,2000|0|0|1,1|0|0|0,99|0|0|4,200|0|0|0,",
            [0, 1, 1, 0],
            true,
        );
        assert!(free.checked);
        assert_eq!(free.mean, Some(-50.));
        assert_eq!(free.drums.through(2000.), Some((1, 0)));
        let claimed = sample(
            map,
            "0|0|0|0,2100|0|0|1,50|0|0|4,200|0|0|0,",
            [1, 0, 1, 0],
            true,
        );
        assert!(claimed.checked);
        assert_eq!(claimed.mean, Some(0.));
        assert_eq!(claimed.drums.through(2100.), Some((1, 0)));
    }
}
