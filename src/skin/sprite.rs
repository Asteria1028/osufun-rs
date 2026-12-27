//! 皮肤、故事板共用的 GPUI 贴图路径。原图在加载线程解码一次。
//! GPUI 的彩色图片接口没有旋转和染色参数，小型变体在这里按需生成并限制显存驻留量。

use anyhow::{Result, ensure};
use gpui_kit::{App, Bounds, Corners, Pixels, RenderImage, Window, point, size};
use image::{DynamicImage, Frame, ImageDecoder, ImageReader, Limits, RgbaImage};
use std::{
    collections::HashMap,
    f32::consts::TAU,
    io::Cursor,
    sync::{Arc, Mutex},
};

/// 开启 UseSkinSprites 的故事板复用本次播放已解码的皮肤资源。
/// 只按逻辑名称查找，不能通过故事板访问皮肤目录里的任意文件。
impl super::Skin {
    pub(crate) fn storyboard_frames(
        &self,
        name: &str,
    ) -> Option<impl ExactSizeIterator<Item = (Arc<RenderImage>, f32, f32)> + '_> {
        let name = name.strip_suffix(".png").unwrap_or(name);
        let stem = name.strip_suffix("@2x").unwrap_or(name);
        let frames = self.images.get(stem).map(Vec::as_slice).or_else(|| {
            if let Some((prefix, glyph)) = stem.rsplit_once('-') {
                let ch = match glyph {
                    "dot" => Some('.'),
                    "percent" => Some('%'),
                    s if s.len() == 1 => s.chars().next(),
                    _ => None,
                };
                if let Some(ch) = ch {
                    for (font, config) in self.fonts.iter().zip(&self.settings.fonts) {
                        if prefix.eq_ignore_ascii_case(&config.prefix)
                            && let Some(sprite) = font.glyph(ch)
                        {
                            return Some(std::slice::from_ref(sprite));
                        }
                    }
                }
            }
            // 显式引用 hit300-1 或 sliderb0 时只返回该帧。
            let base = stem.trim_end_matches(|c: char| c.is_ascii_digit());
            let index = stem[base.len()..].parse::<usize>().ok()?;
            let sprite = self.images.get(base.trim_end_matches('-'))?.get(index)?;
            Some(std::slice::from_ref(sprite))
        })?;
        (!frames.is_empty()).then(|| frames.iter().map(|s| (s.image.clone(), s.width, s.height)))
    }
}

pub(crate) fn decode(bytes: &[u8], max_pixels: usize) -> Result<Arc<RenderImage>> {
    let (pixels, _, _) = read_pixels(bytes, max_pixels)?;
    Ok(bgra(pixels))
}

/// 超出显示需求的皮肤素材先在加载线程缩小，保留原始尺寸给布局使用。
/// 故事板使用上面的 decode 严格检查尺寸，避免改变其原始坐标。
pub(super) fn decode_skin(bytes: &[u8], budget: usize) -> Result<(Arc<RenderImage>, u32, u32)> {
    let (pixels, w, h) = read_pixels(bytes, 8 * 1024 * 1024)?;
    let limit = budget / 4;
    ensure!(limit > 0, "贴图预算不足");
    // 完全透明的占位资源仍算存在，保留其布局尺寸，像素压成可直接跳过的单点。
    if pixels.as_chunks::<4>().0.iter().all(|p| p[3] == 0) {
        return Ok((render_image(RgbaImage::new(1, 1)), w, h));
    }
    let pixels = if (w * h) as usize <= limit {
        pixels
    } else {
        let scale = (limit as f64 / (w * h) as f64).sqrt();
        let tw = ((w as f64 * scale) as u32).clamp(1, limit as u32);
        let th = ((h as f64 * scale) as u32).clamp(1, limit as u32 / tw);
        image::imageops::thumbnail(&pixels, tw, th)
    };
    Ok((bgra(pixels), w, h))
}

