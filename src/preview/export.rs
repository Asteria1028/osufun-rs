//! 录像制作采用独立于 GPUI 的固定帧时间轴。离线编码不依赖窗口可见性、刷新率或声卡。
//! 开始导出前重新校验输入，磁盘和内存只保留当前任务所需的临时资源。
//!
//! 可以从 [`Canvas::paint`] 看一帧如何合成。它先铺背景或视频，再依次绘制故事板后景、
//! [`field`] 中的物件与光标、故事板前景和 [`hud`]。[`thumbnail`] 复用这条路径绘制编辑器预览。
//! [`audio`] 按同一段回放的时间换算音频采样位置，[`codec`] 负责与编码器交互。
mod audio;
mod codec;
mod effects;
mod field;
mod gpu;
pub(crate) mod highlights;
mod hud;
mod layers;
pub(crate) mod layout;
pub(crate) mod profile;
#[cfg(test)]
mod tests;
mod thumbnail;
pub(crate) use thumbnail::Motion;

use super::{
    Chart, Mods, Player,
    recording::{Recording, ReplayTrack, analysis::Analysis, ghost::Ghost, pp::PpTimeline},
};
use crate::replay::Replay;
use anyhow::{Context, Result, ensure};
pub(crate) use codec::{Codec, Encoder, preflight_target};
pub(crate) use effects::{Effects, FrameTime, Glow, SAMPLES};
use layers::{Layers, Target};
use layout::Layout;
pub(crate) use profile::{Encoding, Exposure, Look, Speed, Trail};
use resvg::tiny_skia::Pixmap;
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

pub(crate) const HEIGHTS: [u32; 4] = [720, 1080, 1440, 2160];
pub(crate) const FPS: [u32; 3] = [30, 60, 120];

