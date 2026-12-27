//! 旧版太鼓 ScoreV1。普通鼓点决定连击，双打、连打、转盘只追加分数。
//! [太鼓旧版计分模拟](https://github.com/ppy/osu/blob/master/osu.Game.Rulesets.Taiko/Difficulty/TaikoLegacyScoreSimulator.cs)、
//! [太鼓判定说明](https://osu.ppy.sh/wiki/en/Gameplay/Judgement/osu%21taiko)。
use super::super::scoring::{Event, MAX_STEPS, Point, Timeline};
use super::{Beatmap, Drums, Hit, Kind, Replay, mask, rolls::Section};
use anyhow::{Result, ensure};
use std::sync::atomic::{AtomicBool, Ordering};

struct Score<'a> {
    map: &'a Beatmap,
    factor: f64,
    combo: u32,
    highest: u32,
    score: u32,
    previous: [Option<(f32, u32)>; 2],
    points: Vec<Point>,
}

impl Score<'_> {
    fn kiai(&self, target: f32, points: u32) -> u32 {
        if self
            .map
            .control_points
            .effect_point_at(target.into())
            .is_some_and(|p| p.kiai)
        {
            points * 6 / 5
        } else {
            points
        }
    }

    fn normal(&self, target: f32, great: bool) -> u32 {
        let base = if great { 300 } else { 150 };
        // 当前音符加连击前每十连升一档，最多十档。倍率只乘连击加分。
        let step = (f64::from(base / 35 * 2) * self.factor).floor() as u32;
        self.kiai(target, base + step * (self.combo.min(100) / 10))
    }

    fn add(&mut self, at: f32, value: u32) -> Option<()> {
        if self.points.len() >= MAX_STEPS || self.points.last().is_some_and(|p| p.at > at) {
            return None;
        }
        self.score = self.score.checked_add(value)?;
        self.highest = self.highest.max(self.combo);
        Timeline::push(
            &mut self.points,
            Point {
                at,
                combo: self.combo,
                score: self.score,
            },
        );
        Some(())
    }

    fn note(&mut self, e: &Event) -> Option<()> {
        let value = match e.kind {
            Kind::TaikoGreat | Kind::TaikoOk => {
                let value = self.normal(e.target, e.kind == Kind::TaikoGreat);
                // 大鼓点两次击打可能跨过十连边界，第二次沿用第一击的档位。
                self.previous.rotate_right(1);
                self.previous[0] = Some((e.target, value));
                self.combo += 1;
                value
            }
            Kind::TaikoMiss => {
                self.combo = 0;
                0
            }
            Kind::StrongHit => {
                self.previous
                    .iter_mut()
                    .find(|p| p.is_some_and(|(target, _)| target == e.target))?
                    .take()?
                    .1
            }
            _ => return None,
        };
        self.add(e.at, value)
    }
}

// 旧版以拍长的 1/8 或 1/6 为起点，在 60 到 120 毫秒之间按倍数调整。
fn interval(map: &Beatmap, section: Section) -> Option<f64> {
    let beat = map
        .control_points
        .timing_point_at(section.start.into())
        .map_or(500., |p| p.beat_len);
    if !beat.is_finite() || beat <= 0. {
        return None;
    }
    let triplet = map.format_version >= 8 && matches!(map.slider_tick_rate, 1.5 | 3. | 6.);
    let mut dt = beat / if triplet { 6. } else { 8. };
    if dt <= 0. {
        return None;
    }
    while dt < 60. {
        dt *= 2.;
    }
    while dt > 120. {
        dt /= 2.;
    }
    Some(dt)
}

fn quota(section: Section, od: f32, rate: f32) -> u32 {
    let half_turns = 5. + (f64::from(od) - 5.) * if od < 5. { 0.4 } else { 0.5 };
    let spins = (f64::from(section.end - section.start) / 1000. * half_turns).trunc() as f32;
    let speed = if rate > 1. {
        0.75
    } else if rate < 1. {
        1.5
    } else {
        1.
    };
    ((spins * 1.65).trunc() * speed).max(1.) as u32
}

/// 旧版会对过快、过慢的连打施加限制，录像没有逐个刻度的结算记录。
/// 以最后一个命中刻度的谱面时刻为基准。遇到限制区间时不把近似窗口
/// 当作实际奖励，交给普通鼓点的连击核对。只保留一个游标，不展开整段刻度。
#[derive(Default)]
struct Roll {
    next: u32,
}

