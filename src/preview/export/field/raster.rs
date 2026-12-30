//! 将皮肤、滑条轨迹和内置数字转成可复用的位图，再按本帧的位置和透明度合成。
//! 跟随球和光标每帧都会移动，位图只保存不随时间变化的部分。
use super::{Ink, MAX_TEXTURE_PIXELS, Mods, P, Sprite, Tile, View};
use crate::preview::standard::Body;
use resvg::tiny_skia::{
    FilterQuality, LineCap, LineJoin, Paint, PathBuilder, Pixmap, PixmapPaint, Stroke, Transform,
};

/// 大型皮肤的空心圆和光标常有大片全透明区域。分块只做一次，把相邻的
/// 有效块合为水平条带，同一张图仍只提交一次绘制。四周多检查一行／列，
/// 保留双线性采样需要的透明边界，小图、密集图直接走整图绘制。
pub(super) fn visible_blocks(bitmap: &Pixmap) -> Option<resvg::tiny_skia::Path> {
    use resvg::tiny_skia::Rect;
    let (w, h) = (bitmap.width() as usize, bitmap.height() as usize);
    if w * h < 128 * 128 || w.min(h) < 32 {
        return None;
    }
    let block = w.max(h).div_ceil(48).max(16);
    let src = bitmap.pixels();
    let mut builder = PathBuilder::new();
    let mut area = 0;
    let mut runs = 0;
    for top in (0..h).step_by(block) {
        let bottom = (top + block).min(h);
        let mut begin = None;
        for left in (0..w).step_by(block).chain(std::iter::once(w)) {
            let lo = left.saturating_sub(1);
            let hi = (left + block + 1).min(w);
            let visible = left < w
                && (top.saturating_sub(1)..(bottom + 1).min(h))
                    .any(|y| src[y * w + lo..y * w + hi].iter().any(|p| p.alpha() != 0));
            if visible {
                begin.get_or_insert(left);
            } else if let Some(start) = begin.take() {
                runs += 1;
                area += (left - start) * (bottom - top);
                if runs > 128 || area * 2 >= w * h {
                    return None;
                }
                builder.push_rect(Rect::from_ltrb(
                    start as f32,
                    top as f32,
                    left as f32,
                    bottom as f32,
                )?);
            }
        }
    }
    builder.finish()
}

/// CPU 画布需要预乘 RGBA，GPUI 原图为直通 BGRA。只转换实际使用的颜色和动画帧。
pub(super) fn skin_tile(frame: &Sprite, tint: u32) -> Option<Tile> {
    let src = frame.image.as_bytes(0)?.as_chunks::<4>().0;
    let size = frame.image.size(0);
    let (w, h) = (size.width.0 as usize, size.height.0 as usize);
    if w == 0 || h == 0 || w.checked_mul(h)? != src.len() {
        return None;
    }
    let factor = ((MAX_TEXTURE_PIXELS as f32 / (w * h) as f32).sqrt()).min(1.);
    let ow = ((w as f32 * factor) as usize).max(1);
    let oh = ((h as f32 * factor) as usize).max(1);
    let mut bitmap = Pixmap::new(ow as u32, oh as u32)?;
    let [_, red, green, blue] = tint.to_be_bytes();
    for (y, row) in bitmap
        .data_mut()
        .as_chunks_mut::<4>()
        .0
        .chunks_mut(ow)
        .enumerate()
    {
        let offset = if oh == h {
            y * w
        } else {
            ((2 * y + 1) * h / (2 * oh)) * w
        };
        for (x, p) in row.iter_mut().enumerate() {
            let sx = if ow == w {
                x
            } else {
                (2 * x + 1) * w / (2 * ow)
            };
            let [b, g, r, a] = src[offset + sx];
            let channel = |component: u8, tone: u8| {
                ((u32::from(component) * u32::from(tone) * u32::from(a) + 32512) / 65025) as u8
            };
            *p = [channel(r, red), channel(g, green), channel(b, blue), a];
        }
    }
    Some(Tile::image(bitmap))
}

