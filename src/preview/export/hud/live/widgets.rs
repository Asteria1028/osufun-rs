use super::{paint::Brush, *};

impl Frame<'_, '_> {
    pub(super) fn counter(&mut self, mut a: Area, item: Item) {
        let track = self.scene.track;
        let missing = || "-".to_owned();
        let look = self.scene.style.look;
        let (text, font, align) = match item {
            Item::Score => {
                let points = self.score();
                let value = points.map_or_else(missing, |v| {
                    if track.data.is_lazer {
                        format!("{v:06}")
                    } else {
                        format!("{v:08}")
                    }
                });
                a = self.score_bounds(a, 0.96);
                (value, Some(Typeface::Score), 1.)
            }
            Item::Accuracy => {
                a = self.score_bounds(a, 0.96 * 0.6);
                (
                    format!("{:.2}%", self.accuracy() * 100.),
                    Some(Typeface::Score),
                    1.,
                )
            }
            Item::Combo => {
                if look.live {
                    self.live_combo(a);
                    return;
                }
                // 用最近一次连击变化的时间作为弹跳起点，任意位置开始导出都一致。
                let events = &track.judgements.events;
                let last = events.partition_point(|e| e.ms <= self.ms);
                if let Some(e) = events[..last]
                    .last()
                    .filter(|e| self.ms - e.ms < 140. && self.stats.combo > 0)
                {
                    let k = 1. - (self.ms - e.ms) / 140.;
                    let extra = a.h * 0.13 * k * k;
                    a.y -= extra;
                    a.h += extra;
                }
                (format!("{}x", self.stats.combo), Some(Typeface::Combo), 0.)
            }
            Item::Pp => (
                self.pp().map_or_else(missing, |v| {
                    format!("{:.*}pp", look.pp_decimals as usize, v)
                }),
                None,
                0.,
            ),
            Item::Ur => {
                let timing = self.strikes.state.timing;
                a.opacity *= timing.alpha(self.ms);
                if a.opacity <= 0. {
                    return;
                }
                let value = timing.ur(self.ms, look.ur_decimals, look.ur_static)
                    / track.data.rate_at(self.ms).max(0.01);
                (
                    format!("{:.*}UR", look.ur_decimals as usize, value),
                    None,
                    0.5,
                )
            }
            _ => return,
        };
        match item {
            Item::Pp => self.caption(a, &text, align, 40. * a.scale),
            Item::Ur => {
                let em = 15. * a.scale;
                a.y += (a.h - em * 0.715) * 0.5;
                self.label(self.hud_font, a, &text, align, em);
            }
            _ => self.number(a, &text, font, align),
        }
    }

    fn score_bounds(&self, mut area: Area, scale: f32) -> Area {
        if let Some(face) = self.skin.map(|s| s.font(Typeface::Score))
            && let Some(glyph) = face.glyph('5')
        {
            let k = scale * area.scale;
            // 皮肤设置里的重叠量同样影响最右一个数字的留白。
            area.w -= 9.6 * area.scale - face.overlap.clamp(-glyph.width, glyph.width) * k;
            area.h = (glyph.height * k).min(area.h * 1.5);
        } else {
            area.w -= 5. * area.scale;
        }
        area
    }

