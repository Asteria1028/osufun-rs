//! 开启特效时才创建这些管线。累加始终只复用一张半精度画布，16 次采样也不存 16 张图。
use super::Context;
use crate::preview::export::{Effects, Glow};
use anyhow::Result;
use wgpu::{Color, CommandEncoder, LoadOp, TextureFormat, TextureView};

struct Pass {
    pipeline: wgpu::RenderPipeline,
    bindings: wgpu::BindGroup,
}

struct Builder<'a> {
    ctx: &'a Context,
    shader: wgpu::ShaderModule,
}

impl Builder<'_> {
    fn pass(
        &self,
        entry: &'static str,
        input: &TextureView,
        glow: Option<(&TextureView, f32)>,
        accumulate: bool,
    ) -> Result<Pass> {
        let device = &self.ctx.device;
        let format = if accumulate {
            TextureFormat::Rgba16Float
        } else {
            TextureFormat::Rgba8Unorm
        };
        let add = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::Constant,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        };
        let strength = [("strength", glow.map_or(0., |(_, v)| f64::from(v)))];
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(entry),
            layout: None,
            vertex: wgpu::VertexState {
                module: &self.shader,
                entry_point: Some("vertex"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &self.shader,
                entry_point: Some(entry),
                compilation_options: wgpu::PipelineCompilationOptions {
                    constants: if glow.is_some() { &strength } else { &[] },
                    ..Default::default()
                },
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: accumulate.then_some(wgpu::BlendState {
                        color: add,
                        alpha: add,
                    }),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        self.ctx.check()?;
        let mut entries = vec![wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::TextureView(input),
        }];
        let sampler;
        if let Some((v, _)) = glow {
            sampler = device.create_sampler(&wgpu::SamplerDescriptor {
                min_filter: wgpu::FilterMode::Linear,
                mag_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            });
            entries.extend([
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(v),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
            ]);
        }
        let bindings = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(entry),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &entries,
        });
        self.ctx.check()?;
        Ok(Pass { pipeline, bindings })
    }
}

impl Pass {
    fn run(
        &self,
        encoder: &mut CommandEncoder,
        target: &TextureView,
        clear: bool,
        weight: Option<f64>,
    ) {
        let load = if clear {
            LoadOp::Clear(Color::TRANSPARENT)
        } else {
            LoadOp::Load
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations {
                    load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&self.pipeline);
        if let Some(v) = weight {
            pass.set_blend_constant(Color {
                r: v,
                g: v,
                b: v,
                a: v,
            });
        }
        pass.set_bind_group(0, &self.bindings, &[]);
        pass.draw(0..3, 0..1);
    }
}

struct Accumulation {
    sum: TextureView,
    add: Pass,
}

struct Bloom {
    a: TextureView,
    b: TextureView,
    highlights: Pass,
    horizontal: Pass,
    vertical: Pass,
}

pub(super) struct Filters {
    pub sample: TextureView,
    accumulation: Option<Accumulation>,
    bloom: Option<Bloom>,
    finish: Pass,
}

impl Filters {
    pub fn new(ctx: &Context, size: [u32; 2], opts: Effects) -> Result<Option<Self>> {
        if opts == Effects::default() {
            return Ok(None);
        }
        let builder = Builder {
            ctx,
            shader: ctx
                .device
                .create_shader_module(wgpu::include_wgsl!("effects.wgsl")),
        };
        ctx.check()?;
        let view = |sz, fmt| {
            ctx.texture(sz, fmt, wgpu::TextureUsages::RENDER_ATTACHMENT)
                .create_view(&Default::default())
        };
        let sample = view(size, TextureFormat::Rgba8Unorm);
        let accumulation = if opts.samples > 1 {
            Some(Accumulation {
                sum: view(size, TextureFormat::Rgba16Float),
                add: builder.pass("copy", &sample, None, true)?,
            })
        } else {
            None
        };
        let source = accumulation.as_ref().map_or(&sample, |a| &a.sum);
        let (bloom, finish) = if opts.glow == Glow::Off {
            (None, builder.pass("copy", source, None, false)?)
        } else {
            let reduced = size.map(|x| x / 4);
            let a = view(reduced, TextureFormat::Rgba8Unorm);
            let b = view(reduced, TextureFormat::Rgba8Unorm);
            let highlights = builder.pass("highlights", source, None, false)?;
            let horizontal = builder.pass("horizontal", &a, None, false)?;
            let vertical = builder.pass("vertical", &b, None, false)?;
            let finish =
                builder.pass("composite", source, Some((&a, opts.glow.amount())), false)?;
            (
                Some(Bloom {
                    a,
                    b,
                    highlights,
                    horizontal,
                    vertical,
                }),
                finish,
            )
        };
        Ok(Some(Self {
            sample,
            accumulation,
            bloom,
            finish,
        }))
    }

    pub fn accumulate(&self, encoder: &mut CommandEncoder, first: bool, weight: f64) {
        if let Some(a) = &self.accumulation {
            a.add.run(encoder, &a.sum, first, Some(weight));
        }
    }

    pub fn finish(&self, encoder: &mut CommandEncoder, target: &TextureView) {
        if let Some(b) = &self.bloom {
            b.highlights.run(encoder, &b.a, true, None);
            b.horizontal.run(encoder, &b.b, true, None);
            b.vertical.run(encoder, &b.a, true, None);
        }
        self.finish.run(encoder, target, true, None);
    }
}
