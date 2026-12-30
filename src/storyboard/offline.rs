//! 离屏故事板。和窗口共用时间轴、可见精灵索引和九种锚点布局。
//! 直接在预乘 RGBA 画布上做加色，包括非纯色背景和游戏物件上方的 Overlay。
use super::{Storyboard, Texture, render};
use crate::skin::sprite::SpriteStyle;
use gpui_kit::{Bounds, Pixels, point, px, size};
use resvg::tiny_skia::{
    BlendMode, Color, FilterQuality, Mask, Paint, Pixmap, PixmapPaint, Rect, Transform,
};
use std::collections::HashMap;

const MAX_BYTES: usize = 24 * super::MIB;
const MAX_IMAGES: usize = 256;
const MAX_PIXELS: usize = 2 * super::MIB;
const MAX_DRAWS: usize = 2048;
const WHITE: u32 = 0xffffff;

/// 4:3 故事板在宽屏导出中只覆盖中间区域。遮罩按分辨率复用，不复制整张画布。
struct Clip {
    dims: [u32; 4],
    mask: Mask,
}

fn viewport([width_px, height_px]: [u32; 2], wide: bool) -> (Bounds<Pixels>, f32, [u32; 4]) {
    let (w, h) = (width_px as f32, height_px as f32);
    let scale = (w / 640.).min(h / 480.);
    let width = ((if wide { 480. * 16. / 9. } else { 640. }) * scale).min(w);
    let height = (480. * scale).min(h);
    let x = (w - width) * 0.5;
    let y = (h - height) * 0.5;
    let bounds = Bounds::new(point(px(x), px(y)), size(px(width), px(height)));
    (
        bounds,
        scale,
        [width_px, height_px, x.round() as u32, y.round() as u32],
    )
}

fn build_clip(dims: [u32; 4]) -> Option<Clip> {
    let [w, h, x, y] = dims;
    if x == 0 && y == 0 {
        return None;
    }
    let mut mask = Mask::new(w, h)?;
    let data = mask.data_mut();
    for row in y..h - y {
        let left = row as usize * w as usize;
        data[left + x as usize..left + (w - x) as usize].fill(255);
    }
    Some(Clip { dims, mask })
}

struct Image {
    bitmap: Pixmap,
    used: u64,
}

#[derive(Default)]
struct Textures {
    images: HashMap<(usize, u32), Image>,
    bytes: usize,
    stamp: u64,
}

impl Textures {
    fn trim(&mut self, limit: usize, slots: usize) {
        while self.bytes > limit || self.images.len() > slots {
            let Some((&old, _)) = self.images.iter().min_by_key(|(_, v)| v.used) else {
                break;
            };
            self.bytes -= self.images.remove(&old).unwrap().bitmap.data().len();
        }
    }

    fn get(&mut self, source: &Texture, tint: u32, budget: &mut Budget) -> Option<&Pixmap> {
        // 透明度、旋转、平移、翻转、加色均直接作用于绘制，不会复制为缓存变体。
        let key = (source.image.id.0, tint);
        if self.images.get(&key).is_none_or(|v| v.used <= budget.start) {
            let n = (source.image.as_bytes(0)?.len() / 4).min(MAX_PIXELS);
            budget.texels = budget.texels.checked_sub(n)?;
        }
        if !self.images.contains_key(&key) {
            let bitmap = convert(source, tint)?;
            let bytes = bitmap.data().len();
            let limit = budget.cache.checked_sub(bytes)?;
            self.trim(limit, MAX_IMAGES - 1);
            self.images.insert(key, Image { bitmap, used: 0 });
            self.bytes += bytes;
        }
        self.stamp = self.stamp.wrapping_add(1);
        let texture = self.images.get_mut(&key)?;
        texture.used = self.stamp;
        Some(&texture.bitmap)
    }
}

