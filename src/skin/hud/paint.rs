//! HUD 与物件共享同一时刻的判定快照。数值和动画都能直接定位，倒放无需重放整段输入。

use super::{
    Component, Kind, V,
    geometry::{Placement, Viewport, key_digit_scale},
};
use crate::{
    preview::recording::judgement::{Grade, Judgements},
    replay::{Replay, Sample},
    skin::{Skin, Sprite, Typeface, sprite::SpriteStyle},
};
use gpui_kit::*;
use std::f32::consts::{FRAC_PI_2, TAU};

const WHITE: u32 = 0xffffff;
const BLUE: u32 = 0x6bd7ff;
const GREEN: u32 = 0x6ce9ba;
const GOLD: u32 = 0xffbf59;
const RED: u32 = 0xff6884;
fn color(hex: u32, opacity: f32) -> Hsla {
    Hsla::from(rgb(hex)).opacity(opacity)
}

pub(crate) struct HudFrame<'a> {
    pub sample: Sample,
    pub replay: &'a Replay,
    pub judgements: &'a Judgements,
    pub score: Option<u64>,
}

struct Panel<'a> {
    sample: Sample,
    score: Option<u64>,
    viewport: Viewport,
    skin: &'a Skin,
    window: &'a mut Window,
    cx: &'a mut App,
    replay: &'a Replay,
    judgements: &'a Judgements,
}

impl Skin {
    pub(crate) fn framed_field(&self, bounds: Bounds<Pixels>) -> Option<Bounds<Pixels>> {
        let width = self.frame_width?;
        Some(Viewport::new(bounds)?.framed(width).mask)
    }

    pub fn paint_hud(
        &self,
        window: &mut Window,
        cx: &mut App,
        bounds: Bounds<Pixels>,
        frame: HudFrame<'_>,
    ) {
        let Some(mut viewport) = Viewport::new(bounds) else {
            return;
        };
        if let Some(width) = self.frame_width {
            viewport = viewport.framed(width);
        }
        window.with_content_mask(
            Some(ContentMask {
                bounds: viewport.mask,
            }),
            |window| {
                let mut panel = Panel {
                    viewport,
                    skin: self,
                    window,
                    cx,
                    sample: frame.sample,
                    replay: frame.replay,
                    judgements: frame.judgements,
                    score: frame.score,
                };
                panel.draw();
            },
        );
    }
}

