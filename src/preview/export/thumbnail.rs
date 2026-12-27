//! 编辑器专用缓存，生命周期与只读 Snapshot 相同。正式导出独立使用目标分辨率。
use super::{Canvas, Clip, Scene, Style, check_frame, field, hud};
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
        ms: f32,
        cancel: &AtomicBool,
    ) -> Result<image::RgbaImage> {
        check_frame(cancel)?;
        let story = scene.layers()?;
        let dim = if story.is_some() { 0 } else { scene.style.dim };
        if self.back.as_ref().is_none_or(|(key, _)| *key != dim) {
            let raw = if dim < 100 {
                self.source
                    .get_or_init(|| bytes.and_then(|b| hud::decoded(b, W, H)))
                    .as_ref()
            } else {
                None
            };
            // 解码期间如果拖到了别处，下一次直接使用这张小图。
            check_frame(cancel)?;
            self.back = Some((dim, hud::blend(W, H, raw.cloned(), dim)?));
        }
        check_frame(cancel)?;
        let hud = hud::Hud::prepare(W, H, scene, self.hud.take(), cancel)?;
        let mut frame = Pixmap::new(W, H).context("无法创建预览画布")?;
        let (_, back) = self.back.take().context("缺少预览背景")?;
        // 只复用小图和静态 HUD，不把滑条、皮肤、故事板的临时纹理缓存带到下一帧。
        let mut canvas = Canvas {
            field: field::Field::new(W, H),
            hud,
            back,
            clip,
            story,
            video: None,
        };
        let result = canvas.paint(&mut frame, scene, ms, cancel);
        self.hud = Some((scene.style.clone(), canvas.hud));
        self.back = Some((dim, canvas.back));
        result?;
        check_frame(cancel)?;
        image::RgbaImage::from_raw(W, H, frame.take()).context("预览尺寸无效")
    }
}
