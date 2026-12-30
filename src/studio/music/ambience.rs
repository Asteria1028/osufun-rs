//! 背景是一块独立的 GPUI 视图，只接收最新的播放器状态。每次请求一帧，
//! 等它上屏后才请求下一帧。窗口隐藏、离开播放器或启用视频时释放视图资源。
use super::Music;
use crate::music::ambience::{Frame, Renderer, Settings};
use gpui_kit::{App, Context, RenderImage, Task};
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

#[derive(Clone, Copy)]
pub(crate) struct Input {
    frame: Frame,
    stamp: Instant,
    rate: f32,
    fps: u32,
    token: u64,
}

impl Music {
    pub(crate) fn light_input(
        &self,
        options: Settings,
        colors: [[f32; 3]; 2],
        ratio: f32,
        anchor: [f32; 2],
        rhythm: bool,
        active: bool,
    ) -> Input {
        let now = Instant::now();
        let beat = self.beat().filter(|_| rhythm);
        let pulse = beat.as_ref().map_or(0., |b| {
            (1. - b.phase).powi(3) * if b.downbeat { 1. } else { 0.68 }
        });
        let kiai = f32::from(beat.is_some_and(|b| b.kiai));
        let clock = self.clock.at(now);
        let bass_treble = self.bands().filter(|_| rhythm).map_or([0.; 2], |bands| {
            [
                bands[..8].iter().sum::<f32>() / 8.,
                bands[24..].iter().sum::<f32>() / 8.,
            ]
        });
        Input {
            frame: Frame {
                options,
                fade: None,
                colors,
                ratio,
                pulse,
                kiai,
                anchor,
                seconds: clock.as_secs_f32(),
                levels: if rhythm { self.levels() } else { [0.; 32] },
                bass_treble,
            },
            stamp: now,
            rate: if self.animated && !self.scrubbing {
                self.tuning.rate()
            } else {
                0.
            },
            fps: options.fps(active),
            token: self.token,
        }
    }
}

impl Input {
    /// 音频进度分块上报。高帧率下按播放速度外推，颜色、电平分别做缓动。
    fn current(self, previous: Option<(Frame, Instant)>, now: Instant) -> Frame {
        let mut frame = self.frame;
        frame.seconds += now
            .saturating_duration_since(self.stamp)
            .as_secs_f32()
            .min(0.25)
            * self.rate;
        if let Some((prev, last)) = previous
            && self.rate > 0.
        {
            let dt = now.saturating_duration_since(last).as_secs_f32();
            let follow = |a: f32, b: f32, tau: f32| b + (a - b) * (-dt / tau).exp();
            for (next, old) in frame
                .colors
                .iter_mut()
                .flatten()
                .zip(prev.colors.iter().flatten())
            {
                *next = follow(*old, *next, 0.42);
            }
            for (next, old) in frame.levels.iter_mut().zip(prev.levels) {
                *next = follow(old, *next, 0.085);
            }
            for (next, old) in frame.bass_treble.iter_mut().zip(prev.bass_treble) {
                *next = follow(old, *next, 0.065);
            }
            frame.kiai = follow(prev.kiai, frame.kiai, 0.32);
            frame.pulse = follow(prev.pulse, frame.pulse, 0.055);
        }
        frame
    }
}

struct Stream {
    cancel: Arc<AtomicBool>,
    wake: async_channel::Sender<()>,
    pending: bool,
    _task: Task<()>,
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

#[derive(Default)]
pub(crate) struct Backdrop {
    pub frame: Option<Arc<RenderImage>>,
    pub failed: bool,
    input: Option<Input>,
    stream: Option<Stream>,
    idle: Option<Task<()>>,
    last: Option<(Settings, u64)>,
    // 复用一个后台线程，设备只在有实际渲染需求时创建。
    worker: super::Latest<1>,
}

impl Backdrop {
    pub(super) fn new(cx: &mut Context<Self>) -> Self {
        cx.on_release(|s, cx| s.clear(cx)).detach();
        Self::default()
    }
    fn discard(&mut self, cx: &mut App) {
        if let Some(old) = self.frame.take() {
            self.consumed();
            cx.drop_image(old, None);
        }
    }
    /// GPUI 可能合并重绘请求。界面尚未取走旧帧时，不继续占用显卡和读回带宽。
    pub(crate) fn consumed(&mut self) {
        if let Some(stream) = &mut self.stream
            && std::mem::take(&mut stream.pending)
        {
            let _ = stream.wake.try_send(());
        }
    }
    pub fn clear(&mut self, cx: &mut App) {
        self.idle = None;
        self.stream = None;
        self.input = None;
        self.last = None;
        self.discard(cx);
    }
    pub fn active(&self) -> bool {
        self.input.is_some() && !self.failed
    }

    /// 切歌、拖动或暂停时立即停绘。短暂停顿保留编译好的管线，无需反复枚举显卡。
    fn park(&mut self, cx: &mut Context<Self>) {
        if self.idle.is_some() || self.stream.is_none() {
            return;
        }
        self.idle = Some(cx.spawn(async move |layer, cx| {
            cx.background_executor().timer(Duration::from_secs(3)).await;
            let _ = layer.update(cx, |s, _| {
                if s.input.is_some_and(|v| v.rate == 0.) {
                    s.stream = None;
                }
            });
        }));
    }