    pub(super) fn health(&mut self, a: Area) {
        let replay = &self.scene.track.data;
        let samples = replay.health();
        let end = samples.partition_point(|&(ms, _)| ms <= self.ms);
        let hp = samples[..end].last().map(|&(ms, value)| {
            let t = ((self.ms - ms) / 150.).clamp(0., 1.);
            let v = if end > 1 {
                let last = samples[end - 2].1;
                last + (value - last) * t
            } else {
                value
            };
            v.clamp(0., 1.)
        });
        let bar = self
            .skin
            .and_then(|skin| skin.frame("scorebar-colour", self.ms));
        let k = a.scale;
        self.backplate("scorebar-bg", a, false);
        let Some(hp) = hp else {
            return;
        };
        if let Some(bar) = bar {
            let marker = self.skin.and_then(|s| s.frame("scorebar-marker", self.ms));
            let (x, y) = if marker.is_some() {
                (12., 12.5)
            } else {
                (4.8, 16.)
            };
            let x = a.x + x * k;
            let y = a.y + y * k;
            let (w, h) = (bar.width * k, bar.height * k);
            self.graphic(
                bar,
                [x, y, w, h],
                Brush {
                    fill: hp,
                    tint: a.color,
                    ..Brush::new(a.opacity)
                },
            );
            let name = if hp < 0.2 {
                "scorebar-kidanger2"
            } else if hp < 0.5 {
                "scorebar-kidanger"
            } else {
                "scorebar-ki"
            };
            if let Some(m) = marker.or_else(|| self.skin.and_then(|s| s.frame(name, self.ms))) {
                let y = if marker.is_some() { y + h * 0.5 } else { y };
                self.graphic(
                    m,
                    [
                        x + w * hp - m.width * k * 0.5,
                        y - m.height * k * 0.5,
                        m.width * k,
                        m.height * k,
                    ],
                    Brush::new(a.opacity),
                );
            }
        } else if self
            .skin
            .is_none_or(|s| s.frame("scorebar-bg", self.ms).is_none())
        {
            self.out.rect(
                [a.x + 10. * k, a.y + 14. * k, a.w - 20. * k, 12. * k],
                0x181c2a,
                a.opacity * 0.8,
            );
            self.out.rect(
                [a.x + 10. * k, a.y + 14. * k, (a.w - 20. * k) * hp, 12. * k],
                if hp < 0.2 { RED } else { a.color },
                a.opacity,
            );
        }
    }

    pub(super) fn keys(&mut self, a: Area) {
        let replay = &self.scene.track.data;
        let sample = replay.sample(self.ms);
        let [l, r, b] = if self.scene.style.look.active_keys {
            self.presses.at(replay, self.ms)
        } else {
            [
                sample.key_counts.0,
                sample.key_counts.1,
                replay.smoke_at(&sample).1,
            ]
        };
        let k = a.scale;
        let right = a.x + a.w;
        // inputoverlay-background 的设计方向横向，贴右边时须绕左上角旋转 90 度。
        self.backplate("inputoverlay-background", a, true);
        let keys = [
            (sample.left, l),
            (sample.right, r),
            (replay.smoke_at(&sample).0, b),
        ];
        let count = if replay.is_lazer { 3 } else { 2 };
        for (i, &(down, n)) in keys[..count].iter().enumerate() {
            let center = [right - 24. * k, a.y + (30.4 + 47.2 * i as f32) * k];
            let state = presses::key(replay, self.ms, i, down);
            let press = k * state.size;
            let mut color = a.color;
            if let Some(key) = self.skin.and_then(|s| s.frame("inputoverlay-key", self.ms)) {
                let w = key.width * press;
                let h = key.height * press;
                self.graphic(
                    key,
                    [center[0] - w * 0.5, center[1] - h * 0.5, w, h],
                    Brush {
                        tint: state.tint,
                        ..Brush::new(a.opacity)
                    },
                );
                if color == WHITE {
                    color = self
                        .skin
                        .and_then(|s| s.settings.input_text)
                        .unwrap_or(WHITE);
                }
            } else {
                self.out.rect(
                    [
                        center[0] - 21. * press,
                        center[1] - 19. * press,
                        42. * press,
                        38. * press,
                    ],
                    if down { 0x895023 } else { 0x222436 },
                    0.9 * a.opacity,
                );
            }
            let label = if n > 0 {
                n.to_string()
            } else {
                format!("B{}", i + 1)
            };
            let area = Area {
                x: center[0] - 20. * press,
                y: center[1] - 4.5 * press,
                w: 40. * press,
                h: 9. * press,
                scale: press,
                color,
                ..a
            };
            if n == 0 || !self.entry(area, &label, 0.5, true) {
                self.label(
                    self.hud_font,
                    area,
                    &label,
                    0.5,
                    if n == 0 { 14. * press } else { 13. * press },
                );
            }
        }
    }

