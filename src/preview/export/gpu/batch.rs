//! 连续使用同一张图集且裁剪相同的实例合为一次绘制。半透明物件严格保持原顺序。
use super::{
    Context,
    atlas::{Atlas, Key, Region, Sheet},
};
use crate::skin::sprite::SpriteStyle;
use anyhow::{Result, ensure};
use resvg::tiny_skia::Pixmap;
use std::ops::Range;
use wgpu::{BufferUsages, TextureFormat};

type Instance = [[f32; 4]; 5];
// 实况多次曝光时 HUD 和场景共用实例缓冲。上限 1.25 MiB，计入固定预算。
const MAX_QUADS: usize = 16_384;

struct Run {
    group: wgpu::BindGroup,
    clip: [u32; 4],
    indices: Range<u32>,
}

impl crate::storyboard::offline::Sprites for Batch {
    fn size(&self) -> [u32; 2] {
        self.size
    }
    fn clip(&mut self, area: [u32; 4]) {
        self.clip = area;
    }
    fn sprite(&mut self, id: usize, bitmap: &Pixmap, area: [f32; 4], style: SpriteStyle) {
        self.image(Key::Story(id), bitmap, area, style);
    }
}

pub(in crate::preview::export) struct Batch {
    ctx: Context,
    pipeline: wgpu::RenderPipeline,
    buffer: wgpu::Buffer,
    atlas: Atlas,
    sliders: super::slider::Sliders,
    background: Sheet,
    video: Option<(u32, Sheet)>,
    pub size: [u32; 2],
    pub clip: [u32; 4],
    instances: Vec<Instance>,
    runs: Vec<Run>,
    overflow: bool,
}

