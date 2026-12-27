//! osu!stable 标准模式。ScoreV1 参照 ppy/osu 的 OsuLegacyScoreSimulator。
//! 先按物件和操作独立生成，再决定是否可展示。
mod v2;
use super::{
    AtomicBool, Beatmap, Event, Grade, Judgements, Ordering, Part, Replay, Result, ScoreTimeline,
    ensure,
};
use serde_json::Value;

fn mod_multiplier(mods: &[Value], v2: bool) -> Option<f64> {
    let mut result = 1.;
    for (i, m) in mods.iter().enumerate() {
        let name = m["acronym"].as_str()?;
        if mods[..i].iter().any(|other| other["acronym"] == name) {
            return None;
        }
        result *= match name {
            "NM" | "PF" | "SD" | "TD" => 1.,
            "SV2" | "V2" | "NF" if v2 => 1.,
            "HR" if v2 => 1.10,
            "DT" | "NC" if v2 => 1.20,
            "HR" | "HD" => 1.06,
            "DT" | "NC" | "FL" => 1.12,
            "NF" | "EZ" => 0.5,
            "HT" => 0.3,
            "SO" => 0.9,
            // 自动游玩及未知组合不对外提供逐项分数。
            _ => return None,
        };
    }
    Some(result)
}

pub(in crate::preview::recording) fn difficulty(map: &Beatmap) -> Option<f64> {
    peppy_stars(map, map.circle_size)
}

/// 太鼓计分沿用原谱的物件密度、OD 和 HP，但把 CS 固定成 2，包括标准模式转谱。
pub(in crate::preview::recording) fn taiko_factor(map: &Beatmap, mods: &[Value]) -> Option<f64> {
    let rating = peppy_stars(map, 2.)?;
    Some((rating + 1.) * mod_multiplier(mods, false)?)
}

fn peppy_stars(map: &Beatmap, cs: f32) -> Option<f64> {
    let first = map.hit_objects.first()?.start_time.round_ties_even();
    let last = map.hit_objects.last()?.start_time.round_ties_even();
    // CalculateDifficultyPeppyStars 只使用原谱属性。游玩长度取首尾物件起点
    // 时间差，减去休息段并截断到整秒。密度这一项先收窄为 f32。
    let breaks = map
        .breaks
        .iter()
        .map(|b| b.end_time.round_ties_even() - b.start_time.round_ties_even())
        .sum::<f64>();
    let seconds = ((last - first - breaks) / 1000.).trunc();
    if !seconds.is_finite() || seconds < 0. {
        return None;
    }
    let density = if seconds == 0. {
        16.
    } else {
        ((map.hit_objects.len() as f64 / seconds * 8.) as f32).min(16.)
    };
    let raw = f64::from(map.hp_drain_rate)
        + f64::from(map.overall_difficulty)
        + f64::from(cs)
        + f64::from(density);
    let rating = (raw / 38. * 5.).round_ties_even();
    (0.0..=7.).contains(&rating).then_some(rating)
}

fn value(e: &Event) -> u32 {
    match e.result {
        Grade::Great => 300,
        Grade::Ok => 100,
        Grade::Meh => 50,
        Grade::Hit if e.part == Part::Tick && !e.legacy_end_value => 10,
        Grade::Hit => 30,
        Grade::Drop | Grade::Miss => 0,
    }
}

#[derive(Default)]
struct Running {
    combo: u32,
    points: u32,
}

impl Running {
    fn apply(&mut self, e: &Event, scale: f64) -> Option<()> {
        let value = value(e);
        // 头、尾、折返和刻度有固定分。整条滑条评价加分时不再增加连击。
        let extra = if value >= 50 {
            (f64::from(self.combo.saturating_sub(1)) * f64::from(value / 25) * scale).trunc() as u32
        } else {
            0
        };
        self.points = self.points.checked_add(value)?.checked_add(extra)?;
        if e.part != Part::Slider {
            if value != 0 {
                self.combo = self.combo.checked_add(1)?;
            } else if e.part != Part::Tail {
                self.combo = 0;
            }
        }
        Some(())
    }
}