fn read_pixels(bytes: &[u8], max_pixels: usize) -> Result<(RgbaImage, u32, u32)> {
    let mut limits = Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(96 * 1024 * 1024);
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    reader.limits(limits);
    let decoder = reader.into_decoder()?;
    let (w, h) = decoder.dimensions();
    let pixels = u64::from(w) * u64::from(h);
    ensure!(
        pixels > 0 && pixels <= max_pixels as u64,
        "贴图尺寸超过限制"
    );
    Ok((DynamicImage::from_decoder(decoder)?.into_rgba8(), w, h))
}

fn bgra(mut pixels: RgbaImage) -> Arc<RenderImage> {
    // GPUI RenderImage 接收未预乘的 BGRA。后续变体也始终保持该通道顺序。
    for bgra in pixels.as_chunks_mut::<4>().0 {
        bgra.swap(0, 2);
    }
    render_image(pixels)
}

fn render_image(pixels: RgbaImage) -> Arc<RenderImage> {
    Arc::new(RenderImage::new(vec![Frame::new(pixels)]))
}

#[derive(Clone, Copy)]
pub(crate) struct SpriteStyle {
    pub tint: u32,
    pub opacity: f32,
    pub radians: f32,
    pub flip_x: bool,
    pub flip_y: bool,
    pub additive: bool,
    pub guard_edges: bool,
}

impl Default for SpriteStyle {
    fn default() -> Self {
        Self {
            tint: 0xffffff,
            opacity: 1.,
            radians: 0.,
            flip_x: false,
            flip_y: false,
            additive: false,
            guard_edges: false,
        }
    }
}

#[derive(Hash, Eq, PartialEq, Clone, Copy)]
struct Key {
    id: usize,
    tint: u32,
    alpha: u8,
    angle: u16,
    backdrop: Option<u32>,
    aspect: i16,
    resolution: u16,
    flip_x: bool,
    flip_y: bool,
    additive: bool,
    guard_edges: bool,
}

impl Key {
    const STEPS: u16 = 1024;

    fn new(image: &RenderImage, w: f32, h: f32, style: SpriteStyle) -> Self {
        let angle = ((style.radians.rem_euclid(TAU) * (f32::from(Self::STEPS) / TAU)).round()
            as u16)
            % Self::STEPS;
        // 无旋转时直接让 GPU 做非等比缩放。变体按显示尺寸分档，避免为一个
        // 24 像素的拖尾每个角度和透明度都保留一张高分辨率贴图。
        let aspect = if angle == 0 {
            0
        } else {
            ((w / h).log2().clamp(-12., 12.) * 128.).round() as i16
        };
        let cap = if angle == 0 { 640 } else { 384 };
        let dim = image.size(0);
        let source = dim.width.0.max(dim.height.0) as u16;
        let requested = (w.max(h) * 1.2).ceil() as u16;
        let resolution = [64, 96, 128, 192, 256, 384, 512]
            .into_iter()
            .find(|r| *r >= requested)
            .unwrap_or(cap)
            .min(cap)
            .min(if angle == 0 { source } else { cap });
        Self {
            id: image.id.0,
            tint: style.tint & 0xffffff,
            alpha: (style.opacity.clamp(0., 1.) * 255.).round() as u8,
            backdrop: None,
            angle,
            aspect,
            resolution,
            flip_x: style.flip_x,
            flip_y: style.flip_y,
            additive: style.additive,
            guard_edges: style.guard_edges,
        }
    }

    fn identity(self) -> bool {
        !self.guard_edges
            && self.tint == 0xffffff
            && self.alpha == 255
            && self.angle == 0
            && !self.flip_x
            && !self.flip_y
            && !self.additive
    }

    fn sin_cos(self) -> (f32, f32) {
        (f32::from(self.angle) * (TAU / f32::from(Self::STEPS))).sin_cos()
    }

    fn bounds(self, bounds: Bounds<Pixels>) -> Bounds<Pixels> {
        if self.angle == 0 {
            return bounds;
        }
        let (s, c) = self.sin_cos();
        let (w, h) = (bounds.size.width, bounds.size.height);
        let dim = size(w * c.abs() + h * s.abs(), h * c.abs() + w * s.abs());
        Bounds::new(
            bounds.center() - point(dim.width * 0.5, dim.height * 0.5),
            dim,
        )
    }

