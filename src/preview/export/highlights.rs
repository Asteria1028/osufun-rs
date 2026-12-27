//! 精彩片段根据当前回放实际记录选取。窗口使用原局真实毫秒，返回值仍按谱面毫秒定位。
use super::{Clip, Snapshot};
use crate::{
    preview::recording::{
        judgement::{Event, Grade, Part},
        pp::PpTimeline,
    },
    replay::Replay,
};
use anyhow::{Result, ensure};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Debug)]
pub(crate) struct Highlight {
    pub label: &'static str,
    pub note: String,
    pub clip: Clip,
    pub focus: f32,
}

struct Timeline<'a> {
    replay: &'a Replay,
    end: f32,
    cancel: &'a AtomicBool,
}

impl Timeline<'_> {
    fn check(&self, i: usize) -> Result<()> {
        if i.is_multiple_of(1024) {
            ensure!(!self.cancel.load(Ordering::Acquire), "已取消精彩片段分析");
        }
        Ok(())
    }

    fn real(&self, ms: f32) -> f64 {
        self.replay.real_time(ms.into())
    }

    fn map(&self, at: f64) -> f32 {
        (self.replay.map_time(at) as f32).clamp(0., self.end)
    }

    /// 在首尾处平移窗口，保留失误前的铺垫或救回后的节奏。
    fn clip(&self, focus: f32, before: f64, length: f64) -> Clip {
        let first = self.real(0.);
        let last = self.real(self.end);
        let length = length.min(last - first);
        let start = (self.real(focus) - before).clamp(first, (last - length).max(first));
        Clip {
            start: self.map(start),
            end: self.map(start + length),
        }
    }
}

pub(crate) fn personal_best(
    input: &Snapshot,
    before: u64,
    current: u64,
    cancel: &AtomicBool,
) -> Option<Highlight> {
    let t = &input.track;
    let end = t.data.last_ms.min(input.chart.duration);
    // 本机版本的原始分数、重演分数和历史标准分一致时才标注刷新时间。
    if cancel.load(Ordering::Acquire)
        || !t.data.is_lazer
        || current <= before
        || current != t.data.score
        || t.score.at(end) != Some(current)
    {
        return None;
    }
    let focus = t.score.first_above(before)?.clamp(0., end);
    let tl = Timeline {
        replay: &t.data,
        end,
        cancel,
    };
    Some(Highlight {
        label: "刷新本机最佳",
        note: format!(
            "超过此前同账号、同版本最高通过分 {before}，本局提高 {} 分。",
            current - before
        ),
        clip: tl.clip(focus, 13000., 18000.),
        focus,
    })
}

pub(crate) fn suggest(
    input: &Snapshot,
    pp: Option<&PpTimeline>,
    cancel: &AtomicBool,
) -> Result<Vec<Highlight>> {
    let track = &input.track;
    let j = &track.judgements;
    let end = input.chart.duration.min(track.data.last_ms);
    let t = Timeline {
        replay: &track.data,
        end,
        cancel,
    };
    t.check(0)?;
    if end <= 0. || t.real(end) - t.real(0.) < 10_000. {
        return Ok(Vec::new());
    }
    let events = &j.events
        [j.events.partition_point(|e| e.ms < 0.)..j.events.partition_point(|e| e.ms <= end)];
    if events.is_empty() {
        return Ok(Vec::new());
    }
    let mut list = Vec::with_capacity(5);
    let mut add = |item: Option<Highlight>| {
        if let Some(item) = item
            && !list.iter().any(|h: &Highlight| h.clip == item.clip)
        {
            list.push(item);
        }
    };
    add(longest(&t, events, |ms| j.at(ms).max_combo));
    add(dense(&t, events)?);
    add(rescue(&t, events, track.data.health())?);
    // 早退时录像末帧不等于谱面结束。最后物件的前缀最大结束时间涵盖跨越尾部的长滑条。
    if let [first, .., last] = input.chart.notes.as_slice() {
        add(ending(&t, events, first.start, last.latest_end)?);
    }
    if let Some(pp) = pp.filter(|p| p.peak().is_some()) {
        add(growth(&t, events, |ms| pp.at(ms))?);
    }
    t.check(0)?;
    Ok(list)
}

