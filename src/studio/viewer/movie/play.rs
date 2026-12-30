//! 预览使用导出时钟。最多每秒送 30 帧到 GPUI，渲染跟不上时直接跳到此刻的
//! 输出帧，不积压帧，也不改变原局速度。只有显式操作才启动，离开界面即停止。
use super::{Editor, Studio, export};
use anyhow::{Context as _, Result};
use gpui_kit::{Context, RenderImage};
use std::{
    sync::{Arc, atomic::Ordering},
    time::{Duration, Instant},
};

pub(super) fn image(mut frame: image::RgbaImage) -> Arc<RenderImage> {
    for pixel in frame.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Arc::new(RenderImage::new(vec![image::Frame::new(frame)]))
}

struct Picture {
    time: f32,
    pixels: Arc<RenderImage>,
    last: bool,
}

impl Editor {
    pub(crate) fn pause(&mut self) {
        if self.playing {
            self.playing = false;
            self.frame_cancel.store(true, Ordering::Release);
        }
    }
}

impl Studio {
    pub(crate) fn movie_step(&mut self, forward: bool, cx: &mut Context<Self>) {
        let Some(e) = self
            .preview
            .editor
            .as_mut()
            .filter(|e| !e.preparing && !e.dragging() && !e.loading)
        else {
            return;
        };
        e.pause();
        let data = &e.input.track.data;
        let Ok(clock) = e.clip.clock(data, e.input.chart.duration, e.config.fps) else {
            return;
        };
        let n = clock.index(data, e.playhead);
        let index = if e.playhead >= e.clip.end {
            clock.frames - 1
        } else if forward {
            (n + 1).min(clock.frames - 1)
        } else {
            n.saturating_sub(1)
        };
        e.playhead = clock.at(data, index);
        self.refresh_movie(cx);
    }

    pub(crate) fn toggle_movie_preview(&mut self, cx: &mut Context<Self>) {
        let Some(e) = self.preview.editor.as_mut() else {
            return;
        };
        if e.playing {
            e.pause();
            cx.notify();
            return;
        }
        if !e.ready() || self.movies.show || self.images.hidden {
            return;
        }
        let Ok(clock) = e
            .clip
            .clock(&e.input.track.data, e.input.chart.duration, e.config.fps)
        else {
            return;
        };
        let mut first = clock.index(&e.input.track.data, e.playhead);
        if first + 1 == clock.frames {
            first = 0;
        }
        e.playing = true;
        e.frame_cancel.store(true, Ordering::Release);
        e.frame_cancel = Default::default();
        let ticket = e.frame_cancel.clone();
        let cancel = ticket.clone();
        let weak = Arc::downgrade(&e.input);
        let config = e.config.clone();
        let (clip, pp, guest) = (e.clip, e.pp.clone(), e.include_guest);
        let (tx, rx) = async_channel::bounded::<Result<Picture>>(1);
        cx.notify();
        self.movies.preview_work.submit(move || {
            let render = || -> Result<()> {
                let input = weak.upgrade().context("录像已关闭")?;
                let mut player =
                    export::Motion::new(&input, &config, clip, pp.as_deref(), guest, &cancel)?;
                let fps = f64::from(config.fps);
                let interval = Duration::from_secs_f64(1. / fps.min(30.));
                let mut index = first;
                let mut origin = None;
                let mut due = Duration::ZERO;
                while !cancel.load(Ordering::Acquire) && !tx.is_closed() {
                    let time = clock.at(&input.track.data, index);
                    let pixels = image(player.frame(time, &cancel)?);
                    let last = index + 1 >= clock.frames;
                    let start = *origin.get_or_insert_with(Instant::now);
                    let target = start + due;
                    // 首帧准备时间不计入播放时间。队列至多放一帧，释放慢时由发送端自然限速。
                    while Instant::now() < target {
                        if cancel.load(Ordering::Acquire) || tx.is_closed() {
                            return Ok(());
                        }
                        std::thread::sleep(
                            target
                                .saturating_duration_since(Instant::now())
                                .min(Duration::from_millis(20)),
                        );
                    }
                    if tx
                        .send_blocking(Ok(Picture { time, pixels, last }))
                        .is_err()
                        || last
                    {
                        break;
                    }
                    due = (due + interval).max(start.elapsed());
                    let at = first + (due.as_secs_f64() * fps).round() as u64;
                    index = at.clamp(index + 1, clock.frames - 1);
                }
                Ok(())
            };
            if let Err(err) = render()
                && !cancel.load(Ordering::Acquire)
            {
                let _ = tx.send_blocking(Err(err));
            }
        });
        #[cfg(test)]
        let deterministic = cx.is_test();
        cx.spawn(async move |view, cx| {
            loop {
                #[cfg(test)]
                let frame = if deterministic {
                    match rx.try_recv() {
                        Err(async_channel::TryRecvError::Empty) => {
                            if ticket.load(Ordering::Acquire) {
                                return;
                            }
                            cx.background_executor()
                                .timer(Duration::from_millis(4))
                                .await;
                            continue;
                        }
                        Ok(frame) => frame,
                        Err(_) => return,
                    }
                } else if let Ok(frame) = rx.recv().await {
                    frame
                } else {
                    return;
                };
                #[cfg(not(test))]
                let Ok(frame) = rx.recv().await else { return };
                if ticket.load(Ordering::Acquire) {
                    return;
                }
                let keep = view.update(cx, |s, cx| {
                    let Some(e) = s
                        .preview
                        .editor
                        .as_mut()
                        .filter(|e| e.playing && Arc::ptr_eq(&ticket, &e.frame_cancel))
                    else {
                        return false;
                    };
                    if s.movies.show || s.images.hidden || e.loading || e.dragging() {
                        e.pause();
                        cx.notify();
                        return false;
                    }
                    match frame {
                        Ok(frame) => {
                            e.clear(cx);
                            e.playhead = frame.time;
                            e.thumbnail = Some(frame.pixels);
                            e.playing = !frame.last;
                            cx.notify();
                            e.playing
                        }
                        Err(err) => {
                            e.pause();
                            s.message(format!("动态预览已停止 · {err}"), cx);
                            false
                        }
                    }
                });
                if !matches!(keep, Ok(true)) {
                    return;
                }
            }
        })
        .detach();
    }
}