// 先按颜色染色再做预乘，透明边缘经双线性采样不会出现黑边。
fn convert(texture: &Texture, tint: u32) -> Option<Pixmap> {
    let data = texture.image.as_bytes(0)?.as_chunks::<4>().0;
    let size = texture.image.size(0);
    let (w, h) = (size.width.0 as usize, size.height.0 as usize);
    if w == 0 || h == 0 || w.checked_mul(h)? != data.len() {
        return None;
    }
    let scale = (MAX_PIXELS as f32 / data.len() as f32).sqrt().min(1.);
    let ow = ((w as f32 * scale) as usize).max(1);
    let oh = ((h as f32 * scale) as usize).max(1);
    let mut bitmap = Pixmap::new(ow as u32, oh as u32)?;
    let [_, tr, tg, tb] = tint.to_be_bytes();
    let multiply =
        |v: u8, t: u8, a: u8| ((u32::from(v) * u32::from(t) * u32::from(a) + 32512) / 65025) as u8;
    let target = bitmap.data_mut().as_chunks_mut::<4>().0;
    if tint == WHITE && texture.uniform_alpha == Some(1.) && ow == w && oh == h {
        for (to, &[b, g, r, a]) in target.iter_mut().zip(data) {
            *to = [r, g, b, a];
        }
    } else {
        for (y, row) in target.chunks_mut(ow).enumerate() {
            let source_row = (if oh == h {
                y
            } else {
                (2 * y + 1) * h / (2 * oh)
            }) * w;
            for (x, out) in row.iter_mut().enumerate() {
                let pos = if ow == w {
                    x
                } else {
                    (2 * x + 1) * w / (2 * ow)
                };
                let [b, g, r, a] = data[source_row + pos];
                *out = [
                    multiply(r, tr, a),
                    multiply(g, tg, a),
                    multiply(b, tb, a),
                    a,
                ];
            }
        }
    }
    Some(bitmap)
}

struct Budget {
    start: u64,
    cache: usize,
    texels: usize,
    pixels: usize,
}

#[derive(Default)]
pub(crate) struct Layer {
    textures: Textures,
    clip: Option<Clip>,
    active: Vec<usize>,
}

/// 不依赖具体图形 API。批绘制端可通过裁剪矩形代替整张像素遮罩。
pub(crate) trait Sprites {
    fn size(&self) -> [u32; 2];
    fn clip(&mut self, area: [u32; 4]);
    fn sprite(&mut self, id: usize, image: &Pixmap, area: [f32; 4], style: SpriteStyle);
}

enum Target<'a> {
    Pixels(&'a mut Pixmap),
    Batch(&'a mut dyn Sprites),
}

impl Target<'_> {
    fn size(&self) -> [u32; 2] {
        match self {
            Self::Pixels(p) => [p.width(), p.height()],
            Self::Batch(b) => b.size(),
        }
    }
}

impl Layer {
    pub(crate) fn enqueue(
        &mut self,
        batch: &mut dyn Sprites,
        story: &Storyboard,
        ms: f32,
        front: bool,
    ) {
        self.draw(&mut Target::Batch(batch), story, ms, front);
    }

    pub(crate) fn paint(
        &mut self,
        pixels: &mut Pixmap,
        story: &Storyboard,
        ms: f32,
        front: bool,
        dim: u8,
    ) {
        let shade = if front { 0 } else { dim.min(100) };
        if shade == 100 {
            pixels.fill(Color::from_rgba8(10, 11, 20, 255));
            return;
        }
        self.draw(&mut Target::Pixels(pixels), story, ms, front);
        // 背景、视频、后景全部合成后再暗化，保留加色顺序。前景不参与暗化。
        if shade > 0 {
            darken(pixels, shade);
        }
    }

    fn draw(&mut self, target: &mut Target<'_>, story: &Storyboard, ms: f32, front: bool) {
        let scene = &story.scenes[usize::from(front)];
        if ms.is_finite() && !scene.sprites.is_empty() {
            scene.active_into(ms, &mut self.active);
            if !self.active.is_empty() {
                let size = target.size();
                let (bounds, scale, dims) = viewport(size, story.script.widescreen);
                if let Target::Batch(batch) = target {
                    let [w, h, x, y] = dims;
                    batch.clip([x, y, w - 2 * x, h - 2 * y]);
                }
                if self.clip.as_ref().is_some_and(|old| old.dims != dims) {
                    self.clip = None;
                }
                let needs_mask =
                    matches!(target, Target::Pixels(_)) && (dims[2] > 0 || dims[3] > 0);
                let area = size[0] as usize * size[1] as usize;
                let limit = if needs_mask {
                    MAX_BYTES.saturating_sub(area)
                } else {
                    MAX_BYTES
                };
                self.textures.trim(limit, MAX_IMAGES);
                if needs_mask && self.clip.is_none() && area <= MAX_BYTES {
                    self.clip = build_clip(dims);
                }
                let mut budget = Budget {
                    start: self.textures.stamp,
                    cache: limit,
                    texels: 4 * super::MIB,
                    pixels: area.saturating_mul(7),
                };
                let clip = self.clip.as_ref();
                let passing = story.script.health.passing(ms);
                let mut draws = 0;
                for &index in &self.active {
                    if draws == MAX_DRAWS || budget.pixels == 0 || (needs_mask && clip.is_none()) {
                        break;
                    }
                    let sprite = &scene.sprites[index];
                    if !sprite.spec.layer.visible(passing) {
                        continue;
                    }
                    let Some(pose) = sprite.spec.timeline.sample(ms) else {
                        continue;
                    };
                    let Some(frame) = sprite.frame(ms - pose.animation_start) else {
                        continue;
                    };
                    let texture = &story.images[frame];
                    if texture.uniform_alpha == Some(0.) {
                        continue;
                    }
                    let Some((rect, style)) =
                        render::layout(bounds, scale, sprite.spec.origin, pose, texture)
                    else {
                        continue;
                    };
                    self.textures
                        .draw(target, texture, rect, style, clip, &mut budget);
                    draws += 1;
                }
            }
        }
    }
}

