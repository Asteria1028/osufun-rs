//! 导出使用的无窗口 GPU 后端，设备、贴图和读回缓冲随当前任务释放。
mod atlas;
mod batch;
mod budget;
mod context;
mod effects;
mod readback;
mod slider;
#[cfg(test)]
mod tests;

use super::{Canvas, Clock, Effects, FrameTime, Layers, Progress, Scene, Target, codec};
use anyhow::{Context as _, Result};
pub(super) use atlas::Key;
pub(super) use batch::Batch;
use context::Context;
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::atomic::AtomicBool,
};

#[derive(Debug)]
pub(super) struct DrawError;

impl std::fmt::Display for DrawError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("显卡绘制失败，请选择自动或 CPU 渲染")
    }
}
impl std::error::Error for DrawError {}

// 部分驱动在初始化或设备丢失时会触发底层断言。出错的整套设备随后销毁，绝不继续使用。
fn guarded<T>(op: impl FnOnce() -> Result<T>) -> Result<T> {
    catch_unwind(AssertUnwindSafe(op))
        .map_err(|_| DrawError)?
        .context(DrawError)
}

struct Renderer {
    ctx: Context,
    batch: Batch,
    target: wgpu::TextureView,
    filters: Option<effects::Filters>,
    output: readback::Readback,
}

impl Renderer {
    fn new(
        ctx: Context,
        back: &resvg::tiny_skia::Pixmap,
        frames: u64,
        options: Effects,
    ) -> Result<Self> {
        let batch = Batch::new(&ctx, back)?;
        let frame = ctx.texture(
            batch.size,
            wgpu::TextureFormat::Rgba8Unorm,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        );
        let target = frame.create_view(&Default::default());
        let filters = effects::Filters::new(&ctx, batch.size, options)?;
        let output = readback::Readback::new(
            &ctx,
            batch.size,
            &target,
            ctx.budget.frames.min(frames as usize),
        )?;
        ctx.check()?;
        Ok(Self {
            ctx,
            batch,
            target,
            filters,
            output,
        })
    }

    fn submit(
        &mut self,
        layers: &mut Layers,
        scene: &Scene<'_>,
        time: FrameTime,
        index: u64,
        cancel: &AtomicBool,
    ) -> Result<()> {
        let mut encoder = self.ctx.device.create_command_encoder(&Default::default());
        if let Some(filters) = &self.filters {
            for sub in time.samples(scene, layers.clip) {
                layers.world(Target::Gpu(&mut self.batch), scene, sub.ms, time.ms, cancel)?;
                let mut sample = self.ctx.device.create_command_encoder(&Default::default());
                self.batch.render(&mut sample, &filters.sample, true)?;
                filters.accumulate(&mut sample, sub.first, f64::from(sub.weight) / 256.);
                // 下一次采样会复用实例缓冲和图集空位，先提交前一次写入所对应的命令。
                self.ctx
                    .queue
                    .submit([sample.finish()])
                    .context("无法提交采样帧")?;
            }
            filters.finish(&mut encoder, &self.target);
        } else {
            layers.world(
                Target::Gpu(&mut self.batch),
                scene,
                time.ms,
                time.ms,
                cancel,
            )?;
        }
        layers
            .hud
            .enqueue(&mut self.batch, scene, layers.clip, time.ms);
        self.batch
            .render(&mut encoder, &self.target, self.filters.is_none())?;
        self.output.submit(index, encoder)
    }
}

pub(super) fn encode(
    spec: codec::Spec<'_>,
    prepare: impl FnOnce() -> Result<Canvas>,
    scene: &Scene<'_>,
    clock: &Clock,
    p: &Progress,
) -> Result<()> {
    let mut ctx = guarded(Context::new)?;
    ctx.budget = budget::Budget::plan(
        ctx.available,
        spec.encoding.memory_mib,
        [spec.width, spec.height],
        scene.style.effects,
        scene.style.video && scene.track.video.is_some(),
    )
    .context(DrawError)?;
    #[cfg(test)]
    eprintln!(
        "video memory allowance {}MiB, readback slots {}",
        ctx.available / (1024 * 1024),
        ctx.budget.frames
    );
    let Canvas {
        mut layers, back, ..
    } = prepare()?;
    // 底图只在开始时上传一次。GPU 合成 HUD 直接使用字形图集，不持有 CPU 的缩放缓存。
    layers.hud.release_cpu_tiles();
    let mut renderer = guarded(|| Renderer::new(ctx, &back, clock.frames, scene.style.effects))?;
    drop(back);
    let mut submitted = 0;
    codec::encode_nv12(spec, |index, bytes| {
        p.check()?;
        p.encoding();
        let result = guarded(|| {
            // 先填满固定长度的环形缓冲，此后每次补一帧并等待最早提交的一帧。
            let end = (index + renderer.output.capacity()).min(clock.frames);
            while submitted < end {
                let ms = clock.at(&scene.track.data, submitted);
                renderer.submit(
                    &mut layers,
                    scene,
                    FrameTime::new(ms, spec.fps),
                    submitted,
                    &p.cancel,
                )?;
                submitted += 1;
            }
            renderer.output.take(index, bytes, &p.cancel)
        });
        p.check()?;
        result?;
        p.complete_frame(index, clock.frames);
        Ok(())
    })
}