    fn pixels(self) -> usize {
        (usize::from(self.resolution) + 2 * usize::from(self.guard_edges)).pow(2)
    }
}

struct Entry {
    image: Arc<RenderImage>,
    used: u64,
}

#[derive(Default)]
struct Cache {
    entries: HashMap<Key, Entry>,
    recent: HashMap<usize, Key>,
    budget: Option<FrameBudget>,
    clock: u64,
    bytes: usize,
}

#[derive(Clone, Copy)]
struct FrameBudget {
    pixels: usize,
    variants: usize,
}

impl FrameBudget {
    fn reserve(&mut self, key: &mut Key) -> bool {
        if self.variants == 0 {
            return false;
        }
        // 仅对新生成的变体降级。以外接正方形计费，旋转和极端宽高比也不会超额。
        while key.pixels() > self.pixels {
            if key.resolution <= 32 {
                return false;
            }
            key.resolution = (key.resolution / 2).max(32);
        }
        self.pixels -= key.pixels();
        self.variants -= 1;
        true
    }
}

pub(crate) struct Transforms {
    limit: usize,
    cache: Mutex<Cache>,
}

impl Transforms {
    pub fn new(max_bytes: usize) -> Self {
        Self {
            limit: max_bytes,
            cache: Mutex::default(),
        }
    }

    pub fn bytes(&self) -> usize {
        self.cache.lock().unwrap().bytes
    }

    pub fn release(&self, cx: &mut App) {
        let cache = std::mem::take(&mut *self.cache.lock().unwrap());
        for entry in cache.entries.into_values() {
            cx.drop_image(entry.image, None);
        }
    }

    pub fn paint(
        &self,
        window: &mut Window,
        image: &Arc<RenderImage>,
        bounds: Bounds<Pixels>,
        style: SpriteStyle,
    ) -> bool {
        // 皮肤粒子的旋转和透明度按档复用；故事板仍保留细粒度的关键帧。
        let style = SpriteStyle {
            radians: (style.radians * (128. / TAU)).round() * (TAU / 128.),
            opacity: (style.opacity * 15.).round() / 15.,
            ..style
        };
        self.paint_over(window, image, bounds, style, None)
    }

    pub(crate) fn begin_layer(&self, pixels: usize, variants: usize) {
        self.cache.lock().unwrap().budget = Some(FrameBudget { pixels, variants });
    }

    pub(crate) fn paint_over(
        &self,
        window: &mut Window,
        image: &Arc<RenderImage>,
        bounds: Bounds<Pixels>,
        style: SpriteStyle,
        backdrop: Option<u32>,
    ) -> bool {
        // 皮肤常用 1×1 透明图隐藏元素。它们无需上传图集或生成旋转变体。
        if matches!(image.as_bytes(0), Some([_, _, _, 0])) {
            return true;
        }
        let (w, h) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
        if w <= 0. || h <= 0. || !w.is_finite() || !h.is_finite() {
            return true;
        }
        let factor = window.scale_factor();
        let mut key = Key::new(image, w * factor, h * factor, style);
        key.backdrop = backdrop;
        if key.alpha == 0 {
            return true;
        }
        let (texture, key) = if key.identity() {
            (image.clone(), key)
        } else if let Some(texture) = self.texture(window, image, key) {
            texture
        } else {
            // 只有预算不足才请求内置图形兜底，透明皮肤元素仍应保持隐藏。
            return false;
        };
        let bounds = key.bounds(bounds);
        let source = if key.guard_edges {
            padded_bounds(bounds, &texture)
        } else {
            bounds
        };
        window
            .paint_image(bounds, source, Corners::default(), texture, 0, false)
            .is_ok()
    }