/// 全屏遮罩无裁剪和抗锯齿。按 tiny-skia 的低精度 SourceOver 取整，
/// 连续处理预乘 RGBA，避免每帧把整幅视频再走一遍通用画笔流水线。
pub(crate) fn darken(pixels: &mut Pixmap, shade: u8) {
    let alpha = (u16::from(shade) * 255 + 50) / 100;
    let tint = [10, 11, 20, 255].map(|v: u16| ((v * alpha + 127) / 255) as u8);
    for rgba in pixels.data_mut().as_chunks_mut::<4>().0 {
        for (v, add) in rgba.iter_mut().zip(tint) {
            *v = add + ((u16::from(*v) * (255 - alpha) + 255) >> 8) as u8;
        }
    }
}

impl Textures {
    fn draw(
        &mut self,
        target: &mut Target<'_>,
        texture: &Texture,
        rect: Bounds<Pixels>,
        style: SpriteStyle,
        clip: Option<&Clip>,
        budget: &mut Budget,
    ) {
        let center = rect.center();
        let (cx, cy) = (f32::from(center.x), f32::from(center.y));
        let (w, h) = (f32::from(rect.size.width), f32::from(rect.size.height));
        let (s, c) = style.radians.sin_cos();
        let (rx, ry) = (
            (c.abs() * w + s.abs() * h) * 0.5,
            (s.abs() * w + c.abs() * h) * 0.5,
        );
        if !cx.is_finite() || !cy.is_finite() || !rx.is_finite() || !ry.is_finite() {
            return;
        }
        // 按实际裁切后的像素成本限制大量同屏粒子；超大场外区域不计入工作量。
        let area = |center: f32, r: f32, max: u32| {
            ((center + r).ceil().min(max as f32) - (center - r).floor().max(0.)).max(0.) as usize
        };
        let [width, height] = target.size();
        let cost = area(cx, rx, width).saturating_mul(area(cy, ry, height));
        if cost == 0 || cost > budget.pixels {
            return;
        }
        budget.pixels -= cost;
        let pixels = match target {
            Target::Pixels(dst) => dst,
            Target::Batch(batch) => {
                // 只上传一次预乘原色图，逐帧变化的色调和透明度作为绘制参数传递。
                if let Some(bitmap) = self.get(texture, WHITE, budget) {
                    batch.sprite(texture.image.id.0, bitmap, [cx, cy, w, h], style);
                }
                return;
            }
        };
        // 只有跨过故事板边界的精灵才需要逐像素读取遮罩。
        let mask = clip.and_then(|clip| {
            let [width, height, x, y] = clip.dims;
            (cx - rx < x as f32
                || cy - ry < y as f32
                || cx + rx > (width - x) as f32
                || cy + ry > (height - y) as f32)
                .then_some(&clip.mask)
        });
        let blend_mode = if style.additive {
            BlendMode::Plus
        } else {
            BlendMode::SourceOver
        };
        // 单色粒子和拉伸的遮罩无需构造整张贴图，也能保持旋转边缘的抗锯齿。
        if let Some([b, g, r, a]) = texture.solid {
            let [_, tr, tg, tb] = style.tint.to_be_bytes();
            let mul = |x: u8, y: u8| ((u16::from(x) * u16::from(y) + 127) / 255) as u8;
            let mut paint = Paint {
                blend_mode,
                ..Default::default()
            };
            paint.set_color_rgba8(
                mul(r, tr),
                mul(g, tg),
                mul(b, tb),
                (f32::from(a) * style.opacity).round() as u8,
            );
            if style.radians == 0. {
                if let Some(rect) = Rect::from_xywh(cx - w * 0.5, cy - h * 0.5, w, h) {
                    pixels.fill_rect(rect, &paint, Transform::identity(), mask);
                }
            } else if let Some(rect) = Rect::from_xywh(-w * 0.5, -h * 0.5, w, h) {
                pixels.fill_rect(rect, &paint, Transform::from_row(c, s, -s, c, cx, cy), mask);
            }
            return;
        }
        let Some(bitmap) = self.get(texture, style.tint, budget) else {
            return;
        };
        let dx = if style.flip_x { -w } else { w };
        let dy = if style.flip_y { -h } else { h };
        let sx = dx / bitmap.width() as f32;
        let sy = dy / bitmap.height() as f32;
        let tr = Transform::from_row(
            sx * c,
            sx * s,
            -sy * s,
            sy * c,
            cx - 0.5 * (dx * c - dy * s),
            cy - 0.5 * (dx * s + dy * c),
        );
        let paint = PixmapPaint {
            blend_mode,
            quality: FilterQuality::Bilinear,
            opacity: style.opacity.clamp(0., 1.),
        };
        pixels.draw_pixmap(0, 0, bitmap.as_ref(), &paint, tr, mask);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        preview::{Reader, recording::judgement::Judgements},
        replay::Replay,
    };
    use image::{Rgba, RgbaImage};
    use rosu_map::Beatmap;
    use std::{
        collections::HashMap,
        sync::{Arc, atomic::AtomicBool},
    };