impl Panel<'_> {
    fn draw(&mut self) {
        let stats = self.judgements.at(self.sample.ms);
        // 整屏血条底图可能也画着分数框。先画底图和血量，避免遮暗后画的计数器。
        for c in self.skin.hud.iter().filter(|c| c.kind == Kind::Health) {
            self.health(c);
        }
        for c in &self.skin.hud {
            match c.kind {
                Kind::Combo => self.number(c, Typeface::Combo, format!("{}x", stats.combo)),
                Kind::Accuracy => {
                    self.number(c, Typeface::Score, format!("{:.2}%", stats.accuracy * 100.))
                }
                // 只展示按判定独立算出的数值。无法重算的旧版录像仅在结尾显示记录分数。
                Kind::Score => {
                    let points = self.score.or_else(|| {
                        (self.sample.ms >= self.replay.last_ms).then_some(self.replay.score)
                    });
                    if let Some(n) = points {
                        self.number(c, Typeface::Score, format!("{n:08}"))
                    }
                }
                Kind::Health => continue,
                Kind::Progress => self.progress(c),
                Kind::Keys => self.keys(c),
                Kind::Errors => self.errors(c),
                Kind::Judgements => {
                    let p = self.viewport.place(c, V(142., 136.));
                    for (index, (label, count, tint)) in [
                        ("300", stats.great, BLUE),
                        ("100", stats.ok, GREEN),
                        ("50", stats.meh, GOLD),
                        ("×", stats.miss, RED),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        let y = 17. + index as f32 * 34.;
                        self.text(&p, V(34., y), label.to_owned(), 24., tint);
                        self.text(&p, V(105., y), count.to_string(), 24., WHITE);
                    }
                }
                Kind::Kps => self.label(c, format!("{} KPS", self.sample.kps)),
                Kind::Ur => {
                    if let Some(value) = self.judgements.ur(self.sample.ms) {
                        self.label(c, format!("{value:.1} UR"));
                    }
                }
            }
        }
    }

    fn label(&mut self, c: &Component, text: String) {
        let p = self.viewport.place(c, V(140., 34.));
        self.text(&p, V(70., 17.), text, 28., WHITE);
    }

    fn number(&mut self, c: &Component, face: Typeface, text: String) {
        let font = self.skin.font(face);
        let Some((w, h)) = font.measure(&text) else {
            let h = if matches!(face, Typeface::Combo) {
                48.
            } else {
                56.
            };
            let w = h * 0.55 * text.len() as f32;
            let p = self.viewport.place(c, V(w, h));
            self.text(&p, V(w * 0.5, h * 0.5), text, h * 0.9, WHITE);
            return;
        };
        // LegacyScoreCounter 与 LegacyAccuracyCounter 的外边距在组件构造时设置，
        // 不包含在布局 JSON 的 Position 中。
        let V(mx, my) = match (c.legacy, c.kind) {
            (true, Kind::Score) => V(10., 0.),
            (true, Kind::Accuracy) => V(17., 9.),
            _ => V(0., 0.),
        };
        let p = self.viewport.place(c, V(w + 2. * mx, h + 2. * my));
        let mut x = mx;
        for ch in text.chars() {
            let glyph = font.glyph(ch).unwrap();
            self.image(
                &p,
                glyph,
                V(x + glyph.width * 0.5, my + h * 0.5),
                V(glyph.width, glyph.height),
                SpriteStyle::default(),
            );
            x += glyph.width - font.overlap;
        }
    }

    fn image(&mut self, p: &Placement, frame: &Sprite, center: V, dim: V, mut style: SpriteStyle) {
        let point_at = p.point(center.0, center.1);
        let extent = size(px(dim.0 * p.scale.0), px(dim.1 * p.scale.1));
        let bounds = Bounds::new(
            point_at - point(extent.width * 0.5, extent.height * 0.5),
            extent,
        );
        style.radians += p.angle;
        self.skin
            .transforms
            .paint(self.window, &frame.image, bounds, style);
    }

    fn text(&mut self, p: &Placement, center: V, text: String, height: f32, tint: u32) {
        let size = px((height * p.scale.1).clamp(8., 96.));
        let run = TextRun {
            len: text.len(),
            font: crate::platform::ui_font(self.cx).bold(),
            color: color(tint, 1.),
            underline: None,
            strikethrough: None,
            background_color: None,
        };
        let line = self
            .window
            .text_system()
            .shape_line(text.into(), size, &[run], None);
        let origin = p.point(center.0, center.1) - point(line.width() * 0.5, size * 0.5);
        let _ = line.paint(origin, size, TextAlign::Left, None, self.window, self.cx);
    }

    fn rect(&mut self, p: &Placement, center: V, dim: V, fill: Hsla) {
        if dim.0 <= 0. || dim.1 <= 0. {
            return;
        }
        if (p.angle / FRAC_PI_2 - (p.angle / FRAC_PI_2).round()).abs() < 0.0001 {
            let bounds = p.bounds(center, dim);
            self.window.paint_quad(quad(
                bounds,
                px(0.),
                fill,
                px(0.),
                transparent_black(),
                BorderStyle::default(),
            ));
            return;
        }
        let V(x, y) = center;
        let (w, h) = (dim.0 * 0.5, dim.1 * 0.5);
        let mut path = PathBuilder::fill();
        path.move_to(p.point(x - w, y - h));
        path.line_to(p.point(x + w, y - h));
        path.line_to(p.point(x + w, y + h));
        path.line_to(p.point(x - w, y + h));
        path.close();
        if let Ok(path) = path.build() {
            self.window.paint_path(path, fill);
        }
    }

    fn progress(&mut self, c: &Component) {
        let t = (self.sample.ms / self.replay.last_ms.max(1.)).clamp(0., 1.);
        if !c.circular {
            let p = self.viewport.place(c, V(410., 10.));
            self.rect(&p, V(205., 5.), V(410., 10.), color(WHITE, 0.28));
            self.rect(&p, V(205. * t, 5.), V(410. * t, 10.), color(GREEN, 0.96));
            return;
        }
        let p = self.viewport.place(c, V(33., 33.));
        for (radius, portion, fill) in [
            (16.5, 1., color(WHITE, 0.8)),
            (14.5, 1., color(0x121826, 0.9)),
            (13., t, color(WHITE, 0.96)),
        ] {
            if portion <= 0. {
                continue;
            }
            let mut path = PathBuilder::fill();
            path.move_to(p.point(16.5, 16.5));
            let steps = (portion * 36.).ceil();
            for i in 0..=steps as u32 {
                let (s, cos) = (i as f32 * portion * TAU / steps).sin_cos();
                path.line_to(p.point(16.5 + radius * s, 16.5 - radius * cos));
            }
            path.close();
            if let Ok(path) = path.build() {
                self.window.paint_path(path, fill)
            }
        }
    }

    fn keys(&mut self, c: &Component) {
        // LegacyKeyCounterDisplay 以 46×46 的容器排版，贴图自带的透明留白不能再压进容器。
        // 标准玩法按 B1 / B2 / B3（烟雾）排列，不按底图上的装饰框数量切分。
        let sample = self.sample;
        let (left, right) = sample.key_counts;
        let smoke = self.replay.smoke_at(&sample);
        let legacy = c.legacy && self.replay.is_lazer;
        let n = if legacy { 3 } else { 2 };
        let height = 7.35 + 46. + (n - 1) as f32 * 47.2;
        let p = self.viewport.place(c, V(46., height));
        if let Some(bg) = self.skin.frame("inputoverlay-background", self.sample.ms) {
            let length = bg.width * 1.05;
            self.image(
                &p,
                bg,
                V(47. - bg.height * 0.5, length * 0.5),
                V(length, bg.height),
                SpriteStyle {
                    radians: FRAC_PI_2,
                    ..Default::default()
                },
            );
        }
        let keys = [(sample.left, left), (sample.right, right), smoke];
        for (i, &(down, count)) in keys[..n].iter().enumerate() {
            let tint = if !down {
                WHITE
            } else if i < 2 {
                0xffde00
            } else {
                0xf8009e
            };
            let center = V(23., 7.35 + 23. + i as f32 * 47.2);
            let scale = if down { 0.8 } else { 1. };
            let text_color =
                if let Some(image) = self.skin.frame("inputoverlay-key", self.sample.ms) {
                    self.image(
                        &p,
                        image,
                        center,
                        V(image.width * scale, image.height * scale),
                        SpriteStyle {
                            tint,
                            ..Default::default()
                        },
                    );
                    self.skin.settings.input_text.unwrap_or(0x000000)
                } else {
                    self.rect(
                        &p,
                        center,
                        V(44. * scale, 44. * scale),
                        color(if down { tint } else { 0x191b2b }, 0.88),
                    );
                    if down { 0x1b1b25 } else { WHITE }
                };
            let label = if count > 0 {
                count.to_string()
            } else if legacy {
                ["B1", "B2", "B3"][i].to_owned()
            } else {
                ["L", "R"][i].to_owned()
            };
            let font = self.skin.font(Typeface::Key);
            if count > 0
                && let Some((width, height)) = font.measure(&label)
            {
                let k = scale * key_digit_scale(width, height, p.scale.1);
                let mut x = center.0 - width * k * 0.5;
                for ch in label.chars() {
                    let digit = font.glyph(ch).unwrap();
                    let dim = V(digit.width * k, digit.height * k);
                    self.image(
                        &p,
                        digit,
                        V(x + dim.0 * 0.5, center.1),
                        dim,
                        SpriteStyle {
                            tint: text_color,
                            ..Default::default()
                        },
                    );
                    x += (digit.width - font.overlap) * k;
                }
            } else {
                let height = (58. / label.len() as f32).min(16.) * scale;
                self.text(&p, center, label, height, text_color);
            }
        }
    }

    fn health(&mut self, c: &Component) {
        let marker = self.skin.frame("scorebar-marker", self.sample.ms);
        let bar = self.skin.frame("scorebar-colour", self.sample.ms);
        let bg = self.skin.frame("scorebar-bg", self.sample.ms);
        let offset = if marker.is_some() {
            V(4.8, 16.)
        } else {
            V(12., 12.48)
        };
        let natural = match (bg, bar) {
            (Some(bg), _) => V(bg.width, bg.height),
            (_, Some(bar)) => V(bar.width + 2. * offset.0, bar.height + 2. * offset.1),
            _ => V(400., 18.),
        };
        let p = self.viewport.place(c, natural);
        if let Some(bg) = bg {
            self.image(
                &p,
                bg,
                V(bg.width * 0.5, bg.height * 0.5),
                V(bg.width, bg.height),
                SpriteStyle::default(),
            );
        }
        let samples = self.replay.health();
        let count = samples.partition_point(|(at, _)| *at <= self.sample.ms);
        let Some(&(ms, hp)) = samples[..count].last() else {
            return;
        };
        // .osr 血量采样很稀疏。只用已经发生的样本做短暂过渡，避免提前显示失误。
        let t = ((self.sample.ms - ms) / 150.).clamp(0., 1.);
        let hp = if count > 1 {
            let prev = samples[count - 2].1;
            prev + (hp - prev) * t
        } else {
            hp
        };
        let Some(bar) = bar else {
            if bg.is_some() {
                return;
            }
            let p = self.viewport.place(c, V(400., 18.));
            self.rect(&p, V(200., 9.), V(400., 18.), color(0x151728, 0.9));
            self.rect(
                &p,
                V(200. * hp, 9.),
                V(400. * hp, 18.),
                color(if hp < 0.2 { RED } else { GREEN }, 0.94),
            );
            return;
        };
        let dim = V(bar.width, bar.height);
        let center = V(offset.0 + dim.0 * 0.5, offset.1 + dim.1 * 0.5);
        let width = dim.0 * hp;
        let mask = p.bounds(V(offset.0 + width * 0.5, center.1), V(width, dim.1));
        let point_at = p.point(center.0, center.1);
        let extent = size(px(dim.0 * p.scale.0), px(dim.1 * p.scale.1));
        let bounds = Bounds::new(
            point_at - point(extent.width * 0.5, extent.height * 0.5),
            extent,
        );
        let style = SpriteStyle {
            radians: p.angle,
            ..Default::default()
        };
        self.window
            .with_content_mask(Some(ContentMask { bounds: mask }), |window| {
                self.skin
                    .transforms
                    .paint(window, &bar.image, bounds, style);
            });
        let old = if hp < 0.2 {
            "scorebar-kidanger2"
        } else if hp < 0.5 {
            "scorebar-kidanger"
        } else {
            "scorebar-ki"
        };
        if let Some(icon) = marker.or_else(|| self.skin.frame(old, self.sample.ms)) {
            let y = if marker.is_some() { center.1 } else { offset.1 };
            self.image(
                &p,
                icon,
                V(offset.0 + width, y),
                V(icon.width, icon.height),
                SpriteStyle::default(),
            );
        }
    }

    fn errors(&mut self, c: &Component) {
        let [great, ok, meh] = self.judgements.windows;
        if meh <= 0. {
            return;
        }
        // 新版误差条的局部坐标沿 Y 轴，常见 -90° 布局会把它转为水平方向。
        // 传统版本来就沿 X 轴，坐标不能再互换一次。
        let axis = |along, across| {
            if c.vertical {
                V(across, along)
            } else {
                V(along, across)
            }
        };
        let length = if c.vertical { 200. } else { meh * 3.2 };
        let mid = length * 0.5;
        let p = self.viewport.place(c, axis(length, 24.));
        self.rect(&p, axis(mid, 12.), axis(length, 9.), color(0x17172a, 0.7));
        if c.colors {
            for (window, hex) in [(meh, GOLD), (ok, GREEN), (great, BLUE)] {
                self.rect(
                    &p,
                    axis(mid, 12.),
                    axis(length * window / meh, 6.),
                    color(hex, 0.85),
                );
            }
        }
        let events = &self.judgements.events;
        let end = events.partition_point(|event| event.ms <= self.sample.ms);
        let mut sum = 0.;
        let mut count = 0;
        let now = self.replay.real_ms(self.sample.ms);
        for event in events[..end].iter().rev().take(160) {
            let age = now - self.replay.real_ms(event.ms);
            if age > 2800. {
                break;
            }
            let Some(delta) = event.offset_ms else {
                continue;
            };
            let pos = mid + mid * (delta / meh).clamp(-1., 1.);
            let tint = match event.result {
                Grade::Great => BLUE,
                Grade::Ok => GREEN,
                Grade::Meh => GOLD,
                _ => continue,
            };
            self.rect(
                &p,
                axis(pos, 12.),
                axis(c.thickness, 16.),
                color(tint, (1. - age / 2800.).clamp(0., 1.)),
            );
            if c.average && count < 12 {
                sum += pos;
                count += 1;
            }
        }
        self.rect(&p, axis(mid, 12.), axis(2., 24.), color(WHITE, 1.));
        if count > 0 {
            self.rect(
                &p,
                axis(sum / count as f32, 3.),
                axis(9., 4.),
                color(WHITE, 0.94),
            );
        }
    }
}
