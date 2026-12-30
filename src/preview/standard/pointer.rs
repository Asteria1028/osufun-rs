mod path;
use super::*;
use crate::replay::{Replay, Sample};
pub(crate) use path::TrailPath;

pub(crate) struct Pointer<'a> {
    pub replay: &'a Replay,
    pub sample: Sample,
    pub skin: Option<&'a Skin>,
    pub look: Look,
    pub size: f32,
    pub color: u32,
    pub primary: Option<u32>,
    pub trail: bool,
}

impl Pointer<'_> {
    pub fn paint(&self, dst: &mut impl Surface, path: Option<&mut TrailPath>) {
        let ms = self.sample.ms;
        let data = self.replay;
        if !self.look.cursor || !(data.first_ms..=data.last_ms).contains(&ms) {
            return;
        }
        // 录像光标已经是实际游玩坐标。HR/MR 仅翻转物件，不能二次翻转光标。
        let pos = P(self.sample.x, self.sample.y);
        let pressed = self.sample.left || self.sample.right;
        let k = self.size;
        let hex = self.primary.unwrap_or(self.color);
        let clock = if self.look.live {
            data.real_time(f64::from(ms)) as f32
        } else {
            ms
        };
        let spin = clock * std::f32::consts::TAU / 10000.;
        let skin = self.skin.filter(|_| self.look.skin_cursor);
        let expand = if !skin.is_some_and(|s| s.settings.cursor_expand) {
            1.
        } else if self.look.live {
            self.expansion()
        } else if pressed {
            1.2
        } else {
            1.
        };
        if self.trail {
            self.trail(dst, skin, spin, hex, expand, path);
        }
        dst.end_trail();
        if self.look.ripples {
            let end = self.sample.press_count().min(data.presses().len());
            let lifetime = if self.look.live { 700. } else { 220. };
            for press in
                data.presses()[..end]
                    .iter()
                    .rev()
                    .take(if self.look.live { 16 } else { 3 })
            {
                let age = (data.real_time(ms.into()) - data.real_time(press.ms.into())) as f32;
                if !(0.0..lifetime).contains(&age) {
                    break;
                }
                let (x, y) = data.cursor(press.ms);
                let fade = 1. - age / lifetime;
                let (scale, opacity) = if self.look.live {
                    ((0.5 - 0.45 * fade * fade) * 0.625f32.powi(2), 0.3 * fade)
                } else {
                    ((0.18 + age / 320.) * k, fade)
                };
                if skin.is_none()
                    || !dst.sprite("cursor-ripple", P(x, y), age, scale, tint(WHITE, opacity))
                {
                    dst.disc(P(x, y), (8. + age * 0.15) * k, 1.3 * k, hex, 0.62 * fade);
                }
            }
        }
        let rendered = if let Some(s) = skin
            && let Some(sprite) = s.frame("cursor", ms)
        {
            let scale = k * 0.625 * expand;
            let center = if s.settings.cursor_center {
                pos
            } else {
                P(
                    pos.0 + sprite.width * scale * 0.5,
                    pos.1 + sprite.height * scale * 0.5,
                )
            };
            let radians = if s.settings.cursor_rotate { spin } else { 0. };
            dst.sprite(
                "cursor",
                center,
                ms,
                scale,
                SpriteStyle {
                    radians,
                    ..Default::default()
                },
            )
        } else {
            false
        };
        if !rendered {
            dst.disc(pos, if pressed { 19. * k } else { 15. * k }, 0., hex, 0.23);
            if pressed {
                dst.disc(pos, 15. * k, 1.6 * k, hex, 0.9);
            }
            dst.disc(pos, 9. * k, 0., hex, 1.);
            dst.disc(pos, 9. * k, 2. * k, WHITE, 1.);
            dst.disc(pos, 3. * k, 0., 0x271e36, 0.9);
        }
        if let Some(s) = skin
            && let Some(middle) = s.frame("cursormiddle", ms)
        {
            let scale = 0.625 * k;
            let center = if self.look.live && !s.settings.cursor_center {
                P(
                    pos.0 + middle.width * scale * 0.5,
                    pos.1 + middle.height * scale * 0.5,
                )
            } else {
                pos
            };
            dst.sprite("cursormiddle", center, ms, scale, Default::default());
        }
        if self.primary.is_some() {
            let r = if pressed { 20. * k } else { 17. * k };
            dst.disc(pos, r + 1.4 * k, 5. * k, 0x090b16, 0.7);
            dst.disc(pos, r, 2.2 * k, hex, 0.96);
        }
    }

    // 新的按键从原尺寸放大，松开时从当下尺寸收回。一次过渡只有 100 ms。
    fn expansion(&self) -> f32 {
        let data = self.replay;
        let now = data.real_time(f64::from(self.sample.ms));
        let end = data.frame_number(self.sample.ms);
        let frames = &data.frames()[..end];
        let mut release = 1.;
        for i in (end.saturating_sub(128)..end).rev() {
            let previous = i.checked_sub(1).map_or(0, |old| frames[old].buttons);
            if frames[i].buttons == previous {
                continue;
            }
            let t = ((now - data.real_time(f64::from(frames[i].ms))) / 100.).max(0.) as f32;
            if frames[i].buttons != 0 {
                return 1. + 0.3 * (t - (1. - release)).clamp(0., 1.) * release;
            }
            if t >= 1. {
                return 1.;
            }
            release = 1. - t;
        }
        if self.sample.left || self.sample.right {
            1.3
        } else {
            1.
        }
    }

    fn trail(
        &self,
        out: &mut impl Surface,
        skin: Option<&Skin>,
        angle: f32,
        hex: u32,
        expand: f32,
        path: Option<&mut TrailPath>,
    ) {
        let ms = self.sample.ms;
        let now = self.replay.real_time(ms as f64);
        let middle = skin.is_some_and(|s| s.frame("cursormiddle", ms).is_some());
        let spin = if !self.look.live && skin.is_some_and(|s| s.settings.trail_rotate) {
            angle
        } else {
            0.
        };
        let k = self.size * f32::from(self.look.trail_scale) / 100.
            * if self.look.live { expand } else { 1. };
        let alpha = f32::from(self.look.trail_opacity) / 100.;
        if alpha == 0. {
            return;
        }
        if (self.look.trail == Trail::Long || (self.look.trail == Trail::Classic && middle))
            && let Some(path) = path
        {
            let sprite = skin.and_then(|s| s.frame("cursortrail", 0.));
            let width = sprite.map_or(14., |s| s.width);
            let step = (width * 0.25 / (f32::from(self.look.long_density) / 100.)).max(0.125);
            path.points(
                self.replay,
                self.sample,
                step,
                self.look.long_length,
                |p, fade| {
                    if let (Some(s), Some(image)) = (skin, sprite) {
                        out.skin_sprite(
                            s,
                            image,
                            p,
                            0.625 * k,
                            SpriteStyle {
                                additive: true,
                                ..tint(WHITE, fade * alpha)
                            },
                        );
                    } else {
                        out.disc(p, (1.6 + 6. * fade) * k, 0., hex, 0.46 * fade * alpha);
                    }
                    !out.exhausted()
                },
            );
            return;
        }
        // 短轨迹的点固定在 60 Hz 时间格上，不随 30/60/120 帧输出或显示器刷新率变化。
        let classic = self.look.trail == Trail::Classic && !middle;
        let (count, step) = match self.look.trail {
            Trail::Classic if classic => (9, 1000. / 60.),
            Trail::Long | Trail::Classic => (72, 4.),
            Trail::Smooth => (if middle { 30 } else { 18 }, 3.),
        };
        let last = if classic {
            (now / step).floor() * step
        } else {
            now - step
        };
        let mut previous: Option<P> = None;
        for i in (0..count).rev() {
            let t = last - f64::from(i) * step;
            let at = self.replay.map_time(t) as f32;
            let at = if self.look.live && classic {
                at.floor()
            } else {
                at
            };
            if at < self.replay.first_ms {
                continue;
            }
            let (x, y) = self.replay.cursor(at);
            let p = P(x, y);
            if self.look.trail == Trail::Long
                && previous.is_some_and(|q| (q.0 - x).abs() + (q.1 - y).abs() < 1.)
            {
                continue;
            }
            previous = Some(p);
            let lifetime = if classic {
                150.
            } else {
                step * f64::from(count + 1)
            };
            let fade = (1. - ((now - t) / lifetime) as f32).clamp(0., 1.);
            let style = SpriteStyle {
                radians: spin,
                ..tint(WHITE, fade * alpha)
            };
            if skin.is_none() || !out.sprite("cursortrail", p, at, 0.625 * k, style) {
                out.disc(p, (1.6 + 6. * fade) * k, 0., hex, 0.46 * fade * alpha);
            }
        }
    }
}