    fn texture(
        &self,
        window: &mut Window,
        image: &RenderImage,
        mut key: Key,
    ) -> Option<(Arc<RenderImage>, Key)> {
        let mut cache = self.cache.lock().unwrap();
        cache.clock = cache.clock.wrapping_add(1);
        let clock = cache.clock;
        if let Some(entry) = cache.entries.get_mut(&key) {
            entry.used = clock;
            return Some((entry.image.clone(), key));
        }
        if let Some(mut budget) = cache.budget {
            let resolution = key.resolution;
            if !budget.reserve(&mut key) {
                // 只回退到同张图、相同混合与翻转方式的近邻帧，避免重用其他资源。
                let prior = *cache.recent.get(&key.id)?;
                let delta = prior.angle.abs_diff(key.angle);
                if prior.additive != key.additive
                    || prior.guard_edges != key.guard_edges
                    || prior.backdrop != key.backdrop
                    || prior.flip_x != key.flip_x
                    || prior.flip_y != key.flip_y
                    || delta.min(Key::STEPS - delta) > 48
                    || prior.alpha.abs_diff(key.alpha) > 48
                {
                    return None;
                }
                let entry = cache.entries.get_mut(&prior)?;
                entry.used = clock;
                return Some((entry.image.clone(), prior));
            }
            if resolution != key.resolution
                && let Some(entry) = cache.entries.get_mut(&key)
            {
                entry.used = clock;
                return Some((entry.image.clone(), key));
            }
            // 若降档后命中缓存，不计入本帧的新变体预算。
            cache.budget = Some(budget);
        }
        let image = transform(image, key);
        let bytes = image.as_bytes(0).unwrap().len();
        // 即使大量小尺寸贴图的总像素很少，图集描述符和查找表也需要上限。
        while cache.bytes + bytes > self.limit || cache.entries.len() >= 768 {
            let Some((&oldest, _)) = cache.entries.iter().min_by_key(|(_, e)| e.used) else {
                break;
            };
            let old = cache.entries.remove(&oldest).unwrap();
            if cache.recent.get(&oldest.id) == Some(&oldest) {
                cache.recent.remove(&oldest.id);
            }
            cache.bytes -= old.image.as_bytes(0).unwrap().len();
            // GPUI 对前后帧仍在使用的图集条目延迟释放，避免影响已录制的绘制指令。
            let _ = window.drop_image(old.image);
        }
        if bytes <= self.limit {
            cache.bytes += bytes;
            if cache.budget.is_some() {
                cache.recent.insert(key.id, key);
            }
            cache.entries.insert(
                key,
                Entry {
                    image: image.clone(),
                    used: clock,
                },
            );
        }
        Some((image, key))
    }
}

// GPUI 线性采样放大的小贴图时，最外侧可能读到图集里相邻的像素。
// 仅在生成光标变体时留一圈透明像素。绘制时裁掉这圈，热点和可见尺寸不变。
fn finish_texture(pixels: RgbaImage, key: Key) -> Arc<RenderImage> {
    if !key.guard_edges {
        return render_image(pixels);
    }
    let mut padded = RgbaImage::new(pixels.width() + 2, pixels.height() + 2);
    image::imageops::replace(&mut padded, &pixels, 1, 1);
    render_image(padded)
}

fn padded_bounds(bounds: Bounds<Pixels>, image: &RenderImage) -> Bounds<Pixels> {
    let dim = image.size(0);
    let dx = bounds.size.width / (dim.width.0 - 2) as f32;
    let dy = bounds.size.height / (dim.height.0 - 2) as f32;
    Bounds::new(
        bounds.origin - point(dx, dy),
        size(bounds.size.width + dx * 2., bounds.size.height + dy * 2.),
    )
}