fn longest(
    t: &Timeline<'_>,
    events: &[Event],
    max_combo: impl Fn(f32) -> u32,
) -> Option<Highlight> {
    // 最高连击是单调前缀，只查第一次达到该值的时刻。同毫秒内先达峰再断连也能定位。
    let maximum = max_combo(t.end);
    let index = events.partition_point(|e| max_combo(e.ms) < maximum);
    let peak = events.get(index)?;
    (maximum >= 30 && t.real(peak.ms) - t.real(events.first()?.ms) >= 3000.).then(|| Highlight {
        label: "最长连击",
        note: format!("首次达到本局最高 {maximum} 连击"),
        clip: t.clip(peak.ms, 14_000., 17_000.),
        focus: peak.ms,
    })
}

fn attack(e: &Event) -> bool {
    matches!(e.part, Part::Circle | Part::Head)
}

fn lost(e: &Event) -> bool {
    matches!(e.result, Grade::Miss | Grade::Drop)
}

fn dense(t: &Timeline<'_>, events: &[Event]) -> Result<Option<Highlight>> {
    // 按每个起始时刻滑动 12 秒，左右指针只向前。一次滑条只把头部算作一次击打，
    // 但刻度、折返或尾判丢失都会令窗口失去“全连”资格。
    const SPAN: f64 = 12_000.;
    if t.real(t.end) - t.real(0.) < SPAN {
        return Ok(None);
    }
    let (mut left, mut right) = (0, 0);
    let (mut attacks, mut errors) = (0usize, 0usize);
    let (mut peak, mut clean, mut at) = (0usize, 0usize, 0.);
    let mut last_attack = 0.;
    let last_start = t.real(t.end) - SPAN;
    while left < events.len() {
        t.check(left)?;
        let ms = events[left].ms;
        let start = t.real(ms.max(0.)).min(last_start);
        let finish = t.map(start + SPAN);
        while right < events.len() && events[right].ms <= finish {
            t.check(right)?;
            if attack(&events[right]) {
                attacks += 1;
                last_attack = events[right].ms;
            }
            errors += usize::from(lost(&events[right]));
            right += 1;
        }
        peak = peak.max(attacks);
        if errors == 0 && attacks > clean && t.real(last_attack) - start >= SPAN / 2. {
            clean = attacks;
            at = start;
        }
        if start >= last_start {
            break;
        }
        // 同一毫秒不能挑着只取命中的那几个节点。
        while left < right && events[left].ms == ms {
            t.check(left)?;
            attacks -= usize::from(attack(&events[left]));
            errors -= usize::from(lost(&events[left]));
            left += 1;
        }
    }
    // 至少每秒五次击打，并达到本局峰值密度的八成，避免将稀疏过渡段标为难段。
    Ok((clean >= 60 && clean * 5 >= peak * 4).then(|| Highlight {
        label: "难段全连",
        note: format!("12 秒内命中 {clean} 个圆圈和滑条头，无漏击或掉点"),
        clip: Clip {
            start: t.map(at),
            end: t.map(at + SPAN),
        },
        focus: t.map(at + SPAN / 2.),
    }))
}

fn rescue(t: &Timeline<'_>, events: &[Event], health: &[(f32, f32)]) -> Result<Option<Highlight>> {
    let (mut cursor, mut hits) = (0usize, 0usize);
    let mut low: Option<(f32, f32, usize)> = None;
    let mut best = None;
    let mut rise = 0.;
    for (i, &(ms, hp)) in health.iter().enumerate() {
        t.check(i)?;
        if ms > t.end {
            break;
        }
        if ms < 0. {
            continue;
        }
        while cursor < events.len() && events[cursor].ms <= ms {
            t.check(cursor)?;
            hits += usize::from(attack(&events[cursor]) && !lost(&events[cursor]));
            cursor += 1;
        }
        if hp == 0. || low.is_some_and(|(start, _, _)| t.real(ms) - t.real(start) > 12_000.) {
            low = None;
        }
        if hp > 0. && hp <= 0.15 && low.is_none_or(|(_, v, _)| hp <= v) {
            low = Some((ms, hp, hits));
        }
        let Some((start, minimum, before)) = low else {
            continue;
        };
        let span = t.real(ms) - t.real(start);
        // 用实际记录的低点和恢复点，排除空白休息段或同一时间的重复采样。
        if hp >= 0.55 && hp - minimum > rise && hits - before >= 4 && span >= 800. {
            rise = hp - minimum;
            best = Some((start, minimum, hp, span));
        }
    }
    Ok(best.map(|(focus, min, max, span)| Highlight {
        label: "极限救回",
        note: format!(
            "血量在 {:.1} 秒内从 {:.0}% 回升到 {:.0}%",
            span / 1000.,
            min * 100.,
            max * 100.
        ),
        clip: t.clip(focus, 4000., (span + 7000.).max(12_000.)),
        focus,
    }))
}

