//! 离屏游戏层。直接按谱面时间查询已经重演好的判定，不需要窗口、设备时钟或上一帧。
//! 滑条轨迹和皮肤原图在一次导出内复用，动态位置、旋转与透明度不进入纹理缓存键。
//!
//! 从 [`Field::paint`] 进入一次绘制，依次调用 [`objects`]、[`effects`] 和 [`cursor`]。
//! 离屏画布和 GPUI 窗口共享判定、皮肤与输入数据。这里的 [`raster`] 只向内存位图写像素。

mod cursor;
mod effects;
mod objects;
mod raster;
#[cfg(test)]
mod tests;

use super::Scene;
use crate::{
    preview::{Mods, Point2 as P},
    skin::{Skin, Sprite, Typeface},
};
use raster::{blit, glyph_tile, radial, skin_tile, visible_blocks};
use resvg::tiny_skia::Pixmap;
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

/// 缓存仅属于这张画布。同一次导出的各帧可以复用，切换谱面或 Mods 后重新填充。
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
        // 三个阶段分别限制绘制次数与像素量，密集物件消耗完预算后仍能画出判定和光标。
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
}
