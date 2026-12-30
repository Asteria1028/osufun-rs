//! 录像中常变的数字只光栅化一次。固定宽度仅作用于数字，pp、UR、小数点和逗号
//! 保留各自的字宽和基线。玩家名直接画入静态卡片，缺字时整行使用系统字体。
use super::*;
use anyhow::Context;
use resvg::tiny_skia::{FillRule, Paint, PathBuilder, Transform};
use ttf_parser::{Face, GlyphId, OutlineBuilder};

const HUD: &[u8] = include_bytes!("../../../../../assets/fonts/Quicksand-Bold.ttf");
const BOARD: &[u8] = include_bytes!("../../../../../assets/fonts/Ubuntu-Regular.ttf");
const CHARS: &str = "0123456789.%x,-pURKBM";
const EM: f32 = 72.;

#[derive(Default)]
struct Outline(PathBuilder);

impl OutlineBuilder for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.move_to(x, -y);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.0.line_to(x, -y);
    }
    fn quad_to(&mut self, x: f32, y: f32, end_x: f32, end_y: f32) {
        self.0.quad_to(x, -y, end_x, -end_y);
    }
    fn curve_to(&mut self, x: f32, y: f32, a: f32, b: f32, u: f32, v: f32) {
        self.0.cubic_to(x, -y, a, -b, u, -v);
    }
    fn close(&mut self) {
        self.0.close();
    }
}

struct Metrics {
    face: Face<'static>,
    unit: f32,
    ascent: f32,
}
impl Metrics {
    fn new(bytes: &'static [u8]) -> Result<Self> {
        let face = Face::parse(bytes, 0).map_err(|_| anyhow::anyhow!("无法读取实况字体"))?;
        let unit = 1. / f32::from(face.units_per_em());
        let ascent = ('A'..='Z')
            .filter_map(|c| face.glyph_bounding_box(face.glyph_index(c)?))
            .map(|b| b.y_max)
            .max()
            .context("实况字体缺少大写字母")? as f32
            * unit;
        Ok(Self { face, unit, ascent })
    }
    fn advance(&self, id: GlyphId) -> f32 {
        // 上游以 128px 的字面度量，先取整字距，再缩放到设计字号。
        (f32::from(self.face.glyph_hor_advance(id).unwrap_or(0)) * self.unit * 128.).round() / 128.
    }
    fn glyph(&self, c: char, tabular: f32, board: bool) -> Result<Glyph> {
        let id = self.face.glyph_index(c).context("实况字体缺少数字")?;
        let mut outline = Outline::default();
        let b = self
            .face
            .outline_glyph(id, &mut outline)
            .context("实况字形为空")?;
        let unit = self.unit * EM;
        let (x, y) = (f32::from(b.x_min) * unit, -f32::from(b.y_max) * unit);
        let inset = if board { 2. } else { 1. };
        let w = (f32::from(b.x_max) * unit).ceil() - x.floor() + 2. * inset;
        let h = (-f32::from(b.y_min) * unit).ceil() - y.floor() + 2. * inset;
        let mut ink = Paint::default();
        ink.set_color_rgba8(255, 255, 255, 255);
        let mut bit = Pixmap::new(w as u32, h as u32).context("实况字形尺寸无效")?;
        let path = outline.0.finish().context("实况字形无轮廓")?;
        let transform =
            Transform::from_row(unit, 0., 0., unit, inset - x.floor(), inset - y.floor());
        bit.fill_path(&path, &ink, FillRule::Winding, transform, None);
        if board {
            // 缺少 scoreentry 时玩家卡只剩十几个像素高，给细竖笔画补少量轮廓。
            let stroke = resvg::tiny_skia::Stroke {
                width: 0.04 / self.unit,
                line_join: resvg::tiny_skia::LineJoin::Round,
                ..Default::default()
            };
            bit.stroke_path(&path, &ink, &stroke, transform, None);
        }
        let (advance, bearing) = if c.is_ascii_digit() {
            (tabular, (tabular - w / EM) * 0.5)
        } else {
            (self.advance(id), (x.floor() - inset) / EM)
        };
        let medium = half(&bit)?;
        let small = half(&medium)?;
        Ok(Glyph {
            sizes: [bit, medium, small],
            advance,
            x: bearing,
            y: self.ascent + (y.floor() - inset) / EM,
        })
    }
}