    pub(super) fn player(&mut self, a: Area, card: &Pixmap) {
        self.out
            .stamp(card, a.x, a.y, a.w / card.width() as f32, a.opacity);
        let k = a.scale;
        // 导出只包含当前录像的一行计分板，序号限定在这张表内。对照局不推断双方名次。
        if self.scene.style.look.solo_number && self.scene.ghost.is_none() {
            let number = Area {
                x: a.x + 102. * k,
                y: a.y + a.h * 0.5 - 22. * k,
                w: 30. * k,
                h: 20.9 * k,
                scale: 2.2 * k,
                opacity: a.opacity * 0.8 * 0.32,
                ..a
            };
            if !self.entry(number, "1", 1., false) {
                self.label(self.board_font, number, "1", 1., 28. * k);
            }
        }
        let values = Area {
            x: a.x + 4.15 * k,
            y: a.y + a.h * 0.5 + 8.25 * k,
            w: 83. * k,
            h: 9.6 * k,
            opacity: a.opacity * 0.8,
            ..a
        };
        if let Some(score) = self.scene.track.score.at(self.ms) {
            let text = crate::display::grouped(score);
            let origin = Area {
                x: a.x + 3.2 * k,
                y: a.y + a.h * 0.5 + 8.8 * k,
                ..values
            };
            if !self.entry(origin, &text, 0., false) {
                self.label(self.board_font, values, &text, 0., values.h / 0.71);
            }
        }
        let combo_area = Area {
            x: a.x + 86.7 * k,
            w: 44. * k,
            color: if a.color == WHITE { 0x99faff } else { a.color },
            ..values
        };
        let combo = format!("{}x", crate::display::grouped(self.stats.max_combo.into()));
        let origin = Area {
            x: a.x + 88. * k,
            y: a.y + a.h * 0.5 + 8.8 * k,
            ..combo_area
        };
        if !self.entry(origin, &combo, 1., false) {
            self.label(self.board_font, combo_area, &combo, 1., values.h / 0.71);
        }
    }

    pub(super) fn hits(&mut self, a: Area) {
        let all = [
            self.stats.great,
            self.stats.ok,
            self.stats.meh,
            self.stats.miss,
        ];
        let counts = &all[usize::from(!self.scene.style.look.show_great)..];
        let cell = (a.w / counts.len() as f32).min(48. * a.scale);
        for (i, n) in counts.iter().enumerate() {
            self.caption(
                Area {
                    x: a.x + cell * i as f32,
                    w: cell * 0.98,
                    ..a
                },
                &n.to_string(),
                0.,
                20. * a.scale,
            );
        }
    }

    pub(super) fn mods(&mut self, a: Area, items: &[Badge]) {
        let look = self.scene.style.look;
        let end = items.len()
            - usize::from(
                !look.lazer_badge
                    && items
                        .last()
                        .is_some_and(|b| b.icon == Some("selection-mod-lazer")),
            );
        let items = &items[..end];
        if items.is_empty() {
            return;
        }
        let wanted =
            (if look.mod_fold { 16. } else { 80. } + f32::from(look.mod_spacing)) * a.scale;
        let size = a.h.min(a.w / items.len() as f32);
        let anchor = (48. * a.scale).min(size * 0.75);
        let step = ((a.w - anchor - size * 0.5) / (items.len().saturating_sub(1).max(1) as f32))
            .min(wanted)
            .max(0.);
        // 有些图标带长方形外框，需为最右侧图标预留半个实际宽度。
        let inset = items
            .first()
            .and_then(|item| self.skin?.frame(item.icon?, self.ms))
            .filter(|icon| !look.live || icon.width > 100.)
            .map_or(0., |icon| {
                let w = icon.width * a.scale.min(1.6 * size / icon.height);
                (w.min(1.6 * size) * 0.5 - anchor).max(0.)
            });
        for (i, item) in items.iter().enumerate() {
            let x = a.x + a.w - anchor - i as f32 * step - inset;
            let h = size;
            if let Some(img) = item.icon.and_then(|name| self.skin?.frame(name, self.ms)) {
                let k = (a.scale.min(1.6 * h / img.height)).min(1.6 * h / img.width);
                let (w, ih) = (img.width * k, img.height * k);
                self.graphic(
                    img,
                    [x - w * 0.5, a.y + (a.h - ih) * 0.5, w, ih],
                    Brush {
                        tint: a.color,
                        ..Brush::new(a.opacity)
                    },
                );
            } else {
                self.out.stamp(
                    &item.fallback,
                    x - h * 0.5,
                    a.y + (a.h - h) * 0.5,
                    h / item.fallback.width() as f32,
                    a.opacity,
                );
            }
        }
    }
}