fn ending(t: &Timeline<'_>, events: &[Event], first: f32, last: f32) -> Result<Option<Highlight>> {
    let length = t.real(last) - t.real(first);
    if length < 20_000. {
        return Ok(None);
    }
    let window = (length * 0.15).min(12_000.);
    let mut candidate = None;
    for (i, e) in events.iter().rev().enumerate() {
        t.check(i)?;
        let distance = (t.real(last) - t.real(e.ms)).max(0.);
        if distance > window {
            break;
        }
        if lost(e) {
            candidate = Some((events.len() - i - 1, distance));
        }
    }
    if let Some((index, distance)) = candidate {
        let e = &events[index];
        // 连续失误只取第一处，且之前必须有实际命中，排除挂着不打的整段空输入。
        let mut hits = 0;
        for (i, prior) in events[..index].iter().rev().enumerate() {
            t.check(i)?;
            if t.real(e.ms) - t.real(prior.ms) > 10_000. {
                break;
            }
            if attack(prior) && !lost(prior) {
                hits += 1;
                if hits == 4 {
                    break;
                }
            }
        }
        if hits < 4 {
            return Ok(None);
        }
        let what = match e.part {
            Part::Circle => "圆圈漏击",
            Part::Head => "滑条漏头",
            Part::Tick => "滑条漏点",
            Part::Repeat(_) => "折返漏点",
            Part::Tail => "滑条掉尾",
            Part::Slider => "滑条失误",
            Part::Spinner => "转盘失误",
        };
        return Ok(Some(Highlight {
            label: "尾杀失误",
            note: format!("距谱面结束 {:.1} 秒出现{what}", distance / 1000.),
            clip: t.clip(e.ms, 11_000., 15_000.),
            focus: e.ms,
        }));
    }
    Ok(None)
}

