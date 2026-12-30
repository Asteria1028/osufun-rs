//! 文本、数字和卡片底板在每段视频开始时栅格化一次。播放进度变化只组合已生成的字形。
mod live;
use super::{
    Clip, Scene, Style, check_frame, gpu,
    layout::{Item, Slot},
};
use anyhow::{Context, Result};
pub(super) use live::graph::strain;
use resvg::{
    tiny_skia::{Color, FilterQuality, IntSize, Paint, Pixmap, PixmapPaint, Rect, Transform},
    usvg,
};
use std::{
    fmt::Write as _,
    io::{Cursor, Read},
    path::Path,
    sync::atomic::AtomicBool,
};

pub(super) fn decoded(bytes: &[u8], w: u32, h: u32) -> Option<image::RgbaImage> {
    if bytes.len() > 32 * 1024 * 1024 {
        return None;
    }
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(100 * 1024 * 1024);
    reader.limits(limits);
    use image::ImageDecoder;
    let decoder = reader.into_decoder().ok()?;
    let (a, b) = decoder.dimensions();
    if a == 0
        || b == 0
        || a as u64 * b as u64 > 24_000_000
        || decoder.total_bytes() > 96 * 1024 * 1024
    {
        return None;
    }
    let original = image::DynamicImage::from_decoder(decoder).ok()?;
    // 先裁切到目标比例，防止极端长宽比的图片在等比放大时分配巨幅中间缓冲。
    let width = a.min(((b as u64 * w as u64) / h as u64).max(1) as u32);
    let height = b.min(((a as u64 * h as u64) / w as u64).max(1) as u32);
    if (a, b) == (w, h) {
        return Some(original.into_rgba8());
    }
    // 裁切使用借用的像素视图。6000×4000 的背景若先 crop_imm 会临时复制 77 MiB。
    // 用原生通道缩放，保证半透明边缘和高位深图片与 DynamicImage::resize_exact 一致。
    use image::{DynamicImage::*, GenericImageView, imageops};
    let (x, y) = ((a - width) / 2, (b - height) / 2);
    macro_rules! resized {
        ($kind:ident, $buf:ident) => {{
            let view = $buf.view(x, y, width, height);
            $kind(imageops::resize(
                &*view,
                w,
                h,
                imageops::FilterType::Triangle,
            ))
        }};
    }
    let result = match &original {
        ImageRgb8(img) => resized!(ImageRgb8, img),
        ImageRgba8(img) => resized!(ImageRgba8, img),
        ImageLuma8(img) => resized!(ImageLuma8, img),
        ImageLumaA8(img) => resized!(ImageLumaA8, img),
        ImageRgb16(img) => resized!(ImageRgb16, img),
        ImageRgba16(img) => resized!(ImageRgba16, img),
        ImageLuma16(img) => resized!(ImageLuma16, img),
        ImageLumaA16(img) => resized!(ImageLumaA16, img),
        ImageRgb32F(img) => resized!(ImageRgb32F, img),
        ImageRgba32F(img) => resized!(ImageRgba32F, img),
        _ => return None,
    };
    drop(original);
    Some(result.into_rgba8())
}

pub(super) fn backdrop(
    w: u32,
    h: u32,
    bytes: Option<&[u8]>,
    dim: u8,
    black: bool,
) -> Result<Pixmap> {
    let image = bytes.filter(|_| dim < 100).and_then(|b| decoded(b, w, h));
    blend(w, h, image, dim, black)
}

