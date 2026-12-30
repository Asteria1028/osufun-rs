//! 离线导出直接按谱面时间取帧，不等待或修改实时播放器的请求队列。
//! 两次导出互不共享解码器，单次导出的顺序读始终复用同一个 FFmpeg 进程。
mod scale;

use super::{
    Local, Resources, Video,
    ffmpeg::{Decoder, Profile},
};
use anyhow::{Context, Result, ensure};
use image::RgbaImage;
use resvg::tiny_skia::{
    BlendMode, Color, FilterQuality, Pixmap, PixmapPaint, PixmapRef, Transform,
};
use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

enum Input {
    Pending {
        source: Resources,
        name: String,
        program: PathBuf,
    },
    Running {
        // 字段按声明顺序析构。Windows 下要先关闭视频进程，才能删除解压的临时文件。
        decoder: Decoder,
        _file: Local,
    },
    Closed,
}

struct Frame {
    slot: u32,
    dim: u8,
    image: Pixmap,
}

pub(crate) struct RawFrame<'a> {
    pub slot: u32,
    pub image: &'a RgbaImage,
    pub offset: (f32, f32),
}

pub(crate) struct Offline {
    input: Input,
    profile: Profile,
    start: f32,
    offset: (f32, f32),
    frame: Option<Frame>,
    raw: Option<(u32, RgbaImage)>,
    scaler: scale::Scaler,
}

fn check(cancel: &AtomicBool) -> Result<()> {
    ensure!(!cancel.load(Ordering::Acquire), "已取消视频导出");
    Ok(())
}

pub(crate) fn open(video: &Video, ffmpeg: &Path, cancel: &AtomicBool) -> Result<Offline> {
    check(cancel)?;
    let spec = &video.spec;
    // 片段可能在视频开始前就已结束，第一次确实需要视频时再解压。
    Ok(Offline {
        profile: Profile::default(),
        input: Input::Pending {
            source: video.source.clone(),
            name: spec.name.clone(),
            program: ffmpeg.to_owned(),
        },
        start: spec.ms,
        offset: (spec.x, spec.y),
        frame: None,
        raw: None,
        scaler: scale::Scaler::default(),
    })
}

impl Offline {
    pub(crate) fn hd(mut self, height: u32, fps: u32) -> Self {
        self.profile = Profile::hd(height, fps);
        self
    }

    /// 编辑器只保留最后的预览帧和已解压的本机源。进程在工作线程上结束，
    /// 视频结尾或解码失败时丢弃会话，之后往回拖仍能重新取帧。
    pub(crate) fn suspend(mut self) -> Option<Self> {
        match &mut self.input {
            Input::Running { decoder, .. } => decoder.suspend(),
            Input::Closed => return None,
            Input::Pending { .. } => {}
        }
        Some(self)
    }

    fn slot(&self, ms: f32) -> Option<u32> {
        let elapsed = ms - self.start;
        (elapsed.is_finite() && elapsed >= 0. && !matches!(self.input, Input::Closed))
            .then(|| (elapsed * self.profile.fps as f32 / 1000.).floor() as u32)
    }

    fn read(&mut self, slot: u32, cancel: &AtomicBool) -> Result<Option<RgbaImage>> {
        if let Input::Pending {
            source,
            name,
            program,
        } = &self.input
        {
            ensure!(program.is_absolute(), "需要本机 FFmpeg 路径");
            let ext = name
                .rsplit_once('.')
                .context("未知视频格式")?
                .1
                .to_ascii_lowercase();
            let file = Local::open(source, name, &ext, cancel)?;
            check(cancel)?;
            let decoder = Decoder::with_program(file.path(), &ext, program.clone())?
                .with_profile(self.profile);
            self.input = Input::Running {
                decoder,
                _file: file,
            };
        }
        let Input::Running { decoder, .. } = &mut self.input else {
            return Ok(None);
        };
        // 首次调用直接定位到片段起点。后续请求由既有解码器限时读取并跳过多余帧。
        decoder.frame(slot, cancel)
    }

    fn source(&mut self, slot: u32, cancel: &AtomicBool) -> Result<Option<RgbaImage>> {
        match self.read(slot, cancel) {
            Ok(Some(image)) => {
                check(cancel)?;
                Ok(Some(image))
            }
            result => {
                self.input = Input::Closed;
                self.frame = None;
                self.raw = None;
                self.scaler = scale::Scaler::default();
                check(cancel)?;
                if result.is_err() {
                    eprintln!("导出时无法读取视频，已回退至静态背景");
                }
                Ok(None)
            }
        }
    }

