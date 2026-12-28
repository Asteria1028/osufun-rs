//! 根据当前谱面时间查询可见物件。轨迹、滑条球与跟随圈分别处理 Hidden 下的可见性。
use super::{COLORS, DARK, Draw, Ink, Key, P, WHITE, raster::slider_tile};
use crate::{
    preview::{Note, recording::judgement::Part},
    skin::CirclePart,
};
use resvg::tiny_skia::{FilterQuality, PixmapPaint, Transform};

impl Draw<'_> {
    pub(super) fn objects(&mut self) {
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
            let piece = if slider {
                CirclePart::Head
            } else {
                CirclePart::Hit
            };
            let (base, cover) = piece.layers(self.skin);
            if !self.sprite(base, pos, age, scale, ink) {
                self.circle(pos, radius + 3., 0., DARK, 0.4 * a);
                self.circle(pos, radius, 0., hex, 0.88 * a);
                self.circle(pos, radius, 3., WHITE, a);
                self.circle(pos, radius * 0.8, 1., WHITE, a * 0.28);
            }
            let overlay = |draw: &mut Self| {
                let ink = Ink::new(WHITE, a);
                draw.sprite(cover, pos, age, scale, ink);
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
        let (base, cover) = CirclePart::Tail.layers(self.skin);
        if !self.sprite(base, end, age, scale, Ink::new(hex, opacity)) {
            self.circle(end, r * 0.72, 1.7, hex, opacity * 0.85);
        }
        self.sprite(cover, end, age, scale, Ink::new(WHITE, opacity));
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
}