impl Roll {
    fn hit(&mut self, ms: f32, start: f64, until: f64, dt: f64) -> Option<bool> {
        let offset = (f64::from(ms) - start) / dt;
        if self.next != 0 {
            let elapsed = offset - f64::from(self.next - 1);
            if !(0.5..=5.).contains(&elapsed) {
                return None;
            }
        }
        let target = ((offset - 0.5).ceil() as u32).max(self.next);
        if (f64::from(target) - offset).abs() > 0.5 || start + f64::from(target) * dt >= until {
            return Some(false);
        }
        self.next = target + 1;
        Some(true)
    }
}

fn score(
    map: &Beatmap,
    r: &Replay,
    hits: &[Hit],
    drums: &Drums,
    notes: &[Event],
    cancel: &AtomicBool,
) -> Option<Timeline> {
    if r.is_lazer
        || r.mode != 1
        || notes.is_empty()
        || notes.len() > MAX_STEPS
        || r.mods
            .iter()
            .any(|m| matches!(m["acronym"].as_str(), Some("V2" | "SV2")))
    {
        return None;
    }
    let mut play = Score {
        map,
        factor: crate::preview::recording::score::taiko_factor(map, &r.mods)?,
        combo: 0,
        highest: 0,
        score: 0,
        previous: [None; 2],
        points: Vec::with_capacity(notes.len()),
    };
    let mut remaining = notes.iter().peekable();
    let sections = drums.visible(f32::NEG_INFINITY, f32::INFINITY);
    let frames = r.frames();
    let mut cursor = 0;
    for (i, &s) in sections.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        if s.start > r.last_ms {
            break;
        }
        let dt = if s.swell() { 0. } else { interval(map, s)? };
        let start = f64::from(s.start);
        let end = f64::from(s.end);
        let mut next = hits
            .get(hits.partition_point(|h| h.at < start))
            .map_or(f64::INFINITY, |h| h.at);
        if let Some(&after) = sections.get(i + 1) {
            let offset = if after.swell() {
                0.
            } else {
                interval(map, after)?
            };
            next = next.min(f64::from(after.start) - offset);
        }
        let until = if next - end > dt.trunc() * 2. {
            end + dt.trunc()
        } else {
            end
        };
        let from = start - dt * 0.5;
        while let Some(e) = remaining.next_if(|e| f64::from(e.at) < from) {
            play.note(e)?;
        }
        // 对鼓点和奖励窗口重叠的旧录像不猜测按键归属。
        if remaining.peek().is_some_and(|e| f64::from(e.at) < until) {
            return None;
        }
        let first = frames.partition_point(|f| f64::from(f.ms) < from);
        let last = frames.partition_point(|f| f64::from(f.ms) < until);
        if first < cursor {
            return None;
        }
        cursor = last;
        let mut previous = if first > 0 {
            mask(&frames[first - 1], 1).ok()?
        } else {
            0
        };
        let mut active = super::rolls::Swell::default();
        let limit = quota(s, map.overall_difficulty, r.clock_rate);
        let mut roll = Roll::default();
        for (index, f) in frames[first..last].iter().enumerate() {
            if index.is_multiple_of(1024) && cancel.load(Ordering::Relaxed) {
                return None;
            }
            let state = mask(f, 1).ok()?;
            let down = state & !previous;
            previous = state;
            if down == 0 {
                continue;
            }
            if s.swell() {
                let rim = down & 9 != 0;
                let centre = down & 6 != 0;
                if rim && centre {
                    return None;
                }
                let before = active.count;
                active.press(f.ms, rim, centre, true, limit);
                if active.count > before {
                    let points = if active.count == limit {
                        2 * play.normal(s.end, true)
                    } else {
                        300
                    };
                    play.add(f.ms, points)?;
                }
            } else if roll.hit(f.ms, start, until, dt)? {
                play.add(f.ms, play.kiai(s.start, if s.strong { 720 } else { 300 }))?;
            }
        }
    }
    for (i, e) in remaining.enumerate() {
        if i.is_multiple_of(1024) && cancel.load(Ordering::Relaxed) {
            return None;
        }
        play.note(e)?;
    }
    Some(Timeline::new(play.points, play.highest))
}

pub(super) fn calculate(
    map: &Beatmap,
    r: &Replay,
    hits: &[Hit],
    drums: &Drums,
    notes: &[Event],
    cancel: &AtomicBool,
) -> Result<Option<Timeline>> {
    let timeline = score(map, r, hits, drums, notes, cancel);
    ensure!(!cancel.load(Ordering::Relaxed), "已取消旧版太鼓计分");
    Ok(timeline)
}

#[cfg(test)]
mod tests;
