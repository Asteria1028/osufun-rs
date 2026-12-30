use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Trail {
    #[default]
    Smooth,
    Classic,
    Long,
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Exposure {
    #[default]
    Center,
    Linear,
    Gaussian,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Look {
    pub zoom: u16,
    pub shift_x: i16,
    pub shift_y: i16,
    pub objects: bool,
    pub numbers: bool,
    pub approach: bool,
    pub follow_points: bool,
    pub hidden_follow: bool,
    pub slider_end: bool,
    pub slider_follow: bool,
    pub follow_transition: bool,
    pub reverse_arrows: bool,
    pub slider_ticks: bool,
    pub slider_border: u16,
    pub slider_width: u8,
    pub slider_light: u8,
    pub snake_in: bool,
    pub snake_out: bool,
    pub judgments: bool,
    /// 实况方案按固定时间轴还原皮肤判定和光标，普通回放保留 lazer 的反馈。
    pub live: bool,
    pub result_ms: u16,
    pub result_drift: bool,
    pub hit_light: bool,
    pub tick_flash: bool,
    pub particles: bool,
    pub skin_particles: bool,
    pub cursor: bool,
    pub skin_cursor: bool,
    pub ripples: bool,
    pub trail: Trail,
    pub trail_scale: u16,
    pub trail_opacity: u8,
    pub long_length: u16,
    pub long_density: u16,
    pub active_keys: bool,
    pub aim_seconds: u8,
    pub aim_size: u16,
    pub aim_cap: bool,
    pub aim_normalize: bool,
    pub aim_fallback: bool,
    pub aim_ur: bool,
    pub aim_ur_scale: u16,
    pub aim_ur_decimals: u8,
    pub aim_ur_static: bool,
    pub timing_seconds: u8,
    pub timing_pointer: bool,
    pub timing_misses: bool,
    pub timing_miss_scale: u16,
    pub timing_speed: bool,
    pub show_great: bool,
    pub pp_decimals: u8,
    pub ur_decimals: u8,
    pub ur_static: bool,
    pub combo_pulse: bool,
    /// 仅表示本次单人计分板中的次序，不使用线上排名。
    pub solo_number: bool,
    pub lazer_badge: bool,
    pub mod_spacing: i16,
    pub mod_fold: bool,
    pub hud_motion: bool,
    pub exposure: Exposure,
    /// 快门宽度相对于一个输出帧的百分比。
    pub shutter: u16,
}
impl Default for Look {
    fn default() -> Self {
        Self {
            zoom: 100,
            shift_x: 0,
            shift_y: 0,
            objects: true,
            numbers: true,
            approach: true,
            follow_points: true,
            hidden_follow: false,
            slider_end: true,
            slider_follow: true,
            follow_transition: false,
            reverse_arrows: true,
            slider_ticks: true,
            slider_border: 100,
            slider_width: 100,
            slider_light: 0,
            snake_in: false,
            snake_out: false,
            judgments: true,
            live: false,
            result_ms: 480,
            result_drift: true,
            hit_light: true,
            tick_flash: true,
            particles: false,
            skin_particles: false,
            cursor: true,
            skin_cursor: true,
            ripples: false,
            trail: Trail::Smooth,
            trail_scale: 100,
            trail_opacity: 100,
            long_length: 2048,
            long_density: 100,
            active_keys: true,
            aim_seconds: 10,
            aim_size: 100,
            aim_cap: true,
            aim_normalize: false,
            aim_fallback: false,
            aim_ur: false,
            aim_ur_scale: 100,
            aim_ur_decimals: 0,
            aim_ur_static: false,
            timing_seconds: 10,
            timing_pointer: true,
            timing_misses: true,
            timing_miss_scale: 150,
            timing_speed: false,
            show_great: false,
            pp_decimals: 0,
            ur_decimals: 0,
            ur_static: false,
            combo_pulse: true,
            solo_number: false,
            lazer_badge: true,
            mod_spacing: 0,
            mod_fold: false,
            hud_motion: false,
            exposure: Exposure::Center,
            shutter: 50,
        }
    }
}
impl Look {
    pub fn validate(self) -> Result<()> {
        ensure!(
            (50..=150).contains(&self.zoom)
                && (-128..=128).contains(&self.shift_x)
                && (-96..=96).contains(&self.shift_y)
                && (25..=200).contains(&self.trail_scale)
                && self.trail_opacity <= 100
                && (1..=10_000).contains(&self.long_length)
                && (-15..=80).contains(&self.mod_spacing)
                && (10..=300).contains(&self.long_density)
                && (1..=30).contains(&self.aim_seconds)
                && (150..=1500).contains(&self.result_ms)
                && (25..=250).contains(&self.aim_size)
                && (25..=250).contains(&self.aim_ur_scale)
                && self.aim_ur_decimals <= 2
                && (25..=300).contains(&self.timing_miss_scale)
                && (1..=30).contains(&self.timing_seconds)
                && self.pp_decimals <= 2
                && self.ur_decimals <= 2
                && (25..=200).contains(&self.shutter)
                && self.slider_border <= 200
                && (60..=140).contains(&self.slider_width)
                && self.slider_light <= 100,
            "画面或 HUD 设置超出范围"
        );
        Ok(())
    }
}