pub(super) fn blend(
    w: u32,
    h: u32,
    image: Option<image::RgbaImage>,
    dim: u8,
    black: bool,
) -> Result<Pixmap> {
    let size = IntSize::from_wh(w, h).context("无法创建视频背景")?;
    if let Some(map) = image {
        let base = if black { [0; 3] } else { [10, 11, 20] };
        let brightness = 100 - dim as u32;
        // 原地合成不透明底图后直接交给 tiny-skia，避免另一张等大的 4K 画布。
        let mut pixels = map.into_raw();
        for p in pixels.as_chunks_mut::<4>().0 {
            let k = u32::from(p[3]) * brightness;
            for i in 0..3 {
                p[i] = ((u32::from(p[i]) * k + base[i] * (25500 - k)) / 25500) as u8;
            }
            p[3] = 255;
        }
        return Pixmap::from_vec(pixels, size).context("背景图像素尺寸无效");
    }
    let mut result = Pixmap::new(w, h).context("无法创建视频背景")?;
    if black {
        result.fill(Color::BLACK);
        return Ok(result);
    }
    // 无封面时绘制低亮度渐变，仍然保持不透明，以便直接送入视频编码器。
    for (y, row) in result
        .data_mut()
        .chunks_exact_mut(w as usize * 4)
        .enumerate()
    {
        let v = y as f32 / h as f32;
        for (x, p) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let u = x as f32 / w as f32;
            let a = (1. - u) * (1. - v);
            let b = u * v;
            *p = [
                (15. + 24. * a) as u8,
                (17. + 7. * a + 17. * b) as u8,
                (31. + 22. * a + 21. * b) as u8,
                255,
            ];
        }
    }
    Ok(result)
}

fn escaped(s: &str, limit: usize) -> String {
    let mut len = 0;
    let mut out = String::new();
    for c in s
        .chars()
        .filter(|c| !c.is_control() && *c != '\u{fffe}' && *c != '\u{ffff}')
    {
        len += if c.is_ascii() { 1 } else { 2 };
        if len > limit {
            out.push('…');
            break;
        }
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(c),
        }
    }
    out
}

fn svg(w: u32, h: u32, body: &str) -> Result<Pixmap> {
    let text = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" font-family="sans-serif" font-weight="700">{body}</svg>"#
    );
    let resolvers = crate::scorecard::art::resolvers().context("未找到可用的系统字体")?;
    let tree = usvg::Tree::from_str(&text, &usvg::Options::default(), &resolvers)?;
    let mut out = Pixmap::new(w, h).context("无法绘制文字")?;
    resvg::render(&tree, Transform::identity(), &mut out.as_mut());
    Ok(out)
}

fn avatar(path: &Path) -> Option<Pixmap> {
    let file = std::fs::File::open(path).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > 4 * 1024 * 1024 {
        return None;
    }
    let mut raw = Vec::with_capacity(meta.len() as usize);
    file.take(4 * 1024 * 1024).read_to_end(&mut raw).ok()?;
    let img = decoded(&raw, 40, 40)?;
    let mut out = Pixmap::new(40, 40)?;
    for (x, y, pixel) in img.enumerate_pixels() {
        let r = (x as f32 - 19.5).hypot(y as f32 - 19.5);
        let a = (pixel[3] as f32 * (20.5 - r).clamp(0., 1.)) as u8;
        let offset = ((y * 40 + x) * 4) as usize;
        for i in 0..3 {
            out.data_mut()[offset + i] = (pixel[i] as u16 * a as u16 / 255) as u8;
        }
        out.data_mut()[offset + 3] = a;
    }
    Some(out)
}

fn stamp(dst: &mut Pixmap, src: &Pixmap, x: f32, y: f32, scale: f32, opacity: f32) {
    if opacity <= 0. {
        return;
    }
    let brush = PixmapPaint {
        opacity: opacity.min(1.),
        quality: FilterQuality::Bilinear,
        ..Default::default()
    };
    dst.draw_pixmap(
        0,
        0,
        src.as_ref(),
        &brush,
        Transform::from_row(scale, 0., 0., scale, x, y),
        None,
    );
}

