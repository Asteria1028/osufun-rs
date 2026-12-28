//! 录像制作采用独立于 GPUI 的固定帧时间轴。离线编码不依赖窗口可见性、刷新率或声卡。
//! 开始导出前重新校验输入，磁盘和内存只保留当前任务所需的临时资源。
//!
//! 可以从 [`Canvas::paint`] 看一帧如何合成。它先铺背景或视频，再依次绘制故事板后景、
//! [`field`] 中的物件与光标、故事板前景和 [`hud`]。[`thumbnail`] 复用这条路径绘制编辑器预览。
//! [`audio`] 按同一段回放的时间换算音频采样位置，[`codec`] 负责与编码器交互。
mod audio;
mod codec;
mod field;
pub(crate) mod highlights;
mod hud;
pub(crate) mod layout;
#[cfg(test)]
mod tests;
mod thumbnail;

use super::{
    Chart, Mods, Player,
    recording::{Recording, ReplayTrack, analysis::Analysis, ghost::Ghost, pp::PpTimeline},
};
use crate::replay::Replay;
use anyhow::{Context, Result, ensure};
pub(crate) use codec::{Codec, Encoder, preflight_target};
use layout::Layout;
use resvg::tiny_skia::Pixmap;
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

pub(crate) const HEIGHTS: [u32; 4] = [720, 1080, 1440, 2160];
pub(crate) const FPS: [u32; 3] = [30, 60, 120];

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Style {
    pub cursor_color: u32,
    pub cursor_scale: f32,
    pub trail: bool,
    pub skin: bool,
    pub dim: u8,
    pub story: bool,
    pub video: bool,
    pub overlay: Layout,
    pub anonymous: bool,
    pub avatar: Option<PathBuf>,
    pub intro: bool,
    pub outro: bool,
}
impl Default for Style {
    fn default() -> Self {
        Self {
            cursor_color: 0xffdf71,
            cursor_scale: 1.,
            trail: true,
            skin: true,
            dim: 68,
            story: true,
            video: true,
            overlay: Default::default(),
            anonymous: false,
            avatar: None,
            intro: false,
            outro: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Settings {
    pub height: u32,
    pub fps: u32,
    pub codec: Codec,
    pub encoder: Encoder,
    pub music: bool,
    pub hits: bool,
    pub style: Style,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            height: 1080,
            fps: 60,
            codec: Default::default(),
            encoder: Default::default(),
            music: true,
            hits: true,
            style: Default::default(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Clip {
    pub start: f32,
    pub end: f32,
}
impl Clip {
    pub fn full(duration: f32) -> Self {
        Self {
            start: 0.,
            end: duration,
        }
    }
    pub fn seconds(self, replay: &Replay) -> f64 {
        (replay.real_time(self.end.into()) - replay.real_time(self.start.into())) / 1000.
    }
    pub fn clock(self, replay: &Replay, duration: f32, fps: u32) -> Result<Clock> {
        ensure!(
            FPS.contains(&fps)
                && self.start >= 0.
                && self.end <= duration
                && self.end - self.start >= 100.,
            "所选片段无效，至少需要 0.1 秒"
        );
        let secs = self.seconds(replay);
        ensure!(
            secs.is_finite() && secs > 0. && secs <= 7200.,
            "单个视频最长为两小时，请缩短片段"
        );
        let frames = (secs * f64::from(fps)).ceil() as u64;
        Ok(Clock {
            start: replay.real_time(self.start.into()),
            frames,
            fps: f64::from(fps),
        })
    }
}

pub(crate) struct Clock {
    start: f64,
    pub frames: u64,
    fps: f64,
}
impl Clock {
    fn at(&self, data: &Replay, i: u64) -> f32 {
        data.map_time(self.start + 1000. * i as f64 / self.fps) as f32
    }
}

pub(crate) struct Scene<'a> {
    pub chart: &'a Chart,
    pub track: &'a ReplayTrack,
    pub mods: Mods,
    pub ghost: Option<&'a Ghost>,
    pub style: &'a Style,
    pub pp: Option<&'a PpTimeline>,
}

/// 只在打开编辑器时创建一次。它不会进入待处理队列，切换设置只传递 Arc。
pub(crate) struct Snapshot {
    pub track: ReplayTrack,
    pub chart: Arc<Chart>,
    mods: Mods,
    pub ghost: Option<Ghost>,
    background: Option<Arc<Vec<u8>>>,
    pub source: super::Resources,
    // 只在单个后台预览任务里加锁。UI 切换匿名、拖动和关闭都不等这把锁。
    thumbnail: std::sync::Mutex<thumbnail::Thumbnail>,
}

impl Snapshot {
    pub fn from_player(player: &Player, ghost: Option<Ghost>) -> Option<Self> {
        let mut track = player.replay.clone()?;
        track.video = None;
        Some(Self {
            track,
            chart: player.media.chart.clone(),
            mods: player.mods,
            ghost,
            background: player.media.background.as_ref().map(|b| b.data.clone()),
            source: player.media.archive.clone(),
            thumbnail: Default::default(),
        })
    }
    pub fn estimate(&self, cancel: &AtomicBool) -> Option<Arc<PpTimeline>> {
        self.track
            .pp_cache
            .resolve(cancel, || {
                Analysis::estimate(
                    &self.source,
                    &self.track.data,
                    &self.track.judgements,
                    cancel,
                )
            })
            .ok()
    }
    pub fn preview(
        &self,
        style: &Style,
        clip: Clip,
        ms: f32,
        pp: Option<&PpTimeline>,
        guest: bool,
        cancel: &AtomicBool,
    ) -> Result<image::RgbaImage> {
        let scene = Scene {
            track: &self.track,
            chart: &self.chart,
            mods: self.mods,
            ghost: self.ghost.as_ref().filter(|_| guest),
            style,
            pp,
        };
        self.thumbnail
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .render(
                &scene,
                self.background.as_deref().map(Vec::as_slice),
                clip,
                ms,
                cancel,
            )
    }
}

struct Canvas {
    field: field::Field,
    hud: hud::Hud,
    back: Pixmap,
    clip: Clip,
    story: Option<crate::storyboard::offline::Layer>,
    video: Option<super::video::offline::Offline>,
}

fn check_frame(cancel: &AtomicBool) -> Result<()> {
    ensure!(!cancel.load(Ordering::Relaxed), "已取消绘制");
    Ok(())
}

impl Scene<'_> {
    fn layers(&self) -> Result<Option<crate::storyboard::offline::Layer>> {
        self.style.overlay.validate()?;
        ensure!(
            (0.5..=2.).contains(&self.style.cursor_scale) && self.style.dim <= 100,
            "画面参数有误"
        );
        Ok((self.style.story
            && self
                .track
                .storyboard
                .as_ref()
                .is_some_and(|s| s.has_visuals()))
        .then(crate::storyboard::offline::Layer::default))
    }
}

impl Canvas {
    fn new(
        w: u32,
        h: u32,
        scene: &Scene<'_>,
        background: Option<&[u8]>,
        clip: Clip,
    ) -> Result<Self> {
        let story = scene.layers()?;
        let back = hud::backdrop(
            w,
            h,
            background,
            if story.is_some() { 0 } else { scene.style.dim },
        )?;
        Ok(Self {
            field: field::Field::new(w, h),
            hud: hud::Hud::new(w, h, scene)?,
            back,
            clip,
            story,
            video: None,
        })
    }

    fn paint(
        &mut self,
        frame: &mut Pixmap,
        scene: &Scene<'_>,
        ms: f32,
        cancel: &AtomicBool,
    ) -> Result<()> {
        check_frame(cancel)?;
        // 视频帧（包括黑边）已覆盖全部像素，4K 时可省掉每帧约 32 MiB 的底图复制。
        let dim = if self.story.is_some() {
            0
        } else {
            scene.style.dim
        };
        let covered = match &mut self.video {
            Some(video) => video.blit(frame, ms, dim, cancel)?,
            None => false,
        };
        if !covered {
            frame.data_mut().copy_from_slice(self.back.data());
        }
        let story = self.story.as_mut().zip(scene.track.storyboard.as_ref());
        if let Some((layer, script)) = story {
            layer.paint(frame, script, ms, false, scene.style.dim);
        }
        check_frame(cancel)?;
        self.field.paint(frame, scene, ms);
        check_frame(cancel)?;
        if let Some((layer, script)) = self.story.as_mut().zip(scene.track.storyboard.as_ref()) {
            layer.paint(frame, script, ms, true, scene.style.dim);
        }
        check_frame(cancel)?;
        self.hud.paint(frame, scene, self.clip, ms);
        Ok(())
    }
}

#[derive(Default)]
pub(crate) struct Progress {
    pub cancel: AtomicBool,
    pub total: AtomicU64,
    pub current: AtomicU64,
    pub stage: std::sync::atomic::AtomicU8,
}
impl Progress {
    pub fn check(&self) -> Result<()> {
        ensure!(!self.cancel.load(Ordering::Acquire), "已取消导出");
        Ok(())
    }
    pub fn status(&self) -> (&'static str, f32) {
        let total = self.total.load(Ordering::Acquire);
        let pct = self.current.load(Ordering::Acquire) as f32 / total.max(1) as f32;
        (
            match self.stage.load(Ordering::Acquire) {
                0 => "读取原始录像",
                1 => "准备音轨",
                2 => "准备画面",
                3 => "正在编码",
                _ => "写入视频",
            },
            pct.min(1.),
        )
    }
}

pub(crate) fn ffmpeg() -> Result<PathBuf> {
    super::video::ffmpeg::find_program().context("需要 FFmpeg，请将它放在程序旁或加入系统 PATH")
}

pub(crate) struct Export<'a> {
    pub options: &'a Settings,
    pub clip: Clip,
    pub target: &'a Path,
    pub ffmpeg: &'a Path,
    pub progress: &'a Progress,
}

impl Export<'_> {
    /// 每个任务独占重新读取的回放，逐阶段释放素材，不修改播放器或排队中的其他片段。
    pub fn render(&self, recording: Recording, ghost: Option<&Ghost>) -> Result<()> {
        let p = self.progress;
        p.check()?;
        let o = self.options;
        let Recording {
            mut media,
            mut track,
            mods,
        } = recording;
        let clock = self.clip.clock(&track.data, media.chart.duration, o.fps)?;
        ensure!(HEIGHTS.contains(&o.height), "暂不支持此分辨率");
        let h = o.height;
        let w = h * 16 / 9;
        p.total.store(clock.frames, Ordering::Release);
        p.stage.store(1, Ordering::Release);
        let temp = tempfile::Builder::new().prefix("osufun-mix-").tempdir()?;
        let wav = temp.path().join("audio.wav");
        let sound = audio::write(audio::Spec {
            media: &media,
            track: &track,
            start_ms: f64::from(self.clip.start),
            duration_secs: clock.frames as f64 / clock.fps,
            music: o.music,
            hits: o.hits,
            path: &wav,
            cancel: &p.cancel,
        })?;
        // 此后编码器只读取临时 WAV，不再需要原始音乐或解码后的音效库。
        drop(media.audio.take());
        track.sounds = Arc::default();
        p.check()?;
        p.stage.store(2, Ordering::Release);
        let pp = if o.style.overlay.slots[layout::Item::Pp as usize].enabled {
            Analysis::estimate(&media.archive, &track.data, &track.judgements, &p.cancel).ok()
        } else {
            None
        };
        p.check()?;
        let scene = Scene {
            chart: &media.chart,
            track: &track,
            mods,
            ghost,
            style: &o.style,
            pp: pp.as_ref(),
        };
        let mut canvas = Canvas::new(
            w,
            h,
            &scene,
            media.background.take().as_ref().map(|b| b.data.as_slice()),
            self.clip,
        )?;
        if o.style.video
            && o.style.dim < 100
            && let Some(video) = track.video.as_deref()
        {
            canvas.video = Some(super::video::offline::open(video, self.ffmpeg, &p.cancel)?);
        }
        p.check()?;
        let input = codec::Spec {
            target: self.target,
            wav: sound.then_some(wav.as_path()),
            ffmpeg: self.ffmpeg,
            width: w,
            height: h,
            fps: o.fps,
            frames: clock.frames,
            codec: o.codec,
            encoder: o.encoder,
            cancel: &p.cancel,
        };
        codec::encode(input, |i, pixels| {
            p.check()?;
            if i == 0 {
                p.stage.store(3, Ordering::Release)
            }
            let ms = clock.at(&track.data, i);
            canvas.paint(pixels, &scene, ms, &p.cancel)?;
            p.current.store(i + 1, Ordering::Release);
            if i + 1 == clock.frames {
                p.stage.store(4, Ordering::Release)
            }
            Ok(())
        })
    }
}