/// 小字在采样前先按面积缩小，避免以单个像素决定整段细笔画的明暗。
fn half(src: &Pixmap) -> Result<Pixmap> {
    let mut dst =
        Pixmap::new(src.width().div_ceil(2), src.height().div_ceil(2)).context("字形缩放失败")?;
    dst.draw_pixmap(
        0,
        0,
        src.as_ref(),
        &resvg::tiny_skia::PixmapPaint {
            quality: resvg::tiny_skia::FilterQuality::Bilinear,
            ..Default::default()
        },
        Transform::from_scale(0.5, 0.5),
        None,
    );
    Ok(dst)
}

struct Glyph {
    sizes: [Pixmap; 3],
    advance: f32,
    x: f32,
    y: f32,
}

pub(super) struct Font {
    glyphs: Vec<Glyph>,
    ascent: f32,
}

impl Font {
    pub fn hud() -> Result<Self> {
        Self::new(HUD, false)
    }
    pub fn board() -> Result<Self> {
        Self::new(BOARD, true)
    }
    fn new(bytes: &'static [u8], board: bool) -> Result<Self> {
        let metrics = Metrics::new(bytes)?;
        let tabular = metrics.advance(metrics.face.glyph_index('5').context("缺少实况数字")?);
        let glyphs = CHARS
            .chars()
            .map(|c| metrics.glyph(c, tabular, board))
            .collect::<Result<_>>()?;
        Ok(Self {
            glyphs,
            ascent: metrics.ascent,
        })
    }
    #[cfg(test)]
    pub fn bytes(&self) -> usize {
        self.glyphs
            .iter()
            .flat_map(|g| &g.sizes)
            .map(|p| p.data().len())
            .sum()
    }

    pub fn draw(
        &self,
        value: &str,
        area: Area,
        align: f32,
        em: f32,
        mut draw: impl FnMut(&Pixmap, f32, f32, f32),
    ) {
        let run = || {
            value
                .chars()
                .filter_map(|c| CHARS.find(c).map(|i| &self.glyphs[i]))
        };
        let width = run().map(|g| g.advance).sum::<f32>();
        if width <= 0. || area.w <= 0. {
            return;
        }
        let size = em.min(area.w / width);
        let mut x = area.x + (area.w - width * size) * align;
        let top = area.y + (area.h - self.ascent * size) * 0.5;
        let level = if size < EM * 0.35 {
            2
        } else if size < EM * 0.70 {
            1
        } else {
            0
        };
        let k = size * (1u32 << level) as f32 / EM;
        for g in run() {
            draw(&g.sizes[level], x + g.x * size, top + g.y * size, k);
            x += g.advance * size;
        }
    }
}

/// 皮肤菜单按钮的右端用作玩家栏。先按素材的逻辑尺寸取右端，不能把整张横幅压扁。
pub(super) fn player_plate(sprite: &Sprite) -> Option<Pixmap> {
    let mut cache = field::Cache::default();
    let (_, bg) = cache.hud(sprite, 0xe6e6e6)?;
    let mut card = Pixmap::new(404, 180)?;
    let k = card.width() as f32 / 230.;
    let w = k * sprite.width;
    let h = k * sprite.height;
    if w < 101. || !(45. ..=720.).contains(&h) {
        return None;
    }
    let transform = Transform::from_row(
        w / bg.width() as f32,
        0.,
        0.,
        h / bg.height() as f32,
        404. - w,
        90. - 0.5 * h,
    );
    card.draw_pixmap(
        0,
        0,
        bg.as_ref(),
        &resvg::tiny_skia::PixmapPaint {
            opacity: 0.48,
            quality: resvg::tiny_skia::FilterQuality::Bilinear,
            ..Default::default()
        },
        transform,
        None,
    );
    Some(card)
}

