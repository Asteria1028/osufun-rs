use super::{Key, SizeClass, Source};
use anyhow::{Context, Result, ensure};
use gpui_kit::RenderImage;
use image::{
    AnimationDecoder, DynamicImage, Frame, ImageDecoder, ImageFormat, ImageReader, Limits,
    codecs::{gif::GifDecoder, webp::WebPDecoder},
};
use std::{
    io::{Cursor, Read},
    path::Path,
    sync::Arc,
};

pub(super) const THUMB: (u32, u32) = (576, 160);
const AVATAR: (u32, u32) = (160, 160);
const MIB: usize = 1024 * 1024;

pub(super) fn load(key: &Key, source: &Source, path: Option<&Path>) -> Result<Arc<RenderImage>> {
    let bytes;
    let data = if let Source::Preview(data) = source {
        data.as_slice()
    } else {
        let max = if matches!(key, Key::Background(_) | Key::Jacket(_)) {
            16 * MIB
        } else {
            4 * MIB
        };
        let file = std::fs::File::open(path.context("无法读取图片文件")?)?;
        let mut buf = Vec::new();
        file.take(max as u64 + 1).read_to_end(&mut buf)?;
        ensure!(buf.len() <= max, "图片文件过大");
        bytes = buf;
        &bytes
    };
    decode(data, key)
}

pub(super) fn decode(data: &[u8], key: &Key) -> Result<Arc<RenderImage>> {
    let avatar = matches!(key, Key::Avatar(_));
    let background = matches!(key, Key::Background(_) | Key::Jacket(_));
    let format = image::guess_format(data)?;
    let mut limits = Limits::default();
    let dimension = if background { 8192 } else { 4096 };
    limits.max_image_width = Some(dimension);
    limits.max_image_height = Some(dimension);
    limits.max_alloc = Some(if background {
        96 * 1024 * 1024
    } else {
        32 * 1024 * 1024
    });
    if avatar {
        match format {
            ImageFormat::Gif => {
                let mut decoder = GifDecoder::new(Cursor::new(data))?;
                decoder.set_limits(limits)?;
                return animation(decoder.into_frames());
            }
            ImageFormat::WebP => {
                let mut decoder = WebPDecoder::new(Cursor::new(data))?;
                decoder.set_limits(limits.clone())?;
                if decoder.has_animation() {
                    return animation(decoder.into_frames());
                }
            }
            _ => {}
        }
    }
    ensure!(
        matches!(format, ImageFormat::Jpeg | ImageFormat::Png)
            || (avatar && format == ImageFormat::WebP),
        "图片格式不支持"
    );
    let mut reader = ImageReader::with_format(Cursor::new(data), format);
    reader.limits(limits);
    let mut decoder = reader.into_decoder()?;
    let orientation = decoder.orientation()?;
    let mut image = DynamicImage::from_decoder(decoder)?;
    image.apply_orientation(orientation);
    let bounds = match key {
        Key::Jacket(_) => {
            let size = image.width().min(image.height());
            image = image.crop(
                (image.width() - size) / 2,
                (image.height() - size) / 2,
                size,
                size,
            );
            (88, 88)
        }
        Key::Cover(_, SizeClass::Thumb) => THUMB,
        Key::Cover(_, SizeClass::Detail) => (1920, 1080),
        Key::Background(_) => (2560, 1440),
        Key::Avatar(_) => AVATAR,
    };
    Ok(Arc::new(RenderImage::new(vec![Frame::new(bgra(
        image, bounds,
    ))])))
}

fn bgra(mut image: DynamicImage, (w, h): (u32, u32)) -> image::RgbaImage {
    if image.width() > w || image.height() > h {
        image = image.thumbnail(w, h)
    }
    let mut pixels = image.into_rgba8();
    for pixel in pixels.pixels_mut() {
        pixel.0.swap(0, 2)
    }
    pixels
}

// Cap avatar memory even when a tiny compressed file expands to many frames.
// If it exceeds the animation budget, display the first complete frame.
fn animation(frames: image::Frames<'_>) -> Result<Arc<RenderImage>> {
    let mut decoded = Vec::new();
    let mut bytes = 0;
    for frame in frames {
        let frame = frame?;
        let delay = frame.delay();
        let pixels = bgra(DynamicImage::ImageRgba8(frame.into_buffer()), AVATAR);
        bytes += pixels.as_raw().len();
        if bytes > 8 * MIB || decoded.len() >= 180 {
            decoded.truncate(1);
            break;
        }
        decoded.push(Frame::from_parts(pixels, 0, 0, delay));
    }
    ensure!(!decoded.is_empty(), "头像没有可用帧");
    Ok(Arc::new(RenderImage::new(decoded)))
}