enum Target<'a> {
    Cpu(&'a mut Pixmap),
    Gpu(&'a mut gpu::Batch),
}
impl Target<'_> {
    fn width(&self) -> u32 {
        match self {
            Self::Cpu(p) => p.width(),
            Self::Gpu(b) => b.size[0],
        }
    }
    fn stamp(&mut self, src: &Pixmap, x: f32, y: f32, scale: f32, opacity: f32) {
        self.layer(src, [x, y], scale, opacity, false)
    }
    fn layer(&mut self, src: &Pixmap, [x, y]: [f32; 2], scale: f32, opacity: f32, additive: bool) {
        if opacity <= 0. {
            return;
        }
        match self {
            Self::Cpu(dst) if additive => dst.draw_pixmap(
                0,
                0,
                src.as_ref(),
                &PixmapPaint {
                    opacity: opacity.min(1.),
                    blend_mode: resvg::tiny_skia::BlendMode::Plus,
                    quality: FilterQuality::Bilinear,
                },
                Transform::from_row(scale, 0., 0., scale, x, y),
                None,
            ),
            Self::Cpu(dst) => stamp(dst, src, x, y, scale, opacity),
            Self::Gpu(batch) => {
                // 仅静态字形、卡片和底板进入图集，显存缓存不会引用逐帧改写的 CachedTile。
                // Hud 的这些像素在本次导出中不可变，且与本次导出的图集同寿命。
                let key = gpu::Key::Hud(src.data().as_ptr() as usize);
                let w = src.width() as f32 * scale;
                let h = src.height() as f32 * scale;
                batch.image(
                    key,
                    src,
                    [x + w * 0.5, y + h * 0.5, w, h],
                    crate::skin::sprite::SpriteStyle {
                        opacity,
                        additive,
                        ..Default::default()
                    },
                );
            }
        }
    }

    fn rect(&mut self, pos: [f32; 4], color: u32, opacity: f32) {
        self.bar(pos, color, opacity, false)
    }
    fn bar(&mut self, pos: [f32; 4], color: u32, opacity: f32, additive: bool) {
        let [x, y, w, h] = pos;
        match self {
            Self::Gpu(batch) => batch.solid(
                [x + w * 0.5, y + h * 0.5, w, h],
                crate::skin::sprite::SpriteStyle {
                    tint: color,
                    opacity,
                    additive,
                    ..Default::default()
                },
            ),
            Self::Cpu(out) => {
                if let Some(rect) = Rect::from_xywh(x, y, w, h) {
                    let mut paint = Paint::default();
                    if additive {
                        paint.blend_mode = resvg::tiny_skia::BlendMode::Plus;
                    }
                    paint.set_color_rgba8(
                        (color >> 16) as u8,
                        (color >> 8) as u8,
                        color as u8,
                        (opacity * 255.) as u8,
                    );
                    out.fill_rect(rect, &paint, Transform::identity(), None);
                }
            }
        }
    }
}