fn transform(image: &RenderImage, key: Key) -> Arc<RenderImage> {
    let source = image.as_bytes(0).unwrap();
    let dim = image.size(0);
    let (w, h) = (dim.width.0 as usize, dim.height.0 as usize);
    // 判定、数字及缩圈最常用的是纯透明度/染色。无需对每个像素进行坐标反算。
    if key.angle == 0
        && !key.flip_x
        && !key.flip_y
        && !key.additive
        && w.max(h) <= key.resolution as usize
    {
        let mut out = RgbaImage::from_raw(w as u32, h as u32, source.to_vec()).unwrap();
        if key.tint == 0xffffff {
            for p in out.as_chunks_mut::<4>().0 {
                p[3] = multiply(p[3], key.alpha);
            }
        } else {
            let [blue, green, red, _] = key.tint.to_le_bytes();
            for p in out.as_chunks_mut::<4>().0 {
                p[0] = multiply(p[0], blue);
                p[1] = multiply(p[1], green);
                p[2] = multiply(p[2], red);
                p[3] = multiply(p[3], key.alpha);
            }
        }
        return finish_texture(out, key);
    }
    let (s, c) = key.sin_cos();
    let ratio = if key.angle == 0 {
        w as f32 / h as f32
    } else {
        2f32.powf(key.aspect as f32 / 128.)
    };
    let bw = c.abs() * ratio + s.abs();
    let bh = s.abs() * ratio + c.abs();
    // 对旋转后的外接矩形做逆变换。先按目标宽高比缩放再旋转，中心坐标保持不变。
    // 旋转大图只保留适合预览的分辨率，避免每个角度都分配一张全屏图。
    let limit = f32::from(key.resolution);
    // 故事板经常以一个实色像素拉伸成长条。斜向旋转时，外接矩形得有足够
    // 的像素表现透明角，不能再把它当作一个像素整体放大。
    let factor = if key.angle.is_multiple_of(Key::STEPS / 4) {
        (h as f32).min(w as f32 / ratio).min(limit / bw.max(bh))
    } else {
        limit / bw.max(bh)
    };
    let out_w = (bw * factor).round().max(1.) as u32;
    let out_h = (bh * factor).round().max(1.) as u32;
    let mut out = RgbaImage::new(out_w, out_h);
    let dx = bw / out_w as f32;
    let dy = bh / out_h as f32;
    let sx = (if key.flip_x { -1. } else { 1. }) * w as f32 / ratio;
    let sy = (if key.flip_y { -1. } else { 1. }) * h as f32;
    let row_len = out_w as usize * 4;
    for (y, row) in out.chunks_exact_mut(row_len).enumerate() {
        let v = (y as f32 + 0.5) * dy - bh * 0.5;
        for (x, dst) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let u = (x as f32 + 0.5) * dx - bw * 0.5;
            let x = (u * c + v * s) * sx + w as f32 * 0.5;
            let y = (v * c - u * s) * sy + h as f32 * 0.5;
            if x < 0. || y < 0. || x >= w as f32 || y >= h as f32 {
                continue;
            }
            let sample = bilinear(source, w, h, x, y);
            if sample[3] == 0 {
                continue;
            }
            dst[0] = multiply(sample[0], key.tint as u8);
            dst[1] = multiply(sample[1], (key.tint >> 8) as u8);
            dst[2] = multiply(sample[2], (key.tint >> 16) as u8);
            dst[3] = multiply(sample[3], key.alpha);
            if let Some(background) = key.backdrop {
                // 底色已知时可预先求出饱和加法结果。透明区仍由底层精灵绘制。
                let alpha = dst[3];
                for (channel, base) in dst[..3].iter_mut().zip(background.to_le_bytes()) {
                    *channel = base.saturating_add(multiply(*channel, alpha));
                }
                dst[3] = 255;
            } else if key.additive {
                // GPUI 对未知底图没有加法管线。用亮度作蒙版近似光效。
                let peak = dst[0].max(dst[1]).max(dst[2]);
                dst[3] = multiply(dst[3], peak);
                if peak != 0 {
                    for channel in &mut dst[..3] {
                        *channel = (u16::from(*channel) * 255 / u16::from(peak)) as u8;
                    }
                }
            }
        }
    }
    finish_texture(out, key)
}