    #[test]
    fn dimming_matches_source_over_for_every_shade() {
        let mut base = Pixmap::new(257, 2).unwrap();
        for (i, pixel) in base.pixels_mut().iter_mut().enumerate() {
            let v = i as u8;
            let a = if i < 257 { 255 } else { v };
            *pixel = resvg::tiny_skia::ColorU8::from_rgba(v, !v, v.reverse_bits(), a).premultiply();
        }
        let rect = Rect::from_xywh(0., 0., 257., 2.).unwrap();
        for shade in 1..100 {
            let mut target = base.clone();
            darken(&mut target, shade);
            let mut reference = base.clone();
            let mut paint = Paint {
                anti_alias: false,
                ..Default::default()
            };
            paint.set_color_rgba8(10, 11, 20, ((u16::from(shade) * 255 + 50) / 100) as u8);
            reference.fill_rect(rect, &paint, Transform::identity(), None);
            let mismatch = target
                .data()
                .iter()
                .zip(reference.data())
                .position(|(a, b)| a != b);
            assert_eq!(mismatch, None, "shade {shade}");
        }
    }

    fn load(script: &str, images: &[(&str, RgbaImage)]) -> anyhow::Result<Storyboard> {
        let dir = tempfile::tempdir()?;
        let mut files = HashMap::new();
        for (name, image) in images {
            let path = dir.path().join(name);
            image.save(&path)?;
            files.insert((*name).to_owned(), path);
        }
        let text =
            format!("osu file format v14\n[General]\nWidescreenStoryboard:0\n[Events]\n{script}");
        Storyboard::load(
            text.as_bytes(),
            &Beatmap::from_bytes(text.as_bytes())?,
            &mut Reader::Library(&files),
            &Replay::parse(&crate::replay::test_osr("1234567890abcdef1234567890abcdef"))?,
            &Judgements::default(),
            &AtomicBool::new(false),
        )
    }

    fn rgb(pixels: &Pixmap, x: u32, y: u32) -> [u8; 3] {
        let pixel = pixels.pixel(x, y).unwrap();
        [pixel.red(), pixel.green(), pixel.blue()]
    }

