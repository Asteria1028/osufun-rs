//! CPU 与显卡的基本绘图接口，物件状态和顺序由 preview::standard 统一计算。
use super::{DARK, Draw, Ink, Key, P, Target, WHITE, raster::slider_tile};
use crate::{
    preview::standard::{Body, Surface},
    skin::sprite::SpriteStyle,
};
use resvg::tiny_skia::{FilterQuality, PixmapPaint, Transform};

impl Surface for Draw<'_> {
    fn skin_sprite(
        &mut self,
        _skin: &crate::skin::Skin,
        image: &crate::skin::Sprite,
        p: P,
        scale: f32,
        style: SpriteStyle,
    ) {
        let mut ink = Ink::new(style.tint, style.opacity).rotate(style.radians);
        ink.mirror = style.flip_x;
        ink.additive = style.additive;
        self.image(image, p, scale, ink);
    }
    fn hit_label(&mut self, pos: P, code: &str, h: f32, a: f32, hex: u32, turn: f32) {
        let code = if code == "×" { b"x" } else { code.as_bytes() };
        self.label(
            code,
            P(pos.0 + 0.8, pos.1 + 1.),
            h,
            Ink::new(DARK, a * 0.86).rotate(turn),
        );
        self.label(code, pos, h, Ink::new(hex, a).rotate(turn));
    }
    fn exhausted(&self) -> bool {
        self.commands == 0 || self.left == 0
    }
    fn end_trail(&mut self) {
        self.left = self.view.area();
        self.skin_pixels = super::MAX_TEXTURE_PIXELS;
        self.commands = 24;
    }
    fn sprite(&mut self, name: &str, pos: P, age: f32, scale: f32, style: SpriteStyle) -> bool {
        let mut ink = Ink::new(style.tint, style.opacity).rotate(style.radians);
        ink.mirror = style.flip_x;
        ink.additive = style.additive;
        Draw::sprite(self, name, pos, age, scale, ink)
    }
    fn disc(&mut self, p: P, r: f32, line: f32, hex: u32, a: f32) {
        self.circle(p, r, line, hex, a);
    }
    fn digits(&mut self, value: u32, p: P, r: f32, alpha: f32) {
        self.number(value, p, r, alpha);
    }
    fn arrow(&mut self, p: P, r: f32, angle: f32, a: f32) {
        self.glyph(
            b'<',
            p,
            r * 1.2,
            Ink::new(WHITE, a).rotate(angle + std::f32::consts::PI),
        );
    }
    fn shade(&mut self, alpha: f32) {
        let p = self.view.point(P(-64., -48.));
        let w = self.view.scale * 640.;
        let h = self.view.scale * 480.;
        if !self.spend(self.view.area()) {
            return;
        }
        match &mut self.pixels {
            Target::Cpu(dst) => {
                use resvg::tiny_skia::{Paint, Rect};
                if let Some(rect) = Rect::from_xywh(p.0, p.1, w, h) {
                    let mut paint = Paint::default();
                    paint.set_color_rgba8(0, 0, 0, (alpha * 255.).round() as u8);
                    dst.fill_rect(rect, &paint, Transform::identity(), None);
                }
            }
            Target::Gpu(batch) => batch.solid(
                [p.0 + w * 0.5, p.1 + h * 0.5, w, h],
                SpriteStyle {
                    opacity: alpha,
                    tint: 0,
                    ..Default::default()
                },
            ),
        }
    }
    fn meter(&mut self, meter: &crate::skin::Sprite, pos: P, fill: f32, alpha: f32) {
        self.image(
            meter,
            pos,
            0.625,
            Ink {
                fill,
                ..Ink::new(WHITE, alpha)
            },
        );
    }
    fn slider_body(&mut self, body: Body<'_>) {
        let Body {
            index,
            border,
            track,
            alpha: opacity,
            ..
        } = body;
        let view = self.view;
        let mods = self.scene.mods;
        if self.slider_pixels > 0
            && let Target::Gpu(batch) = &mut self.pixels
            && let Some((texels, cost)) = batch.slider(view, mods, body, self.left)
        {
            self.slider_pixels = self
                .slider_pixels
                .saturating_sub(texels.min(super::MAX_TEXTURE_PIXELS));
            self.left -= cost;
            return;
        }
        if opacity <= 0. || self.left == 0 || self.slider_pixels == 0 {
            return;
        }
        // 动态区间只用于这一帧，不能让上百个收尾切片挤掉皮肤图和静态轨迹。
        let temporary;
        let (key, tile) = if body.moving() {
            temporary = slider_tile(view, mods, body);
            (Key::Moving(index, body.extent), temporary.as_ref())
        } else {
            let key = Key::Slider(index, border, track);
            (key, self.cache.get(key, || slider_tile(view, mods, body)))
        };
        if let Some(tile) = tile {
            self.slider_pixels = self
                .slider_pixels
                .saturating_sub(tile.bitmap.data().len() / 4);
            let cost = (tile.bitmap.data().len() as f32 * 0.25 * tile.scale.powi(2)) as usize;
            if cost <= self.left {
                self.left -= cost;
                if let Target::Cpu(dst) = &mut self.pixels {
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
                    dst.draw_pixmap(0, 0, tile.bitmap.as_ref(), &paint, tr, None);
                } else {
                    let w = tile.bitmap.width() as f32 * tile.scale;
                    let h = tile.bitmap.height() as f32 * tile.scale;
                    self.pixels.tile(
                        key,
                        tile,
                        P(tile.offset.0 + w * 0.5, tile.offset.1 + h * 0.5),
                        w,
                        h,
                        Ink::new(WHITE, opacity),
                    );
                }
            }
        }
    }
}