/// 绘制和压缩是独立的步骤。例如没有硬件编码器时，也可以用显卡绘制、CPU 压缩。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Renderer {
    #[default]
    Auto,
    Gpu,
    Cpu,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Style {
    pub look: Look,
    pub effects: Effects,
    pub cursor_color: u32,
    pub cursor_scale: f32,
    pub trail: bool,
    pub skin: bool,
    pub dim: u8,
    pub black_dim: bool,
    pub intro_dim: Option<u8>,
    pub break_dim: Option<u8>,
    pub rolling_score: bool,
    pub rolling_accuracy: bool,
    pub rolling_pp: bool,
    pub story: bool,
    pub video: bool,
    pub overlay: Layout,
    pub anonymous: bool,
    #[serde(skip)]
    pub avatar: Option<PathBuf>,
    /// 备用素材只能来自本机选择。导出的方案不会携带路径，导入也不会读取外部路径。
    #[serde(skip)]
    pub hud_skin: Option<PathBuf>,
    pub intro: bool,
    pub outro: bool,
}
impl Default for Style {
    fn default() -> Self {
        Self {
            effects: Default::default(),
            look: Default::default(),
            cursor_color: 0xffdf71,
            cursor_scale: 1.,
            trail: true,
            skin: true,
            dim: 68,
            black_dim: false,
            intro_dim: None,
            break_dim: None,
            rolling_score: false,
            rolling_accuracy: false,
            rolling_pp: false,
            story: true,
            video: true,
            overlay: Default::default(),
            anonymous: false,
            avatar: None,
            hud_skin: None,
            intro: false,
            outro: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Settings {
    pub height: u32,
    pub fps: u32,
    pub codec: Codec,
    pub encoder: Encoder,
    pub encoding: Encoding,
    pub renderer: Renderer,
    pub hd_video: bool,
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
            encoding: Default::default(),
            renderer: Default::default(),
            hd_video: false,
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
            (1..=360).contains(&fps)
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
    pub(crate) fn index(&self, data: &Replay, ms: f32) -> u64 {
        let frame =
            ((data.real_time(f64::from(ms)) - self.start) * self.fps / 1000.).round() as u64;
        frame.min(self.frames.saturating_sub(1))
    }
    pub(crate) fn at(&self, data: &Replay, i: u64) -> f32 {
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
    /// 设计宽度上的难度采样点。无分段难度时由 HUD 用物件密度绘制替代曲线。
    strain: Option<&'a [f32]>,
}

/// 只在打开编辑器时创建一次。它不会进入待处理队列，切换设置只传递 Arc。
pub(crate) struct Snapshot {
    pub track: ReplayTrack,
    pub chart: Arc<Chart>,
    mods: Mods,
    pub ghost: Option<Ghost>,
    background: Option<Arc<Vec<u8>>>,
    pub source: super::Resources,
    strain: Arc<std::sync::OnceLock<Vec<f32>>>,
    // 只在单个后台预览任务里加锁。UI 切换匿名、拖动和关闭都不等这把锁。
    thumbnail: std::sync::Mutex<thumbnail::Thumbnail>,
}

impl Snapshot {
    /// 只替换与皮肤有关的视图资源。判定、PP、谱面与光标轨迹沿用原来的 Arc。
    pub(crate) fn with_skin(
        &self,
        origin: crate::preferences::ReplaySkin,
        location: &crate::lazer::Location,
        cancel: &AtomicBool,
    ) -> Result<Self> {
        check_frame(cancel)?;
        let mut track = self.track.clone();
        let skin =
            super::recording::load_skin(&origin, location, &track.data, true, false, cancel)?;
        if let Some(story) = track
            .storyboard
            .as_deref()
            .filter(|story| story.uses_skin_images())
        {
            let story = story.without_images().load_images(
                &mut self.source.open()?,
                skin.as_ref(),
                cancel,
            )?;
            track.story_warning = story.warning();
            track.storyboard = Some(Arc::new(story));
        }
        track.options.skin = origin;
        track.skin = skin.map(Arc::new);
        check_frame(cancel)?;
        Ok(Self {
            track,
            chart: self.chart.clone(),
            mods: self.mods,
            ghost: self.ghost.clone(),
            background: self.background.clone(),
            source: self.source.clone(),
            strain: self.strain.clone(),
            thumbnail: Default::default(),
        })
    }

    pub fn from_player(player: &Player, ghost: Option<Ghost>) -> Option<Self> {
        let track = player.replay.clone()?;
        Some(Self {
            track,
            chart: player.media.chart.clone(),
            mods: player.mods,
            ghost,
            background: player.media.background.as_ref().map(|b| b.data.clone()),
            source: player.media.archive.clone(),
            strain: Default::default(),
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
    fn scene<'a>(
        &'a self,
        style: &'a Style,
        pp: Option<&'a PpTimeline>,
        guest: bool,
        cancel: &AtomicBool,
    ) -> Result<Scene<'a>> {
        check_frame(cancel)?;
        if self.strain.get().is_none()
            && style.overlay.slots[layout::Item::Density as usize].enabled
        {
            let line = hud::strain(&self.source, &self.track, &self.chart, cancel);
            check_frame(cancel)?;
            let _ = self.strain.set(line);
        }
        Ok(Scene {
            track: &self.track,
            chart: &self.chart,
            mods: self.mods,
            ghost: self.ghost.as_ref().filter(|_| guest),
            style,
            pp,
            strain: self.strain.get().map(Vec::as_slice),
        })
    }
    pub fn preview(
        &self,
        style: &Style,
        clip: Clip,
        time: FrameTime,
        pp: Option<&PpTimeline>,
        guest: bool,
        cancel: &AtomicBool,
    ) -> Result<image::RgbaImage> {
        let scene = self.scene(style, pp, guest, cancel)?;
        self.thumbnail
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .render(
                &scene,
                self.background.as_deref().map(Vec::as_slice),
                clip,
                time,
                cancel,
            )
    }
}

struct Canvas {
    layers: Layers,
    back: Pixmap,
    scratch: effects::Scratch,
}

fn check_frame(cancel: &AtomicBool) -> Result<()> {
    ensure!(!cancel.load(Ordering::Relaxed), "已取消绘制");
    Ok(())
}

impl Scene<'_> {
    fn layers(&self) -> Result<Option<crate::storyboard::offline::Layer>> {
        self.style.validate()?;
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
            scene.backdrop_dim(story.is_some()),
            scene.style.black_dim,
        )?;
        Ok(Self {
            layers: Layers {
                field: field::Field::new(w, h),
                hud: hud::Hud::new(w, h, scene)?,
                clip,
                story,
                video: None,
            },
            back,
            scratch: Default::default(),
        })
    }

    fn paint(
        &mut self,
        frame: &mut Pixmap,
        scene: &Scene<'_>,
        time: FrameTime,
        cancel: &AtomicBool,
    ) -> Result<()> {
        let effects = scene.style.effects;
        for sub in time.samples(scene, self.layers.clip) {
            self.layers.world(
                Target::Cpu(frame, &self.back),
                scene,
                sub.ms,
                time.ms,
                cancel,
            )?;
            self.scratch.add(frame, sub);
        }
        check_frame(cancel)?;
        self.scratch.glow(frame, effects.glow);
        check_frame(cancel)?;
        self.layers
            .hud
            .paint(frame, scene, self.layers.clip, time.ms);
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
    fn encoding(&self) {
        self.stage.store(3, Ordering::Release);
    }
    fn complete_frame(&self, index: u64, total: u64) {
        self.current.store(index + 1, Ordering::Release);
        if index + 1 == total {
            self.stage.store(4, Ordering::Release)
        }
    }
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
        o.validate()?;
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
        let strain = o.style.overlay.slots[layout::Item::Density as usize]
            .enabled
            .then(|| hud::strain(&media.archive, &track, &media.chart, &p.cancel));
        p.check()?;
        let scene = Scene {
            chart: &media.chart,
            track: &track,
            mods,
            ghost,
            style: &o.style,
            pp: pp.as_ref(),
            strain: strain.as_deref(),
        };
        let prepare = || -> Result<Canvas> {
            p.check()?;
            let mut canvas = Canvas::new(
                w,
                h,
                &scene,
                media.background.as_ref().map(|b| b.data.as_slice()),
                self.clip,
            )?;
            if let Some(video) = track
                .video
                .as_deref()
                .filter(|_| o.style.video && o.style.lightest_dim() < 100)
            {
                let stream = super::video::offline::open(video, self.ffmpeg, &p.cancel)?;
                canvas.layers.video = Some(if o.hd_video {
                    stream.hd(o.height, o.fps)
                } else {
                    stream
                });
            }
            Ok(canvas)
        };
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
            encoding: o.encoding,
            cancel: &p.cancel,
        };
        let mut fallback = None;
        if o.renderer != Renderer::Cpu {
            let result = gpu::encode(input, prepare, &scene, &clock, p);
            p.check()?;
            match result {
                Err(error) if o.renderer == Renderer::Auto && error.is::<gpu::DrawError>() => {
                    // 仅绘制失败允许重试，取消、磁盘和编码错误直接上报。未完成的临时视频
                    // 已由 encode_with 清理，音频仍然有效。重新打开视频，避免从错误位置解码。
                    #[cfg(test)]
                    eprintln!("movie fallback: {error:#}");
                    fallback = Some("显卡绘制不可用");
                    p.stage.store(2, Ordering::Release);
                    p.current.store(0, Ordering::Release);
                }
                other => {
                    crate::diagnostics::calculation(
                        "movie",
                        "wgpu",
                        other.is_err().then_some("导出失败"),
                    );
                    return other;
                }
            }
        }
        crate::diagnostics::calculation("movie", "cpu", fallback);
        let mut canvas = prepare()?;
        drop(media.background.take());
        codec::encode(input, |i, pixels| {
            p.check()?;
            p.encoding();
            let ms = clock.at(&track.data, i);
            canvas.paint(pixels, &scene, FrameTime::new(ms, o.fps), &p.cancel)?;
            p.complete_frame(i, clock.frames);
            Ok(())
        })
    }
}
