//! 播放器只向后台提交颜色、节拍和最近的电平，不传文件路径或音频数据。
//! 效果在固定尺寸的工作缓冲中生成，窗口大小和系统缩放不增加回读量。
mod renderer;
pub(crate) use renderer::Renderer;
use serde::{Deserialize, Serialize};

pub const W: u32 = 512;
pub const H: u32 = 288;

#[derive(Default, Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub(crate) enum Scene {
    Classic,
    #[default]
    Aurora,
    Orbit,
    Waves,
}
#[derive(Default, Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub(crate) enum Strength {
    Subtle,
    #[default]
    Normal,
    Rich,
}
#[derive(Default, Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub(crate) enum Rate {
    Low,
    #[default]
    Normal,
    High,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Settings {
    pub scene: Scene,
    pub strength: Strength,
    pub rate: Rate,
    pub rim: bool,
    pub dust: bool,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            scene: Default::default(),
            strength: Default::default(),
            rate: Default::default(),
            rim: true,
            dust: true,
        }
    }
}

impl Settings {
    pub fn fps(self, active: bool) -> u32 {
        if !active {
            return 12;
        }
        match self.rate {
            Rate::Low => 15,
            Rate::Normal => 30,
            Rate::High => 60,
        }
    }

    pub fn power(self) -> f32 {
        match self.strength {
            Strength::Subtle => 0.54,
            Strength::Normal => 0.82,
            Strength::Rich => 1.12,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Frame {
    pub options: Settings,
    pub fade: Option<(Scene, f32)>,
    pub colors: [[f32; 3]; 2],
    pub levels: [f32; 32],
    pub bass_treble: [f32; 2],
    pub seconds: f32,
    pub ratio: f32,
    pub pulse: f32,
    pub kiai: f32,
    pub anchor: [f32; 2],
}

impl Frame {
    fn parameters(&self) -> [[f32; 4]; 13] {
        let mut params = [[0.; 4]; 13];
        let mode = |scene: Scene| match scene {
            Scene::Classic => 0.,
            Scene::Aurora => 1.,
            Scene::Orbit => 2.,
            Scene::Waves => 3.,
        };
        let levels = self.levels.map(|v| {
            if v.is_finite() {
                (v * 2.8).clamp(0., 1.)
            } else {
                0.
            }
        });
        let energy = levels[26..].iter().sum::<f32>() / 6.;
        params[0] = [
            self.seconds,
            self.ratio.clamp(0.75, 3.),
            mode(self.options.scene),
            self.options.power(),
        ];
        let [a, b] = self.colors;
        params[1] = [a[0], a[1], a[2], energy];
        params[2] = [b[0], b[1], b[2], self.pulse.clamp(0., 1.)];
        params[3] = [
            self.kiai.clamp(0., 1.),
            f32::from(self.options.dust),
            self.anchor[0],
            self.anchor[1],
        ];
        params[4..12].copy_from_slice(levels.as_chunks::<4>().0);
        if let Some((previous, weight)) = self.fade {
            params[12] = [mode(previous), weight.clamp(0., 1.), 0., 0.];
        }
        params[12][2..].copy_from_slice(&self.bass_treble);
        params
    }
}

#[cfg(test)]
mod tests;