fn growth(
    t: &Timeline<'_>,
    events: &[Event],
    pp: impl Fn(f32) -> Option<f32>,
) -> Result<Option<Highlight>> {
    let mut previous = None;
    let mut best = None;
    let mut gain = 0.;
    for (i, e) in events.iter().enumerate() {
        t.check(i)?;
        let Some(value) = pp(e.ms) else { continue };
        if previous == Some(value) {
            continue;
        }
        previous = Some(value);
        let start = t.real(e.ms) - 10_000.;
        if start < t.real(0.) {
            continue;
        }
        let Some(base) = pp(t.map(start)) else {
            continue;
        };
        // 首次估算从 0 跳到某个 PP 数值不算实战提升。
        if base > 0. && value - base >= 5. && value - base > gain {
            gain = value - base;
            best = Some((e.ms, base, value));
        }
    }
    Ok(best.map(|(focus, base, value)| Highlight {
        label: "PP 增长",
        note: format!("10 秒内预估 PP 从 {base:.1} 增至 {value:.1}"),
        clip: t.clip(focus, 12_000., 16_000.),
        focus,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{preview::Point2, replay::test_modded_osr};

    fn replay(mods: &str) -> Replay {
        let mut replay = Replay::parse(&test_modded_osr(&"a".repeat(32), mods)).unwrap();
        replay.last_ms = 120_000.;
        replay.configure_ramp(0., 120_000.);
        replay
    }

    fn timeline<'a>(replay: &'a Replay, cancel: &'a AtomicBool) -> Timeline<'a> {
        Timeline {
            replay,
            end: replay.last_ms,
            cancel,
        }
    }

    fn hit(ms: f32) -> Event {
        Event {
            ms,
            frame: 0,
            object: 0,
            part: Part::Circle,
            result: Grade::Great,
            sound: false,
            legacy_end_value: false,
            offset_ms: Some(0.),
            pos: Point2(128., 192.),
            node: 0,
        }
    }

    fn check_clip(item: &Highlight, r: &Replay) {
        assert!(item.clip.start >= 0. && item.clip.end <= r.last_ms);
        assert!((item.clip.start..=item.clip.end).contains(&item.focus));
        assert!((10.0..30.).contains(&item.clip.seconds(r)));
        assert!(!item.label.is_empty() && !item.note.is_empty());
    }

    #[test]
    fn dense_pass_is_measured_in_real_seconds_and_rejects_a_single_lost_node() -> Result<()> {
        let cancel = AtomicBool::new(false);
        for mods in [
            r#"{"mods":[]}"#,
            r#"{"mods":[{"acronym":"DT"}]}"#,
            r#"{"mods":[{"acronym":"WU"}]}"#,
        ] {
            let r = replay(mods);
            let t = timeline(&r, &cancel);
            let mut hits: Vec<_> = (0..65)
                .map(|n| hit(r.map_ms(25_000. + n as f32 * 180.)))
                .collect();
            let best = dense(&t, &hits)?.unwrap();
            check_clip(&best, &r);
            assert!((best.clip.seconds(&r) - 12.).abs() < 0.001);
            assert!(best.note.contains("65"));
            hits[30].part = Part::Tail;
            hits[30].result = Grade::Drop;
            assert!(dense(&t, &hits)?.is_none());
        }
        Ok(())
    }

    #[test]
    fn recovery_needs_a_real_trough_and_successful_input_between_samples() -> Result<()> {
        let r = replay(r#"{"mods":[]}"#);
        let flag = AtomicBool::new(false);
        let t = timeline(&r, &flag);
        let hp = [(1000., 0.8), (3500., 0.08), (6200., 0.5), (7100., 0.7)];
        let hits = [4000., 4500., 4700., 4850., 5100.].map(hit);
        let rescue_at = rescue(&t, &hits, &hp)?.unwrap();
        check_clip(&rescue_at, &r);
        assert_eq!(rescue_at.focus, 3500.);
        assert!(rescue_at.note.contains("8%") && rescue_at.note.contains("70%"));
        assert!(rescue(&t, &[], &hp)?.is_none());
        assert!(rescue(&t, &hits, &[])?.is_none());
        assert!(rescue(&t, &hits, &[(3500., 0.), (7100., 1.)])?.is_none());
        assert!(rescue(&t, &hits, &[(3500., 0.1), (50_000., 1.)])?.is_none());
        Ok(())
    }

    #[test]
    fn tail_requires_actual_map_end_and_combo_uses_first_peak() -> Result<()> {
        let r = replay(r#"{"mods":[]}"#);
        let cancel = AtomicBool::new(false);
        let t = timeline(&r, &cancel);
        let mut e: Vec<_> = (0..61).map(|i| hit(107_000. + i as f32 * 200.)).collect();
        e[60].result = Grade::Miss;
        let peak = longest(&t, &e, |ms| if ms >= 118_800. { 60 } else { 20 }).unwrap();
        check_clip(&peak, &r);
        assert_eq!(peak.focus, 118_800.);
        let tail = ending(&t, &e, 0., 120_000.)?.unwrap();
        check_clip(&tail, &r);
        assert_eq!((tail.focus, tail.clip.end), (119_000., 120_000.));
        assert!(ending(&t, &e, 0., 195_000.)?.is_none());
        assert!(ending(&t, &e[60..], 0., 120_000.)?.is_none());
        assert!(longest(&t, &e, |_| 15).is_none());
        Ok(())
    }

    #[test]
    fn pp_growth_ignores_initialization_and_missing_values_and_checks_cancellation() -> Result<()> {
        let r = replay(r#"{"mods":[{"acronym":"HT"}]}"#);
        let cancel = AtomicBool::new(false);
        let t = timeline(&r, &cancel);
        let e = [10_000., 15_000., 20_000., 30_000.].map(hit);
        let value = |ms: f32| {
            if ms < 10_000. {
                Some(0.)
            } else if ms < 20_000. {
                Some(150.)
            } else {
                Some(181.)
            }
        };
        assert!(growth(&t, &e[..2], value)?.is_none());
        assert!(growth(&t, &e, |_| None)?.is_none());
        let peak = growth(&t, &e, value)?.unwrap();
        assert_eq!(peak.focus, 20_000.);
        check_clip(&peak, &r);
        cancel.store(true, Ordering::Release);
        assert!(growth(&t, &e, value).is_err());
        assert!(dense(&t, &e).is_err());
        Ok(())
    }
}