impl Batch {
    pub(super) fn new(ctx: &Context, back: &Pixmap) -> Result<Self> {
        let shader = ctx
            .device
            .create_shader_module(wgpu::include_wgsl!("quad.wgsl"));
        ctx.check()?;
        let attributes = wgpu::vertex_attr_array![
            0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Float32x4, 4 => Float32x4,
        ];
        let pipeline = ctx
            .device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("movie sprites"),
                layout: None,
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vertex"),
                    compilation_options: Default::default(),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: size_of::<Instance>() as u64,
                        step_mode: wgpu::VertexStepMode::Instance,
                        attributes: &attributes,
                    })],
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleStrip,
                    ..Default::default()
                },
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("fragment"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: TextureFormat::Rgba8Unorm,
                        blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            });
        ctx.check()?;
        let atlas = Atlas::new(ctx, pipeline.get_bind_group_layout(0));
        let size = [back.width(), back.height()];
        let background = atlas.sheet(size, TextureFormat::Rgba8Unorm);
        ctx.upload(&background.texture, [0, 0], size, back.data());
        let buffer = ctx.buffer(
            (MAX_QUADS * size_of::<Instance>()) as u64,
            BufferUsages::VERTEX | BufferUsages::COPY_DST,
        );
        ctx.check()?;
        Ok(Self {
            ctx: ctx.clone(),
            pipeline,
            buffer,
            atlas,
            sliders: super::slider::Sliders::new(ctx)?,
            background,
            video: None,
            size,
            clip: [0, 0, size[0], size[1]],
            instances: Vec::new(),
            runs: Vec::new(),
            overflow: false,
        })
    }

    pub fn reset_clip(&mut self) {
        self.clip = [0, 0, self.size[0], self.size[1]];
    }

    fn push(
        &mut self,
        region: Option<Region>,
        [cx, cy, w, h]: [f32; 4],
        style: SpriteStyle,
        shape: [f32; 2],
        opaque: bool,
    ) {
        if style.opacity <= 0. || w <= 0. || h <= 0. {
            return;
        }
        let (sin, cos) = style.radians.sin_cos();
        let dx = if style.flip_x { -w * 0.5 } else { w * 0.5 };
        let dy = if style.flip_y { -h * 0.5 } else { h * 0.5 };
        let [_, r, g, b] = style.tint.to_be_bytes();
        let x = 2. / self.size[0] as f32;
        let y = -2. / self.size[1] as f32;
        let instance = [
            [cx * x - 1., cy * y + 1., x, y],
            [dx * cos, dx * sin, -dy * sin, dy * cos],
            region.as_ref().map_or([0.; 4], |s| s.texels),
            [
                r as f32 / 255.,
                g as f32 / 255.,
                b as f32 / 255.,
                style.opacity.min(1.),
            ],
            [
                shape[0],
                shape[1],
                f32::from(style.additive),
                f32::from(opaque),
            ],
        ];
        if !instance.iter().flatten().all(|f| f.is_finite()) {
            return;
        }
        let index = self.instances.len() as u32;
        if self.instances.len() >= MAX_QUADS {
            self.overflow = true;
            return;
        }
        self.instances.push(instance);
        if let Some(last) = self.runs.last_mut()
            && last.clip == self.clip
            && region.as_ref().is_none_or(|s| last.group == s.group)
        {
            last.indices.end += 1;
        } else {
            let group = region
                .map(|s| s.group)
                .unwrap_or_else(|| self.background.region.group.clone());
            self.runs.push(Run {
                group,
                clip: self.clip,
                indices: index..index + 1,
            });
        }
    }

    pub fn image(&mut self, key: Key, bitmap: &Pixmap, area: [f32; 4], style: SpriteStyle) {
        if self.overflow {
            return;
        }
        if let Some(region) = self.atlas.find(key, bitmap) {
            self.push(Some(region), area, style, [0., 0.], false);
        } else {
            self.overflow = true;
        }
    }

    pub fn solid(&mut self, area: [f32; 4], style: SpriteStyle) {
        self.push(None, area, style, [-1., 0.], false);
    }
    pub fn circle(&mut self, center: [f32; 2], r: f32, width: f32, color: u32, opacity: f32) {
        if r <= 0. {
            return;
        }
        let side = 2. * r + 1.;
        let inner = if width > 0. { (r - width).max(0.) } else { 0. };
        let style = SpriteStyle {
            tint: color,
            opacity,
            ..Default::default()
        };
        self.push(
            None,
            [center[0], center[1], side, side],
            style,
            [r, inner],
            false,
        );
    }

    pub fn screen(&self) -> [f32; 4] {
        let [w, h] = self.size.map(|x| x as f32);
        [w * 0.5, h * 0.5, w, h]
    }

    pub fn background(&mut self) {
        self.push(
            Some(self.background.region.clone()),
            self.screen(),
            Default::default(),
            [0., 0.],
            false,
        );
    }

    pub fn video(&mut self, slot: u32, raw: &image::RgbaImage, offset: (f32, f32)) {
        let size = [raw.width(), raw.height()];
        if self
            .video
            .as_ref()
            .is_none_or(|(_, s)| s.texture.width() != size[0] || s.texture.height() != size[1])
        {
            self.video = Some((u32::MAX, self.atlas.sheet(size, TextureFormat::Bgra8Unorm)));
        }
        let (last, sheet) = self.video.as_mut().unwrap();
        if *last != slot {
            self.ctx.upload(&sheet.texture, [0, 0], size, raw.as_raw());
            *last = slot;
        }
        let [w, h] = self.size.map(|x| x as f32);
        let [iw, ih] = size.map(|x| x as f32);
        let scale = (w / iw).min(h / ih);
        let area = [
            w * 0.5 + offset.0 * h / 480.,
            h * 0.5 + offset.1 * h / 480.,
            iw * scale,
            ih * scale,
        ];
        let region = sheet.region.clone();
        // 视频以原始 BGRA 尺寸上传，缩放交给线性采样器，黑边由 clear 提供。
        self.push(Some(region), area, Default::default(), [0., 0.], true);
    }

    /// 返回 None 时可用既有的受限 CPU 栅格器处理异常轮廓或显存不足的情况。
    pub fn slider(
        &mut self,
        view: super::super::field::View,
        mods: crate::preview::Mods,
        body: crate::preview::standard::Body<'_>,
        budget: usize,
    ) -> Option<(usize, usize)> {
        let mask = self.sliders.mask(&self.atlas, view, mods, body)?;
        let cost = (mask.area[2] * mask.area[3]) as usize;
        if cost > budget {
            return Some((0, 0));
        }
        let style = SpriteStyle {
            tint: body.track,
            opacity: body.alpha,
            ..Default::default()
        };
        self.push(
            Some(mask.region),
            mask.area,
            style,
            [-2. - f32::from(body.light) / 100., body.border as f32],
            false,
        );
        Some((mask.texels, cost))
    }

    pub fn render(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        clear: bool,
    ) -> Result<()> {
        self.ctx.check()?;
        ensure!(!self.overflow, "当前画面超出显卡素材预算");
        self.sliders.render(&self.ctx, encoder)?;
        if self.instances.is_empty() && !clear {
            return Ok(());
        }
        self.ctx
            .queue
            .write_buffer(&self.buffer, 0, bytemuck::cast_slice(&self.instances));
        let color = wgpu::Color {
            r: 5. / 255.,
            g: 6. / 255.,
            b: 11. / 255.,
            a: 1.,
        };
        let load = if clear {
            wgpu::LoadOp::Clear(color)
        } else {
            wgpu::LoadOp::Load
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_vertex_buffer(0, self.buffer.slice(..));
        for run in &self.runs {
            let [x, y, w, h] = run.clip;
            pass.set_scissor_rect(x, y, w, h);
            pass.set_bind_group(0, &run.group, &[]);
            pass.draw(0..4, run.indices.clone());
        }
        drop(pass);
        self.instances.clear();
        self.runs.clear();
        self.atlas.submitted();
        Ok(())
    }
}
