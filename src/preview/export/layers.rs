//! 两个导出后端和静态预览共用绘制顺序。视频或底图 → 故事板后景 → 暗化 →
//! 物件、判定、光标 → 故事板前景。HUD 在运动模糊和柔光完成后单独绘制。
use super::{Clip, Scene, check_frame, field, gpu, hud};
use crate::{preview::video, skin::sprite::SpriteStyle, storyboard};
use anyhow::Result;
use resvg::tiny_skia::Pixmap;
use std::sync::atomic::AtomicBool;

impl super::Style {
    pub(crate) fn lightest_dim(&self) -> u8 {
        self.dim
            .min(self.intro_dim.unwrap_or(100))
            .min(self.break_dim.unwrap_or(100))
    }
}

impl Scene<'_> {
    pub(super) fn changing_dim(&self) -> bool {
        self.style.intro_dim.is_some_and(|v| v != self.style.dim)
            || (!self.track.breaks.is_empty()
                && self.style.break_dim.is_some_and(|v| v != self.style.dim))
    }

    pub(super) fn backdrop_dim(&self, story: bool) -> u8 {
        if story || self.changing_dim() {
            0
        } else {
            self.style.dim
        }
    }

    fn dim_at(&self, clip: Clip, ms: f32) -> u8 {
        let normal = self.style.dim;
        let data = &self.track.data;
        let ramp = |from: u8, to: u8, elapsed: f32| {
            let left = (1. - elapsed / 1000.).clamp(0., 1.);
            (f32::from(to) + (f32::from(from) - f32::from(to)) * left * left).round() as u8
        };
        if let Some(rest) = self.style.break_dim {
            let pauses = &self.track.breaks;
            let upto = pauses.partition_point(|p| p.0 <= ms);
            if let Some(&(start, end)) = pauses[..upto].last() {
                let now = data.real_ms(ms);
                let a = data.real_ms(start);
                let b = data.real_ms(end);
                if b - a >= 1000. && now < b + 1000. {
                    return if now < b {
                        ramp(normal, rest, now - a)
                    } else {
                        ramp(rest, normal, now - b)
                    };
                }
            }
        }
        if let Some(intro) = self.style.intro_dim {
            // 片段第一帧已经过了第一组物件的提前时间，不另加片头改变剪辑长度。
            let start = (clip.start - self.mods.approach(self.chart.ar)).max(0.);
            return ramp(intro, normal, data.real_ms(ms) - data.real_ms(start));
        }
        normal
    }
}

pub(super) struct Layers {
    pub field: field::Field,
    pub hud: hud::Hud,
    pub clip: Clip,
    pub story: Option<storyboard::offline::Layer>,
    pub video: Option<video::offline::Offline>,
}

pub(super) enum Target<'a> {
    Cpu(&'a mut Pixmap, &'a Pixmap),
    Gpu(&'a mut gpu::Batch),
}

impl Target<'_> {
    fn background(
        &mut self,
        video: Option<&mut video::offline::Offline>,
        ms: f32,
        dim: u8,
        cancel: &AtomicBool,
    ) -> Result<bool> {
        match self {
            Self::Cpu(frame, back) => {
                if let Some(video) = video
                    && video.blit(frame, ms, dim, cancel)?
                {
                    return Ok(true);
                }
                frame.data_mut().copy_from_slice(back.data());
            }
            Self::Gpu(batch) => {
                if let Some(video) = video
                    && let Some(frame) = video.raw(ms, cancel)?
                {
                    batch.video(frame.slot, frame.image, frame.offset);
                    return Ok(true);
                }
                batch.background();
            }
        }
        Ok(false)
    }

    fn sprites(
        &mut self,
        layer: &mut storyboard::offline::Layer,
        script: &storyboard::Storyboard,
        ms: f32,
        front: bool,
        dim: u8,
    ) {
        match self {
            Self::Cpu(frame, _) => layer.paint(frame, script, ms, front, dim),
            Self::Gpu(batch) => {
                if front || dim < 100 {
                    layer.enqueue(*batch, script, ms, front);
                    batch.reset_clip();
                }
            }
        }
    }
}

impl Layers {
    pub fn world(
        &mut self,
        mut target: Target<'_>,
        scene: &Scene<'_>,
        ms: f32,
        video_ms: f32,
        cancel: &AtomicBool,
    ) -> Result<()> {
        check_frame(cancel)?;
        let changing = scene.changing_dim();
        let dim = if changing {
            scene.dim_at(self.clip, ms)
        } else {
            scene.style.dim
        };
        let base = if scene.style.black_dim { 0 } else { dim };
        let story = self.story.is_some();
        // 宽快门会覆盖上一帧的时刻。视频按输出帧取样，避免解码器每帧回退重启。
        let video = target.background(
            self.video.as_mut(),
            video_ms,
            if story { 0 } else { base },
            cancel,
        )?;
        if let Some((layer, script)) = self.story.as_mut().zip(scene.track.storyboard.as_ref()) {
            target.sprites(layer, script, ms, false, base);
        }
        // CPU 视频合成时已调暗，普通静态底图在解码时也已调暗。GPU 经线性采样的视频和
        // 含加色精灵的故事板则必须等背景合成后再统一暗化。
        if dim > 0
            && (story || video || changing)
            && let Target::Cpu(pixels, _) = &mut target
        {
            if scene.style.black_dim {
                let gain = u16::from(100 - dim);
                for p in pixels.data_mut().as_chunks_mut::<4>().0 {
                    for c in &mut p[..3] {
                        *c = ((u16::from(*c) * gain + 50) / 100) as u8;
                    }
                }
            } else if !story && !video {
                storyboard::offline::darken(pixels, dim);
            }
        }
        if dim > 0
            && (story || video || changing)
            && let Target::Gpu(batch) = &mut target
        {
            batch.solid(
                batch.screen(),
                SpriteStyle {
                    tint: if scene.style.black_dim { 0 } else { 0x0a0b14 },
                    opacity: dim as f32 / 100.,
                    ..Default::default()
                },
            );
        }
        check_frame(cancel)?;
        match &mut target {
            Target::Cpu(frame, _) => self.field.paint(frame, scene, ms),
            Target::Gpu(batch) => self.field.enqueue(batch, scene, ms),
        }
        check_frame(cancel)?;
        if let Some((layer, script)) = self.story.as_mut().zip(scene.track.storyboard.as_ref()) {
            target.sprites(layer, script, ms, true, dim);
        }
        self.hud.sample(target, scene, ms);
        check_frame(cancel)
    }
}
