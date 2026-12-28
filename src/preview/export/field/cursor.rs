//! 光标在物件和判定之后绘制。对照回放按自身时间采样轨迹。
use super::{DARK, Draw, Ink, MAX_TEXTURE_PIXELS, P, WHITE};

impl Draw<'_> {
    pub(super) fn cursors(&mut self) {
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
