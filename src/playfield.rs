//! 预览画布。每帧传入共享的谱面数据、当前毫秒数和 Mods。
//! 画笔只负责当前帧，播放、暂停和跳转都由 [`crate::preview::Player`] 管理。

use crate::preview::{Chart, Mods, Note, Point2 as P};
use gpui_kit::*;
use std::sync::Arc;

const COLORS: [u32; 5] = [0xff679f, 0x69d8ff, 0xb395ff, 0xffb560, 0x5fe2c0];
const WHITE: u32 = 0xffffff;

pub fn field(chart: Arc<Chart>, ms: f32, mods: Mods) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, cx| {
            // 布局完成后才知道画布的实际大小。取较小的缩放比例保持纵横比，
            // 以画布中心为原点定位物件，调整窗口尺寸时无需重新解析谱面。
            let scale =
                (f32::from(bounds.size.width) / 640.).min(f32::from(bounds.size.height) / 480.);
            if scale <= 0. {
                return;
            }
            let mut painter = Painter {
                win: window,
                cx,
                center: bounds.center(),
                scale,
                ms,
                mods,
            };
            match chart.mode {
                1 => painter.taiko(&chart),
                2 => painter.catch(&chart),
                3 => painter.mania(&chart),
                _ => painter.standard(&chart),
            }
        },
    )
    .size_full()
}

struct Painter<'a> {
    win: &'a mut Window,
    cx: &'a mut App,
    center: Point<Pixels>,
    scale: f32,
    ms: f32,
    mods: Mods,
}

fn color(hex: u32, alpha: f32) -> Hsla {
    Hsla::from(rgb(hex)).opacity(alpha.clamp(0., 1.))
}