fn stroke(bitmap: &mut Pixmap, path: &resvg::tiny_skia::Path, width: f32, color: u32, alpha: u8) {
    let [_, red, green, blue] = color.to_be_bytes();
    let mut paint = Paint::default();
    paint.set_color_rgba8(red, green, blue, alpha);
    let style = Stroke {
        width,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Default::default()
    };
    bitmap.stroke_path(path, &paint, &style, Transform::identity(), None);
}

/// 只栅格化滑条轨迹的可见包围盒。4K 或超长轨迹也限制到约一百万像素，
/// 滑条球与节点仍使用原始谱面坐标单独绘制。
pub(super) fn slider_tile(view: View, mods: Mods, body: Body<'_>) -> Option<Tile> {
    let Body {
        radius: r,
        border,
        track,
        width,
        ..
    } = body;
    let mut points = body.points();
    let start = view.point(points.next()?.flip(mods));
    let (mut min, mut max) = (start, start);
    for p in points {
        let v = view.point(p.flip(mods));
        min = P(min.0.min(v.0), min.1.min(v.1));
        max = P(max.0.max(v.0), max.1.max(v.1));
    }
    let pad = r * view.scale + 2.;
    let left = (min.0 - pad).floor().max(0.);
    let top = (min.1 - pad).floor().max(0.);
    let w = (max.0 + pad).ceil().min(view.width as f32) - left;
    let h = (max.1 + pad).ceil().min(view.height as f32) - top;
    if w <= 0. || h <= 0. || !w.is_finite() || !h.is_finite() {
        return None;
    }
    let fit = (MAX_TEXTURE_PIXELS as f32 / (w * h)).sqrt().min(1.);
    let first = P((start.0 - left) * fit, (start.1 - top) * fit);
    if !first.0.is_finite()
        || !first.1.is_finite()
        || first.0.abs() > 65536.
        || first.1.abs() > 65536.
    {
        return None;
    }
    let mut bitmap = Pixmap::new((w * fit).ceil() as u32, (h * fit).ceil() as u32)?;
    let mut builder = PathBuilder::new();
    builder.move_to(first.0, first.1);
    for p in body.points().skip(1) {
        let v = view.point(p.flip(mods));
        // 异常谱面可能包含巨大场外控制点，避免把极端坐标送进栅格器。
        let x = (v.0 - left) * fit;
        let y = (v.1 - top) * fit;
        if !x.is_finite() || !y.is_finite() || x.abs() > 65536. || y.abs() > 65536. {
            return None;
        }
        builder.line_to(x, y);
    }
    let path = builder.finish()?;
    stroke(&mut bitmap, &path, r * 2. * view.scale * fit, border, 207);
    stroke(
        &mut bitmap,
        &path,
        (r - width).max(0.1) * 2. * view.scale * fit,
        track,
        255,
    );
    if body.light > 0 {
        // 小步描边模拟中心高光。固定路径只烘焙一次，动态路径减少层数以约束 CPU 成本。
        let steps = if body.moving() { 6 } else { 14 };
        let inner = (r - width).max(0.1) * 2. * view.scale * fit;
        for i in 1..steps {
            let t = i as f32 / steps as f32;
            let strength = t * f32::from(body.light) / 100.;
            let [_, red, green, blue] = track.to_be_bytes();
            let [r, g, b] = [red, green, blue]
                .map(|c| (f32::from(c) + strength * f32::from(255 - c)).round() as u8);
            stroke(
                &mut bitmap,
                &path,
                inner * (1. - t),
                u32::from_be_bytes([0, r, g, b]),
                255,
            );
        }
    }
    Some(Tile {
        islands: None,
        bitmap,
        offset: P(left, top),
        scale: 1. / fit,
        used: 0,
    })
}