/// 在预乘空间插值，透明图边缘的黑色 RGB 不会在旋转时渗进轮廓。
/// 8 位定点权重的总和是 65536，四通道的中间结果都可以放入 u32。
#[inline]
fn bilinear(data: &[u8], w: usize, h: usize, x: f32, y: f32) -> [u8; 4] {
    let x = (x - 0.5).max(0.);
    let y = (y - 0.5).max(0.);
    let (i, j) = (x as usize, y as usize);
    let fx = ((x - i as f32) * 256.).round() as u32;
    let fy = ((y - j as f32) * 256.).round() as u32;
    let a = (j * w + i) * 4;
    if fx == 0 && fy == 0 {
        return [data[a], data[a + 1], data[a + 2], data[a + 3]];
    }
    let b = a + usize::from(i + 1 < w) * 4;
    let c = a + usize::from(j + 1 < h) * w * 4;
    let d = c + b - a;
    let wa = u32::from(data[a + 3]) * (256 - fx) * (256 - fy);
    let wb = u32::from(data[b + 3]) * fx * (256 - fy);
    let wc = u32::from(data[c + 3]) * (256 - fx) * fy;
    let wd = u32::from(data[d + 3]) * fx * fy;
    let alpha = wa + wb + wc + wd;
    if alpha == 0 {
        return [0; 4];
    }
    let channel = |offset: usize| {
        let total = u32::from(data[a + offset]) * wa
            + u32::from(data[b + offset]) * wb
            + u32::from(data[c + offset]) * wc
            + u32::from(data[d + offset]) * wd;
        ((total + alpha / 2) / alpha) as u8
    };
    [
        channel(0),
        channel(1),
        channel(2),
        ((alpha + 32768) >> 16) as u8,
    ]
}

