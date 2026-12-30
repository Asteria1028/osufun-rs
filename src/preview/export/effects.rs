//! 运动模糊在真实播放时间采样，不能直接把谱面毫秒数等分（尤其是加速、减速 Mods）。
//! HUD 在所有画面效果结束后才叠加。默认不需要任何额外缓冲。
use super::{Clip, Exposure, Scene};
use anyhow::{Result, ensure};
use resvg::tiny_skia::Pixmap;

pub(crate) const SAMPLES: [u8; 5] = [1, 2, 4, 8, 16];

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) enum Glow {
    #[default]
    Off,
    Soft,
    Bright,
}
impl Glow {
    pub(super) fn amount(self) -> f32 {
        match self {
            Self::Off => 0.,
            Self::Soft => 0.4,
            Self::Bright => 0.8,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Effects {
    pub samples: u8,
    pub glow: Glow,
}
impl Default for Effects {
    fn default() -> Self {
        Self {
            samples: 1,
            glow: Glow::Off,
        }
    }
}
impl Effects {
    pub fn validate(self) -> Result<()> {
        ensure!(SAMPLES.contains(&self.samples), "请选择支持的运动模糊档位");
        Ok(())
    }
}

#[derive(Clone, Copy)]
pub(crate) struct FrameTime {
    pub ms: f32,
    pub fps: u32,
}
impl FrameTime {
    pub fn new(ms: f32, fps: u32) -> Self {
        Self { ms, fps }
    }

    /// 对称快门用于常规预览，拖影只混合过去的帧。高于 100% 的曝光会跨过前一帧，
    /// 例如 16 倍、150% 时每张输出图使用 24 个采样。任意裁切点均可独立重建。
    pub(super) fn samples(self, scene: &Scene<'_>, clip: Clip) -> impl Iterator<Item = Subframe> {
        let style = scene.style;
        let rate = usize::from(style.effects.samples).clamp(1, 16);
        let width = f64::from(style.look.shutter) / 100.;
        let count = if rate == 1 {
            1
        } else {
            (rate as f64 * width.max(1.)).round().min(32.) as usize
        };
        let data = &scene.track.data;
        let center = if count == 1 {
            0.
        } else {
            data.real_time(f64::from(self.ms))
        };
        let curve = style.look.exposure;
        let mut weights = [1f64; 32];
        if count > 1 && curve != Exposure::Center {
            for (i, w) in weights[..count].iter_mut().enumerate() {
                let u = i as f64 / (count - 1) as f64;
                *w = 0.01
                    + if curve == Exposure::Linear {
                        u
                    } else {
                        (-((2. * u - 1.) * 1.5).powi(2)).exp()
                    };
            }
        }
        let total = weights[..count].iter().sum::<f64>();
        let mut sum = 0.;
        let mut assigned = 0;
        (0..count).map(move |i| {
            sum += weights[i];
            let upto = (sum * 256. / total).round() as u16;
            let weight = upto - assigned;
            assigned = upto;
            let t = if curve == Exposure::Linear {
                (i + 1) as f64 / count as f64 - 1.
            } else {
                (i as f64 + 0.5) / count as f64 - 0.5
            };
            let ms = if count == 1 {
                self.ms
            } else {
                let real = center + t * width * 1000. / f64::from(self.fps.max(1));
                (data.map_time(real) as f32).clamp(clip.start, clip.end)
            };
            Subframe {
                ms,
                weight,
                first: i == 0,
                last: i + 1 == count,
            }
        })
    }
}

#[derive(Clone, Copy)]
pub(super) struct Subframe {
    pub ms: f32,
    pub weight: u16,
    pub first: bool,
    pub last: bool,
}

// 权重总和固定为 256。最大通道和 255×256 加舍入余量仍小于 u16::MAX。
#[derive(Default)]
pub(super) struct Scratch {
    sum: Vec<[u16; 3]>,
    bright: Vec<[u8; 3]>,
    blur: Vec<[u8; 3]>,
}
impl Scratch {
    pub fn add(&mut self, pixels: &mut Pixmap, s: Subframe) {
        if s.first && s.last {
            return;
        }
        let rgba = pixels.data_mut().as_chunks_mut::<4>().0;
        self.sum.resize(rgba.len(), [0; 3]);
        for (sum, p) in self.sum.iter_mut().zip(rgba) {
            for i in 0..3 {
                let value = p[i] as u16 * s.weight;
                sum[i] = if s.first { value } else { sum[i] + value };
                if s.last {
                    p[i] = ((sum[i] + 128) >> 8) as u8;
                }
            }
        }
    }

    pub fn glow(&mut self, frame: &mut Pixmap, mode: Glow) {
        if mode == Glow::Off || frame.width() < 4 || frame.height() < 4 {
            return;
        }
        let stride = frame.width() as usize;
        let (w, h) = (stride / 4, frame.height() as usize / 4);
        let pixels = frame.data_mut().as_chunks_mut::<4>().0;
        self.bright.resize(w * h, [0; 3]);
        self.blur.resize(w * h, [0; 3]);
        // 每 4×4 像素提取一份高光，再做两次一维高斯近似，和 GPU 采用相同的权重。
        for (i, bright) in self.bright.iter_mut().enumerate() {
            let first = (i / w * stride + i % w) * 4;
            let mut rgb = [0u16; 3];
            for y in 0..4 {
                let start = first + stride * y;
                for p in &pixels[start..start + 4] {
                    for k in 0..3 {
                        rgb[k] += u16::from(p[k]);
                    }
                }
            }
            let peak = rgb[0].max(rgb[1]).max(rgb[2]) as f32 / (16. * 255.);
            let gain = ((peak - 0.55) / 0.45).clamp(0., 1.);
            *bright = rgb.map(|c| (c as f32 * (gain / 16.)).round() as u8);
        }
        for axis in [1, w] {
            for (i, out) in self.blur.iter_mut().enumerate() {
                let pos = if axis == 1 { i % w } else { i / w };
                let end = if axis == 1 { w - 1 } else { h - 1 };
                let mut rgb = [0u16; 3];
                for (j, weight) in [1u16, 4, 6, 4, 1].into_iter().enumerate() {
                    let p = (pos + j).saturating_sub(2).min(end);
                    let src = self.bright[i - pos * axis + p * axis];
                    for k in 0..3 {
                        rgb[k] += u16::from(src[k]) * weight;
                    }
                }
                *out = rgb.map(|v| ((v + 8) / 16) as u8);
            }
            std::mem::swap(&mut self.bright, &mut self.blur);
        }
        let scale = mode.amount() / 255.;
        let sample = |x: usize, n: usize| {
            let p = (x as f32 * 0.25 - 0.375).clamp(0., (n - 1) as f32);
            (p as usize, (p as usize + 1).min(n - 1), p.fract())
        };
        for (y, row) in pixels.chunks_exact_mut(stride).enumerate() {
            let (a, b, v) = sample(y, h);
            for (x, out) in row.iter_mut().enumerate() {
                let (l, r, u) = sample(x, w);
                for (k, channel) in out[..3].iter_mut().enumerate() {
                    let at = |j: usize| {
                        let c = self.bright[j * w + l][k] as f32;
                        c + u * (self.bright[j * w + r][k] as f32 - c)
                    };
                    let light = at(a) * (1. - v) + at(b) * v;
                    let base = *channel as f32;
                    *channel = (base + (255. - base) * light * scale).round() as u8;
                }
            }
        }
    }
}
