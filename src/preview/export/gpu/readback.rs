//! 按显示顺序读回紧密排列的 NV12。GPU、导出线程和 FFmpeg 可以分别处理相邻三帧。
//! 一旦进入管道背压就停止提交，缓冲数与录像长度无关。
use super::Context;
use crate::preview::export::check_frame;
use anyhow::{Context as _, Result, bail, ensure};
use std::{
    sync::{
        atomic::AtomicBool,
        mpsc::{self, Receiver, TryRecvError},
    },
    time::{Duration, Instant},
};
use wgpu::{Buffer, BufferUsages as Usage};

struct Pending {
    index: wgpu::SubmissionIndex,
    ready: Receiver<bool>,
}
struct Slot {
    buffer: Buffer,
    pending: Option<Pending>,
}

pub(super) struct Readback {
    ctx: Context,
    convert: wgpu::ComputePipeline,
    bindings: wgpu::BindGroup,
    nv12: Buffer,
    size: [u32; 2],
    slots: Vec<Slot>,
}

impl Readback {
    pub fn new(
        ctx: &Context,
        [w, h]: [u32; 2],
        color: &wgpu::TextureView,
        count: usize,
    ) -> Result<Self> {
        ensure!(
            w.is_multiple_of(4) && h.is_multiple_of(2) && (1..=3).contains(&count),
            "视频帧尺寸有误"
        );
        let shader = ctx
            .device
            .create_shader_module(wgpu::include_wgsl!("nv12.wgsl"));
        ctx.check()?;
        let convert = ctx
            .device
            .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("movie BT.709"),
                layout: None,
                module: &shader,
                entry_point: Some("convert"),
                compilation_options: Default::default(),
                cache: None,
            });
        ctx.check()?;
        let bytes = u64::from(w) * u64::from(h) * 3 / 2;
        let nv12 = ctx.buffer(bytes, Usage::STORAGE | Usage::COPY_SRC);
        let bindings = ctx.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("movie NV12"),
            layout: &convert.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(color),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: nv12.as_entire_binding(),
                },
            ],
        });
        let slots = (0..count)
            .map(|_| Slot {
                buffer: ctx.buffer(bytes, Usage::MAP_READ | Usage::COPY_DST),
                pending: None,
            })
            .collect();
        ctx.check()?;
        Ok(Self {
            ctx: ctx.clone(),
            convert,
            bindings,
            nv12,
            size: [w, h],
            slots,
        })
    }

    pub fn capacity(&self) -> u64 {
        self.slots.len() as u64
    }

    pub fn submit(&mut self, frame: u64, mut encoder: wgpu::CommandEncoder) -> Result<()> {
        let n = (frame % self.capacity()) as usize;
        let slot = &mut self.slots[n];
        ensure!(slot.pending.is_none(), "显卡缓冲区仍在使用");
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&self.convert);
            pass.set_bind_group(0, &self.bindings, &[]);
            pass.dispatch_workgroups(self.size[0].div_ceil(32), self.size[1].div_ceil(16), 1);
        }
        encoder.copy_buffer_to_buffer(&self.nv12, 0, &slot.buffer, 0, self.nv12.size());
        let index = self
            .ctx
            .queue
            .submit([encoder.finish()])
            .context("无法提交显卡任务")?;
        self.ctx.check()?;
        let (tx, ready) = mpsc::sync_channel(1);
        slot.buffer
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| {
                let _ = tx.send(result.is_ok());
            });
        slot.pending = Some(Pending { index, ready });
        Ok(())
    }

    pub fn take(&mut self, frame: u64, bytes: &mut [u8], cancel: &AtomicBool) -> Result<()> {
        let n = (frame % self.capacity()) as usize;
        let slot = &mut self.slots[n];
        let job = slot.pending.take().context("尚未生成这一帧")?;
        let start = Instant::now();
        loop {
            check_frame(cancel)?;
            self.ctx.check()?;
            match job.ready.try_recv() {
                Ok(true) => break,
                Ok(false) | Err(TryRecvError::Disconnected) => bail!("无法读回视频帧"),
                Err(TryRecvError::Empty) => {}
            }
            ensure!(
                start.elapsed() < Duration::from_secs(15),
                "显卡长时间没有响应"
            );
            let poll = wgpu::PollType::Wait {
                submission_index: Some(job.index.clone()),
                timeout: Some(Duration::from_millis(40)),
            };
            match self.ctx.device.poll(poll) {
                Ok(_) | Err(wgpu::PollError::Timeout) => {}
                Err(_) => bail!("无法等待显卡完成绘制"),
            }
        }
        // 视图必须先于 unmap 和下一次 poll 释放。不能持有其借用等待管道，避免设备丢失时死锁。
        {
            let view = slot
                .buffer
                .slice(..)
                .get_mapped_range()
                .context("无法读取显卡缓冲区")?;
            ensure!(view.len() == bytes.len(), "显卡输出数据尺寸有误");
            bytes.copy_from_slice(&view);
        }
        slot.buffer.unmap();
        Ok(())
    }
}
