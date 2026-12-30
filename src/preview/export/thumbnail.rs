//! 编辑器专用缓存，生命周期与只读 Snapshot 相同。正式导出独立使用目标分辨率。
use super::{Canvas, Clip, Scene, Style, check_frame, field, hud};
use crate::preview::video::offline;
use anyhow::{Context, Result};
use resvg::tiny_skia::Pixmap;
use std::{cell::OnceCell, sync::atomic::AtomicBool};

const W: u32 = 960;
const H: u32 = 540;

#[derive(Default)]
pub(super) struct Thumbnail {
    // 原尺寸解码结果不驻留。只有未调暗的小图和最近使用的底图，共约 4 MiB。
    source: OnceCell<Option<image::RgbaImage>>,
    back: Option<(u8, Pixmap)>,
    hud: Option<(Style, hud::Hud)>,
    video: Option<offline::Offline>,
}

impl Thumbnail {
    #[cfg(test)]
    pub(super) fn bitmap_bytes(&self) -> usize {
        self.source
            .get()
            .and_then(Option::as_ref)
            .map_or(0, |img| img.len())
            + self.back.as_ref().map_or(0, |(_, b)| b.data().len())
            + self.hud.as_ref().map_or(0, |(_, hud)| hud.bitmap_bytes())
    }

    pub(super) fn render(
        &mut self,
        scene: &Scene<'_>,
        bytes: Option<&[u8]>,
        clip: Clip,
        time: super::FrameTime,
        cancel: &AtomicBool,
    ) -> Result<image::RgbaImage> {
        let (mut canvas, shade) = self.prepare(scene, bytes, clip, cancel)?;
        let mut frame = Pixmap::new(W, H).context("无法创建预览画布")?;
        let result = canvas.paint(&mut frame, scene, time, cancel);
        canvas.layers.hud.trim_preview();
        self.hud = Some((scene.style.clone(), canvas.layers.hud));
        self.back = Some((shade, canvas.back));
        result?;
        self.video = canvas.layers.video.and_then(offline::Offline::suspend);
        check_frame(cancel)?;
        image::RgbaImage::from_raw(W, H, frame.take()).context("预览尺寸无效")
    }
}
impl Thumbnail {
    fn prepare(
        &mut self,
        scene: &Scene<'_>,
        bytes: Option<&[u8]>,
        clip: Clip,
        cancel: &AtomicBool,
    ) -> Result<(Canvas, u8)> {
        check_frame(cancel)?;
        let story = scene.layers()?;
        let dim = scene.backdrop_dim(story.is_some());
        let shade = if scene.style.black_dim {
            dim + 128
        } else {
            dim
        };
        if self.back.as_ref().is_none_or(|(key, _)| *key != shade) {
            let raw = if dim < 100 {
                self.source
                    .get_or_init(|| bytes.and_then(|b| hud::decoded(b, W, H)))
                    .as_ref()
            } else {
                None
            };
            // 解码期间如果拖到了别处，下一次直接使用这张小图。
            check_frame(cancel)?;
            self.back = Some((
                shade,
                hud::blend(W, H, raw.cloned(), dim, scene.style.black_dim)?,
            ));
        }
        check_frame(cancel)?;
        let hud = hud::Hud::prepare(W, H, scene, self.hud.take(), cancel)?;
        let (_, back) = self.back.take().context("缺少预览背景")?;
        let video = if let Some(v) =
            scene.track.video.as_deref().filter(|v| {
                scene.style.video && scene.style.lightest_dim() < 100 && !v.missing_local()
            }) {
            self.video
                .take()
                .or_else(|| offline::open(v, &super::ffmpeg().ok()?, cancel).ok())
        } else {
            self.video = None;
            None
        };
        // 只复用小图和静态 HUD，不把滑条、皮肤、故事板的临时纹理缓存带到下一帧。
        let canvas = Canvas {
            layers: super::Layers {
                field: field::Field::new(W, H),
                hud,
                clip,
                story,
                video,
            },
            back,
            scratch: Default::default(),
        };
        Ok((canvas, shade))
    }
}

/// 静音动态预览复用单帧预览的底图和字形。只持有一个正在绘制的场景，停止时释放
/// 视频解码器、滑条遮罩和特效缓冲。编码任务拥有自己的画布，两者不争用同一把锁。
pub(crate) struct Motion<'a> {
    scene: Scene<'a>,
    canvas: Canvas,
    fps: u32,
}

impl<'a> Motion<'a> {
    pub fn new(
        input: &'a super::Snapshot,
        options: &'a super::Settings,
        clip: Clip,
        pp: Option<&'a super::PpTimeline>,
        guest: bool,
        cancel: &AtomicBool,
    ) -> Result<Self> {
        let scene = input.scene(&options.style, pp, guest, cancel)?;
        let (canvas, _) = input
            .thumbnail
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .prepare(
                &scene,
                input.background.as_deref().map(Vec::as_slice),
                clip,
                cancel,
            )?;
        Ok(Self {
            scene,
            canvas,
            fps: options.fps,
        })
    }

    pub fn frame(&mut self, ms: f32, cancel: &AtomicBool) -> Result<image::RgbaImage> {
        check_frame(cancel)?;
        let mut frame = Pixmap::new(W, H).context("无法创建预览画布")?;
        self.canvas.paint(
            &mut frame,
            &self.scene,
            super::FrameTime::new(ms, self.fps),
            cancel,
        )?;
        check_frame(cancel)?;
        image::RgbaImage::from_raw(W, H, frame.take()).context("预览尺寸无效")
    }
}
