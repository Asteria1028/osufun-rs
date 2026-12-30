//! 转盘按原输入重算角度和速度，窗口、编辑器及两种导出后端采用相同的皮肤图层。
use super::*;
use crate::{
    preview::recording::judgement::{Event, Grade},
    replay::Replay,
    skin::Typeface,
};

/// 回放仅有位置和按键。用最近约 200 ms 的输入估算转速，拖动后仍能复现。
fn spinner_rpm(replay: &Replay, start: f32, ms: f32) -> u32 {
    let frames = replay.frames();
    let end = frames.partition_point(|f| f.ms <= ms);
    let from = start.max(ms - 200. * replay.rate_at(ms));
    let begin = frames[..end]
        .partition_point(|f| f.ms < from)
        .max(end.saturating_sub(512));
    let Some(first) = frames[begin..end].first() else {
        return 0;
    };
    let mut angle = (first.y - 192.).atan2(first.x - 256.);
    let mut distance = 0.;
    for f in &frames[begin + 1..end] {
        let now = (f.y - 192.).atan2(f.x - 256.);
        if f.buttons != 0 {
            let delta = (now - angle).abs();
            distance += delta.min(std::f32::consts::TAU - delta);
        }
        angle = now;
    }
    let elapsed = replay.real_ms(ms) - replay.real_ms(first.ms);
    if elapsed < 1. {
        0
    } else {
        (distance / std::f32::consts::TAU * 60000. / elapsed).round() as u32
    }
}

impl Frame<'_> {
    pub(super) fn spinner(
        &self,
        out: &mut impl Surface,
        n: &Note,
        hit: Option<&Event>,
        hex: u32,
        a: f32,
    ) {
        let pos = n.pos.flip(self.mods);
        let dt = ((n.end - self.ms) / (n.end - n.start).max(1.)).clamp(0., 1.);
        let age = (self.ms - n.start).max(0.);
        let Some(replay) = self.replay else {
            out.disc(pos, 148., 4., hex, a);
            out.disc(pos, 42. + dt * 100., 2., WHITE, a * 0.8);
            out.hit_label(pos, "SPIN", 22., a, WHITE, 0.);
            return;
        };
        let sample_ms = self.ms.clamp(n.start, n.end.max(n.start));
        let (x, y) = replay.cursor(sample_ms);
        let angle = (y - pos.1).atan2(x - pos.0);
        let frame = |name: &str| self.skin.and_then(|s| s.frame(name, age));
        let white = tint(WHITE, a);
        let meter = frame("spinner-metre");
        let show_rpm = frame("spinner-rpm").is_some();
        let rpm = if show_rpm || meter.is_some() {
            spinner_rpm(replay, n.start, sample_ms)
        } else {
            0
        };
        if self.skin.is_some_and(|s| s.settings.spinner_fade) {
            out.shade(a * 0.5);
        }
        let mut drawn = false;
        if frame("spinner-circle").is_some() {
            let bg = self
                .skin
                .and_then(|s| s.settings.spinner_bg)
                .unwrap_or(WHITE);
            out.sprite("spinner-background", pos, age, 0.625, tint(bg, a));
            if let Some(meter) = meter
                && rpm > 0
            {
                out.meter(meter, pos, (rpm as f32 / 400.).min(1.), a);
            }
            drawn = out.sprite(
                "spinner-circle",
                pos,
                age,
                0.625,
                SpriteStyle {
                    radians: angle,
                    ..white
                },
            );
            out.sprite("spinner-osu", pos, age, 0.625, white);
        } else {
            out.sprite(
                "spinner-glow",
                pos,
                age,
                0.625,
                SpriteStyle {
                    additive: true,
                    ..tint(hex, a * (1. - dt))
                },
            );
            for (name, turns) in [
                ("spinner-bottom", -1.),
                ("spinner-middle2", 1.),
                ("spinner-top", 2.),
                ("spinner-middle", 1.),
            ] {
                drawn |= out.sprite(
                    name,
                    pos,
                    age,
                    0.625,
                    SpriteStyle {
                        radians: angle * turns,
                        ..white
                    },
                );
            }
        }
        if !drawn {
            out.disc(pos, 148., 0., 0x090b16, a * 0.22);
            out.disc(pos, 148., 4., hex, a);
            out.disc(pos, 37., 2., WHITE, a * 0.55);
            for i in 0..4 {
                let theta = angle + i as f32 * std::f32::consts::FRAC_PI_2;
                let p = P(pos.0 + theta.cos() * 135., pos.1 + theta.sin() * 135.);
                out.disc(
                    p,
                    if i == 0 { 10. } else { 5. },
                    0.,
                    if i == 0 { WHITE } else { hex },
                    a,
                );
            }
            out.disc(pos, 9., 0., hex, a);
        }
        if self.look.approach && !out.sprite("spinner-approachcircle", pos, age, dt, white) {
            out.disc(pos, 42. + dt * 100., 2., WHITE, a * 0.8);
        }
        let anchor = |name: &str, y: f32| {
            if frame(name).is_some_and(|s| s.height > 384.) {
                pos
            } else {
                P(256., y)
            }
        };
        if age < 800.
            && !out.sprite(
                "spinner-spin",
                anchor("spinner-spin", 303.),
                age,
                0.625,
                white,
            )
        {
            out.hit_label(P(256., 303.), "SPIN", 22., a, WHITE, 0.);
        }
        if hit.is_some_and(|e| self.ms >= e.ms && e.result == Grade::Great) {
            out.sprite(
                "spinner-clear",
                anchor("spinner-clear", 102.),
                age,
                0.625,
                white,
            );
        }
        if show_rpm && let Some(skin) = self.skin {
            out.sprite("spinner-rpm", P(256., 393.), age, 0.625, white);
            let center = P(294., 393.);
            let value = rpm.to_string();
            let font = skin.font(Typeface::Score);
            if let Some((w, h)) = font.measure(&value) {
                let k = 0.45f32.min(84. / w).min(19. / h);
                let mut x = center.0 - w * k * 0.5;
                for ch in value.chars() {
                    let glyph = font.glyph(ch).unwrap();
                    out.skin_sprite(
                        skin,
                        glyph,
                        P(x + glyph.width * k * 0.5, center.1),
                        k,
                        white,
                    );
                    x += (glyph.width - font.overlap) * k;
                }
            } else {
                out.hit_label(center, &value, 16., a, WHITE, 0.);
            }
        }
    }
}