    pub fn sync(&mut self, input: Option<Input>, preview: bool, cx: &mut Context<Self>) {
        let Some(input) = input else {
            if self.input.is_some() {
                self.clear(cx);
            }
            return;
        };
        let key = (input.frame.options, input.token);
        let still = input.rate == 0.;
        self.input = Some(input);
        if self.failed {
            return;
        }
        if still && (self.last == Some(key) || !preview) {
            if self.last != Some(key) {
                self.discard(cx);
                self.last = None;
            }
            self.park(cx);
            return;
        }
        if self.idle.take().is_some()
            && let Some(stream) = &self.stream
        {
            let _ = stream.wake.try_send(());
        }
        if self.stream.is_some() {
            return;
        }
        let (wake, resume) = async_channel::bounded(1);
        let (request, requests) = async_channel::bounded(1);
        let (reply, frames) = async_channel::bounded(1);
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        self.worker.submit(move || {
            let render = || -> anyhow::Result<()> {
                if flag.load(Ordering::Acquire) || requests.is_closed() {
                    return Ok(());
                }
                let renderer = Renderer::new()?;
                while let Ok(input) = requests.recv_blocking() {
                    if flag.load(Ordering::Acquire) {
                        break;
                    }
                    let pixels = renderer.draw(input, &flag)?;
                    let image = Arc::new(RenderImage::new(vec![image::Frame::new(pixels)]));
                    if reply.send_blocking(image).is_err() {
                        break;
                    }
                }
                Ok(())
            };
            if !matches!(catch_unwind(AssertUnwindSafe(render)), Ok(Ok(())))
                && !flag.load(Ordering::Acquire)
            {
                crate::diagnostics::calculation("music-background", "gpui", Some("显卡动效不可用"));
            }
        });
        // GPUI 的确定性测试调度器不允许工作线程唤醒测试线程。
        // 真窗口异步接收，测试窗口在调度器内收取同一个结果。
        #[cfg(test)]
        let deterministic = cx.is_test();
        let ticket = cancel.clone();
        let task = cx.spawn(async move |layer, cx| {
            let mut previous: Option<(Frame, Instant)> = None;
            let mut fade = None;
            let mut deadline = Instant::now();
            while let Ok((Some(input), halted)) = layer.read_with(cx, |s, _| {
                (
                    s.input,
                    s.idle.is_some() || s.stream.as_ref().is_some_and(|stream| stream.pending),
                )
            }) {
                if halted {
                    if resume.recv().await.is_err() {
                        return;
                    }
                    continue;
                }
                let started = Instant::now();
                let interval = Duration::from_secs_f64(1. / f64::from(input.fps));
                // 偶尔迟一个刷新周期时保留原有节奏。窗口长时间不取帧才重置基准。
                if started.saturating_duration_since(deadline) >= interval {
                    deadline = started;
                }
                let mut frame = input.current(previous, started);
                if input.rate == 0. {
                    fade = None;
                } else if let Some((last, _)) = previous
                    && last.options.scene != frame.options.scene
                {
                    fade = Some((last.options.scene, started));
                }
                if let Some((scene, at)) = fade {
                    let t = started.duration_since(at).as_secs_f32() / 0.36;
                    if t < 1. {
                        frame.fade = Some((scene, 1. - t * t * (3. - 2. * t)));
                    } else {
                        fade = None
                    }
                }
                previous = Some((frame, started));
                if request.send(frame).await.is_err() {
                    break;
                }
                #[cfg(test)]
                let frame = if deterministic {
                    frames.recv_blocking()
                } else {
                    frames.recv().await
                };
                #[cfg(not(test))]
                let frame = frames.recv().await;
                let Ok(pixels) = frame else {
                    break;
                };
                if ticket.load(Ordering::Acquire) {
                    return;
                }
                let active = layer.update(cx, |s, cx| {
                    let Some(current) = s.input else { return false };
                    if s.idle.is_none()
                        && current.token == input.token
                        && current.frame.options == input.frame.options
                    {
                        s.discard(cx);
                        s.frame = Some(pixels);
                        if let Some(stream) = &mut s.stream {
                            stream.pending = true;
                        }
                        s.last = Some((input.frame.options, input.token));
                        cx.notify();
                        if current.rate == 0. {
                            s.park(cx);
                        }
                    }
                    true
                });
                if !matches!(active, Ok(true)) {
                    return;
                }
                // Windows 的定时器可能比请求晚一个系统时钟刻度。按绝对截止时刻
                // 计算下一次等待，避免每帧舍入损失累积。窗口卡顿后不补画历史帧。
                deadline += interval;
                let now = Instant::now();
                deadline = deadline.max(now);
                let gap = deadline.saturating_duration_since(now);
                if !gap.is_zero() {
                    cx.background_executor().timer(gap).await;
                }
            }
            // 初始化失败后保留原版，不在每个播放进度事件上重试设备枚举。
            if ticket.load(Ordering::Acquire) {
                return;
            }
            let _ = layer.update(cx, |s, cx| {
                s.discard(cx);
                s.stream = None;
                s.failed = true;
                cx.notify();
            });
        });
        self.stream = Some(Stream {
            cancel,
            wake,
            pending: false,
            _task: task,
        });
    }
}