pub(in crate::preview::recording) fn calculate(
    map: &Beatmap,
    mods: &[Value],
    events: &[Event],
    bonus: &[(f32, u32)],
    cancel: &AtomicBool,
) -> Result<Option<ScoreTimeline>> {
    if events.is_empty() || events.len().saturating_add(bonus.len()) > super::MAX_EVENTS {
        return Ok(None);
    }
    let v2 = mods
        .iter()
        .any(|m| matches!(m["acronym"].as_str(), Some("SV2" | "V2")));
    let Some(multiplier) = mod_multiplier(mods, v2) else {
        return Ok(None);
    };
    if v2 {
        return v2::calculate(map, multiplier, events, bonus, cancel);
    }
    let Some(difficulty) = difficulty(map) else {
        return Ok(None);
    };
    let mut score = Running::default();
    let mut timeline = ScoreTimeline {
        multiplier: Some(multiplier),
        points: Vec::with_capacity(events.len() + bonus.len()),
        note: Some("按旧版原始分数计算，已核对判定、最高连击和最终分数"),
        ..Default::default()
    };
    let mut turns = bonus.iter().peekable();
    for (i, e) in events.iter().enumerate() {
        if i.is_multiple_of(1024) {
            ensure!(!cancel.load(Ordering::Relaxed), "已取消");
        }
        while let Some(&(ms, value)) = turns.next_if(|p| p.0 <= e.ms) {
            ensure!(!cancel.load(Ordering::Relaxed), "已取消");
            let Some(points) = score.points.checked_add(value) else {
                return Ok(None);
            };
            score.points = points;
            timeline.push(ms, points);
        }
        let previous = score.points;
        if score.apply(e, multiplier * difficulty).is_none() {
            return Ok(None);
        }
        if score.points != previous {
            timeline.push(e.ms, score.points);
        }
    }
    Ok(turns.peek().is_none().then_some(timeline))
}

pub(in crate::preview::recording) fn verified(
    map: &Beatmap,
    replay: &Replay,
    j: &Judgements,
    cancel: &AtomicBool,
) -> Result<ScoreTimeline> {
    if !j.aligned {
        return Ok(ScoreTimeline::unavailable(
            "旧版录像的判定或连击未能核对，只显示原局总分",
        ));
    }
    let Some(score) = calculate(map, &replay.mods, &j.events, &j.legacy_bonus, cancel)? else {
        return Ok(ScoreTimeline::unavailable(
            "暂时无法核对这局旧版录像的计分，只显示原局总分",
        ));
    };
    if score.agrees(replay) != Some(true) {
        return Ok(ScoreTimeline::unavailable(
            "旧版逐项计分和结算有差异，只显示原局总分",
        ));
    }
    Ok(score)
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::preview::Point2;
    use serde_json::json;

    fn apply(score: &mut Running, part: Part, result: Grade) {
        let e = Event {
            ms: 0.,
            frame: 0,
            object: 0,
            part,
            result,
            sound: false,
            legacy_end_value: false,
            offset_ms: None,
            pos: Point2::default(),
            node: 0,
        };
        score.apply(&e, 4.).unwrap();
    }

    #[test]
    fn slider_tail_miss_and_tick_miss_have_different_effects() {
        let mut s = Running::default();
        apply(&mut s, Part::Head, Grade::Hit);
        apply(&mut s, Part::Tick, Grade::Hit);
        apply(&mut s, Part::Repeat(1), Grade::Hit);
        assert_eq!((s.points, s.combo), (70, 3));
        apply(&mut s, Part::Tail, Grade::Drop);
        assert_eq!((s.points, s.combo), (70, 3));
        apply(&mut s, Part::Slider, Grade::Ok);
        assert_eq!((s.points, s.combo), (202, 3));
        apply(&mut s, Part::Tick, Grade::Drop);
        assert_eq!((s.points, s.combo), (202, 0));
    }

    #[test]
    fn factors_use_the_original_map_and_ignore_breaks_in_play_time() {
        let mut map=Beatmap::from_bytes(b"osu file format v14\n[Difficulty]\nCircleSize:4\nHPDrainRate:5\nOverallDifficulty:5\n[Events]\n2,1500,10300\n[HitObjects]\n100,50,500,1,0\n180,120,11900,1,0\n").unwrap();
        // 11.4s - 8.8s 取整为 2s，密度 8。去掉休息段后密度约 1.45。
        assert_eq!(difficulty(&map), Some(3.));
        map.breaks.clear();
        assert_eq!(difficulty(&map), Some(2.));
        assert_eq!(
            mod_multiplier(&[json!({"acronym":"HD"}), json!({"acronym":"HR"})], false),
            Some(1.06 * 1.06)
        );
        assert_eq!(mod_multiplier(&[json!({"acronym":"SV2"})], false), None);
        assert_eq!(
            mod_multiplier(&[json!({"acronym":"HD"}), json!({"acronym":"HD"})], false),
            None
        );
    }
}
