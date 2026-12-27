//! 标准模式的帧内绘制顺序。先画物件，再叠加判定和皮肤布局，最后绘制光标。
mod cursor;
mod effects;
mod objects;
use super::*;
use crate::skin::CirclePart;

impl Painter<'_> {
    pub(super) fn standard(&mut self, chart: &Chart, dance: bool) {
        if let Some(skin) = self.skin {
            skin.begin_objects();
        }
        let approach = self.mods.approach(chart.ar);
        let r = self.mods.radius(chart.cs);
        if let Some(rec) = self.recording
            && let Some(skin) = self.skin
            && skin.burst(0, 0).is_some()
        {
            self.combo_milestone(skin, &rec.judgement);
        }
        // 延迟命中的圆圈可能超过预览原有的 180 ms 可见区间。
        // 保持查找上界不变，包含同一时间出现的叠打。
        let extra = if self.recording.is_some() { 400. } else { 0. };
        let start = self.ms - extra;
        let window = approach + extra;
        for (index, n) in chart.visible(start, window).rev().take(MAX_VISIBLE) {
            let left = n.start - self.ms;
            let fade = ((1. - left / approach) * 3.).clamp(0., 1.);
            let hit = self
                .recording
                .and_then(|rec| rec.judgement.first_event(index));
            let hit_ms = hit.map_or(n.start, |event| event.ms);
            let after = (self.ms - hit_ms).max(0.);
            let end = if !n.spinner && n.path.is_empty() {
                hit_ms
            } else {
                n.end
            };
            let alpha = fade * (1. - (self.ms - end) / 180.).clamp(0., 1.);
            if alpha <= 0. {
                continue;
            }
            let hex = self
                .skin
                .and_then(|s| s.color(n.combo))
                .unwrap_or(COLORS[n.combo % COLORS.len()]);
            let pos = n.pos.flip(self.mods);
            if n.spinner {
                self.spinner(n, hit, hex, alpha);
                continue;
            }
            if self.skin.is_some()
                && !self.mods.hidden
                && let Some(prev) = index.checked_sub(1).map(|i| &chart.notes[i])
            {
                self.follow_points(prev, n, r, fade);
            }
            if !n.path.is_empty() {
                let track_alpha = if self.mods.hidden {
                    alpha * ((n.end - self.ms) / (n.end - n.start).max(1.)).clamp(0., 1.)
                } else {
                    alpha
                };
                self.slider(n, index, r, hex, track_alpha);
            }
            let a = if self.mods.hidden {
                alpha * ((left / approach - 0.3) * 3.3).clamp(0., 1.)
            } else {
                fade * (1. - after / 135.).clamp(0., 1.)
            };
            if a <= 0. {
                continue;
            }
            let age = (approach - left).max(0.);
            if left > 0. && !self.mods.hidden && self.ms < hit_ms {
                let size = r * (1. + 3. * left / approach);
                if !self.sprite("approachcircle", pos, age, size / 64., tint(hex, a)) {
                    self.ring(pos, size, 2., hex, a);
                }
            }
            let radius = r * (1. + after / 300.);
            let scale = radius / 64.;
            let piece = if n.path.is_empty() {
                CirclePart::Hit
            } else {
                CirclePart::Head
            };
            let (base, overlay) = piece.layers(self.skin);
            if !self.sprite(base, pos, age, scale, tint(hex, a)) {
                self.dot(pos, radius + 3., 0x080b17, 0.4 * a);
                self.circle(pos, radius, color(hex, 0.88 * a), 3., color(WHITE, a));
                self.ring(pos, radius * 0.80, 1., WHITE, a * 0.28);
            }
            let above = self.skin.is_none_or(|s| s.settings.overlay_above);
            if !above {
                self.sprite(overlay, pos, age, scale, tint(WHITE, a));
            }
            let digit_radius = if self.skin.is_some_and(|s| s.settings.legacy) {
                radius
            } else {
                r
            };
            let text = n.number.to_string();
            if !self.digits(Typeface::Circle, &text, pos, digit_radius / 80., a) {
                self.label(pos, text, r * 0.91, a);
            }
            if above {
                self.sprite(overlay, pos, age, scale, tint(WHITE, a));
            }
        }
        if let Some(rec) = self.recording {
            self.effects(chart, &rec.judgement, r);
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