/// 内置圆头数字按需生成。组合编号和判定无需每帧查找字体或临时拼接字符串。
pub(super) fn glyph_tile(code: u8, color: u32) -> Option<Tile> {
    let mut path = PathBuilder::new();
    match code {
        b'0' => {
            path.move_to(24., 8.);
            path.cubic_to(3., 8., 3., 64., 24., 64.);
            path.cubic_to(45., 64., 45., 8., 24., 8.);
            path.close();
        }
        b'1' => {
            path.move_to(12., 20.);
            path.line_to(25., 8.);
            path.line_to(25., 64.);
            path.move_to(12., 64.);
            path.line_to(38., 64.);
        }
        b'2' => {
            path.move_to(9., 21.);
            path.cubic_to(11., 1., 43., 3., 39., 26.);
            path.cubic_to(37., 38., 11., 52., 9., 64.);
            path.line_to(40., 64.);
        }
        b'3' => {
            path.move_to(10., 15.);
            path.cubic_to(27., -3., 56., 26., 21., 35.);
            path.cubic_to(56., 36., 34., 79., 8., 58.);
        }
        b'4' => {
            path.move_to(32., 64.);
            path.line_to(32., 8.);
            path.line_to(6., 46.);
            path.line_to(42., 46.);
        }
        b'5' => {
            path.move_to(38., 8.);
            path.line_to(12., 8.);
            path.line_to(10., 34.);
            path.cubic_to(51., 18., 48., 83., 8., 59.);
        }
        b'6' => {
            path.move_to(35., 10.);
            path.cubic_to(12., -1., -4., 62., 23., 64.);
            path.cubic_to(48., 65., 43., 18., 9., 36.);
        }
        b'7' => {
            path.move_to(8., 8.);
            path.line_to(40., 8.);
            path.line_to(16., 64.);
        }
        b'8' => {
            path.move_to(24., 35.);
            path.cubic_to(-19., 15., 45., -10., 37., 23.);
            path.cubic_to(34., 35., 7., 36., 8., 51.);
            path.cubic_to(9., 75., 70., 62., 24., 35.);
            path.close();
        }
        b'9' => {
            path.move_to(11., 60.);
            path.cubic_to(35., 81., 54., 9., 24., 8.);
            path.cubic_to(0., 7., 4., 54., 39., 34.);
        }
        b'S' => {
            path.move_to(38., 13.);
            path.cubic_to(8., -4., -2., 29., 24., 36.);
            path.cubic_to(51., 43., 38., 77., 8., 58.);
        }
        b'P' => {
            path.move_to(10., 64.);
            path.line_to(10., 8.);
            path.line_to(24., 8.);
            path.cubic_to(46., 8., 46., 38., 24., 38.);
            path.line_to(10., 38.);
        }
        b'I' => {
            path.move_to(11., 8.);
            path.line_to(37., 8.);
            path.move_to(24., 8.);
            path.line_to(24., 64.);
            path.move_to(11., 64.);
            path.line_to(37., 64.);
        }
        b'N' => {
            path.move_to(9., 64.);
            path.line_to(9., 8.);
            path.line_to(39., 64.);
            path.line_to(39., 8.);
        }
        b'x' => {
            path.move_to(9., 21.);
            path.line_to(39., 51.);
            path.move_to(39., 21.);
            path.line_to(9., 51.);
        }
        b'<' => {
            path.move_to(35., 12.);
            path.line_to(10., 36.);
            path.line_to(35., 60.);
        }
        _ => return None,
    }
    let mut bitmap = Pixmap::new(48, 72)?;
    stroke(&mut bitmap, &path.finish()?, 8.5, color, 255);
    Some(Tile::image(bitmap))
}

