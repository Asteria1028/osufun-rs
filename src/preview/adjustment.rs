//! osu!standard Difficulty Adjust。只覆盖明确设置的字段，切换难度后其余值仍取原谱。
//! ppy/osu 的 OsuModDifficultyAdjust、ModDifficultyAdjust 使用 0.1 步长；扩展 AR 可为负值。
use super::Mods;
use rosu_map::Beatmap;
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Parameter {
    #[default]
    Cs,
    Ar,
    Od,
    Hp,
}

impl Parameter {
    pub const ALL: [Self; 4] = [Self::Cs, Self::Ar, Self::Od, Self::Hp];

    pub fn label(self) -> &'static str {
        match self {
            Self::Cs => "CS",
            Self::Ar => "AR",
            Self::Od => "OD",
            Self::Hp => "HP",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::Cs => "circle_size",
            Self::Ar => "approach_rate",
            Self::Od => "overall_difficulty",
            Self::Hp => "drain_rate",
        }
    }

    pub fn minimum(self) -> i16 {
        if self == Self::Ar { -100 } else { 0 }
    }
}

/// 以十分之一为单位，零和未设置具有不同语义。整数也能作为星级缓存键，避免重复加减造成浮点漂移。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct Adjustments([Option<i8>; 4]);

impl Adjustments {
    pub fn active(self) -> bool {
        self.0.iter().any(Option::is_some)
    }

    pub fn get(self, field: Parameter) -> Option<f32> {
        self.0[field as usize].map(|n| f32::from(n) / 10.)
    }

    fn set(&mut self, field: Parameter, tenths: Option<i16>) {
        self.0[field as usize] = tenths.map(|n| n.clamp(field.minimum(), 110) as i8);
    }

    pub(super) fn from_settings(settings: &Value) -> Self {
        let mut da = Self::default();
        da.overlay(settings);
        da
    }

    pub(super) fn overlay(&mut self, settings: &Value) {
        for field in Parameter::ALL {
            if let Some(n) = settings[field.key()].as_f64() {
                self.set(field, Some((n * 10.).round() as i16));
            }
        }
    }

    pub(super) fn settings(self) -> Value {
        let mut result = json!({});
        for field in Parameter::ALL {
            if let Some(n) = self.0[field as usize] {
                if !(0..=100).contains(&n) {
                    result["extended_limits"] = json!(true);
                }
                result[field.key()] = json!(f64::from(n) / 10.);
            }
        }
        result
    }

    pub(super) fn apply(self, map: &mut Beatmap) {
        map.circle_size = self.get(Parameter::Cs).unwrap_or(map.circle_size);
        map.approach_rate = self.get(Parameter::Ar).unwrap_or(map.approach_rate);
        map.overall_difficulty = self.get(Parameter::Od).unwrap_or(map.overall_difficulty);
        map.hp_drain_rate = self.get(Parameter::Hp).unwrap_or(map.hp_drain_rate);
    }
}

impl Mods {
    pub(crate) fn change_da(&mut self, field: Parameter, tenths: Option<i16>) {
        if tenths.is_some() {
            self.hard = false;
            self.easy = false;
        }
        self.da.set(field, tenths);
    }

    pub(crate) fn parameter(self, field: Parameter, base: f32) -> f32 {
        self.da
            .get(field)
            .unwrap_or_else(|| self.adjust(base, field == Parameter::Cs))
    }

    /// 只用于展示。先求物件在屏幕上出现多久，再按 AR 5 两侧的不同斜率反推。
    /// 编辑器和播放器继续使用谱面时间，不能在这里把倍率应用第二遍。
    pub(crate) fn effective_ar(self, base: f32) -> f32 {
        if self.speed() == 1. {
            return self.parameter(Parameter::Ar, base);
        }
        let ms = self.approach(base) / self.speed();
        5. + (1200. - ms) / if ms > 1200. { 120. } else { 150. }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_ar_follows_real_time_without_changing_the_da_input() {
        let mut mods = Mods::default();
        assert_eq!(mods.effective_ar(9.6), 9.6);
        mods.toggle("DT");
        assert!((mods.effective_ar(9.) - 10.333333).abs() < 0.001);
        assert_eq!(mods.effective_ar(10.), 11.);
        // 原来的 AR < 5，变速后落在另一段斜率上。
        assert_eq!(mods.effective_ar(0.), 5.);
        mods.toggle("HT");
        assert!((mods.effective_ar(5.) - 5. / 3.).abs() < 0.001);
        mods.change_da(Parameter::Ar, Some(110));
        assert!((mods.effective_ar(5.) - 10.333333).abs() < 0.001);
        assert_eq!(mods.da.get(Parameter::Ar), Some(11.));
        mods.toggle("HT");
        assert_eq!(mods.effective_ar(5.), 11.);
    }

    #[test]
    fn overrides_keep_zero_distinct_from_unset_and_preserve_extended_values() {
        let settings = json!({"circle_size":11, "approach_rate":-10, "overall_difficulty":10.8, "drain_rate":0});
        let da = Adjustments::from_settings(&settings);
        let mut map = Beatmap::default();
        da.apply(&mut map);
        assert_eq!(
            (
                map.circle_size,
                map.approach_rate,
                map.overall_difficulty,
                map.hp_drain_rate
            ),
            (11., -10., 10.8, 0.)
        );
        let encoded = da.settings();
        assert_eq!(encoded["extended_limits"], true);
        assert_eq!(Adjustments::from_settings(&encoded), da);
        let mut mods = Mods {
            da,
            ..Default::default()
        };
        assert_eq!(mods.approach(5.), 3000.);
        assert!((mods.radius(4.) - 5.12).abs() < 0.00001);
        mods.change_da(Parameter::Ar, Some(110));
        assert_eq!(mods.approach(5.), 300.);
        mods.change_da(Parameter::Ar, None);
        assert_eq!(mods.approach(5.), 1200.);
        assert!(mods.da.settings().get("approach_rate").is_none());
    }

    #[test]
    fn difficulty_adjust_conflicts_only_with_easy_and_hard_rock() {
        let mut mods = Mods::default();
        mods.toggle("HR");
        mods.toggle("HD");
        mods.toggle("DT");
        mods.change_da(Parameter::Cs, Some(120));
        assert!(mods.hidden && mods.dt && !mods.hard && !mods.easy);
        assert_eq!(mods.da.get(Parameter::Cs), Some(11.));
        mods.change_da(Parameter::Ar, Some(-120));
        assert_eq!(mods.da.get(Parameter::Ar), Some(-10.));
        mods.toggle("EZ");
        assert!(!mods.da.active() && mods.easy && mods.hidden && mods.dt);
        assert_eq!(mods.approach(6.), 1440.);
    }
}
