use super::{HEIGHTS, Settings, Style, layout::Layout};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Speed {
    Fast,
    #[default]
    Balanced,
    Quality,
}
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Encoding {
    pub speed: Speed,
    /// 0 跟随编码器默认值。指定目标码率时优先使用码率。
    pub quality: u8,
    pub mbps: u16,
    /// GPU 工作用量预算。只限制本程序的离屏缓冲，不包括驱动和外部 FFmpeg。
    pub memory_mib: u16,
}
impl Encoding {
    pub fn validate(self) -> Result<()> {
        ensure!(
            self.quality <= 51
                && self.mbps <= 300
                && matches!(self.memory_mib, 0 | 128 | 256 | 512 | 1024),
            "视频编码配置超出范围"
        );
        Ok(())
    }
}

pub(crate) use crate::preview::standard::{Exposure, Look, Trail};

impl Settings {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            HEIGHTS.contains(&self.height) && (1..=360).contains(&self.fps),
            "请选择有效分辨率和帧率"
        );
        self.encoding.validate()?;
        self.style.validate()
    }

    pub fn apply_live(&mut self) {
        self.style.overlay = Layout::preset(3);
        self.style.dim = 95;
        self.style.black_dim = true;
        self.style.rolling_score = true;
        self.style.rolling_accuracy = true;
        self.style.rolling_pp = true;
        self.style.look = Look {
            trail: Trail::Classic,
            exposure: Exposure::Linear,
            slider_width: 94,
            slider_border: 150,
            slider_light: 16,
            snake_in: true,
            snake_out: true,
            hidden_follow: true,
            follow_transition: true,
            live: true,
            hud_motion: true,
            result_ms: 1100,
            result_drift: false,
            tick_flash: false,
            skin_particles: true,
            shutter: 150,
            ..Default::default()
        };
    }
}

impl Style {
    pub fn validate(&self) -> Result<()> {
        self.effects.validate()?;
        self.look.validate()?;
        self.overlay.validate()?;
        ensure!(
            (0.5..=2.).contains(&self.cursor_scale)
                && self.dim <= 100
                && self.intro_dim.is_none_or(|v| v <= 100)
                && self.break_dim.is_none_or(|v| v <= 100)
                && self.cursor_color <= 0xffffff,
            "画面参数有误"
        );
        Ok(())
    }
}