/// 旋转和缩放都绕图片中心，皮肤的逻辑尺寸已包含 @2x 换算。
pub(super) fn blit(dst: &mut Pixmap, cached: &Tile, pos: P, w: f32, h: f32, ink: Ink) {
    let tile = &cached.bitmap;
    let (sin, cos) = ink.radians.sin_cos();
    let dx = if ink.mirror { -w } else { w };
    let sx = dx / tile.width() as f32;
    let sy = h / tile.height() as f32;
    let transform = Transform::from_row(
        sx * cos,
        sx * sin,
        -sy * sin,
        sy * cos,
        pos.0 - 0.5 * (dx * cos - h * sin),
        pos.1 - 0.5 * (dx * sin + h * cos),
    );
    if ink.fill < 1. {
        use resvg::tiny_skia::{Pattern, Rect, SpreadMode};
        let top = (pos.1 + h * (0.5 - ink.fill)).round();
        if let Some(rect) = Rect::from_xywh(pos.0 - w * 0.5, top, w, pos.1 + h * 0.5 - top) {
            let paint = Paint {
                shader: Pattern::new(
                    tile.as_ref(),
                    SpreadMode::Pad,
                    FilterQuality::Bilinear,
                    ink.opacity.clamp(0., 1.),
                    transform,
                ),
                anti_alias: false,
                ..Default::default()
            };
            dst.fill_rect(rect, &paint, Transform::identity(), None);
        }
        return;
    }
    if let Some(path) = &cached.islands
        && !ink.additive
        && w * h >= 128. * 128.
        && ink.radians == 0.
    {
        use resvg::tiny_skia::{FillRule, Pattern, SpreadMode};
        let paint = Paint {
            shader: Pattern::new(
                tile.as_ref(),
                SpreadMode::Pad,
                FilterQuality::Bilinear,
                ink.opacity.clamp(0., 1.),
                Transform::identity(),
            ),
            anti_alias: false,
            ..Default::default()
        };
        dst.fill_path(path, &paint, FillRule::Winding, transform, None);
        return;
    }
    let paint = PixmapPaint {
        opacity: ink.opacity.clamp(0., 1.),
        blend_mode: if ink.additive {
            resvg::tiny_skia::BlendMode::Plus
        } else {
            resvg::tiny_skia::BlendMode::SourceOver
        },
        quality: FilterQuality::Bilinear,
    };
    dst.draw_pixmap(0, 0, tile.as_ref(), &paint, transform, None);
}

/// 按水平扫描线裁剪空心圆的内外边界，避免每帧为缩圈构建路径和描边三角形。
/// 中间实心区只进行整数混合；只在一个像素宽的抗锯齿边界计算精确覆盖率。
pub(super) fn radial(dst: &mut Pixmap, pos: P, r: f32, width: f32, ink: Ink) {
    if r <= 0. || ink.opacity <= 0. || !r.is_finite() || !pos.0.is_finite() || !pos.1.is_finite() {
        return;
    }
    let (cx, cy) = (pos.0 - 0.5, pos.1 - 0.5);
    let outer = r + 0.5;
    let inner = if width > 0. { (r - width).max(0.) } else { 0. };
    let available = dst.width() as usize;
    let bottom = ((cy + outer).floor() + 1.).min(dst.height() as f32) as usize;
    let top = (cy - outer).ceil() as usize;
    let alpha = ink.opacity.clamp(0., 1.) * 255.;
    let [_, red, green, blue] = ink.hex.to_be_bytes();
    let channels = [red, green, blue, 255];
    let pixels = dst.data_mut().as_chunks_mut::<4>().0;
    for y in top..bottom {
        let dy2 = (y as f32 - cy).powi(2);
        let span = (outer * outer - dy2).max(0.).sqrt();
        let x0 = ((cx - span).ceil() as usize).min(available);
        let x1 = (((cx + span).floor() + 1.) as usize).min(available);
        if x0 >= x1 {
            continue;
        }
        let row = &mut pixels[y * available..(y + 1) * available];
        let mut paint = |from: usize, to: usize| {
            for (i, out) in row[from..to].iter_mut().enumerate() {
                let d2 = (i as f32 + from as f32 - cx).powi(2) + dy2;
                let a = if d2 <= (r - 0.5).max(0.).powi(2)
                    && (inner == 0. || d2 >= (inner + 0.5).powi(2))
                {
                    alpha
                } else {
                    let d = d2.sqrt();
                    let edge = if inner > 0. {
                        (d - inner + 0.5).min(outer - d)
                    } else {
                        outer - d
                    };
                    alpha * edge.clamp(0., 1.)
                };
                let a = (a + 0.5) as u32;
                if a == 255 {
                    *out = channels;
                    continue;
                }
                for (dest, source) in out.iter_mut().zip(channels) {
                    *dest =
                        ((u32::from(source) * a + u32::from(*dest) * (255 - a) + 127) / 255) as u8;
                }
            }
        };
        let hole = (inner - 0.5).max(0.).powi(2) - dy2;
        if hole > 0. {
            let gap = hole.sqrt();
            paint(x0, (((cx - gap).floor() + 1.) as usize).clamp(x0, x1));
            paint(((cx + gap).ceil() as usize).clamp(x0, x1), x1);
        } else {
            paint(x0, x1);
        }
    }
}
