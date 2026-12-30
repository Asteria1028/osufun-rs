//! 标准模式的帧内绘制顺序。先画物件，再叠加判定和皮肤布局，最后绘制光标。
mod cursor;
mod objects;
use super::*;
use crate::preview::standard::{Body, Frame, Look, Pointer, Surface};

impl Painter<'_> {
    pub(super) fn standard(&mut self, chart: &Chart, dance: bool) {
        if let Some(skin) = self.skin {
            skin.begin_objects();
        }
        let scene = Frame {
            chart,
            skin: self.skin,
            judgements: self.recording.map(|r| r.judgement.as_ref()),
            replay: self.recording.map(|r| r.replay.as_ref()),
            ms: self.ms,
            mods: self.mods,
            look: Look::default(),
        };
        scene.draw(self, MAX_VISIBLE);
        if let Some(rec) = self.recording {
            scene.effects(self);
            if let Some(skin) = self.skin.filter(|_| rec.hud) {
                skin.begin_hud();
                skin.paint_hud(
                    self.win,
                    self.cx,
                    self.bounds,
                    crate::skin::HudFrame {
                        sample: rec.sample,
                        replay: &rec.replay,
                        judgements: &rec.judgement,
                        score: rec.score,
                    },
                );
            }
            self.replay_cursors(rec);
        } else {
            self.preview_cursor(chart, dance);
        }
    }
}

impl Surface for Painter<'_> {
    fn skin_sprite(
        &mut self,
        skin: &Skin,
        image: &crate::skin::Sprite,
        p: P,
        scale: f32,
        style: SpriteStyle,
    ) {
        skin.paint(
            self.win,
            image,
            self.field.point(p),
            scale * self.field.scale,
            style,
        );
    }
    fn hit_label(&mut self, p: P, code: &str, height: f32, a: f32, hex: u32, _turn: f32) {
        self.label_color(p, code.into(), height, a, hex);
    }
    fn sprite(&mut self, name: &str, pos: P, age: f32, scale: f32, style: SpriteStyle) -> bool {
        Painter::sprite(self, name, pos, age, scale, style)
    }
    fn disc(&mut self, p: P, r: f32, line: f32, hex: u32, a: f32) {
        if line > 0. {
            self.ring(p, r, line, hex, a);
        } else {
            self.dot(p, r, hex, a);
        }
    }
    fn digits(&mut self, value: u32, p: P, r: f32, alpha: f32) {
        let text = value.to_string();
        if !self.digits(Typeface::Circle, &text, p, r / 80., alpha) {
            self.label(p, text, r * 0.92, alpha);
        }
    }
    fn arrow(&mut self, p: P, r: f32, _angle: f32, a: f32) {
        self.label(p, "↩".into(), r, a);
    }
    fn slider_body(&mut self, body: Body<'_>) {
        self.path_body(body);
    }
    fn shade(&mut self, alpha: f32) {
        self.rect(P(-64., -48.), 640., 480., 0., color(0, alpha));
    }
    fn meter(&mut self, meter: &crate::skin::Sprite, pos: P, fill: f32, alpha: f32) {
        let Some(skin) = self.skin else { return };
        let h = meter.height * 0.625;
        let w = meter.width * 0.625;
        let center = self.field.point(pos);
        let bounds = Bounds::new(
            self.field
                .point(P(pos.0 - w * 0.5, pos.1 + h * (0.5 - fill))),
            size(px(w * self.field.scale), px(h * fill * self.field.scale)),
        );
        self.win
            .with_content_mask(Some(ContentMask { bounds }), |win| {
                skin.paint(
                    win,
                    meter,
                    center,
                    0.625 * self.field.scale,
                    tint(WHITE, alpha),
                );
            });
    }
    fn end_trail(&mut self) {
        if let Some(skin) = self.skin {
            skin.begin_cursor();
        }
    }
}