    /// 保留解码器的 BGRA 布局，由显卡按目标尺寸缩放。一个源帧可能对应多个输出帧。
    pub(crate) fn raw(&mut self, ms: f32, cancel: &AtomicBool) -> Result<Option<RawFrame<'_>>> {
        check(cancel)?;
        let Some(slot) = self.slot(ms) else {
            return Ok(None);
        };
        if self.raw.as_ref().is_none_or(|(last, _)| *last != slot) {
            self.raw = self.source(slot, cancel)?.map(|image| (slot, image));
        }
        Ok(self.raw.as_ref().map(|(n, image)| RawFrame {
            slot: *n,
            image,
            offset: self.offset,
        }))
    }

    /// 只有用不透明视频覆盖整张画布时才返回 true。否则由调用方写入静态底图。
    pub(crate) fn blit(
        &mut self,
        pixels: &mut Pixmap,
        ms: f32,
        dim: u8,
        cancel: &AtomicBool,
    ) -> Result<bool> {
        check(cancel)?;
        let Some(slot) = self.slot(ms).filter(|_| dim < 100) else {
            return Ok(false);
        };
        let (w, h) = (pixels.width(), pixels.height());
        if self
            .frame
            .as_ref()
            .is_some_and(|f| f.image.width() != w || f.image.height() != h)
        {
            self.frame = None;
        }
        if self
            .frame
            .as_ref()
            .is_none_or(|f| f.slot != slot || f.dim != dim)
        {
            match self.source(slot, cancel)? {
                Some(raw) => {
                    // 60/120 fps 输出常连续使用同一张 24 fps 视频帧。只留一次缩放结果，
                    // 后续帧复用这块内存，4K 最高额外占用约 32 MiB。
                    let image = match self.frame.take() {
                        Some(frame) => frame.image,
                        None => Pixmap::new(w, h).context("无法创建视频画布")?,
                    };
                    let mut frame = Frame { slot, dim, image };
                    paint(&mut frame.image, raw, self.offset, dim, &mut self.scaler);
                    self.frame = Some(frame);
                }
                None => return Ok(false),
            }
        }
        check(cancel)?;
        if let Some(frame) = &self.frame {
            pixels.data_mut().copy_from_slice(frame.image.data());
            return Ok(true);
        }
        Ok(false)
    }
}

