//! 离屏游戏层。直接按谱面时间查询已经重演好的判定，不需要窗口、设备时钟或上一帧。
//! 滑条轨迹和皮肤原图在一次导出内复用，动态位置、旋转与透明度不进入纹理缓存键。
use super::Scene;
use crate::{
    preview::{
        Mods, Note, Point2 as P,
        recording::judgement::{Grade, Part},
    },
    skin::{Skin, Sprite, Typeface},
};
use resvg::tiny_skia::{
    FilterQuality, LineCap, LineJoin, Paint, PathBuilder, Pixmap, PixmapPaint, Stroke, Transform,
};
use std::collections::HashMap;

const WHITE: u32 = 0xffffff;
const DARK: u32 = 0x090b16;
const COLORS: [u32; 5] = [0xff679f, 0x69d8ff, 0xb395ff, 0xffb560, 0x5fe2c0];
const CACHE_BYTES: usize = 32 * 1024 * 1024;
const CACHE_COUNT: usize = 256;
const MAX_TEXTURE_PIXELS: usize = 1024 * 1024;

#[derive(Clone, Copy)]
struct View {
    width: u32,
    height: u32,
    scale: f32,
}

impl View {
    fn point(self, p: P) -> P {
        P(
            self.width as f32 * 0.5 + (p.0 - 256.) * self.scale,
            self.height as f32 * 0.5 + (p.1 - 192.) * self.scale,
        )
    }

    fn area(self) -> usize {
        self.width as usize * self.height as usize
    }
}

#[derive(Clone, Copy, Hash, PartialEq, Eq)]
enum Key {
    Skin(usize, u32),
    Slider(usize, u32, u32),
    Glyph(u8, u32),
}

struct Tile {
    bitmap: Pixmap,
    islands: Option<resvg::tiny_skia::Path>,
    offset: P,
    scale: f32,
    used: u64,
}

impl Tile {
    fn image(bitmap: Pixmap) -> Self {
        Self {
            islands: visible_blocks(&bitmap),
            bitmap,
            offset: P(0., 0.),
            scale: 1.,
            used: 0,
        }
    }
    fn bytes(&self) -> usize {
        self.bitmap.data().len()
            + self.islands.as_ref().map_or(0, |p| {
                std::mem::size_of_val(p.points()) + std::mem::size_of_val(p.verbs())
            })
    }
}