/// 返回 false 表示 Ubuntu 不含该玩家名字的字形，调用方用系统字体补齐整行。
pub(super) fn player(dst: &mut Pixmap, name: &str) -> Result<bool> {
    let font = Metrics::new(BOARD)?;
    let letters: Option<Vec<_>> = name
        .chars()
        .filter(|c| !c.is_control())
        .take(64)
        .map(|c| font.face.glyph_index(c))
        .collect();
    let Some(mut letters) = letters.filter(|v| !v.is_empty()) else {
        return Ok(false);
    };
    let unit = dst.width() as f32 / 202. * 1080. / 768.;
    let size = 19. * unit;
    let advance = |id| font.advance(id) - 2.5 / 128.;
    let width = |ids: &[GlyphId]| ids.iter().copied().map(advance).sum::<f32>() * 19.;
    if width(&letters) > 135. {
        let dots = [font.face.glyph_index('.').context("玩家名字体缺少省略号")?; 3];
        while width(&letters) + width(&dots) > 135. {
            letters.pop();
        }
        letters.extend(dots);
    }
    let mut x = 3. * unit;
    let y = dst.height() as f32 * 0.5 - 19. * unit + font.ascent * size;
    let scale = size * font.unit;
    for id in letters {
        let mut glyph = Outline::default();
        font.face.outline_glyph(id, &mut glyph);
        if let Some(path) = glyph.0.finish() {
            for (offset, c, alpha) in [(0.5 * unit, 26, 163), (0., 255, 204)] {
                let mut ink = Paint::default();
                ink.set_color_rgba8(c, c, c, alpha);
                dst.fill_path(
                    &path,
                    &ink,
                    FillRule::Winding,
                    Transform::from_row(scale, 0., 0., scale, x + offset, y + offset),
                    None,
                );
            }
        }
        x += advance(id) * size;
    }
    Ok(true)
}

/// 皮肤没有某个 Mod 的图标时，仍用内置字体显示缩写，避免换系统后字号跳变。
pub(super) fn badge(label: &str) -> Result<Pixmap> {
    let mut result = svg(
        144,
        144,
        r##"<defs>
      <linearGradient id="shade" x1="0" y1="0" x2=".6" y2="1">
        <stop stop-color="#48484a"/><stop offset="1" stop-color="#242426"/>
      </linearGradient>
      <pattern id="line" width="9" height="9" patternUnits="userSpaceOnUse">
        <path d="M-2 2L2 -2M0 9L9 0M7 11L11 7" stroke="#fff" stroke-opacity=".05" stroke-width="2"/>
      </pattern></defs>
      <rect x="2" y="2" width="140" height="140" rx="17" fill="url(#shade)" stroke="#ddd" stroke-width="4"/>
      <rect x="7" y="7" width="130" height="130" rx="13" fill="url(#line)" stroke="#eee" stroke-opacity=".16" stroke-width="2"/>"##,
    )?;
    let f = Metrics::new(BOARD)?;
    let ids: Vec<_> = label
        .chars()
        .take(6)
        .filter_map(|c| f.face.glyph_index(c))
        .collect();
    let width: f32 = ids.iter().map(|&id| f.advance(id)).sum();
    let em = (121. / width.max(1.)).min(40.);
    let mut x = 72. - width * em * 0.5;
    let y = 72. + f.ascent * em * 0.5;
    for id in ids {
        let mut glyph = Outline::default();
        f.face.outline_glyph(id, &mut glyph);
        if let Some(path) = glyph.0.finish() {
            for (offset, c, alpha) in [(4., 0, 148), (0., 255, 250)] {
                let mut ink = Paint::default();
                ink.set_color_rgba8(c, c, c, alpha);
                result.fill_path(
                    &path,
                    &ink,
                    FillRule::Winding,
                    Transform::from_row(em * f.unit, 0., 0., em * f.unit, x, y + offset),
                    None,
                );
            }
        }
        x += em * f.advance(id);
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn digits_stay_in_their_cells_and_player_names_fall_back_as_a_whole() -> Result<()> {
        let font = Font::hud()?;
        let a = Area {
            x: 0.,
            y: 0.,
            w: 220.,
            h: 60.,
            scale: 1.,
            opacity: 1.,
            color: WHITE,
        };
        let positions = |s: &str| {
            let mut x = Vec::new();
            font.draw(s, a, 0., 56., |p, left, _, k| {
                x.push(left + p.width() as f32 * k * 0.5)
            });
            x
        };
        for (a, b) in positions("111.1pp").iter().zip(positions("555.5pp")) {
            assert!((a - b).abs() < 0.0001);
        }
        assert!((0.69..0.76).contains(&font.ascent));
        let mut out = Pixmap::new(404, 180).unwrap();
        assert!(!player(&mut out, "A玩家")?);
        assert!(out.data().iter().all(|&p| p == 0));
        assert!(player(
            &mut out,
            "Strong Artist with a very long player name"
        )?);
        assert!(out.data().iter().any(|&p| p != 0));
        assert!(font.bytes() + Font::board()?.bytes() < 1024 * 1024);
        Ok(())
    }
}
