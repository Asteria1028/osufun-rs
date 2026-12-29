//! 标准模式的连接点、滑条和转盘。物件位置仍使用谱面坐标，最后由画笔统一换算。
use super::*;
use crate::preview::{
    Note,
    recording::judgement::{Event, Grade, Part},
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

impl Painter<'_> {
    pub(super) fn follow_points(&mut self, prev: &Note, n: &Note, r: f32, fade: f32) {
        if n.combo != prev.combo || prev.spinner || prev.end >= n.start || self.ms >= n.start {
            return;
        }
        let from = prev.at(prev.end).flip(self.mods);
        let to = n.pos.flip(self.mods);
        let dx = to.0 - from.0;
        let dy = to.1 - from.1;
        let count = (dx.hypot(dy) / 32.).min(32.) as usize;
        let style = SpriteStyle {
            radians: dy.atan2(dx),
            ..tint(WHITE, fade)
        };
        for i in 1..count {
            let t = i as f32 / count as f32;
            let age = self.ms - (prev.end + t * (n.start - prev.end));
            if age < 0. && !self.sprite("followpoint", from.lerp(to, t), self.ms, r / 64., style) {
                break;
            }
        }
    }

    pub(super) fn slider(
        &mut self,
        n: &Note,
        index: usize,
        r: f32,
        hex: u32,
        visible: crate::preview::visibility::Visibility,
    ) {
        let a = visible.body;
        let cfg = self.skin.map(|s| &s.settings);
        let border = cfg.and_then(|s| s.slider_border).unwrap_or(0xdce6ff);
        let track = cfg.and_then(|s| s.slider_track).unwrap_or_else(|| {
            if cfg.is_some() {
                (hex & 0xfcfcfc) >> 2
            } else {
                0x262339
            }
        });
        for (rad, fill) in [(r, color(border, 0.81 * a)), (r - 2.8, color(track, a))] {
            let mut path = PathBuilder::stroke(px(rad * 2. * self.field.scale));
            if let PathStyle::Stroke(opts) = &mut path.style {
                opts.line_join = LineJoin::Round;
                opts.line_cap = LineCap::Round;
            }
            path.move_to(self.field.point(n.pos.flip(self.mods)));
            for p in n.path.iter().skip(1) {
                path.line_to(self.field.point(p.flip(self.mods)))
            }
            if let Ok(path) = path.build() {
                self.win.paint_path(path, fill)
            }
        }
        let span_ms = (n.end - n.start).max(1.) / n.spans.max(1) as f32;
        let age = (self.ms - n.start).max(0.);
        let span = ((age / span_ms) as i32).min(n.spans.saturating_sub(1));
        let reversed = span % 2 == 1;
        let head = n.pos.flip(self.mods);
        let tail = n.path.last().unwrap().flip(self.mods);
        let target = if reversed { head } else { tail };
        let scale = r / 64.;
        let (base, overlay) = CirclePart::Tail.layers(self.skin);
        let a = visible.tail;
        if !self.sprite(base, target, age, scale, tint(hex, a)) {
            self.ring(target, r * 0.72, 1.6, hex, a * 0.8);
        }
        self.sprite(overlay, target, age, scale, tint(WHITE, a));
        let a = visible.fade;
        if span < n.spans - 1 {
            let edge = if reversed {
                1
            } else {
                n.path.len().saturating_sub(2)
            };
            let next = n.path[edge].flip(self.mods);
            let style = SpriteStyle {
                radians: (next.1 - target.1).atan2(next.0 - target.0),
                ..tint(WHITE, a)
            };
            let pulse = 1. + 0.07 * (self.ms * 0.019).cos();
            if !self.sprite("reversearrow", target, age, scale * pulse, style) {
                self.label(target, "↩".into(), r, a);
            }
        }
        let a = visible.body;
        if let Some(rec) = self.recording {
            // 只遍历当前往返区间中尚未经过的 tick，避免随回放进度扫描历史事件。
            let events = &rec.judgement.events;
            let begin = events.partition_point(|event| event.ms <= self.ms);
            let end_ms = n.start + (span + 1) as f32 * span_ms;
            for event in events[begin..]
                .iter()
                .take(512)
                .take_while(|e| e.ms <= end_ms)
            {
                if event.object == index
                    && event.part == Part::Tick
                    && !self.sprite("sliderscorepoint", event.pos, age, scale, tint(WHITE, a))
                {
                    self.dot(event.pos, r * 0.102, WHITE, a * 0.74);
                }
            }
        }
        if self.ms < n.start || self.ms > n.end {
            return;
        }
        // Hidden 令滑条轨迹逐渐消失。滑条球和跟随圈仍由跟踪状态控制。
        let a = visible.fade;
        let ball = n.at(self.ms).flip(self.mods);
        let following = self
            .recording
            .is_none_or(|rec| rec.judgement.tracking(index, self.ms));
        if following && !self.sprite("sliderfollowcircle", ball, age, scale, tint(WHITE, a)) {
            self.ring(ball, r * 1.65, 2., WHITE, a * 0.72);
        }
        let t = (span_ms * 0.01).clamp(0.1, 4.);
        let prev = n.at(self.ms - t).flip(self.mods);
        let next = n.at(self.ms + t).flip(self.mods);
        let direction = if reversed { -1. } else { 1. };
        let angle = ((next.1 - prev.1) * direction).atan2((next.0 - prev.0) * direction);
        let color_ball = if cfg.is_some_and(|s| s.ball_tint) {
            hex
        } else {
            WHITE
        };
        let style = SpriteStyle {
            radians: angle,
            flip_x: reversed && cfg.is_none_or(|s| s.ball_flip),
            ..tint(color_ball, a)
        };
        if !self.sprite("sliderb", ball, age, scale, style) {
            let ball_hex = cfg.and_then(|s| s.slider_ball).unwrap_or(hex);
            if !self.sprite("sliderb-nd", ball, age, scale, tint(ball_hex, a)) {
                self.circle(ball, r * 0.81, color(ball_hex, a), 2.4, color(WHITE, a));
            }
            self.sprite(
                "sliderb-spec",
                ball,
                age,
                scale,
                SpriteStyle {
                    additive: true,
                    ..tint(WHITE, a)
                },
            );
        }
    }

    pub(super) fn spinner(&mut self, n: &Note, hit: Option<&Event>, hex: u32, a: f32) {
        let pos = n.pos.flip(self.mods);
        let dt = ((n.end - self.ms) / (n.end - n.start).max(1.)).clamp(0., 1.);
        let age = (self.ms - n.start).max(0.);
        if let (Some(skin), Some(rec)) = (self.skin, self.recording) {
            let cfg = &skin.settings;
            let sample_ms = self.ms.clamp(n.start, n.end.max(n.start));
            let (x, y) = rec.replay.cursor(sample_ms);
            let angle = (y - pos.1).atan2(x - pos.0);
            let rpm = spinner_rpm(&rec.replay, n.start, sample_ms);
            if cfg.spinner_fade {
                self.rect(P(-64., -48.), 640., 480., 0., color(0, 0.5 * a));
            }
            if skin.frame("spinner-circle", age).is_some() {
                self.sprite(
                    "spinner-background",
                    pos,
                    age,
                    0.625,
                    tint(cfg.spinner_bg.unwrap_or(WHITE), a),
                );
                if let Some(meter) = skin.frame("spinner-metre", age) {
                    let fill = (rpm as f32 / 400.).min(1.);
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
                                tint(WHITE, a),
                            );
                        });
                }
                self.sprite(
                    "spinner-circle",
                    pos,
                    age,
                    0.625,
                    SpriteStyle {
                        radians: angle,
                        ..tint(WHITE, a)
                    },
                );
                self.sprite("spinner-osu", pos, age, 0.625, tint(WHITE, a));
            } else {
                self.sprite(
                    "spinner-glow",
                    pos,
                    age,
                    0.625,
                    SpriteStyle {
                        additive: true,
                        ..tint(hex, a * (1. - dt))
                    },
                );
                let mut drawn = false;
                for (name, turns) in [
                    ("spinner-bottom", -1.),
                    ("spinner-middle2", 1.),
                    ("spinner-top", 2.),
                    ("spinner-middle", 1.),
                ] {
                    drawn |= self.sprite(
                        name,
                        pos,
                        age,
                        0.625,
                        SpriteStyle {
                            radians: angle * turns,
                            ..tint(WHITE, a)
                        },
                    );
                }
                if !drawn {
                    self.ring(pos, 148., 4., hex, a);
                }
            }
            if !self.sprite("spinner-approachcircle", pos, age, dt, tint(WHITE, a)) {
                self.ring(pos, 42. + dt * 100., 2., WHITE, a * 0.8);
            }
            let anchor = |name: &str, y: f32| {
                if skin.frame(name, age).is_some_and(|s| s.height > 384.) {
                    pos
                } else {
                    P(256., y)
                }
            };
            if age < 800.
                && !self.sprite(
                    "spinner-spin",
                    anchor("spinner-spin", 303.),
                    age,
                    0.625,
                    tint(WHITE, a),
                )
            {
                self.label(P(256., 303.), "SPIN".to_string(), 22., a);
            }
            if hit.is_some_and(|e| self.ms >= e.ms && e.result == Grade::Great) {
                self.sprite(
                    "spinner-clear",
                    anchor("spinner-clear", 102.),
                    age,
                    0.625,
                    tint(WHITE, a),
                );
            }
            if skin.frame("spinner-rpm", age).is_some() {
                self.sprite("spinner-rpm", P(256., 393.), age, 0.625, tint(WHITE, a));
                let rpm = rpm.to_string();
                if !self.digits(Typeface::Score, &rpm, P(294., 393.), 0.45, a) {
                    self.label(P(294., 393.), rpm, 16., a)
                }
            }
            return;
        }
        self.ring(pos, 148., 4., hex, a);
        self.ring(pos, 42. + dt * 100., 2., WHITE, a * 0.8);
        self.label(pos, "SPIN".to_string(), 22., a);
    }
}