impl Painter<'_> {
    fn point(&self, p: P) -> Point<Pixels> {
        self.center + point(px((p.0 - 256.) * self.scale), px((p.1 - 192.) * self.scale))
    }
    fn rect(&mut self, p: P, w: f32, h: f32, r: f32, fill: Hsla) {
        if w <= 0. || h <= 0. {
            return;
        }
        let bounds = Bounds::new(self.point(p), size(px(w * self.scale), px(h * self.scale)));
        self.win.paint_quad(quad(
            bounds,
            px(r * self.scale),
            fill,
            px(0.),
            transparent_black(),
            BorderStyle::default(),
        ));
    }
    fn circle(&mut self, p: P, r: f32, fill: Hsla, line: f32, stroke: Hsla) {
        let rad = px(r * self.scale);
        let bounds = Bounds::new(self.point(P(p.0 - r, p.1 - r)), size(rad * 2., rad * 2.));
        self.win.paint_quad(quad(
            bounds,
            rad,
            fill,
            px(line * self.scale),
            stroke,
            BorderStyle::default(),
        ));
    }
    fn dot(&mut self, p: P, r: f32, hex: u32, a: f32) {
        self.circle(p, r, color(hex, a), 0., transparent_black());
    }
    fn ring(&mut self, p: P, r: f32, line: f32, hex: u32, a: f32) {
        self.circle(p, r, transparent_black(), line, color(hex, a));
    }
    fn label(&mut self, p: P, text: String, sz: f32, alpha: f32) {
        let run = TextRun {
            len: text.len(),
            font: font("Segoe UI").bold(),
            color: color(WHITE, alpha),
            underline: None,
            strikethrough: None,
            background_color: None,
        };
        let height = px(sz * self.scale);
        let line = self
            .win
            .text_system()
            .shape_line(text.into(), height, &[run], None);
        let origin = self.point(p) - point(line.width() / 2., height / 2.);
        let _ = line.paint(origin, height, TextAlign::Left, None, self.win, self.cx);
    }
    fn slider(&mut self, n: &Note, r: f32, hex: u32, a: f32) {
        for (rad, fill) in [
            (r, color(0xdce6ff, 0.81 * a)),
            (r - 2.8, color(0x262339, a)),
        ] {
            let mut path = PathBuilder::stroke(px(rad * 2. * self.scale));
            if let PathStyle::Stroke(opts) = &mut path.style {
                opts.line_join = LineJoin::Round;
                opts.line_cap = LineCap::Round;
            }
            path.move_to(self.point(n.pos.flip(self.mods)));
            for p in n.path.iter().skip(1) {
                path.line_to(self.point(p.flip(self.mods)))
            }
            if let Ok(path) = path.build() {
                self.win.paint_path(path, fill)
            }
        }
        let end = n.path.last().unwrap().flip(self.mods);
        self.ring(end, r * 0.72, 1.6, hex, a * 0.8);
        if n.spans > 1 {
            let span =
                ((self.ms - n.start).max(0.) / (n.end - n.start).max(1.) * n.spans as f32) as i32;
            if span < n.spans - 1 {
                self.label(
                    if span % 2 == 0 {
                        end
                    } else {
                        n.pos.flip(self.mods)
                    },
                    "↩".into(),
                    r,
                    a,
                )
            }
        }
        if self.ms >= n.start && self.ms <= n.end {
            let ball = n.at(self.ms).flip(self.mods);
            self.ring(ball, r * 1.65, 2., WHITE, a * 0.72);
            self.circle(ball, r * 0.81, color(hex, a), 2.4, color(WHITE, a));
        }
    }

    fn standard(&mut self, chart: &Chart) {
        let approach = self.mods.approach(chart.ar);
        let r = self.mods.radius(chart.cs);
        for n in chart.visible(self.ms, approach).iter().rev() {
            let left = n.start - self.ms;
            let fade = ((1. - left / approach) * 3.).clamp(0., 1.);
            let alpha = fade * (1. - (self.ms - n.end) / 180.).clamp(0., 1.);
            if alpha <= 0. {
                continue;
            }
            let hex = COLORS[n.combo % COLORS.len()];
            let pos = n.pos.flip(self.mods);
            if n.spinner {
                let dt = (n.end - self.ms) / (n.end - n.start).max(1.);
                self.ring(pos, 148., 4., hex, alpha);
                self.ring(pos, 42. + dt.clamp(0., 1.) * 100., 2., WHITE, alpha * 0.8);
                self.label(pos, "SPIN".to_string(), 22., alpha);
                continue;
            }
            if !n.path.is_empty() {
                let track_alpha = if self.mods.hidden {
                    alpha * ((n.end - self.ms) / (n.end - n.start).max(1.)).clamp(0., 1.)
                } else {
                    alpha
                };
                self.slider(n, r, hex, track_alpha);
            }
            let a = if self.mods.hidden {
                alpha * ((left / approach - 0.3) * 3.3).clamp(0., 1.)
            } else {
                fade * (1. + left / 135.).clamp(0., 1.)
            };
            if a <= 0. {
                continue;
            }
            if left > 0. && !self.mods.hidden {
                self.ring(pos, r * (1. + 3. * left / approach), 2., hex, a);
            }
            let radius = r * (1. + (-left / 300.).max(0.));
            self.dot(pos, radius + 3., 0x080b17, 0.4 * a);
            self.circle(pos, radius, color(hex, 0.88 * a), 3., color(WHITE, a));
            self.ring(pos, radius * 0.80, 1., WHITE, a * 0.28);
            self.label(pos, n.number.to_string(), r * 0.91, a);
        }
        for i in (1..=12).rev() {
            let p = chart.cursor(self.ms - 3.5 * i as f32).flip(self.mods);
            self.dot(p, 8. - i as f32 * 0.48, 0xffde76, (13 - i) as f32 / 36.);
        }
        let cursor = chart.cursor(self.ms).flip(self.mods);
        self.dot(cursor, 14., 0xffcb57, 0.24);
        self.circle(cursor, 8.5, color(0xffdb65, 1.), 2., color(WHITE, 1.));
        self.dot(cursor, 3.2, WHITE, 1.);
    }

    fn fade(&self, distance: f32) -> f32 {
        if self.mods.hidden {
            ((distance - 0.17) * 4.).clamp(0., 1.)
        } else {
            1.
        }
    }

    fn mania(&mut self, chart: &Chart) {
        let keys = chart.cs.round().clamp(1., 18.) as usize;
        let width = (440. / keys as f32).min(66.);
        let left = 256. - width * keys as f32 / 2.;
        let view = self.mods.approach(7.);
        for i in 0..keys {
            self.rect(
                P(left + width * i as f32, -48.),
                width - 1.,
                480.,
                0.,
                color(0x080916, 0.78),
            );
        }
        self.rect(
            P(left, 357.),
            width * keys as f32,
            3.,
            0.,
            color(WHITE, 0.88),
        );
        for n in chart.visible(self.ms, view) {
            let col = ((n.pos.0 / 512. * keys as f32) as usize).min(keys - 1);
            let col = if self.mods.mirror {
                keys - 1 - col
            } else {
                col
            };
            let x = left + width * col as f32 + 2.;
            let d = (n.start - self.ms) / view;
            let a = self.fade(d);
            let hex = if keys % 2 == 1 && col == keys / 2 {
                COLORS[4]
            } else {
                COLORS[col.min(keys - col - 1) % 2]
            };
            let top = (357. - (n.end - self.ms) / view * 405.).max(-48.);
            let bottom = (357. - d * 405.).min(357.);
            if n.end >= self.ms {
                self.rect(
                    P(x, top),
                    width - 4.,
                    bottom - top,
                    3.,
                    color(hex, a * 0.58),
                );
                self.rect(P(x, bottom - 12.), width - 4., 12., 3., color(hex, a));
            }
            if d < 0. && self.ms - n.end < 120. {
                self.rect(
                    P(x, 361.),
                    width - 4.,
                    38.,
                    4.,
                    color(hex, 0.85 * (1. - (self.ms - n.end).max(0.) / 120.)),
                );
            }
        }
    }

    fn taiko(&mut self, chart: &Chart) {
        let view = self.mods.approach(5.);
        let mirror = self.mods.mirror;
        let x = move |v: f32| if mirror { 512. - v } else { v };
        self.rect(P(-64., 123.), 640., 115., 8., color(0x090913, 0.82));
        self.ring(P(x(20.), 180.), 38., 3., WHITE, 0.62);
        self.ring(P(x(20.), 180.), 29., 1., WHITE, 0.52);
        for n in chart.visible(self.ms, view).iter().rev() {
            let progress = (n.start - self.ms) / view;
            let p = x(20. + progress.max(0.) * 556.);
            let a = self.fade(progress) * (1. - (self.ms - n.end) / 135.).clamp(0., 1.);
            let r = if n.big { 33. } else { 22. };
            if n.end > n.start {
                let end = x(20. + ((n.end - self.ms) / view).clamp(0., 1.) * 556.);
                self.rect(
                    P(p.min(end), 166.),
                    (end - p).abs(),
                    28.,
                    12.,
                    color(0xffbc55, a),
                );
            }
            self.circle(
                P(p, 180.),
                r,
                color(if n.rim { 0x63cdff } else { 0xff6967 }, a),
                3.,
                color(WHITE, a),
            );
            self.ring(P(p, 180.), r * 0.6, 1.5, WHITE, a * 0.65);
        }
    }

    fn catch(&mut self, chart: &Chart) {
        let view = self.mods.approach(chart.ar);
        let radius = self.mods.radius(chart.cs) * 0.58;
        for n in chart.visible(self.ms, view) {
            let count = if n.spinner {
                0
            } else {
                ((n.end - n.start) / 95.).clamp(0., 100.) as usize
            };
            for i in 0..=count {
                let time = n.start + (n.end - n.start) * i as f32 / count.max(1) as f32;
                let d = (time - self.ms) / view;
                if !(0.0..=1.).contains(&d) {
                    continue;
                }
                let x = n.at(time).flip(self.mods).0;
                let r = if i == 0 || i == count {
                    radius
                } else {
                    radius * 0.46
                };
                let y = 360. - d * 408.;
                self.circle(
                    P(x, y),
                    r,
                    color(COLORS[n.combo % COLORS.len()], self.fade(d)),
                    1.8,
                    color(WHITE, self.fade(d)),
                );
                self.dot(
                    P(x - r * 0.29, y - r * 0.36),
                    r * 0.23,
                    WHITE,
                    self.fade(d) * 0.8,
                );
            }
        }
        let x = chart.cursor(self.ms).flip(self.mods).0;
        self.rect(
            P(x - radius * 2.6, 368.),
            radius * 5.2,
            11.,
            5.,
            color(WHITE, 1.),
        );
        self.rect(
            P(x - radius * 1.8, 380.),
            radius * 3.6,
            6.,
            3.,
            color(COLORS[0], 1.),
        );
    }
}