    #[test]
    fn clips_to_storyboard_and_applies_front_addition_after_dimming() -> anyhow::Result<()> {
        let board = load(
            r#"Sprite,Background,Centre,"back.png",320,240
 V,0,0,1000,900,600
 F,0,0,1000,1
Sprite,Overlay,Centre,"top.png",320,240
 V,0,0,1000,60,60
 F,0,0,1000,1
 P,0,0,1000,A
"#,
            &[
                (
                    "back.png",
                    RgbaImage::from_pixel(1, 1, Rgba([210, 0, 0, 255])),
                ),
                (
                    "top.png",
                    RgbaImage::from_pixel(1, 1, Rgba([80, 50, 0, 255])),
                ),
            ],
        )?;
        let mut layer = Layer::default();
        let mut frame = Pixmap::new(800, 480).unwrap();
        frame.fill(Color::from_rgba8(5, 6, 7, 255));
        layer.paint(&mut frame, &board, 100., false, 0);
        assert_eq!(rgb(&frame, 40, 240), [5, 6, 7]);
        assert_eq!(rgb(&frame, 400, 240), [210, 0, 0]);
        layer.paint(&mut frame, &board, 100., true, 0);
        assert_eq!(rgb(&frame, 400, 240), [255, 50, 0]);
        layer.paint(&mut frame, &board, 100., false, 100);
        assert_eq!(rgb(&frame, 400, 240), [10, 11, 20]);
        layer.paint(&mut frame, &board, 100., true, 100);
        assert_eq!(rgb(&frame, 400, 240), [90, 61, 20]);
        assert_eq!(rgb(&frame, 40, 240), [10, 11, 20]);
        layer.paint(&mut frame, &board, 100., false, 50);
        let [r, g, b] = rgb(&frame, 400, 240);
        assert!((108..=111).contains(&r) && (4..=7).contains(&g) && (9..=11).contains(&b));
        Ok(())
    }

    #[test]
    fn animation_uses_rotated_origin_flip_and_tint_and_can_rewind() -> anyhow::Result<()> {
        let mut first = RgbaImage::new(2, 1);
        first.put_pixel(0, 0, Rgba([255, 0, 0, 255]));
        first.put_pixel(1, 0, Rgba([0, 255, 0, 255]));
        let board = load(
            r#"Animation,Background,TopLeft,"spin.png",320,240,2,100,LoopOnce
 V,0,0,600,20,20
 R,0,0,600,1.5707963
 F,0,0,600,1
 P,0,0,600,H
 C,0,0,600,255,128,255
"#,
            &[
                ("spin0.png", first),
                (
                    "spin1.png",
                    RgbaImage::from_pixel(2, 1, Rgba([255, 255, 0, 255])),
                ),
            ],
        )?;
        let mut layer = Layer::default();
        let paint = |layer: &mut Layer, ms| {
            let mut frame = Pixmap::new(640, 480).unwrap();
            layer.paint(&mut frame, &board, ms, false, 0);
            frame
        };
        let initial = paint(&mut layer, 20.);
        assert_eq!(rgb(&initial, 310, 248), [0, 128, 0]);
        assert_eq!(rgb(&initial, 310, 272), [255, 0, 0]);
        assert_eq!(initial.pixel(330, 250).unwrap().alpha(), 0);
        assert_eq!(rgb(&paint(&mut layer, 500.), 310, 248), [255, 128, 0]);
        let previous = layer.textures.bytes;
        let rewind = paint(&mut layer, 20.);
        assert!(initial.data() == rewind.data());
        assert_eq!(previous, layer.textures.bytes);
        assert!(layer.clip.is_none());
        Ok(())
    }

    #[test]
    fn tint_variants_share_the_same_byte_and_per_frame_limits() {
        let texture = Texture::new(
            Arc::new(gpui_kit::RenderImage::new(vec![image::Frame::new(
                RgbaImage::from_pixel(4, 4, Rgba([64, 128, 240, 128])),
            )])),
            None,
        );
        let mut cache = Textures::default();
        let mut budget = Budget {
            start: 0,
            cache: 128,
            texels: 48,
            pixels: 0,
        };
        let bitmap = cache.get(&texture, WHITE, &mut budget).unwrap();
        assert_eq!(&bitmap.data()[..4], &[120, 64, 32, 128]);
        cache.get(&texture, WHITE, &mut budget).unwrap();
        assert_eq!(budget.texels, 32);
        cache.get(&texture, 0x00ff00, &mut budget).unwrap();
        cache.get(&texture, 0x0000ff, &mut budget).unwrap();
        assert_eq!(cache.bytes, 128);
        assert_eq!(cache.images.len(), 2);
        assert!(cache.get(&texture, WHITE, &mut budget).is_none());
    }
}
