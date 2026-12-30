//! 静态滑条在首次出现时由 GPU 生成双通道遮罩。每个线段是一枚带圆头的
//! 实例，片元着色器计算像素中心到线段的距离。淡出时仅更新最终贴图的透明度。
use super::{
    super::field::View,
    Context,
    atlas::{Atlas, Region},
};
use crate::preview::{Mods, Point2 as P, standard::Body};
use anyhow::{Result, ensure};
use std::{collections::HashMap, ops::Range};
use wgpu::{BufferUsages, TextureFormat};

const AREAS: usize = 4 * 1024 * 1024;
const SEGMENTS: usize = 16 * 512;
const MAX_SLOTS: usize = 128;
type Segment = [[f32; 4]; 2];

#[derive(Clone)]
pub(super) struct Mask {
    pub region: Region,
    pub area: [f32; 4],
    pub texels: usize,
    target: wgpu::TextureView,
    transform: [f32; 3],
    extent: [u16; 2],
    used: u64,
}

struct Pending {
    target: wgpu::TextureView,
    range: Range<u32>,
}

pub(super) struct Sliders {
    pipeline: wgpu::RenderPipeline,
    buffer: wgpu::Buffer,
    slots: HashMap<usize, Mask>,
    segments: Vec<Segment>,
    pending: Vec<Pending>,
    max_texels: usize,
    frame: u64,
    texels: usize,
}

impl Sliders {
    pub fn new(ctx: &Context) -> Result<Self> {
        let module = ctx
            .device
            .create_shader_module(wgpu::include_wgsl!("slider.wgsl"));
        ctx.check()?;
        let merge = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Max,
        };
        let pipeline = ctx
            .device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("slider coverage"),
                layout: None,
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vertex"),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: size_of::<Segment>() as u64,
                        step_mode: wgpu::VertexStepMode::Instance,
                        attributes: &wgpu::vertex_attr_array![0=>Float32x4,1=>Float32x4],
                    })],
                    compilation_options: Default::default(),
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleStrip,
                    ..Default::default()
                },
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fragment"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: TextureFormat::Rg8Unorm,
                        blend: Some(wgpu::BlendState {
                            color: merge,
                            alpha: merge,
                        }),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            });
        ctx.check()?;
        let buffer = ctx.buffer(
            (SEGMENTS * size_of::<Segment>()) as u64,
            BufferUsages::VERTEX | BufferUsages::COPY_DST,
        );
        Ok(Self {
            max_texels: ctx.budget.slider_pixels,
            pipeline,
            buffer,
            slots: HashMap::new(),
            segments: Vec::new(),
            pending: Vec::new(),
            frame: 0,
            texels: 0,
        })
    }

    pub fn mask(&mut self, atlas: &Atlas, view: View, mods: Mods, body: Body<'_>) -> Option<Mask> {
        if let Some(mask) = self.slots.get_mut(&body.index)
            && mask.extent == body.extent
        {
            mask.used = self.frame;
            return Some(mask.clone());
        }
        if self.segments.len() + body.note.path.len().max(2) > SEGMENTS {
            return None;
        }
        if !self.slots.contains_key(&body.index) {
            let fresh = self.allocate(atlas, view, mods, body)?;
            self.texels += fresh.texels;
            self.slots.insert(body.index, fresh);
        }
        let mask = self.slots.get_mut(&body.index)?;
        // 伸缩时保留整个路径的包围盒及同一张纹理，只重新提交可见的圆头线段。
        // 每个曝光采样独立提交，下一次清空遮罩前前一张图的采样已经进入 GPU 队列。
        let [x, y, fit] = mask.transform;
        let size = mask.region.texels;
        let first = self.segments.len() as u32;
        let spec = [
            2. / size[2],
            -2. / size[3],
            body.radius * view.scale * fit,
            (body.radius - body.width).max(0.1) * view.scale * fit,
        ];
        let mut points = body.points().map(|p| view.point(p.flip(mods)));
        let mut a = points.next()?;
        for b in points {
            self.segments.push([
                [
                    (a.0 - x) * fit,
                    (a.1 - y) * fit,
                    (b.0 - x) * fit,
                    (b.1 - y) * fit,
                ],
                spec,
            ]);
            a = b;
        }
        self.pending.push(Pending {
            target: mask.target.clone(),
            range: first..self.segments.len() as u32,
        });
        mask.used = self.frame;
        mask.extent = body.extent;
        Some(mask.clone())
    }

    fn allocate(&mut self, atlas: &Atlas, view: View, mods: Mods, body: Body<'_>) -> Option<Mask> {
        let note = body.note;
        let start = view.point(note.pos.flip(mods));
        let (mut min, mut max) = (start, start);
        for &p in &note.path {
            let v = view.point(p.flip(mods));
            if !v.0.is_finite() || !v.1.is_finite() || v.0.abs() > 65536. || v.1.abs() > 65536. {
                return None;
            }
            min = P(min.0.min(v.0), min.1.min(v.1));
            max = P(max.0.max(v.0), max.1.max(v.1));
        }
        let pad = body.radius * view.scale + 2.;
        let x = (min.0 - pad).floor().max(0.);
        let y = (min.1 - pad).floor().max(0.);
        let [width, height] = view.size();
        let w = (max.0 + pad).ceil().min(width as f32) - x;
        let h = (max.1 + pad).ceil().min(height as f32) - y;
        if w <= 0. || h <= 0. {
            return None;
        }
        let fit = (AREAS as f32 / (w * h)).sqrt().min(1.);
        let size = [(w * fit).ceil() as u32, (h * fit).ceil() as u32];
        let texels = size[0] as usize * size[1] as usize;
        if texels == 0 {
            return None;
        }
        // 每个遮罩只有两个 8 位通道，最多驻留约 32 MiB。不覆盖当前提交尚未使用的槽位。
        while self.texels + texels > self.max_texels || self.slots.len() >= MAX_SLOTS {
            let oldest = *self
                .slots
                .iter()
                .filter(|(_, m)| m.used != self.frame)
                .min_by_key(|(_, m)| m.used)?
                .0;
            self.texels -= self.slots.remove(&oldest)?.texels;
        }
        let sheet = atlas.sheet(size, TextureFormat::Rg8Unorm);
        let (w, h) = (size[0] as f32 / fit, size[1] as f32 / fit);
        Some(Mask {
            region: sheet.region,
            target: sheet.texture.create_view(&Default::default()),
            transform: [x, y, fit],
            extent: body.extent,
            area: [x + w * 0.5, y + h * 0.5, w, h],
            texels,
            used: self.frame,
        })
    }

    pub fn render(&mut self, ctx: &Context, encoder: &mut wgpu::CommandEncoder) -> Result<()> {
        self.frame += 1;
        if self.pending.is_empty() {
            return Ok(());
        }
        ensure!(self.segments.len() <= SEGMENTS, "滑条采样超过每帧预算");
        if !self.segments.is_empty() {
            ctx.queue
                .write_buffer(&self.buffer, 0, bytemuck::cast_slice(&self.segments));
        }
        for item in self.pending.drain(..) {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &item.target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_vertex_buffer(0, self.buffer.slice(..));
            pass.draw(0..4, item.range);
        }
        self.segments.clear();
        Ok(())
    }
}
