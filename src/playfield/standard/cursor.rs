//! 自动光标与实际输入共享同一画布。回放时只绘制可用的本局和对照光标。
use super::*;
use crate::preview::recording::ghost::Ghost;

impl Painter<'_> {
    pub(super) fn replay_cursors(&mut self, rec: &Recording) {
        let pair = match rec.ghost.as_ref() {
            Some(Spectators::Duel(g)) => Some(g),
            Some(Spectators::Group(race)) => {
                let lead = &race.group[0];
                if lead.active(self.ms) {
                    self.recorded_cursor(rec, Some(lead.color));
                }
                let now = self.ms;
                for runner in race.group.iter().skip(1).filter(|p| p.active(now)) {
                    let g = Ghost {
                        data: runner.input.as_ref(),
                        relative_flip: runner.flip,
                        visible: true,
                        trail: true,
                        color: runner.color,
                        primary: lead.color,
                    };
                    let Some((p, down)) = g.at(self.ms) else {
                        continue;
                    };
                    g.draw_trail(self.ms, p, |pos, f| {
                        self.dot(pos, 1.5 + 3. * f, g.color, 0.34 * f)
                    });
                    let r = if down { 11. } else { 8. };
                    self.ring(p, r + 1., 3.8, 0x090b16, 0.58);
                    self.circle(p, r, color(g.color, 0.28), 1.9, color(g.color, 0.92));
                    self.dot(p, 2.8, g.color, 0.95);
                }
                return;
            }
            None => None,
        };
        let secondary = pair.and_then(|g| Some((g, g.at(self.ms)?)));
        if let Some((g, (p, _))) = secondary {
            g.draw_trail(self.ms, p, |at, fade| {
                self.dot(at, 1.6 + 4.6 * fade, g.color, 0.36 * fade);
            });
        }
        self.recorded_cursor(rec, pair.map(|g| g.primary));
        if let Some((g, (p, down))) = secondary {
            // 对照色环小于主局色环，即使两次操作完全重合仍可辨认两种颜色。
            let r = if down { 12.5 } else { 10. };
            self.ring(p, r + 1.2, 4.3, 0x090b16, 0.52);
            self.circle(
                p,
                r,
                color(g.color, if down { 0.35 } else { 0.18 }),
                2.,
                color(g.color, 0.9),
            );
            self.dot(p, 2.6, g.color, 0.85);
        }
    }

    pub(super) fn preview_cursor(&mut self, chart: &Chart, dance: bool) {
        if dance && chart.mode == 0 {
            self.dance_cursor(chart);
            return;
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

    fn dance_cursor(&mut self, chart: &Chart) {
        const MINT: u32 = 0x69e9d5;
        let cursor = chart.dance_cursor(self.ms).flip(self.mods);
        let mut last = cursor;
        // 固定取最近 72 ms 的轨迹。停顿时跳过重复点，跳转不保留上一帧的位置。
        let step = 4. * self.mods.speed();
        for i in 1..=18 {
            let ms = self.ms - i as f32 * step;
            if ms < 0. {
                break;
            }
            let p = chart.dance_cursor(ms).flip(self.mods);
            if (p.0 - last.0).abs() + (p.1 - last.1).abs() < 1. {
                continue;
            }
            let fade = 1. - i as f32 / 19.;
            let hex = if i > 9 { 0xb395ff } else { MINT };
            self.dot(p, 1.5 + 5.5 * fade, hex, 0.5 * fade);
            last = p;
        }
        self.dot(cursor, 15., MINT, 0.24);
        self.circle(cursor, 8.5, color(MINT, 1.), 2., color(WHITE, 1.));
        self.dot(cursor, 3.2, WHITE, 1.);
    }

    fn recorded_cursor(&mut self, rec: &Recording, primary: Option<u32>) {
        let replay = &rec.replay;
        if self.ms < replay.first_ms || self.ms > replay.last_ms {
            return;
        }
        // .osr 的坐标已经是玩家实际看到的位置。HR/MR 不应对它进行二次翻转。
        let state = rec.sample;
        let hex = match (state.left, state.right) {
            (true, true) => WHITE,
            (true, false) => 0xff80ac,
            (false, true) => 0x68cdff,
            _ => 0xffdb65,
        };
        let cfg = self.skin.map(|s| &s.settings);
        let angle = self.ms * std::f32::consts::TAU / 10000.;
        let count = if self
            .skin
            .is_some_and(|s| s.frame("cursormiddle", self.ms).is_some())
        {
            30
        } else {
            18
        };
        let rate = replay.rate_at(self.ms);
        for i in (1..=count).rev() {
            let at = self.ms - 3. * i as f32 * rate;
            if at < replay.first_ms {
                continue;
            }
            let (x, y) = replay.cursor(at);
            let t = 1. - i as f32 / (count + 1) as f32;
            let style = SpriteStyle {
                radians: if cfg.is_some_and(|c| c.trail_rotate) {
                    angle
                } else {
                    0.
                },
                ..tint(WHITE, t)
            };
            if !self.sprite("cursortrail", P(x, y), at, 0.625, style) {
                self.dot(P(x, y), 1.6 + 6. * t, hex, 0.46 * t);
            }
        }
        let cursor = P(state.x, state.y);
        let pressed = state.left || state.right;
        if self.skin.is_some()
            && let Some(index) = state.press_count().checked_sub(1)
            && let Some(press) = replay.presses().get(index)
        {
            let age = (self.ms - press.ms) / rate;
            if (0.0..220.).contains(&age) {
                let (x, y) = replay.cursor(press.ms);
                self.sprite(
                    "cursor-ripple",
                    P(x, y),
                    age,
                    0.18 + age / 320.,
                    tint(WHITE, 1. - age / 220.),
                );
            }
        }
        if let Some(skin) = self.skin
            && let Some(frame) = skin.frame("cursor", self.ms)
        {
            skin.begin_cursor();
            let cfg = &skin.settings;
            let scale = if pressed && cfg.cursor_expand {
                0.75
            } else {
                0.625
            };
            let center = if cfg.cursor_center {
                cursor
            } else {
                P(
                    cursor.0 + frame.width * scale * 0.5,
                    cursor.1 + frame.height * scale * 0.5,
                )
            };
            let style = SpriteStyle {
                radians: if cfg.cursor_rotate { angle } else { 0. },
                ..Default::default()
            };
            self.sprite("cursor", center, self.ms, scale, style);
        } else {
            self.dot(cursor, if pressed { 19. } else { 15. }, hex, 0.23);
            if pressed {
                self.ring(cursor, 15., 1.6, hex, 0.9);
            }
            self.circle(cursor, 9., color(hex, 1.), 2., color(WHITE, 1.));
            self.dot(cursor, 3., 0x271e36, 0.9);
        }
        self.sprite(
            "cursormiddle",
            cursor,
            self.ms,
            0.625,
            SpriteStyle::default(),
        );
        if let Some(hex) = primary {
            let r = if pressed { 20. } else { 17. };
            self.ring(cursor, r + 1.4, 5., 0x090b16, 0.7);
            self.ring(cursor, r, 2.2, hex, 0.96);
        }
    }
}
