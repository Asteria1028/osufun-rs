//! 计分倍率与音频时钟是两套量。按回放计分版本区分旧 V1 和新版 V2，
//! 先处理覆盖单项的组合，再逐个乘上剩余 Mods。参照 osu!lazer
//! OsuScoreMultiplierCalculatorV1/V2 和 ScoreMultiplierCalculator.CalculateFor。
use crate::replay::Replay;
use rosu_map::Beatmap;
use serde_json::Value;

pub(super) use crate::replay::MOD_REBALANCE as V2;

/// DA 要比较更改前的谱面参数。渲染用的 Beatmap 已经应用了 DA。
#[derive(Clone, Copy)]
pub struct Base([f32; 4]);

impl Base {
    pub fn new(map: &Beatmap) -> Self {
        Self([
            map.circle_size,
            map.hp_drain_rate,
            map.overall_difficulty,
            map.approach_rate,
        ])
    }

    fn difficulty_adjust(self, settings: &Value) -> f64 {
        let fields = [
            "circle_size",
            "drain_rate",
            "overall_difficulty",
            "approach_rate",
        ];
        let mut factor = 1.;
        for (name, raw) in fields.into_iter().zip(self.0) {
            let chosen = settings[name].as_f64().map_or(raw, |v| v as f32);
            let delta = (f64::from(chosen) - f64::from(raw)).abs();
            factor *= (1. - delta * 0.5).max(0.1);
        }
        factor.max(0.1)
    }
}

pub(super) fn config<'a>(replay: &'a Replay, id: &str) -> Option<&'a Value> {
    replay
        .mods
        .iter()
        .find(|m| name(m) == Some(id))
        .map(|m| &m["settings"])
}

fn name(value: &Value) -> Option<&str> {
    value["acronym"].as_str().or_else(|| value.as_str())
}

pub(super) fn classic(replay: &Replay) -> bool {
    config(replay, "CL").is_some_and(|c| c["no_slider_head_accuracy"].as_bool().unwrap_or(true))
}

fn slow(rate: f64) -> f64 {
    (rate * 20.).trunc() / 20. * 1.4 - 0.5
}

fn fast(rate: f64) -> f64 {
    let rounded = (rate * 10.).trunc() / 10.;
    let penalty = if rounded == 1. || rounded == 1.5 {
        0.
    } else {
        0.01
    };
    (rounded - 1.) * 0.46 + 1. - penalty
}

fn rate_multiplier(rate: f64) -> f64 {
    if rate < 1. { slow(rate) } else { fast(rate) }
}

fn hidden(s: &Value, timing: bool) -> f64 {
    let mut factor = 1.04;
    if s["only_fade_approach_circles"].as_bool() == Some(true) {
        factor -= 0.02;
    }
    if timing {
        factor -= 0.02;
    }
    factor
}

fn flashlight(s: &Value) -> f64 {
    let size = s["size_multiplier"].as_f64().unwrap_or(1.) as f32;
    let mut factor = (1.2 - 0.2 * (f64::from(size) - 1.)).clamp(1.02, 1.2);
    if s["combo_based_size"].as_bool() == Some(false) {
        factor = 1. + (factor - 1.) / 5.;
    }
    factor
}

fn deflate(s: &Value) -> f64 {
    let scale = s["start_scale"].as_f64().unwrap_or(2.) as f32;
    1. - (0.02 * f64::from(scale - 2.)).max(0.)
}

fn modern(id: &str, settings: &Value, base: Base) -> Option<f64> {
    let value = |key: &str, default| settings[key].as_f64().unwrap_or(default);
    Some(match id {
        "EZ" => (0.8 - (0.1 * (value("retries", 2.) - 2.)).max(0.)).max(0.4),
        "NF" => 0.5,
        "HT" | "DC" => slow(value("speed_change", 0.75)),
        "DT" | "NC" => fast(value("speed_change", 1.5)),
        "HR" => 1.09,
        "HD" => hidden(settings, false),
        "BL" => 1.24,
        "TC" => 1.02,
        "FL" => flashlight(settings),
        "TP" => 0.01,
        "DA" => base.difficulty_adjust(settings),
        "CL" => {
            if settings["classic_note_lock"].as_bool() == Some(false) {
                0.96
            } else {
                0.985
            }
        }
        "RD" | "AD" => 0.7,
        "RX" | "AP" | "AS" => 0.1,
        "SO" => 0.95,
        "DF" => deflate(settings),
        "WU" | "WD" => {
            let start = value("initial_rate", 1.);
            let end = value("final_rate", if id == "WU" { 1.5 } else { 0.75 });
            0.8 * rate_multiplier(start.min(end)) + 0.2 * rate_multiplier(start.max(end))
        }
        "MG" => 0.7 - f64::from(value("attraction_strength", 0.5) as f32) * 0.6,
        "SY" => 0.99,
        "NM" | "SD" | "PF" | "ST" | "AC" | "MR" | "AL" | "SG" | "AT" | "CN" | "TR" | "WG"
        | "SI" | "GR" | "BR" | "MU" | "NS" | "RP" | "FR" | "BU" | "DP" | "BM" | "TD" | "V2"
        | "SV2" => 1.,
        _ => return None,
    })
}