fn paint(
    dst: &mut Pixmap,
    mut raw: RgbaImage,
    offset: (f32, f32),
    dim: u8,
    scaler: &mut scale::Scaler,
) {
    // 实时后端给 GPUI 的像素为 BGRA，画布需要 RGBA。缩放前合并换色和暗化，
    // 使逐像素工作量受解码分辨率限制。位置与实时预览一致，暗色与导出的静态图一致。
    let a = u16::from(dim);
    let tint = |v: u8, base: u16| ((u16::from(v) * (100 - a) + base * a) / 100) as u8;
    for pixel in raw.pixels_mut() {
        let [b, g, r, _] = pixel.0;
        pixel.0 = [tint(r, 10), tint(g, 11), tint(b, 20), 255];
    }
    if offset == (0., 0.)
        && dst.width() >= raw.width()
        && dst.width() * raw.height() == dst.height() * raw.width()
    {
        if dst.width() == raw.width() {
            dst.data_mut().copy_from_slice(raw.as_raw());
        } else {
            scaler.draw(dst, &raw);
        }
        return;
    }
    let source = PixmapRef::from_bytes(raw.as_raw(), raw.width(), raw.height())
        .expect("解码器只返回尺寸有效的四通道图像");
    let (w, h) = (dst.width() as f32, dst.height() as f32);
    let (iw, ih) = (raw.width() as f32, raw.height() as f32);
    let scale = (w / iw).min(h / ih);
    let x = (w - iw * scale) * 0.5 + offset.0 * h / 480.;
    let y = (h - ih * scale) * 0.5 + offset.1 * h / 480.;
    dst.fill(Color::from_rgba8(
        tint(5, 10),
        tint(6, 11),
        tint(11, 20),
        255,
    ));
    dst.draw_pixmap(
        0,
        0,
        source,
        &PixmapPaint {
            quality: FilterQuality::Bilinear,
            blend_mode: BlendMode::Source,
            ..Default::default()
        },
        Transform::from_scale(scale, scale).post_translate(x, y),
        None,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn movie(source: Resources) -> Video {
        Video::new(
            crate::storyboard::Video {
                ms: 750.,
                name: "clip.mp4".into(),
                x: 0.,
                y: 0.,
            },
            source,
        )
    }

    #[test]
    fn colours_dimming_and_storyboard_offsets() {
        let raw = RgbaImage::from_pixel(4, 4, image::Rgba([3, 80, 250, 255]));
        let mut pixels = Pixmap::new(8, 4).unwrap();
        let mut scaler = scale::Scaler::default();
        paint(&mut pixels, raw.clone(), (120., 0.), 0, &mut scaler);
        let row = &pixels.data()[..8 * 4];
        assert_eq!(&row[8..12], &[5, 6, 11, 255]);
        assert_eq!(&row[12..16], &[250, 80, 3, 255]);
        assert_eq!(&row[24..28], &[250, 80, 3, 255]);
        assert_eq!(&row[28..32], &[5, 6, 11, 255]);
        paint(&mut pixels, raw, (0., 0.), 50, &mut scaler);
        assert_eq!(&pixels.data()[12..16], &[130, 45, 11, 255]);
    }

    #[test]
    fn scaled_video_preserves_pixel_centres_and_reuses_rows() {
        let mut scaler = scale::Scaler::default();
        for (iw, ih, w, h) in [
            (32, 18, 64, 36),
            (1, 1, 4, 4),
            (33, 15, 88, 40),
            (7, 3, 28, 12),
            (48, 27, 64, 36),
            (16, 9, 16, 9),
            (19, 13, 57, 39),
        ] {
            let mut raw = RgbaImage::from_fn(iw, ih, |x, y| {
                image::Rgba([
                    (x * 37 + y * 83) as u8,
                    (x * 77) as u8,
                    (y * 123) as u8,
                    255,
                ])
            });
            let mut actual = Pixmap::new(w, h).unwrap();
            paint(&mut actual, raw.clone(), (0., 0.), 0, &mut scaler);
            for p in raw.pixels_mut() {
                p.0.swap(0, 2);
            }
            let mut expected = Pixmap::new(w, h).unwrap();
            let s = w as f32 / iw as f32;
            expected.draw_pixmap(
                0,
                0,
                PixmapRef::from_bytes(raw.as_raw(), iw, ih).unwrap(),
                &PixmapPaint {
                    quality: FilterQuality::Bilinear,
                    blend_mode: BlendMode::Source,
                    ..Default::default()
                },
                Transform::from_scale(s, s),
                None,
            );
            let delta = actual
                .data()
                .iter()
                .zip(expected.data())
                .map(|(a, b)| a.abs_diff(*b))
                .max()
                .unwrap();
            assert!(
                delta <= 1,
                "source {iw}x{ih} -> {w}x{h}, max difference {delta}"
            );
            assert!(actual.pixels().iter().all(|p| p.alpha() == 255));
        }
    }

    #[test]
    fn lazy_start_missing_file_and_cancellation_leave_background_intact() -> Result<()> {
        let cancel = AtomicBool::new(false);
        let video = movie(Resources::Library(Default::default()));
        let mut decoder = open(&video, &std::env::current_exe()?, &cancel)?;
        let mut pixels = Pixmap::new(3, 2).unwrap();
        pixels.fill(Color::WHITE);
        assert!(!decoder.blit(&mut pixels, 749., 0, &cancel)?);
        assert!(!decoder.blit(&mut pixels, 750., 100, &cancel)?);
        assert!(matches!(decoder.input, Input::Pending { .. }));
        cancel.store(true, Ordering::Release);
        assert!(decoder.blit(&mut pixels, 750., 0, &cancel).is_err());
        cancel.store(false, Ordering::Release);
        assert!(!decoder.blit(&mut pixels, 750., 0, &cancel)?);
        assert!(matches!(decoder.input, Input::Closed));
        assert_eq!(pixels.data(), &[255; 24]);
        Ok(())
    }

    #[test]
    fn cached_video_paints_the_whole_frame_without_a_backdrop() -> Result<()> {
        let cancel = AtomicBool::new(false);
        let video = movie(Resources::Library(Default::default()));
        let mut decoder = open(&video, &std::env::current_exe()?, &cancel)?;
        let mut image = Pixmap::new(3, 2).unwrap();
        image.fill(Color::WHITE);
        decoder.frame = Some(Frame {
            slot: 0,
            dim: 30,
            image,
        });
        let mut pixels = Pixmap::new(3, 2).unwrap();
        for ms in [750., 768., 789.] {
            pixels.fill(Color::BLACK);
            assert!(decoder.blit(&mut pixels, ms, 30, &cancel)?);
            assert_eq!(pixels.data(), &[255; 24]);
        }
        assert!(!decoder.blit(&mut pixels, 810., 30, &cancel)?);
        assert!(matches!(decoder.input, Input::Closed));
        Ok(())
    }

    #[test]
    #[ignore = "需要本机 FFmpeg 和 6 秒静音合成素材 target/replay-video.mp4"]
    fn offline_video_clip() -> Result<()> {
        let source = Resources::Library(std::sync::Arc::new(std::collections::HashMap::from([(
            "clip.mp4".to_owned(),
            PathBuf::from("target/replay-video.mp4"),
        )])));
        let video = movie(source);
        let cancel = AtomicBool::new(false);
        let mut decoder = open(&video, &super::super::ffmpeg::find_program()?, &cancel)?;
        let mut pixels = Pixmap::new(320, 180).unwrap();
        assert!(decoder.blit(&mut pixels, 4250., 0, &cancel)?);
        assert_eq!(decoder.frame.as_ref().context("中段未读到画面")?.slot, 84);
        let first = pixels.data().to_vec();
        pixels.fill(Color::WHITE);
        assert!(decoder.blit(&mut pixels, 4260., 0, &cancel)?);
        assert_eq!(pixels.data(), first);
        for n in 1..=60 {
            assert!(decoder.blit(&mut pixels, 4250. + n as f32 * 1000. / 60., 0, &cancel)?);
        }
        assert_eq!(decoder.frame.as_ref().context("视频解码中断")?.slot, 108);
        assert_ne!(pixels.data(), first);
        pixels.fill(Color::WHITE);
        assert!(!decoder.blit(&mut pixels, 7100., 0, &cancel)?);
        assert!(matches!(decoder.input, Input::Closed));
        assert!(decoder.frame.is_none());
        assert!(pixels.data().iter().all(|&x| x == 255));
        Ok(())
    }
}