#[inline]
fn multiply(a: u8, b: u8) -> u8 {
    ((u16::from(a) * u16::from(b) + 127) / 255) as u8
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::px;
    use std::f32::consts::FRAC_PI_2;

    #[test]
    fn cursor_textures_keep_a_clear_gutter_without_moving_the_hotspot() {
        let source = render_image(RgbaImage::from_pixel(
            40,
            28,
            image::Rgba([60, 80, 250, 255]),
        ));
        let frame = Bounds::new(point(px(45.), px(22.)), size(px(88.), px(62.)));
        for (radians, opacity) in [(0., 1.), (0., 0.5), (FRAC_PI_2, 1.), (0.49, 0.6)] {
            let key = Key::new(
                &source,
                88.,
                62.,
                SpriteStyle {
                    guard_edges: true,
                    radians,
                    opacity,
                    ..Default::default()
                },
            );
            assert!(!key.identity());
            let result = transform(&source, key);
            let visible = key.bounds(frame);
            let outer = padded_bounds(visible, &result);
            let (w, h) = (
                result.size(0).width.0 as usize,
                result.size(0).height.0 as usize,
            );
            let pixels = result.as_bytes(0).unwrap();
            assert!(pixels.len() <= key.pixels() * 4);
            assert!(pixels.as_chunks::<4>().0.iter().any(|p| p[3] != 0));
            for (i, p) in pixels.as_chunks::<4>().0.iter().enumerate() {
                if i % w == 0 || i % w == w - 1 || i / w == 0 || i / w == h - 1 {
                    assert_eq!(p[3], 0);
                }
            }
            // GPUI 按可见区域和整张图的比值定位图集子区域。
            for (length, total, origin, center, n) in [
                (
                    visible.size.width,
                    outer.size.width,
                    outer.left(),
                    frame.center().x,
                    w,
                ),
                (
                    visible.size.height,
                    outer.size.height,
                    outer.top(),
                    frame.center().y,
                    h,
                ),
            ] {
                assert_eq!((length / total * n as f32).round() as usize, n - 2);
                assert!((origin + total * 0.5 - center).abs() < px(0.001));
            }
        }
    }

    #[test]
    fn color_opacity_and_additive_mask_use_bgra() {
        let image =
            render_image(RgbaImage::from_raw(2, 1, vec![255, 0, 255, 255, 0, 0, 0, 255]).unwrap());
        let key = Key::new(
            &image,
            2.,
            1.,
            SpriteStyle {
                tint: 0xff3344,
                opacity: 0.4,
                ..Default::default()
            },
        );
        let frame = transform(&image, key);
        assert_eq!(frame.as_bytes(0).unwrap(), &[68, 0, 255, 102, 0, 0, 0, 102]);
        let bright = transform(
            &image,
            Key {
                additive: true,
                ..key
            },
        );
        assert_eq!(bright.as_bytes(0).unwrap()[7], 0);
        assert!(Key::new(&image, 2., 1., SpriteStyle::default()).identity());
    }

    #[test]
    fn flip_and_rotate_about_scaled_center() {
        let image =
            render_image(RgbaImage::from_raw(2, 1, vec![1, 2, 3, 255, 7, 8, 9, 255]).unwrap());
        let style = SpriteStyle {
            flip_x: true,
            radians: FRAC_PI_2,
            ..Default::default()
        };
        let key = Key::new(&image, 2., 1., style);
        let frame = transform(&image, key);
        assert_eq!((frame.size(0).width.0, frame.size(0).height.0), (1, 2));
        assert_eq!(frame.as_bytes(0).unwrap(), &[7, 8, 9, 255, 1, 2, 3, 255]);
        let bounds = Bounds::new(point(px(10.), px(20.)), size(px(30.), px(90.)));
        let scaled = Key::new(&image, 30., 90., style).bounds(bounds);
        assert!(f32::from((scaled.size.width - px(90.)).abs()) < 0.001);
        assert!(f32::from((scaled.size.height - px(30.)).abs()) < 0.001);
        assert_eq!(bounds.center(), scaled.center());
    }

    #[test]
    fn transformed_resolution_scales_with_visible_size_and_stays_bounded() {
        let image = render_image(RgbaImage::new(2048, 1024));
        let style = SpriteStyle {
            radians: 1.2,
            ..Default::default()
        };
        let cursor = transform(&image, Key::new(&image, 24., 12., style));
        let full = transform(&image, Key::new(&image, 2048., 1024., style));
        assert!(cursor.as_bytes(0).unwrap().len() <= 64 * 64 * 4);
        assert!(full.as_bytes(0).unwrap().len() <= 384 * 384 * 4);
    }

    #[test]
    fn interpolating_transparent_pixels_does_not_darken_the_edge() {
        let frame = [230, 120, 70, 255, 0, 0, 0, 0];
        assert_eq!(bilinear(&frame, 2, 1, 1., 0.5), [230, 120, 70, 128]);
        assert_eq!(bilinear(&frame, 2, 1, 0.5, 0.5), [230, 120, 70, 255]);
        let empty = [0; 4];
        assert_eq!(bilinear(&empty, 1, 1, 0.9, 0.1), [0; 4]);
        let white = [255; 16];
        assert_eq!(bilinear(&white, 2, 2, 0.85, 1.2), [255; 4]);
    }

    #[test]
    fn saturated_addition_over_known_colour_obeys_source_opacity() {
        let image = render_image(
            RgbaImage::from_raw(2, 1, vec![100, 30, 255, 255, 200, 40, 80, 128]).unwrap(),
        );
        let mut key = Key::new(
            &image,
            2.,
            1.,
            SpriteStyle {
                opacity: 0.5,
                additive: true,
                ..Default::default()
            },
        );
        key.backdrop = Some(0xc86420);
        let mixed = transform(&image, key);
        assert_eq!(
            mixed.as_bytes(0).unwrap(),
            &[82, 115, 255, 255, 82, 110, 220, 255]
        );
    }

    #[test]
    fn frame_budget_limits_new_variants_and_scales_the_last_one() {
        let image = render_image(RgbaImage::new(700, 700));
        let mut key = Key::new(
            &image,
            700.,
            700.,
            SpriteStyle {
                radians: 0.01,
                ..Default::default()
            },
        );
        assert!(key.angle > 0);
        let mut budget = FrameBudget {
            pixels: 384 * 384 + 192 * 192,
            variants: 3,
        };
        assert!(budget.reserve(&mut key));
        assert_eq!(key.resolution, 384);
        assert!(budget.reserve(&mut key));
        assert_eq!(key.resolution, 192);
        assert_eq!(budget.pixels, 0);
        assert!(!budget.reserve(&mut key));
        budget.pixels = 100_000;
        budget.variants = 0;
        assert!(!budget.reserve(&mut key));
    }
}