/// 大型皮肤的空心圆和光标常有大片全透明区域。分块只做一次，把相邻的
/// 有效块合为水平条带，同一张图仍只提交一次绘制。四周多检查一行／列，
/// 保留双线性采样需要的透明边界，小图、密集图直接走整图绘制。
fn visible_blocks(bitmap: &Pixmap) -> Option<resvg::tiny_skia::Path> {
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

#[derive(Default)]
struct Cache {
    tiles: HashMap<Key, Tile>,
    bytes: usize,
    clock: u64,
}

impl Cache {
    fn get(&mut self, key: Key, build: impl FnOnce() -> Option<Tile>) -> Option<&Tile> {
        if !self.tiles.contains_key(&key) {
            let tile = build()?;
            self.insert(key, tile)?;
        }
        self.clock = self.clock.wrapping_add(1);
        let tile = self.tiles.get_mut(&key)?;
        tile.used = self.clock;
        Some(tile)
    }

    fn insert(&mut self, key: Key, tile: Tile) -> Option<()> {
        let bytes = tile.bytes();
        if bytes > CACHE_BYTES {
            return None;
        }
        while self.bytes + bytes > CACHE_BYTES || self.tiles.len() >= CACHE_COUNT {
            let oldest = *self.tiles.iter().min_by_key(|(_, t)| t.used)?.0;
            self.bytes -= self.tiles.remove(&oldest)?.bytes();
        }
        self.bytes += bytes;
        self.tiles.insert(key, tile);
        Some(())
    }
}

/// CPU 画布需要预乘 RGBA，GPUI 原图为直通 BGRA。只转换实际使用的颜色和动画帧。
fn skin_tile(frame: &Sprite, tint: u32) -> Option<Tile> {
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
fn slider_tile(
    view: View,
    mods: Mods,
    note: &Note,
    r: f32,
    border: u32,
    track: u32,
) -> Option<Tile> {
    let start = view.point(note.pos.flip(mods));
    let (mut min, mut max) = (start, start);
    for &p in &note.path {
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
    for &p in note.path.iter().skip(1) {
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
        (r - 2.8) * 2. * view.scale * fit,
        track,
        255,
    );
    Some(Tile {
        islands: None,
        bitmap,
        offset: P(left, top),
        scale: 1. / fit,
        used: 0,
    })
}

/// 内置圆头数字按需生成。组合编号和判定无需每帧查找字体或临时拼接字符串。
fn glyph_tile(code: u8, color: u32) -> Option<Tile> {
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

#[derive(Clone, Copy)]
struct Ink {
    hex: u32,
    opacity: f32,
    radians: f32,
    mirror: bool,
}
impl Ink {
    fn new(hex: u32, opacity: f32) -> Self {
        Self {
            hex,
            opacity,
            radians: 0.,
            mirror: false,
        }
    }
    fn rotate(mut self, radians: f32) -> Self {
        self.radians = radians;
        self
    }
}

/// 旋转和缩放都绕图片中心，皮肤的逻辑尺寸已包含 @2x 换算。
fn blit(dst: &mut Pixmap, cached: &Tile, pos: P, w: f32, h: f32, ink: Ink) {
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
    if let Some(path) = &cached.islands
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
        quality: FilterQuality::Bilinear,
        ..Default::default()
    };
    dst.draw_pixmap(0, 0, tile.as_ref(), &paint, transform, None);
}

/// 按水平扫描线裁剪空心圆的内外边界，避免每帧为缩圈构建路径和描边三角形。
/// 中间实心区只进行整数混合；只在一个像素宽的抗锯齿边界计算精确覆盖率。
fn radial(dst: &mut Pixmap, pos: P, r: f32, width: f32, ink: Ink) {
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

pub(super) struct Field {
    view: View,
    source: Option<(usize, Mods, u32)>,
    cache: Cache,
}

impl Field {
    pub(super) fn new(width: u32, height: u32) -> Self {
        Self {
            view: View {
                width,
                height,
                scale: (width as f32 / 640.).min(height as f32 / 480.),
            },
            source: None,
            cache: Cache::default(),
        }
    }

    pub(super) fn paint(&mut self, pixels: &mut Pixmap, input: &Scene<'_>, ms: f32) {
        let view = self.view;
        if !ms.is_finite() || pixels.width() != view.width || pixels.height() != view.height {
            return;
        }
        let radius = input.mods.radius(input.chart.cs);
        let source = (
            input.chart.notes.as_ptr() as usize,
            input.mods,
            radius.to_bits(),
        );
        if self.source != Some(source) {
            self.cache = Cache::default();
            self.source = Some(source);
        }
        let mut draw = Draw {
            view,
            pixels,
            first_use: self.cache.clock,
            skin_pixels: 4 * MAX_TEXTURE_PIXELS,
            slider_pixels: 4 * MAX_TEXTURE_PIXELS,
            cache: &mut self.cache,
            scene: input,
            skin: input.track.skin.as_deref().filter(|_| input.style.skin),
            ms,
            radius,
            left: view.area().saturating_mul(9),
            commands: 4096,
        };
        draw.objects();
        draw.skin_pixels = MAX_TEXTURE_PIXELS;
        draw.left = view.area().saturating_mul(2);
        draw.commands = 512;
        draw.effects();
        draw.skin_pixels = MAX_TEXTURE_PIXELS;
        draw.left = view.area().saturating_mul(3);
        draw.commands = 192;
        draw.cursors();
    }
}

struct Draw<'a> {
    view: View,
    pixels: &'a mut Pixmap,
    cache: &'a mut Cache,
    scene: &'a Scene<'a>,
    skin: Option<&'a Skin>,
    ms: f32,
    radius: f32,
    left: usize,
    commands: usize,
    first_use: u64,
    skin_pixels: usize,
    slider_pixels: usize,
}

impl Draw<'_> {
    fn spend(&mut self, cost: usize) -> bool {
        if self.commands == 0 || self.left < cost {
            return false;
        }
        self.commands -= 1;
        self.left -= cost;
        true
    }

    fn circle(&mut self, p: P, r: f32, line: f32, hex: u32, alpha: f32) {
        let scale = self.view.scale;
        let radius = r * scale;
        let width = line * scale;
        let cost = if line > 0. {
            7. * radius * (width + 2.)
        } else {
            4. * radius * radius
        };
        if alpha > 0. && self.spend(cost as usize) {
            radial(
                self.pixels,
                self.view.point(p),
                radius,
                width,
                Ink::new(hex, alpha),
            );
        }
    }

    fn sprite(&mut self, name: &str, pos: P, age: f32, scale: f32, ink: Ink) -> bool {
        self.skin
            .and_then(|s| s.frame(name, age))
            .is_some_and(|f| self.image(f, pos, scale, ink))
    }

    fn image(&mut self, sprite: &Sprite, pos: P, scale: f32, ink: Ink) -> bool {
        if ink.opacity <= 0. || scale <= 0. {
            return true;
        }
        let w = sprite.width * scale * self.view.scale;
        let h = sprite.height * scale * self.view.scale;
        let point = self.view.point(pos);
        let margin = (w + h) * 0.5;
        if !point.0.is_finite()
            || !point.1.is_finite()
            || point.0 + margin < 0.
            || point.1 + margin < 0.
            || point.0 - margin > self.view.width as f32
            || point.1 - margin > self.view.height as f32
            || matches!(sprite.image.as_bytes(0), Some([_, _, _, 0]))
        {
            return true;
        }
        let key = Key::Skin(sprite.image.id.0, ink.hex);
        // 缩得很小的高分辨率皮肤仍有昂贵的转换开销。按本帧首次用到的源图计费，
        // 重复拖尾只计绘制面积，预算不因快进前是否正好缓存了某一帧而改变。
        if self
            .cache
            .tiles
            .get(&key)
            .is_none_or(|tile| tile.used <= self.first_use)
        {
            let source = sprite
                .image
                .as_bytes(0)
                .map_or(0, |b| (b.len() / 4).min(MAX_TEXTURE_PIXELS));
            if source > self.skin_pixels {
                return false;
            }
            self.skin_pixels -= source;
        }
        if !self.spend((w * h) as usize) {
            return false;
        }
        let Some(tile) = self.cache.get(key, || skin_tile(sprite, ink.hex)) else {
            return false;
        };
        blit(self.pixels, tile, point, w, h, ink);
        true
    }

    fn glyph(&mut self, code: u8, pos: P, height: f32, ink: Ink) {
        let h = height * self.view.scale;
        if !self.spend((h * h) as usize) {
            return;
        }
        if let Some(tile) = self
            .cache
            .get(Key::Glyph(code, ink.hex), || glyph_tile(code, ink.hex))
        {
            blit(
                self.pixels,
                tile,
                self.view.point(pos),
                h * (2. / 3.),
                h,
                ink,
            );
        }
    }

    fn label(&mut self, text: &[u8], pos: P, height: f32, ink: Ink) {
        let step = height * 0.65;
        let x = pos.0 - 0.5 * (text.len() as f32 - 1.) * step;
        for (i, &code) in text.iter().enumerate() {
            self.glyph(code, P(x + i as f32 * step, pos.1), height, ink);
        }
    }

    fn number(&mut self, mut n: u32, pos: P, r: f32, alpha: f32) {
        let mut buf = [0u8; 10];
        let mut from = buf.len();
        loop {
            from -= 1;
            buf[from] = b'0' + (n % 10) as u8;
            n /= 10;
            if n == 0 {
                break;
            }
        }
        let digits = &buf[from..];
        let ink = Ink::new(WHITE, alpha);
        if let Some(font) = self.skin.map(|skin| skin.font(Typeface::Circle))
            && let Some((width, _)) = font.measure(std::str::from_utf8(digits).unwrap())
        {
            let scale = r / 80.;
            let mut x = pos.0 - width * scale * 0.5;
            for &c in digits {
                let glyph = font.glyph(char::from(c)).unwrap();
                self.image(glyph, P(x + glyph.width * scale * 0.5, pos.1), scale, ink);
                x += (glyph.width - font.overlap) * scale;
            }
        } else {
            self.label(
                digits,
                pos,
                (r * 0.92).min(r * 2.45 / digits.len() as f32),
                ink,
            );
        }
    }

    fn objects(&mut self) {
        let input = self.scene;
        let chart = input.chart;
        let approach = input.mods.approach(chart.ar);
        let r = self.radius;
        let mut sliders = 0;
        let mut spinners = 0;
        // 与窗口使用同一个分块可见索引。提前 400 ms 覆盖迟打后仍在淡出的圆圈。
        for (index, n) in chart
            .visible(self.ms - 400., approach + 400.)
            .rev()
            .take(192)
        {
            if self.commands == 0 || self.left == 0 {
                break;
            }
            let left = n.start - self.ms;
            let fade = ((1. - left / approach) * 3.).clamp(0., 1.);
            let hit = input
                .track
                .judgements
                .first_event(index)
                .map_or(n.start, |e| e.ms);
            let after = (self.ms - hit).max(0.);
            let end = if n.spinner || !n.path.is_empty() {
                n.end
            } else {
                hit
            };
            let alpha = fade * (1. - (self.ms - end) / 180.).clamp(0., 1.);
            if alpha <= 0. {
                continue;
            }
            let hex = self
                .skin
                .and_then(|s| s.color(n.combo))
                .unwrap_or(COLORS[n.combo % COLORS.len()]);
            let pos = n.pos.flip(input.mods);
            if n.spinner {
                if spinners < 3 {
                    self.spinner(n, pos, hex, alpha);
                    spinners += 1;
                }
                continue;
            }
            let slider = !n.path.is_empty();
            if slider && sliders < 16 {
                self.slider(index, n, hex, alpha);
                sliders += 1;
            }
            let a = if input.mods.hidden {
                alpha * ((left / approach - 0.3) * 3.3).clamp(0., 1.)
            } else {
                fade * (1. - after / 135.).clamp(0., 1.)
            };
            if a <= 0. {
                continue;
            }
            let age = (approach - left).max(0.);
            let ink = Ink::new(hex, a);
            if left > 0. && !input.mods.hidden && self.ms < hit {
                let extent = r * (1. + 3. * left / approach);
                if !self.sprite("approachcircle", pos, age, extent / 64., ink) {
                    self.circle(pos, extent, 2., hex, a);
                }
            }
            let radius = r * (1. + after / 300.);
            let scale = radius / 64.;
            let use_circle = !slider || !self.sprite("sliderstartcircle", pos, age, scale, ink);
            if use_circle && !self.sprite("hitcircle", pos, age, scale, ink) {
                self.circle(pos, radius + 3., 0., DARK, 0.4 * a);
                self.circle(pos, radius, 0., hex, 0.88 * a);
                self.circle(pos, radius, 3., WHITE, a);
                self.circle(pos, radius * 0.8, 1., WHITE, a * 0.28);
            }
            let overlay = |draw: &mut Self| {
                let ink = Ink::new(WHITE, a);
                if !slider || !draw.sprite("sliderstartcircleoverlay", pos, age, scale, ink) {
                    draw.sprite("hitcircleoverlay", pos, age, scale, ink);
                }
            };
            let above = self.skin.is_none_or(|s| s.settings.overlay_above);
            if !above {
                overlay(self);
            }
            let size = if self.skin.is_some_and(|s| s.settings.legacy) {
                radius
            } else {
                r
            };
            self.number(n.number, pos, size, a);
            if above {
                overlay(self);
            }
        }
    }

    fn slider(&mut self, index: usize, n: &Note, hex: u32, alpha: f32) {
        let scene = self.scene;
        let mods = scene.mods;
        let cfg = self.skin.map(|s| &s.settings);
        let border = cfg.and_then(|c| c.slider_border).unwrap_or(0xdce6ff);
        let track = cfg.and_then(|c| c.slider_track).unwrap_or_else(|| {
            if cfg.is_some() {
                (hex & 0xfcfcfc) >> 2
            } else {
                0x262339
            }
        });
        let r = self.radius;
        let view = self.view;
        let opacity = if mods.hidden {
            alpha * ((n.end - self.ms) / (n.end - n.start).max(1.)).clamp(0., 1.)
        } else {
            alpha
        };
        if opacity > 0.
            && self.left > 0
            && self.slider_pixels > 0
            && let Some(tile) = self.cache.get(Key::Slider(index, border, track), || {
                slider_tile(view, mods, n, r, border, track)
            })
        {
            self.slider_pixels = self
                .slider_pixels
                .saturating_sub(tile.bitmap.data().len() / 4);
            let cost = (tile.bitmap.data().len() as f32 * 0.25 * tile.scale.powi(2)) as usize;
            if cost <= self.left {
                self.left -= cost;
                let paint = PixmapPaint {
                    opacity,
                    quality: if tile.scale == 1. {
                        FilterQuality::Nearest
                    } else {
                        FilterQuality::Bilinear
                    },
                    ..Default::default()
                };
                let tr = Transform::from_scale(tile.scale, tile.scale)
                    .post_translate(tile.offset.0, tile.offset.1);
                self.pixels
                    .draw_pixmap(0, 0, tile.bitmap.as_ref(), &paint, tr, None);
            }
        }
        let span_ms = (n.end - n.start).max(1.) / n.spans.max(1) as f32;
        let age = (self.ms - n.start).max(0.);
        let span = ((age / span_ms) as i32).min(n.spans.saturating_sub(1));
        let reverse = span % 2 == 1;
        let end = if reverse {
            n.pos
        } else {
            *n.path.last().unwrap()
        }
        .flip(mods);
        let scale = r / 64.;
        if !self.sprite("sliderendcircle", end, age, scale, Ink::new(hex, opacity))
            && !self.sprite("hitcircle", end, age, scale, Ink::new(hex, opacity))
        {
            self.circle(end, r * 0.72, 1.7, hex, opacity * 0.85);
        }
        if !self.sprite(
            "sliderendcircleoverlay",
            end,
            age,
            scale,
            Ink::new(WHITE, opacity),
        ) {
            self.sprite(
                "hitcircleoverlay",
                end,
                age,
                scale,
                Ink::new(WHITE, opacity),
            );
        }
        if span < n.spans - 1 && n.path.len() > 1 {
            let edge = if reverse { 1 } else { n.path.len() - 2 };
            let p = n.path[edge].flip(mods);
            let angle = (p.1 - end.1).atan2(p.0 - end.0);
            let pulse = 1. + 0.07 * (self.ms * 0.019).cos();
            let ink = Ink::new(WHITE, opacity).rotate(angle);
            if !self.sprite("reversearrow", end, age, scale * pulse, ink) {
                self.glyph(
                    b'<',
                    end,
                    r * pulse * 1.2,
                    ink.rotate(angle + std::f32::consts::PI),
                );
            }
        }
        let events = &scene.track.judgements.events;
        let start = events.partition_point(|e| e.ms <= self.ms);
        let until = n.start + (span + 1) as f32 * span_ms;
        for e in events[start..]
            .iter()
            .take(512)
            .take_while(|e| e.ms <= until)
        {
            if self.commands == 0 {
                break;
            }
            if e.object == index
                && e.part == Part::Tick
                && !self.sprite(
                    "sliderscorepoint",
                    e.pos,
                    age,
                    scale,
                    Ink::new(WHITE, opacity),
                )
            {
                self.circle(e.pos, r * 0.1, 0., WHITE, 0.74 * opacity);
            }
        }
        if !(n.start..=n.end).contains(&self.ms) {
            return;
        }
        let ball = n.at(self.ms).flip(mods);
        if scene.track.judgements.tracking(index, self.ms)
            && !self.sprite(
                "sliderfollowcircle",
                ball,
                age,
                scale,
                Ink::new(WHITE, alpha),
            )
        {
            self.circle(ball, r * 1.65, 2., WHITE, 0.72 * alpha);
        }
        let delta = (span_ms * 0.01).clamp(0.1, 4.);
        let before = n.at(self.ms - delta).flip(mods);
        let after = n.at(self.ms + delta).flip(mods);
        let sign = if reverse { -1. } else { 1. };
        let angle = ((after.1 - before.1) * sign).atan2((after.0 - before.0) * sign);
        let mut ink = Ink::new(
            if cfg.is_some_and(|c| c.ball_tint) {
                hex
            } else {
                WHITE
            },
            alpha,
        )
        .rotate(angle);
        ink.mirror = reverse && cfg.is_none_or(|c| c.ball_flip);
        if !self.sprite("sliderb", ball, age, scale, ink) {
            let tint = cfg.and_then(|c| c.slider_ball).unwrap_or(hex);
            if !self.sprite("sliderb-nd", ball, age, scale, Ink::new(tint, alpha)) {
                self.circle(ball, r * 0.81, 0., tint, alpha);
                self.circle(ball, r * 0.81, 2.4, WHITE, alpha);
            }
            self.sprite("sliderb-spec", ball, age, scale, Ink::new(WHITE, alpha));
        }
    }

    fn spinner(&mut self, n: &Note, pos: P, hex: u32, a: f32) {
        let dt = ((n.end - self.ms) / (n.end - n.start).max(1.)).clamp(0., 1.);
        let age = (self.ms - n.start).max(0.);
        let (x, y) = self
            .scene
            .track
            .data
            .cursor(self.ms.clamp(n.start, n.end.max(n.start)));
        let angle = (y - pos.1).atan2(x - pos.0);
        let ink = Ink::new(WHITE, a);
        let mut skinned = self.sprite("spinner-circle", pos, age, 0.625, ink.rotate(angle));
        if !skinned {
            for (name, turn) in [
                ("spinner-bottom", -1.),
                ("spinner-middle2", 1.),
                ("spinner-top", 2.),
                ("spinner-middle", 1.),
            ] {
                skinned |= self.sprite(name, pos, age, 0.625, ink.rotate(angle * turn));
            }
        }
        if !skinned {
            self.circle(pos, 148., 0., DARK, a * 0.22);
            self.circle(pos, 148., 4., hex, a);
            self.circle(pos, 37., 2., WHITE, a * 0.55);
            for i in 0..4 {
                let theta = angle + i as f32 * std::f32::consts::FRAC_PI_2;
                let p = P(pos.0 + theta.cos() * 135., pos.1 + theta.sin() * 135.);
                self.circle(
                    p,
                    if i == 0 { 10. } else { 5. },
                    0.,
                    if i == 0 { WHITE } else { hex },
                    a,
                );
            }
            self.circle(pos, 9., 0., hex, a);
        }
        if !self.sprite("spinner-approachcircle", pos, age, dt, ink) {
            self.circle(pos, 42. + dt * 100., 2., WHITE, a * 0.8);
        }
    }

    fn effects(&mut self) {
        let events = &self.scene.track.judgements.events;
        let end = events.partition_point(|e| e.ms <= self.ms);
        let start = events[..end]
            .partition_point(|e| e.ms < self.ms - 480.)
            .max(end.saturating_sub(96));
        for e in &events[start..end] {
            let age = self.ms - e.ms;
            let small = matches!(e.result, Grade::Hit | Grade::Drop);
            let miss = matches!(e.result, Grade::Miss | Grade::Drop);
            let progress = age / if small { 190. } else { 480. };
            if progress >= 1. {
                continue;
            }
            let a = (2. - 2. * progress).min(1.);
            let pos = P(
                e.pos.0,
                e.pos.1
                    + if miss {
                        26. * progress * progress
                    } else {
                        -9. * progress
                    },
            );
            let (name, code, hex): (&str, &[u8], u32) = match e.result {
                Grade::Great => ("hit300", b"300", 0x68d8ff),
                Grade::Ok => ("hit100", b"100", 0x66f2ab),
                Grade::Meh => ("hit50", b"50", 0xf6c665),
                Grade::Miss | Grade::Drop => ("hit0", b"x", 0xff5f80),
                Grade::Hit if e.part == Part::Tick => ("sliderpoint10", b"", WHITE),
                Grade::Hit => ("sliderpoint30", b"", WHITE),
            };
            let r = self.radius;
            let scale = r / 64.
                * if small {
                    0.68
                } else {
                    1. + 0.22 * (1. - (progress * 4.).min(1.))
                };
            let ink = Ink::new(WHITE, a).rotate(if miss { progress * 0.4 } else { 0. });
            if self.sprite(name, pos, age, scale, ink) {
                continue;
            }
            if code.is_empty() || e.result == Grade::Great {
                self.circle(
                    e.pos,
                    r * ((if small { 0.27 } else { 0.74 }) + progress),
                    1.8,
                    hex,
                    a * 0.7,
                );
            }
            if !code.is_empty() {
                let h = r * if small { 0.62 } else { 0.82 };
                self.label(
                    code,
                    P(pos.0 + 0.8, pos.1 + 1.),
                    h,
                    Ink::new(DARK, a * 0.86).rotate(ink.radians),
                );
                self.label(code, pos, h, Ink::new(hex, a).rotate(ink.radians));
            }
        }
    }

    fn cursors(&mut self) {
        let scene = self.scene;
        let ghost = scene.ghost.and_then(|g| Some((g, g.at(self.ms)?)));
        if scene.style.trail
            && let Some((g, (p, _))) = ghost
        {
            g.draw_trail(self.ms, p, |at, fade| {
                self.circle(at, 1.6 + 4.6 * fade, 0., g.color, 0.36 * fade)
            });
        }
        let k = scene.style.cursor_scale.clamp(0.25, 3.);
        let data = &scene.track.data;
        if (data.first_ms..=data.last_ms).contains(&self.ms) {
            let sample = data.sample(self.ms);
            let p = P(sample.x, sample.y);
            let cfg = self.skin.map(|skin| &skin.settings);
            let angle = self.ms * std::f32::consts::TAU / 10000.;
            let hex = scene.ghost.map_or(scene.style.cursor_color, |g| g.primary);
            let down = sample.left || sample.right;
            if scene.style.trail {
                let now = data.real_time(self.ms as f64);
                let count = if self
                    .skin
                    .is_some_and(|s| s.frame("cursormiddle", self.ms).is_some())
                {
                    30
                } else {
                    18
                };
                for i in (1..=count).rev() {
                    let at = data.map_time(now - 3. * f64::from(i)) as f32;
                    if at < data.first_ms {
                        continue;
                    }
                    let (x, y) = data.cursor(at);
                    let fade = 1. - i as f32 / (count + 1) as f32;
                    let spin = if cfg.is_some_and(|c| c.trail_rotate) {
                        angle
                    } else {
                        0.
                    };
                    if !self.sprite(
                        "cursortrail",
                        P(x, y),
                        at,
                        0.625 * k,
                        Ink::new(WHITE, fade).rotate(spin),
                    ) {
                        self.circle(P(x, y), (1.6 + 6. * fade) * k, 0., hex, 0.46 * fade);
                    }
                }
            }
            // 大型拖尾不能耗掉光标本体的预算。
            self.left = self.view.area();
            self.skin_pixels = MAX_TEXTURE_PIXELS;
            self.commands = 24;
            let skinned = if let Some(skin) = self.skin
                && let Some(frame) = skin.frame("cursor", self.ms)
            {
                let cfg = &skin.settings;
                let scale = k * if down && cfg.cursor_expand {
                    0.75
                } else {
                    0.625
                };
                let pos = if cfg.cursor_center {
                    p
                } else {
                    P(
                        p.0 + frame.width * scale * 0.5,
                        p.1 + frame.height * scale * 0.5,
                    )
                };
                self.image(
                    frame,
                    pos,
                    scale,
                    Ink::new(WHITE, 1.).rotate(if cfg.cursor_rotate { angle } else { 0. }),
                )
            } else {
                false
            };
            if !skinned {
                self.circle(p, if down { 19. * k } else { 15. * k }, 0., hex, 0.23);
                if down {
                    self.circle(p, 15. * k, 1.6 * k, hex, 0.9);
                }
                self.circle(p, 9. * k, 0., hex, 1.);
                self.circle(p, 9. * k, 2. * k, WHITE, 1.);
                self.circle(p, 3. * k, 0., 0x271e36, 0.9);
            }
            self.sprite("cursormiddle", p, self.ms, 0.625 * k, Ink::new(WHITE, 1.));
            if scene.ghost.is_some() {
                let r = if down { 20. * k } else { 17. * k };
                self.circle(p, r + 1.4 * k, 5. * k, DARK, 0.7);
                self.circle(p, r, 2.2 * k, hex, 0.96);
            }
        }
        if let Some((g, (p, down))) = ghost {
            let r = if down { 12.5 * k } else { 10. * k };
            self.circle(p, r + 1.2 * k, 4.3 * k, DARK, 0.52);
            self.circle(p, r, 0., g.color, if down { 0.35 } else { 0.18 });
            self.circle(p, r, 2. * k, g.color, 0.90);
            self.circle(p, 2.6 * k, 0., g.color, 0.85);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{lazer::Location, playfield::Ghost, preview::recording::Recording};
    use md5::{Digest, Md5};
    use std::{io::Write, sync::atomic::AtomicBool};

    #[test]
    fn sparse_skin_keeps_bilinear_edges_and_clipping() {
        use resvg::tiny_skia::Color;
        let mut sprite = Pixmap::new(261, 257).unwrap();
        for (x, y) in [
            (0, 0),
            (15, 16),
            (48, 47),
            (128, 128),
            (239, 223),
            (260, 256),
        ] {
            let index = 4 * (y * 261 + x);
            sprite.data_mut()[index..index + 4].copy_from_slice(&[173, 95, 0, 180]);
        }
        let mut tile = Tile::image(sprite);
        assert!(tile.islands.is_some());
        assert!(tile.bytes() > tile.bitmap.data().len());
        for (pos, w, h, rotation, mirror) in [
            (P(160., 160.), 261., 257., 0., false),
            (P(164.2, 151.8), 280.3, 244.1, 0., true),
            (P(20.5, 33.3), 632.3, 591.6, 0., false),
            (P(274.5, 310.), 143.9, 182.5, 0., true),
            (P(130.2, 179.), 212.9, 214., 0.25, false),
        ] {
            let mut ink = Ink::new(WHITE, 0.87).rotate(rotation);
            ink.mirror = mirror;
            let mut sparse = Pixmap::new(320, 320).unwrap();
            sparse.fill(Color::from_rgba8(25, 17, 80, 255));
            let mut plain = sparse.clone();
            blit(&mut sparse, &tile, pos, w, h, ink);
            let blocks = tile.islands.take();
            blit(&mut plain, &tile, pos, w, h, ink);
            tile.islands = blocks;
            let delta = sparse
                .data()
                .iter()
                .zip(plain.data())
                .map(|(a, b)| a.abs_diff(*b))
                .max();
            assert_eq!(delta, Some(0), "width={w}");
        }
        tile.bitmap.fill(Color::WHITE);
        assert!(visible_blocks(&tile.bitmap).is_none());
    }

    #[test]
    fn antialiased_annulus_preserves_the_middle_and_clips_at_the_canvas() {
        let mut pixels = Pixmap::new(16, 16).unwrap();
        radial(&mut pixels, P(8.5, 8.5), 4., 1., Ink::new(0xff0000, 1.));
        assert_eq!(pixels.pixel(8, 8).unwrap().alpha(), 0);
        let edge = pixels.pixel(12, 8).unwrap();
        assert_eq!(
            (edge.red(), edge.green(), edge.blue(), edge.alpha()),
            (128, 0, 0, 128)
        );
        radial(&mut pixels, P(-0.25, 0.25), 3., 0., Ink::new(0x00ff00, 0.5));
        assert_eq!(pixels.pixel(0, 0).unwrap().green(), 128);
        assert_eq!(pixels.pixel(15, 15).unwrap().alpha(), 0);
    }

    #[test]
    fn user_skin_bgra_is_premultiplied_once_and_texture_count_is_bounded() -> anyhow::Result<()> {
        let temp = tempfile::tempdir()?;
        image::RgbaImage::from_pixel(16, 16, image::Rgba([240, 80, 40, 128]))
            .save(temp.path().join("hitcircle.png"))?;
        let skin = Skin::load(temp.path(), &AtomicBool::new(false))?;
        let frame = skin.frame("hitcircle", 0.).unwrap();
        let tile = skin_tile(frame, WHITE).unwrap();
        assert_eq!(&tile.bitmap.data()[..4], &[120, 40, 20, 128]);
        let tint = skin_tile(frame, 0x00ffff).unwrap();
        assert_eq!(&tint.bitmap.data()[..4], &[0, 40, 20, 128]);
        let mut cache = Cache::default();
        for id in 0..CACHE_COUNT + 8 {
            cache
                .get(Key::Skin(id, WHITE), || skin_tile(frame, WHITE))
                .unwrap();
        }
        assert_eq!(cache.tiles.len(), CACHE_COUNT);
        assert_eq!(cache.bytes, 16 * 16 * 4 * CACHE_COUNT);
        assert!(cache.bytes <= CACHE_BYTES && !cache.tiles.contains_key(&Key::Skin(0, WHITE)));
        Ok(())
    }

    #[test]
    fn offscreen_seek_reuses_slider_tracks_and_draws_the_secondary_cursor() -> anyhow::Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("sample.osz");
        let map=b"osu file format v14\n[General]\nMode:0\n[Metadata]\nTitle:Test\nArtist:Test\nCreator:Test\nVersion:Sample\n[Difficulty]\nCircleSize:4\nOverallDifficulty:8\nApproachRate:9\nSliderMultiplier:1.0\nSliderTickRate:2\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n100,50,500,1,0\n180,120,800,2,0,L|280:120,2,100\n256,192,2000,8,0,3100\n";
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&path)?);
        zip.start_file("sample.osu", zip::write::SimpleFileOptions::default())?;
        zip.write_all(map)?;
        drop(zip.finish()?);
        let replay = crate::replay::test_osr(&format!("{:x}", Md5::digest(map)));
        let recording = Recording::load(
            &replay,
            Location::default(),
            Some(&path),
            &AtomicBool::new(false),
        )?;
        let ghost = Ghost {
            data: recording.track.data.clone(),
            relative_flip: (true, false),
            color: 0x00ffff,
            primary: 0xff0088,
            visible: true,
            trail: true,
        };
        let style = super::super::Style::default();
        let mut input = Scene {
            chart: &recording.media.chart,
            track: &recording.track,
            mods: recording.mods,
            ghost: None,
            style: &style,
            pp: None,
        };
        let mut field = Field::new(640, 480);
        let paint = |field: &mut Field, input: &Scene<'_>, ms| {
            let mut pixels = Pixmap::new(640, 480).unwrap();
            field.paint(&mut pixels, input, ms);
            pixels
        };
        let head = paint(&mut field, &input, 475.);
        assert!(head.pixel(158, 102).unwrap().alpha() > 0);
        let earlier = paint(&mut field, &input, 1000.);
        assert!(
            field
                .cache
                .tiles
                .keys()
                .any(|key| matches!(key, Key::Slider(1, _, _)))
        );
        let spinner = paint(&mut field, &input, 2400.);
        assert!(spinner.pixel(320, 240).unwrap().alpha() > 0);
        let rewind = paint(&mut field, &input, 1000.);
        assert!(earlier.data() == rewind.data());
        input.ghost = Some(&ghost);
        let compare = paint(&mut field, &input, 1000.);
        assert_ne!(earlier.pixel(376, 208), compare.pixel(376, 208));
        let ended = paint(&mut field, &input, 5100.);
        assert!(ended.data().iter().all(|&v| v == 0));
        Ok(())
    }
}
