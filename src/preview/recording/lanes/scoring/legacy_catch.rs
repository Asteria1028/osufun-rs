//! 旧版接水果 ScoreV1。按实际接取时间处理。最高连击及总分由外层单独核验。
//! [接水果旧版计分模拟](https://github.com/ppy/osu/blob/master/osu.Game.Rulesets.Catch/Difficulty/CatchLegacyScoreSimulator.cs)。
use super::{AtomicBool, Event, Kind, Ordering, Point, Replay, Result, Timeline, ensure};
use crate::preview::recording::score::legacy_difficulty;
use rosu_map::Beatmap;

#[cfg(test)]
mod tests;

fn multiplier(replay: &Replay) -> Option<f64> {
    let mut factor = 1.;
    for (i, m) in replay.mods.iter().enumerate() {
        let name = m["acronym"].as_str()?;
        if replay.mods[..i]
            .iter()
            .any(|other| other["acronym"] == name)
        {
            return None;
        }
        // 接水果的 HR 和 DT 倍率与标准模式不同。没有可靠规则的 Mods 不给过程分数。
        factor *= match name {
            "NM" | "SD" | "PF" | "MR" => 1.,
            "NF" | "EZ" => 0.5,
            "HT" | "DC" => 0.3,
            "HD" | "DT" | "NC" => 1.06,
            "HR" | "FL" => 1.12,
            _ => return None,
        };
    }
    Some(factor)
}

pub(super) fn calculate(
    map: &Beatmap,
    r: &Replay,
    events: &[Event],
    cancel: &AtomicBool,
) -> Result<Option<Timeline>> {
    let (Some(stars), Some(multiplier)) = (legacy_difficulty(map), multiplier(r)) else {
        return Ok(None);
    };
    let mut points = Vec::with_capacity(events.len());
    let mut combo = 0u32;
    let mut highest = 0;
    let mut score = 0u32;
    for (i, e) in events.iter().enumerate() {
        if i.is_multiple_of(1024) {
            ensure!(!cancel.load(Ordering::Relaxed), "已取消接水果计分");
        }
        let value = match e.kind {
            // 只有水果获得连击加分。大水滴加连击，小水滴漏接不断连。
            Kind::Fruit => {
                300 + (12. * f64::from(combo.saturating_sub(1)) * stars * multiplier).trunc() as u32
            }
            Kind::Droplet => 100,
            Kind::Tiny => 10,
            Kind::FruitMiss | Kind::DropletMiss | Kind::TinyMiss => 0,
            // 旧版文件没有独立的香蕉奖励计数，不从总分反推。
            _ => return Ok(None),
        };
        let Some(updated) = score.checked_add(value) else {
            return Ok(None);
        };
        score = updated;
        combo = e.kind.next_combo(combo);
        highest = highest.max(combo);
        Timeline::push(
            &mut points,
            Point {
                at: e.at,
                combo,
                score,
            },
        );
    }
    Ok(Some(Timeline::new(points, highest)))
}