fn older(id: &str, settings: &Value, base: Base) -> Option<f64> {
    // 旧版倍率依赖 UsesDefaultConfiguration，显式保存的默认值也算默认配置。
    let custom = match id {
        "HD" => settings["only_fade_approach_circles"].as_bool() == Some(true),
        "FL" => {
            settings["follow_delay"].as_f64().is_some_and(|v| v != 120.)
                || settings["size_multiplier"]
                    .as_f64()
                    .is_some_and(|v| v != 1.)
                || settings["combo_based_size"].as_bool() == Some(false)
        }
        _ => false,
    };
    Some(match id {
        "EZ" | "NF" | "DA" | "WU" | "WD" | "MG" | "AS" => 0.5,
        "HT" | "DC" | "DT" | "NC" => {
            let default = if matches!(id, "HT" | "DC") { 0.75 } else { 1.5 };
            let speed = settings["speed_change"].as_f64().unwrap_or(default);
            let offset = (speed * 10.).trunc() / 10. - 1.;
            if speed >= 1. {
                1. + offset / 5.
            } else {
                0.6 + offset
            }
        }
        "HR" | "HD" => {
            if custom {
                1.
            } else {
                1.06
            }
        }
        "FL" | "BL" => {
            if custom {
                1.
            } else {
                1.12
            }
        }
        "CL" => 0.96,
        "TP" | "RX" | "AP" => 0.1,
        "SO" => 0.9,
        "SY" => 0.8,
        _ => {
            modern(id, settings, base)?;
            1.
        }
    })
}

pub(super) fn calculate(replay: &Replay, base: Base) -> Option<f64> {
    let mut entries = Vec::with_capacity(replay.mods.len());
    let v2 = replay.multiplier_version() >= V2;
    for m in &replay.mods {
        let id = name(m)?;
        if let Some(&(_, previous)) = entries.iter().find(|&&(k, _)| k == id) {
            // ppy/osu#35985：有些原生 30000016 录像保存了两组不同的 DA。
            // 参数依次覆盖，但当时两份 Mod 会分别乘 0.5。其他重复项仍不推定倍率。
            if id != "DA"
                || v2
                || replay.version != V2 - 1
                || entries.iter().filter(|&&(k, _)| k == id).count() != 1
                || previous == &m["settings"]
                || ![previous, &m["settings"]]
                    .into_iter()
                    .all(|s| crate::preview::Adjustments::from_settings(s).active())
            {
                return None;
            }
        }
        entries.push((id, &m["settings"]));
    }
    let mut multiplier = 1.;
    if v2 {
        // 一个 Mod 只能被一条组合规则消耗，同一组合不应再叠单项倍率。
        for (a, b) in [
            ("HD", "BL"),
            ("HD", "WG"),
            ("HD", "GR"),
            ("HD", "DF"),
            ("HD", "RP"),
            ("HD", "DP"),
            ("TC", "BL"),
            ("FL", "FR"),
        ] {
            let find = |key| {
                entries
                    .iter()
                    .find(|(id, _)| *id == key)
                    .map(|entry| entry.1)
            };
            let (Some(left), Some(right)) = (find(a), find(b)) else {
                continue;
            };
            multiplier *= match b {
                "BL" => 1.24,
                "DF" => hidden(left, true) * deflate(right),
                "FR" => 1. + (flashlight(left) - 1.) * 0.5,
                _ => hidden(left, true),
            };
            entries.retain(|(id, _)| !(*id == a || *id == b));
        }
    }
    for (id, settings) in entries {
        multiplier *= if v2 {
            modern(id, settings, base)?
        } else {
            older(id, settings, base)?
        };
    }
    (multiplier.is_finite() && multiplier > 0.).then_some(multiplier)
}