fn details(scene: &Scene<'_>, item: Item, slot: Slot) -> Result<Pixmap> {
    let (width, height) = item.dimensions();
    let color = slot.color;
    let label = match item {
        Item::Score => "SCORE",
        Item::Accuracy => "ACC",
        Item::Combo => "COMBO",
        Item::Pp => "~ PP",
        Item::Kps => "KPS",
        Item::Ur => "UR",
        Item::Grade => "评级估计",
        _ => "",
    };
    let track = scene.track;
    let mut body = format!(
        r##"<rect width="{width}" height="{height}" rx="15" fill="#0c0d19" fill-opacity=".84"/><rect x="2" y="{y}" width="5" height="{h}" rx="2.5" fill="#{color:06x}"/>"##,
        y = height * 0.23,
        h = height * 0.54
    );
    let photo = if item == Item::Player && !scene.style.anonymous {
        scene.style.avatar.as_deref().and_then(avatar)
    } else {
        None
    };
    match item {
        Item::Song => {
            let title = escaped(&track.title, 28);
            let detail = escaped(&format!("{}  ·  [{}]", track.artist, track.version), 40);
            body.push_str(&format!(r##"<text x="19" y="33" font-size="24" fill="#ffffff">{title}</text><text x="19" y="59" font-size="17" fill="#{color:06x}">{detail}</text>"##));
        }
        Item::Player => {
            let name = if scene.style.anonymous || track.data.player.is_empty() {
                "匿名玩家".to_owned()
            } else {
                escaped(&track.data.player, 14)
            };
            let x = if photo.is_some() { 62 } else { 19 };
            body.push_str(&format!(
                r##"<text x="{x}" y="34" font-size="21" fill="#{color:06x}">{name}</text>"##
            ));
        }
        Item::Keys | Item::Time => {}
        _ => body.push_str(&format!(
            r##"<text x="17" y="21" font-size="14" fill="#{color:06x}">{label}</text>"##
        )),
    }
    let mut image = svg(width as u32, height as u32, &body)?;
    if let Some(photo) = photo {
        stamp(&mut image, &photo, 12., 6., 1., 1.)
    }
    Ok(image)
}

const GLYPHS: &str = "0123456789.-%×ASBCDFxKMRUp,";
struct Numbers(Vec<Pixmap>);
impl Numbers {
    fn new() -> Result<Self> {
        let mut labels = String::new();
        for (i, c) in GLYPHS.chars().enumerate() {
            let center = i * 66 + 33;
            write!(labels, r##"<text x="{center}" y="61" font-size="58" text-anchor="middle" fill="#ffffff">{c}</text>"##).unwrap();
        }
        let sheet = svg(GLYPHS.chars().count() as u32 * 66, 80, &labels)?;
        let mut glyphs = vec![];
        for i in 0..GLYPHS.chars().count() {
            let bounds = resvg::tiny_skia::IntRect::from_xywh(i as i32 * 66, 0, 66, 80).unwrap();
            glyphs.push(sheet.clone_rect(bounds).context("缺少数字字形")?);
        }
        Ok(Self(glyphs))
    }
    fn paint(&self, out: &mut Target<'_>, value: &str, area: [f32; 4], opacity: f32) {
        self.for_glyph(value, area, |idx, x, y, k| {
            out.stamp(&self.0[idx], x, y, k, opacity)
        });
    }
    fn for_glyph(&self, value: &str, area: [f32; 4], mut paint: impl FnMut(usize, f32, f32, f32)) {
        let advance = |c: char| match c {
            '.' | ',' => 20.,
            '%' => 61.,
            '×' => 43.,
            _ => 40.,
        };
        let [x, y, w, h] = area;
        let width = value.chars().map(advance).sum::<f32>();
        let scale = (h / 56.).min(w / width.max(1.));
        let mut offset = x + w - width * scale;
        let top = y + h * 0.5 - 39. * scale;
        for c in value.chars() {
            let step = advance(c);
            if let Some(index) = GLYPHS.chars().position(|g| g == c) {
                paint(index, offset + (step * 0.5 - 33.) * scale, top, scale);
            }
            offset += step * scale;
        }
    }
}

struct Tile {
    item: Item,
    image: Pixmap,
    area: [f32; 4],
    scale: f32,
    opacity: f32,
    color: u32,
    cache: Option<CachedTile>,
}

// 每个组件只保留最后一种显示状态，跳转或数值变化时直接覆盖。缓存不包含游戏画面。
const MAX_CACHE: usize = 10 * 1024 * 1024;
struct CachedTile {
    pixels: Pixmap,
    text: String,
    buttons: Option<[bool; 2]>,
    ready: bool,
}

impl CachedTile {
    fn new(area: [f32; 4], scale: f32, left: &mut usize) -> Option<Self> {
        let [x, y, w, h] = area;
        // 直接按原来的小数偏移绘制，保留双线性插值。数字字形底部在大号连击框下
        // 最多越过底板 6 个设计像素，不能简单裁成底板大小。
        let width = (x.fract() + w).ceil() as u32;
        let height = (y.fract() + h + 6. * scale).ceil() as u32;
        let bytes = (width as usize)
            .checked_mul(height as usize)?
            .checked_mul(4)?;
        let remaining = left.checked_sub(bytes)?;
        let pixels = Pixmap::new(width, height)?;
        *left = remaining;
        Some(Self {
            pixels,
            text: String::new(),
            buttons: None,
            ready: false,
        })
    }
}

impl Tile {
    fn paint(
        &mut self,
        out: &mut Target<'_>,
        digits: &Numbers,
        keys: Option<&[Pixmap; 2]>,
        text: &str,
        buttons: Option<[bool; 2]>,
    ) {
        let [x, y, w, h] = self.area;
        let (k, a) = (self.scale, self.opacity);
        let draw = |out: &mut Target<'_>, x: f32, y: f32| {
            out.stamp(&self.image, x, y, k, a);
            if let (Some(pressed), Some(keys)) = (buttons, keys) {
                for (i, down) in pressed.into_iter().enumerate() {
                    let left = x + (13. + i as f32 * 72.) * k;
                    out.rect(
                        [left, y + 6. * k, 64. * k, 42. * k],
                        self.color,
                        if down { a * 0.88 } else { a * 0.10 },
                    );
                    out.stamp(&keys[i], left, y + 6. * k, k, a);
                }
            } else if !text.is_empty() {
                digits.paint(
                    out,
                    text,
                    [x + 14. * k, y + 23. * k, w - 29. * k, h - 30. * k],
                    a,
                );
            }
        };
        let (Some(cache), Target::Cpu(dst)) = (&mut self.cache, &mut *out) else {
            draw(out, x, y);
            return;
        };
        if !cache.ready || cache.buttons != buttons || cache.text != text {
            cache.pixels.fill(Color::TRANSPARENT);
            draw(&mut Target::Cpu(&mut cache.pixels), x.fract(), y.fract());
            cache.text.clear();
            cache.text.push_str(text);
            cache.buttons = buttons;
            cache.ready = true;
        }
        // 已经是目标像素，按整数位置合成，不重复缩放或应用组件透明度。
        dst.draw_pixmap(
            x.floor() as i32,
            y.floor() as i32,
            cache.pixels.as_ref(),
            &PixmapPaint::default(),
            Transform::identity(),
            None,
        );
    }
}

pub(super) struct Hud {
    live: Option<live::Overlay>,
    tiles: Vec<Tile>,
    digits: Numbers,
    opening: Option<Pixmap>,
    ending: Option<Pixmap>,
    keys: Option<[Pixmap; 2]>,
    text: String,
}

fn banner(scene: &Scene<'_>, end: bool) -> Result<Pixmap> {
    let track = scene.track;
    let caption = if end { "RESULT" } else { "REPLAY" };
    let title = escaped(&track.title, 39);
    let artist = escaped(
        &format!(
            "{}   ·   [{}]   ·   {}",
            track.artist, track.version, track.mods_label
        ),
        62,
    );
    svg(
        1000,
        258,
        &format!(
            r##"<rect x="0" y="0" width="1000" height="258" rx="28" fill="#101321" fill-opacity=".94"/>
    <text x="48" y="55" font-size="22" fill="#ff82a9">osu!fun     /     {caption}</text>
    <text x="48" y="122" font-size="40" fill="#ffffff">{title}</text>
    <text x="48" y="167" font-size="23" fill="#bbc1d8">{artist}</text>
    <rect x="48" y="200" width="92" height="5" rx="2" fill="#6ee5c4"/>"##
        ),
    )
}

impl Hud {
    pub(super) fn trim_preview(&mut self) {
        if let Some(ui) = &mut self.live {
            ui.trim_preview();
        }
    }
    pub(super) fn release_cpu_tiles(&mut self) {
        for tile in &mut self.tiles {
            tile.cache = None;
        }
    }

    #[cfg(test)]
    pub(super) fn bitmap_bytes(&self) -> usize {
        self.digits
            .0
            .iter()
            .chain(self.tiles.iter().map(|tile| &tile.image))
            .chain(
                self.tiles
                    .iter()
                    .filter_map(|tile| tile.cache.as_ref().map(|entry| &entry.pixels)),
            )
            .chain(self.keys.iter().flatten())
            .chain(self.opening.iter())
            .chain(self.ending.iter())
            .map(|p| p.data().len())
            .sum::<usize>()
            + self.live.as_ref().map_or(0, live::Overlay::bytes)
    }

    pub(super) fn new(w: u32, h: u32, scene: &Scene<'_>) -> Result<Self> {
        Self::prepare(w, h, scene, None, &AtomicBool::new(false))
    }

    /// 同一编辑器只能对应一份谱面和录像。面板移动和缩放只改变绘制位置，
    /// 不改变底板的设计尺寸。换颜色或切换匿名时单独作废受影响的底板。
    pub(super) fn prepare(
        w: u32,
        h: u32,
        scene: &Scene<'_>,
        previous: Option<(Style, Self)>,
        cancel: &AtomicBool,
    ) -> Result<Self> {
        let style = scene.style;
        let mut player_changed = false;
        let mut hud = if let Some((old, mut hud)) = previous {
            player_changed = old.anonymous != style.anonymous
                || old.avatar != style.avatar
                || old.skin != style.skin
                || old.hud_skin != style.hud_skin;
            if old.look.aim_normalize != style.look.aim_normalize
                || old.look.aim_ur_decimals != style.look.aim_ur_decimals
                || old.look.ur_decimals != style.look.ur_decimals
            {
                if let Some(live) = &mut hud.live {
                    live.reset_strikes();
                }
            } else if !player_changed
                && old.overlay == style.overlay
                && old.intro == style.intro
                && old.outro == style.outro
            {
                return Ok(hud);
            }
            hud
        } else {
            Self {
                live: None,
                tiles: Vec::new(),
                digits: Numbers::new()?,
                opening: None,
                ending: None,
                keys: None,
                text: String::with_capacity(32),
            }
        };
        let mut old = std::mem::take(&mut hud.tiles);
        let layout = &style.overlay;
        let needs_live = Item::ALL
            .into_iter()
            .any(|item| layout.live_layer(item) && layout.slots[item as usize].enabled);
        if !needs_live {
            hud.live = None;
        } else if hud.live.is_none() || player_changed {
            hud.live = Some(live::Overlay::new(scene, cancel)?);
        }
        if let Some(live) = &mut hud.live {
            live.prepare_strikes(scene, cancel)?;
            live.prepare_curve(scene)?;
        }
        let mut tiles = Vec::with_capacity(Item::ALL.len());
        // 编辑器 960×540 直接画，缓存底板即可。超预算的组件也走同一路径。
        let mut budget = if h >= 720 { MAX_CACHE } else { 0 };
        for item in Item::ALL {
            let slot = scene.style.overlay.slots[item as usize];
            if !slot.enabled || layout.live_layer(item) {
                continue;
            }
            let [x, y, r, b] = slot.rect(item);
            let reusable = old.iter().position(|tile| {
                tile.item == item
                    && tile.color == slot.color
                    && !(player_changed && item == Item::Player)
            });
            let image = match reusable {
                Some(i) => old.swap_remove(i).image,
                None => {
                    check_frame(cancel)?;
                    details(scene, item, slot)?
                }
            };
            let scale =
                (w as f32 * r / image.width() as f32).min(h as f32 * b / image.height() as f32);
            let area = [x * w as f32, y * h as f32, r * w as f32, b * h as f32];
            tiles.push(Tile {
                item,
                image,
                scale,
                area,
                opacity: slot.opacity,
                color: slot.color,
                cache: CachedTile::new(area, scale, &mut budget),
            });
        }
        let key = |name: &str| {
            svg(
                64,
                42,
                &format!(
                    r##"<text x="32" y="28" text-anchor="middle" font-size="18" fill="#ffffff">{name}</text>"##
                ),
            )
        };
        hud.tiles = tiles;
        if layout.game || !style.overlay.slots[Item::Keys as usize].enabled {
            hud.keys = None;
        } else if hud.keys.is_none() {
            check_frame(cancel)?;
            hud.keys = Some([key("K1")?, key("K2")?]);
        }
        for (enabled, end, image) in [
            (style.intro, false, &mut hud.opening),
            (style.outro, true, &mut hud.ending),
        ] {
            if !enabled {
                *image = None;
            } else if image.is_none() {
                check_frame(cancel)?;
                *image = Some(banner(scene, end)?);
            }
        }
        Ok(hud)
    }

    pub(super) fn paint(&mut self, out: &mut Pixmap, s: &Scene<'_>, clip: Clip, ms: f32) {
        self.draw(&mut Target::Cpu(out), s, clip, ms);
    }

    pub(super) fn enqueue(&mut self, batch: &mut gpu::Batch, s: &Scene<'_>, clip: Clip, ms: f32) {
        self.draw(&mut Target::Gpu(batch), s, clip, ms);
    }

    fn sampled(s: &Scene<'_>) -> bool {
        s.style.overlay.game && s.style.look.hud_motion && s.style.effects.samples > 1
    }

    /// 实况皮肤的装饰框和数字必须在同一层合成，否则整屏血条会把分数遮住。
    /// 片头、片尾与普通信息卡始终在曝光合成后绘制。
    pub(super) fn sample(&mut self, dst: super::Target<'_>, scene: &Scene<'_>, ms: f32) {
        if Self::sampled(scene)
            && let Some(live) = self.live.as_mut()
        {
            let mut dest = match dst {
                super::Target::Cpu(pixels, _) => Target::Cpu(pixels),
                super::Target::Gpu(batch) => Target::Gpu(batch),
            };
            live.paint(&mut dest, scene, ms, scene.track.judgements.at(ms));
        }
    }

    fn draw(&mut self, out: &mut Target<'_>, s: &Scene<'_>, clip: Clip, ms: f32) {
        let t = s.track;
        let stats = t.judgements.at(ms);
        if !Self::sampled(s)
            && let Some(live) = self.live.as_mut()
        {
            live.paint(out, s, ms, stats);
        }
        let inputs = std::cell::LazyCell::new(|| t.data.sample(ms));
        let text = &mut self.text;
        for tile in &mut self.tiles {
            text.clear();
            let mut buttons = None;
            match tile.item {
                Item::Song | Item::Player | Item::Time => {}
                Item::Health
                | Item::Mods
                | Item::Hits
                | Item::Density
                | Item::Aim
                | Item::Timing
                | Item::Pie => continue,
                Item::Keys => buttons = Some([inputs.left, inputs.right]),
                Item::Score => match t.score.at(ms) {
                    Some(v) => write!(text, "{v:07}").unwrap(),
                    None => text.push('-'),
                },
                Item::Combo => write!(text, "{}×", stats.combo).unwrap(),
                Item::Accuracy => write!(text, "{:.2}%", stats.accuracy * 100.).unwrap(),
                Item::Pp => match s.pp.and_then(|p| p.at(ms)) {
                    Some(v) => write!(text, "{v:.0}").unwrap(),
                    None => text.push('-'),
                },
                Item::Kps => write!(text, "{}", inputs.kps).unwrap(),
                Item::Ur => match t.judgements.ur(ms) {
                    Some(v) => write!(text, "{v:.1}").unwrap(),
                    None => text.push('-'),
                },
                Item::Grade => {
                    let n = stats.great + stats.ok + stats.meh + stats.miss;
                    text.push_str(match stats.accuracy {
                        _ if n == 0 => "-",
                        v if v >= 1. => "SS",
                        v if v >= 0.95 && stats.miss == 0 => "S",
                        v if v >= 0.9 => "A",
                        v if v >= 0.8 => "B",
                        v if v >= 0.7 => "C",
                        _ => "D",
                    });
                }
            }
            tile.paint(out, &self.digits, self.keys.as_ref(), text, buttons);
            if tile.item == Item::Time {
                let [x, y, w, h] = tile.area;
                let ratio = ((ms - clip.start) / (clip.end - clip.start).max(1.)).clamp(0., 1.);
                out.rect([x, y, w * ratio, h], tile.color, tile.opacity);
            }
        }
        if self.opening.is_none() && self.ending.is_none() {
            return;
        }
        let elapsed = (t.data.real_time(ms.into()) - t.data.real_time(clip.start.into())) as f32;
        let left = (t.data.real_time(clip.end.into()) - t.data.real_time(ms.into())) as f32;
        let duration = ((elapsed + left) * 0.40).min(1700.);
        if duration < 250. {
            return;
        }
        let unit = out.width() as f32 / 1920.;
        for (card, time, end) in [(&self.opening, elapsed, false), (&self.ending, left, true)] {
            let Some(card) = card.as_ref().filter(|_| time >= 0. && time < duration) else {
                continue;
            };
            let alpha = ((duration - time) / 300.).clamp(0., 1.);
            let x = 460. * unit;
            let y = (411. + 30. * (1. - alpha)) * unit;
            out.stamp(card, x, y, unit, alpha);
            if end {
                text.clear();
                write!(
                    text,
                    "{:.2}%    {}×",
                    stats.accuracy * 100.,
                    stats.max_combo
                )
                .unwrap();
                self.digits.paint(
                    out,
                    text,
                    [x + 180. * unit, y + 179. * unit, 772. * unit, 54. * unit],
                    alpha,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::preview::{
        export::{Style, layout::Layout},
        recording::{Recording, fixture},
    };
    use std::sync::atomic::AtomicBool;

    #[test]
    fn backdrop_composes_alpha_and_dim_in_place() -> Result<()> {
        let mut bytes = Cursor::new(Vec::new());
        image::RgbaImage::from_raw(
            3,
            1,
            vec![200, 100, 80, 255, 255, 123, 67, 0, 90, 50, 220, 128],
        )
        .unwrap()
        .write_to(&mut bytes, image::ImageFormat::Png)?;
        let backdrop = backdrop(3, 1, Some(bytes.get_ref()), 50, false)?;
        assert_eq!(
            backdrop.data(),
            &[105, 55, 50, 255, 10, 11, 20, 255, 30, 20, 70, 255]
        );
        Ok(())
    }

    #[test]
    fn scaled_tiles_share_a_fixed_budget() {
        let mut budget = MAX_CACHE;
        let layout = Layout::preset(2);
        // 实况组件直接使用皮肤图块和几何图形，不分配整张缩放后的卡片。
        for item in Item::ALL
            .into_iter()
            .filter(|&item| !layout.live_layer(item))
        {
            let mut slot = layout.slots[item as usize];
            slot.scale = 1.8;
            let [x, y, w, h] = slot.rect(item);
            let area = [x * 3840., y * 2160., w * 3840., h * 2160.];
            let before = budget;
            let cache = CachedTile::new(area, 3.6, &mut budget).unwrap();
            assert_eq!(before - budget, cache.pixels.data().len());
        }
        let before = budget;
        assert!(CachedTile::new([0., 0., 3840., 2160.], 1., &mut budget).is_none());
        assert_eq!(before, budget);
        assert!(CachedTile::new([0., 0., 40., 40.], 1., &mut 0).is_none());
    }

    #[test]
    fn cached_hud_matches_direct_drawing_across_key_changes_and_seeks() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("sample.osz");
        let r = Recording::load(
            &fixture(&path),
            Default::default(),
            Some(&path),
            &AtomicBool::new(false),
        )?;
        let avatar = dir.path().join("avatar.png");
        image::RgbaImage::from_pixel(48, 48, image::Rgba([40, 220, 30, 183])).save(&avatar)?;
        let mut style = Style {
            overlay: Layout::preset(2),
            avatar: Some(avatar),
            ..Default::default()
        };
        for (i, slot) in style.overlay.slots.iter_mut().enumerate() {
            slot.opacity = if i % 2 == 0 { 0.7 } else { 1. };
            slot.scale = if i % 3 == 0 { 1.15 } else { 1.65 };
        }
        let scene = Scene {
            chart: &r.media.chart,
            track: &r.track,
            mods: r.mods,
            style: &style,
            ghost: None,
            pp: None,
            strain: None,
        };
        let clip = Clip::full(scene.chart.duration);
        let mut cached = Hud::new(1280, 720, &scene)?;
        let mut direct = Hud::new(1280, 720, &scene)?;
        for tile in &mut direct.tiles {
            tile.cache = None;
        }
        let mut a = Pixmap::new(1280, 720).unwrap();
        let mut b = a.clone();
        // 既检查透明边缘，也检查实际叠在不同颜色画面上的结果。最后回到原时刻。
        for (ms, base) in [
            (500., Color::TRANSPARENT),
            (500., Color::WHITE),
            (1500., Color::from_rgba8(17, 20, 80, 255)),
            (810., Color::BLACK),
            (500., Color::TRANSPARENT),
        ] {
            a.fill(base);
            b.fill(base);
            direct.paint(&mut a, &scene, clip, ms);
            cached.paint(&mut b, &scene, clip, ms);
            let key = &cached.tiles[Item::Keys as usize].cache.as_ref().unwrap();
            let sample = r.track.data.sample(ms);
            assert_eq!(key.buttons, Some([sample.left, sample.right]));
            // 先画到预乘透明底再叠回，只允许 8 位通道合成时的舍入差。
            let delta = a
                .data()
                .iter()
                .zip(b.data())
                .map(|(x, y)| x.abs_diff(*y))
                .max()
                .unwrap();
            assert!(delta <= 4, "{ms}: max channel delta {delta}");
        }
        Ok(())
    }
}
