//! 先在工作线程采样一次难度，再将曲线光栅化成两张小图。逐帧只改变前景的裁剪宽度。
use super::{Area, Frame, Item, Overlay, Scene, Target};
use crate::preview::{
    Chart, Resources,
    recording::{
        ReplayTrack,
        analysis::{Metric, Pressure},
    },
};
use anyhow::{Context, Result};
use resvg::tiny_skia::{
    FillRule, FilterQuality, Paint, PathBuilder, Pattern, Pixmap, Rect, SpreadMode, Transform,
};
use std::sync::atomic::AtomicBool;

const WIDTH: u32 = 364;
const HEIGHT: u32 = 198;
const SAMPLES: usize = 240;

fn range(chart: &Chart) -> (f32, f32) {
    let first = chart.notes.first().map_or(0., |n| n.start);
    let end = chart.notes.last().map_or(chart.duration, |n| n.end);
    (first, (end - first).max(1.))
}

/// 阶段内分别取瞄准与速度压力的最大值。这里只提供相对起伏，数值不等同于星数。
pub(in crate::preview::export) fn strain(
    source: &Resources,
    track: &ReplayTrack,
    chart: &Chart,
    cancel: &AtomicBool,
) -> Vec<f32> {
    let Ok(data) = Pressure::build(source, &track.data, &track.judgements, cancel) else {
        return Vec::new();
    };
    let (start, duration) = range(chart);
    let step = duration / SAMPLES as f32;
    let mut result = Vec::with_capacity(SAMPLES);
    for i in 0..SAMPLES {
        let from = start + i as f32 * step;
        let axis = |m| data.range_peak(m, from, from + step).unwrap_or(0.);
        result.push(axis(Metric::AimPressure).hypot(axis(Metric::SpeedPressure)));
    }
    if result.iter().all(|&v| v <= 0.) {
        result.clear();
    }
    result
}

pub(super) struct Curve {
    color: u32,
    back: Pixmap,
    front: Pixmap,
}

impl Curve {
    #[cfg(test)]
    pub fn bytes(&self) -> usize {
        self.back.data().len() + self.front.data().len()
    }

    fn new(bins: &[f32], color: u32) -> Result<Self> {
        // 三角核平滑后再归一化。保持短峰，同时避免单像素柱在视频压缩时产生条纹。
        let mut samples = [0.; SAMPLES];
        if !bins.is_empty() {
            for (i, value) in samples.iter_mut().enumerate() {
                for d in 0..=6 {
                    let j = (i + d).saturating_sub(3).min(SAMPLES - 1);
                    let x = bins[j * bins.len() / SAMPLES];
                    *value += x.max(0.) * (4 - d.abs_diff(3)) as f32;
                }
            }
        }
        let max = samples.iter().copied().fold(0.0001, f32::max);
        let mut path = PathBuilder::new();
        path.move_to(0., HEIGHT as f32);
        for (i, &y) in samples.iter().enumerate() {
            path.line_to(
                i as f32 * WIDTH as f32 / (SAMPLES - 1) as f32,
                HEIGHT as f32 * (1. - y / max),
            );
        }
        path.line_to(WIDTH as f32, HEIGHT as f32);
        path.close();
        let path = path.finish().context("无法绘制难度曲线")?;
        let image = |color: u32| -> Result<Pixmap> {
            let mut pixels = Pixmap::new(WIDTH, HEIGHT).context("无法创建曲线图层")?;
            let mut paint = Paint::default();
            paint.set_color_rgba8((color >> 16) as u8, (color >> 8) as u8, color as u8, 255);
            pixels.fill_path(
                &path,
                &paint,
                FillRule::Winding,
                Transform::identity(),
                None,
            );
            Ok(pixels)
        };
        Ok(Self {
            color,
            back: image(0x333338)?,
            front: image(color)?,
        })
    }
}

impl Overlay {
    pub(in crate::preview::export::hud) fn prepare_curve(
        &mut self,
        scene: &Scene<'_>,
    ) -> Result<()> {
        let slot = scene.style.overlay.slots[Item::Density as usize];
        if !slot.enabled {
            self.curve = None;
        } else if self.curve.as_ref().is_none_or(|c| c.color != slot.color) {
            let samples = scene
                .strain
                .filter(|s| !s.is_empty())
                .unwrap_or(&scene.chart.density);
            self.curve = Some(Curve::new(samples, slot.color)?);
        }
        Ok(())
    }
}

impl Frame<'_, '_> {
    pub(super) fn density(&mut self, a: Area, curve: &Curve) {
        let (start, len) = range(self.scene.chart);
        let t = ((self.ms - start) / len).clamp(0., 1.);
        let scale = a.w / WIDTH as f32;
        // 前后两层各自裁剪，不叠加不透明度，半透明曲线在分界点也没有暗线。
        let split = (a.x + a.w * t).round();
        for (image, left, right) in [
            (&curve.back, split, (a.x + a.w).ceil()),
            (&curve.front, a.x.floor(), split),
        ] {
            if right <= left {
                continue;
            }
            match self.out {
                Target::Cpu(out) => {
                    let Some(rect) = Rect::from_xywh(left, a.y, right - left, a.h) else {
                        continue;
                    };
                    let transform = Transform::from_row(scale, 0., 0., scale, a.x, a.y);
                    let paint = Paint {
                        shader: Pattern::new(
                            image.as_ref(),
                            SpreadMode::Pad,
                            FilterQuality::Bilinear,
                            a.opacity,
                            transform,
                        ),
                        anti_alias: false,
                        ..Default::default()
                    };
                    out.fill_rect(rect, &paint, Transform::identity(), None);
                }
                Target::Gpu(batch) => {
                    let x = left as u32;
                    let w = (right as u32).min(batch.size[0]).saturating_sub(x);
                    if w == 0 {
                        continue;
                    }
                    batch.clip = [x, 0, w, batch.size[1]];
                    self.out.stamp(image, a.x, a.y, scale, a.opacity);
                    if let Target::Gpu(batch) = self.out {
                        batch.reset_clip();
                    }
                }
            }
        }
    }
}

#[test]
fn empty_sparse_and_dense_curves_have_the_same_bounded_storage() {
    for samples in [&[][..], &[0.], &[1., 0., 0.8, 1.], &[0.5; 4096]] {
        let curve = Curve::new(samples, 0x77ff33).unwrap();
        assert_eq!(curve.bytes(), (WIDTH * HEIGHT * 8) as usize);
        assert_eq!(
            curve
                .front
                .data()
                .as_chunks::<4>()
                .0
                .iter()
                .any(|p| p[3] > 0),
            samples.iter().any(|&n| n > 0.)
        );
    }
}
