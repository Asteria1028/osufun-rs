//! 一次只生成一帧，在工作线程等候映射。GPUI 收到的是已经按 BGRA 排列的小图，
//! 主线程无须等待设备，也不必逐像素换色。着色器和缓冲在整次播放中复用。
use super::{Frame, H, W};
use crate::graphics::Gpu;
use anyhow::{Context, Result, bail, ensure};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};
use wgpu::{Buffer, BufferUsages as Usage};

const BYTES: u64 = W as u64 * H as u64 * 4;
pub(crate) struct Renderer {
    gpu: Arc<Gpu>,
    pipeline: wgpu::ComputePipeline,
    group: wgpu::BindGroup,
    params: Buffer,
    pixels: Buffer,
    read: Buffer,
}

impl Renderer {
    pub fn new() -> Result<Self> {
        let gpu = Gpu::acquire()?;
        let device = &gpu.device;
        let module = device.create_shader_module(wgpu::include_wgsl!("scene.wgsl"));
        #[cfg(test)]
        if gpu.check().is_err() {
            eprintln!("{:?}", pollster::block_on(module.get_compilation_info()));
        }
        gpu.check()?;
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("music backdrop"),
            layout: None,
            module: &module,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: None,
        });
        gpu.check()?;
        let buffer = |size, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("music backdrop"),
                size,
                usage,
                mapped_at_creation: false,
            })
        };
        let params = buffer(
            size_of::<[[f32; 4]; 13]>() as u64,
            Usage::UNIFORM | Usage::COPY_DST,
        );
        let pixels = buffer(BYTES, Usage::STORAGE | Usage::COPY_SRC);
        let read = buffer(BYTES, Usage::MAP_READ | Usage::COPY_DST);
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("music backdrop"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: params.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: pixels.as_entire_binding(),
                },
            ],
        });
        gpu.check()?;
        Ok(Self {
            gpu,
            pipeline,
            group,
            params,
            pixels,
            read,
        })
    }

    pub fn draw(&self, frame: Frame, cancel: &AtomicBool) -> Result<image::RgbaImage> {
        ensure!(!cancel.load(Ordering::Acquire), "动效已关闭");
        self.gpu.check()?;
        self.gpu
            .queue
            .write_buffer(&self.params, 0, bytemuck::cast_slice(&frame.parameters()));
        let mut commands = self.gpu.device.create_command_encoder(&Default::default());
        {
            let mut pass = commands.begin_compute_pass(&Default::default());
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.group, &[]);
            pass.dispatch_workgroups(W / 8, H / 8, 1);
        }
        commands.copy_buffer_to_buffer(&self.pixels, 0, &self.read, 0, BYTES);
        let index = self
            .gpu
            .queue
            .submit([commands.finish()])
            .context("未能提交动效绘制")?;
        let (tx, rx) = mpsc::sync_channel(1);
        let slice = self.read.slice(..);
        slice.map_async(wgpu::MapMode::Read, move |result| {
            let _ = tx.send(result.is_ok());
        });
        let start = Instant::now();
        loop {
            ensure!(!cancel.load(Ordering::Acquire), "动效已关闭");
            ensure!(start.elapsed() < Duration::from_secs(3), "动效绘制超时");
            let poll = wgpu::PollType::Wait {
                submission_index: Some(index.clone()),
                timeout: Some(Duration::from_millis(30)),
            };
            match self.gpu.device.poll(poll) {
                Ok(_) | Err(wgpu::PollError::Timeout) => {}
                Err(_) => bail!("显卡暂时不可用"),
            }
            self.gpu.check()?;
            match rx.try_recv() {
                Ok(true) => break,
                Err(mpsc::TryRecvError::Empty) => {}
                _ => bail!("无法读取画面"),
            }
        }
        let pixels = slice.get_mapped_range().context("无法获取画面")?.to_vec();
        self.read.unmap();
        image::RgbaImage::from_raw(W, H, pixels).context("画面尺寸不符")
    }
}
