//! 预览画布。每帧传入共享的谱面数据、当前毫秒数和 Mods。
//! 画笔只负责当前帧，播放、暂停和跳转都由 [`crate::preview::Player`] 管理。

use crate::preview::{
    Chart, Mods, Note, Point2 as P,
    recording::judgement::{Event, Grade, Judgements, Part},
};
use crate::replay::Replay;
use crate::skin::{CirclePart, Skin, Typeface, sprite::SpriteStyle};
use gpui_kit::*;
use std::sync::Arc;

const COLORS: [u32; 5] = [0xff679f, 0x69d8ff, 0xb395ff, 0xffb560, 0x5fe2c0];
const WHITE: u32 = 0xffffff;
// 只限制极端重叠时的绘制工作量，判定和计分仍包含全部物件。
const MAX_VISIBLE: usize = 512;

pub fn field(chart: Arc<Chart>, ms: f32, mods: Mods, dance: bool) -> impl IntoElement {
    scene(chart, ms, mods, None, dance)
}

/// 两局共用主局的谱面与时间轴。对照仅持有原始输入，不再创建播放器、画布或音频设备。
pub(crate) struct Ghost {
    pub data: Arc<Replay>,
    /// 两局玩家视角之间的差异，分别对应水平、垂直翻转。
    pub relative_flip: (bool, bool),
    pub color: u32,
    pub primary: u32,
    pub trail: bool,
    pub visible: bool,
}

impl Ghost {
    fn point(&self, x: f32, y: f32) -> Option<P> {
        // 离开游戏区或录制中断时可能写入屏幕外坐标。不要钳到边缘制造光标停留。
        if !(0. ..=512.).contains(&x) || !(0. ..=384.).contains(&y) {
            return None;
        }
        // 录像已包含各自的 HR/MR 效果。叠打只改变谱面物件，光标不再叠加物件偏移。
        Some(P(
            if self.relative_flip.0 { 512. - x } else { x },
            if self.relative_flip.1 { 384. - y } else { y },
        ))
    }

    pub(crate) fn at(&self, ms: f32) -> Option<(P, bool)> {
        if !self.visible || !(self.data.first_ms..=self.data.last_ms).contains(&ms) {
            return None;
        }
        let frames = self.data.frames();
        let end = frames.partition_point(|f| f.ms <= ms);
        let a = frames.get(end.checked_sub(1)?)?;
        let mut p = self.point(a.x, a.y)?;
        if ms > a.ms {
            let b = frames.get(end)?;
            // 两端都有效才插值，避免从场外占位帧划出穿过整张谱面的拖尾。
            p = p.lerp(self.point(b.x, b.y)?, (ms - a.ms) / (b.ms - a.ms));
        }
        Some((p, a.buttons != 0))
    }

    pub(crate) fn draw_trail(&self, ms: f32, mut last: P, mut draw: impl FnMut(P, f32)) {
        if !self.trail {
            return;
        }
        // 当前光标按谱面时间同步；尾迹按对照局实际经过的 72 ms 取样。
        // 固定采样上限，直接画点，跳转时无需缓存或重建历史轨迹。
        let now = self.data.real_time(f64::from(ms));
        for i in 1..=18 {
            let at = self.data.map_time(now - f64::from(i) * 4.) as f32;
            let Some((p, _)) = self.at(at) else { break };
            if (p.0 - last.0).abs() + (p.1 - last.1).abs() < 1. {
                continue;
            }
            draw(p, 1. - i as f32 / 19.);
            last = p;
        }
    }
}

pub(crate) enum Spectators {
    Duel(Ghost),
    Group(Arc<crate::preview::recording::knockout::Match>),
}

pub(crate) fn replay_field(
    chart: Arc<Chart>,
    ms: f32,
    mods: Mods,
    track: &crate::preview::recording::ReplayTrack,
    hud: bool,
    ghost: Option<Spectators>,
) -> impl IntoElement + use<> {
    scene(
        chart,
        ms,
        mods,
        Some(Recording {
            replay: track.data.clone(),
            skin: track.skin.clone(),
            judgement: track.judgements.clone(),
            score: track.score.at(ms),
            hud,
            ghost,
        }),
        false,
    )
}

struct Recording {
    replay: Arc<Replay>,
    skin: Option<Arc<Skin>>,
    judgement: Arc<Judgements>,
    score: Option<u64>,
    hud: bool,
    ghost: Option<Spectators>,
}

fn scene(
    chart: Arc<Chart>,
    ms: f32,
    mods: Mods,
    recording: Option<Recording>,
    dance: bool,
) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, cx| {
            let skin = recording.as_ref().and_then(|r| r.skin.as_deref());
            let hud_skin =
                skin.filter(|_| chart.mode == 0 && recording.as_ref().is_some_and(|r| r.hud));
            let Some(field) = FieldTransform::new(bounds, hud_skin) else {
                return;
            };
            let mut painter = Painter {
                win: window,
                cx,
                field,
                bounds,
                ms,
                mods,
                recording: recording.as_ref(),
                skin,
            };
            match chart.mode {
                1 => painter.taiko(&chart),
                2 => painter.catch(&chart),
                3 => painter.mania(&chart),
                _ => painter.standard(&chart, dance),
            }
        },
    )
    .size_full()
}

/// 物件、光标和复盘标记共用同一坐标系。整屏皮肤会改变游戏区的中心和尺寸，
/// 需在布局完成后用本帧的画布计算，不能缓存窗口缩放前的坐标。
#[derive(Clone, Copy)]
pub(crate) struct FieldTransform {
    center: Point<Pixels>,
    pub(crate) scale: f32,
}

impl FieldTransform {
    pub(crate) fn new(bounds: Bounds<Pixels>, hud_skin: Option<&Skin>) -> Option<Self> {
        let stage = hud_skin
            .and_then(|skin| skin.framed_field(bounds))
            .unwrap_or(bounds);
        let scale = (f32::from(stage.size.width) / 640.).min(f32::from(stage.size.height) / 480.);
        (scale.is_finite() && scale > 0.).then_some(Self {
            center: stage.center(),
            scale,
        })
    }

    pub(crate) fn point(self, p: P) -> Point<Pixels> {
        self.center + point(px((p.0 - 256.) * self.scale), px((p.1 - 192.) * self.scale))
    }
}

struct Painter<'a> {
    win: &'a mut Window,
    cx: &'a mut App,
    field: FieldTransform,
    bounds: Bounds<Pixels>,
    ms: f32,
    mods: Mods,
    recording: Option<&'a Recording>,
    skin: Option<&'a Skin>,
}

fn tint(hex: u32, opacity: f32) -> SpriteStyle {
    SpriteStyle {
        tint: hex,
        opacity,
        ..Default::default()
    }
}

fn color(hex: u32, alpha: f32) -> Hsla {
    Hsla::from(rgb(hex)).opacity(alpha.clamp(0., 1.))
}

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

/// 只有已经结算的整组连击才能用特殊判定图标，不能预先暴露后续结果。
fn combo_burst(chart: &Chart, judgements: &Judgements, event: &Event) -> Option<&'static str> {
    let group = chart.notes[event.object].combo;
    if chart
        .notes
        .get(event.object + 1)
        .is_some_and(|n| n.combo == group)
    {
        return None;
    }
    let mut great = true;
    for (index, n) in chart.notes[..=event.object].iter().enumerate().rev() {
        if n.combo != group {
            break;
        }
        if event.object - index >= 1024 {
            return None;
        }
        let other = &judgements.events[judgements.objects[index]?];
        if other.ms > event.ms {
            return None;
        }
        match other.result {
            Grade::Great => {}
            Grade::Ok => great = false,
            _ => return None,
        }
    }
    Some(if great {
        "hit300g"
    } else if event.result == Grade::Great {
        "hit300k"
    } else {
        "hit100k"
    })
}

impl Painter<'_> {
    fn rect(&mut self, p: P, w: f32, h: f32, r: f32, fill: Hsla) {
        if w <= 0. || h <= 0. {
            return;
        }
        let bounds = Bounds::new(
            self.field.point(p),
            size(px(w * self.field.scale), px(h * self.field.scale)),
        );
        self.win.paint_quad(quad(
            bounds,
            px(r * self.field.scale),
            fill,
            px(0.),
            transparent_black(),
            BorderStyle::default(),
        ));
    }
    fn circle(&mut self, p: P, r: f32, fill: Hsla, line: f32, stroke: Hsla) {
        let rad = px(r * self.field.scale);
        let bounds = Bounds::new(
            self.field.point(P(p.0 - r, p.1 - r)),
            size(rad * 2., rad * 2.),
        );
        self.win.paint_quad(quad(
            bounds,
            rad,
            fill,
            px(line * self.field.scale),
            stroke,
            BorderStyle::default(),
        ));
    }
    fn dot(&mut self, p: P, r: f32, hex: u32, a: f32) {
        self.circle(p, r, color(hex, a), 0., transparent_black());
    }
    fn ring(&mut self, p: P, r: f32, line: f32, hex: u32, a: f32) {
        self.circle(p, r, transparent_black(), line, color(hex, a));
    }
    fn label(&mut self, p: P, text: String, sz: f32, alpha: f32) {
        self.label_color(p, text, sz, alpha, WHITE);
    }
    fn label_color(&mut self, p: P, text: String, sz: f32, alpha: f32, hex: u32) {
        let run = TextRun {
            len: text.len(),
            font: font("Segoe UI").bold(),
            color: color(hex, alpha),
            underline: None,
            strikethrough: None,
            background_color: None,
        };
        let height = px(sz * self.field.scale);
        let line = self
            .win
            .text_system()
            .shape_line(text.into(), height, &[run], None);
        let origin = self.field.point(p) - point(line.width() / 2., height / 2.);
        let _ = line.paint(origin, height, TextAlign::Left, None, self.win, self.cx);
    }

    /// 皮肤坐标以 SD 资源为准，画布缩放仅在提交给 GPUI 前做一次。
    fn sprite(&mut self, name: &str, pos: P, ms: f32, scale: f32, style: SpriteStyle) -> bool {
        let Some(skin) = self.skin else { return false };
        let Some(frame) = skin.frame(name, ms) else {
            return false;
        };
        let center = self.field.point(pos);
        let style = SpriteStyle {
            guard_edges: matches!(
                name,
                "cursor" | "cursormiddle" | "cursortrail" | "cursor-ripple"
            ),
            ..style
        };
        skin.paint(self.win, frame, center, scale * self.field.scale, style)
    }

    fn digits(&mut self, face: Typeface, text: &str, pos: P, scale: f32, opacity: f32) -> bool {
        let Some(skin) = self.skin else { return false };
        let font = skin.font(face);
        let Some((width, height)) = font.measure(text) else {
            return false;
        };
        // 大小不一的自制数字可能远大于默认尺寸。HUD 限制在右下角，避免盖住物件。
        let scale = match face {
            Typeface::Circle | Typeface::Key => scale,
            Typeface::Combo | Typeface::Score => scale.min(84. / width).min(19. / height),
        };
        let mut x = pos.0 - width * scale * 0.5;
        for c in text.chars() {
            let glyph = font.glyph(c).unwrap();
            let center = self.field.point(P(x + glyph.width * scale * 0.5, pos.1));
            skin.paint(
                self.win,
                glyph,
                center,
                scale * self.field.scale,
                tint(WHITE, opacity),
            );
            x += (glyph.width - font.overlap) * scale;
        }
        true
    }

    fn standard(&mut self, chart: &Chart, dance: bool) {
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
            if let Some(skin) = self.skin {
                skin.begin_hud();
                if rec.hud && skin.has_hud() {
                    skin.paint_hud(
                        self.win,
                        self.cx,
                        self.bounds,
                        crate::skin::HudFrame {
                            ms: self.ms,
                            replay: &rec.replay,
                            judgements: &rec.judgement,
                            score: rec.score,
                        },
                    );
                } else {
                    self.hud(rec);
                }
            }
            let pair = match rec.ghost.as_ref() {
                Some(Spectators::Duel(g)) => Some(g),
                Some(Spectators::Group(race)) => {
                    let lead = &race.group[0];
                    if lead.active(self.ms) {
                        self.recorded_cursor(&rec.replay, Some(lead.color));
                    }
                    let now = self.ms;
                    for runner in race.group.iter().skip(1).filter(|p| p.active(now)) {
                        let g = Ghost {
                            data: runner.input.clone(),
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
            self.recorded_cursor(&rec.replay, pair.map(|g| g.primary));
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
            return;
        }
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

    fn combo_milestone(&mut self, skin: &Skin, judgements: &Judgements) {
        let end = judgements.events.partition_point(|e| e.ms <= self.ms);
        for event in judgements.events[..end].iter().rev().take(96) {
            let elapsed = self.ms - event.ms;
            if elapsed >= 740. {
                break;
            }
            let combo = judgements.at(event.ms).combo;
            let index = match combo {
                30 => 0,
                60 => 1,
                n if n >= 100 && n.is_multiple_of(50) => n as usize / 50,
                _ => continue,
            };
            if judgements.at(event.ms.next_down()).combo >= combo {
                continue;
            }
            let Some(frame) = skin.burst(index, event.object) else {
                break;
            };
            let side = if index % 2 == 0 { -1. } else { 1. };
            let scale = (130. / frame.width).min(255. / frame.height).min(0.625);
            let t = (elapsed / 125.).min(1.);
            let progress = 1. - (1. - t).powi(3);
            let x = 256. + side * (320. + (0.5 - progress) * frame.width * scale);
            let y = 422. - frame.height * scale * 0.5;
            let center = self.field.point(P(x, y));
            let style = SpriteStyle {
                flip_x: side > 0.,
                ..tint(WHITE, ((740. - elapsed) / 340.).min(0.88))
            };
            skin.paint(self.win, frame, center, scale * self.field.scale, style);
            break;
        }
    }

    fn follow_points(&mut self, prev: &Note, n: &Note, r: f32, fade: f32) {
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

    fn slider(&mut self, n: &Note, index: usize, r: f32, hex: u32, a: f32) {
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
        if !self.sprite(base, target, age, scale, tint(hex, a)) {
            self.ring(target, r * 0.72, 1.6, hex, a * 0.8);
        }
        self.sprite(overlay, target, age, scale, tint(WHITE, a));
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
        let a = if self.mods.hidden && self.recording.is_some() {
            1.
        } else {
            a
        };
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

    fn spinner(&mut self, n: &Note, hit: Option<&Event>, hex: u32, a: f32) {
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

    fn effects(&mut self, chart: &Chart, judgements: &Judgements, r: f32) {
        let events = &judgements.events;
        let end = events.partition_point(|event| event.ms <= self.ms);
        let begin = events[..end]
            .partition_point(|event| event.ms < self.ms - 480.)
            .max(end.saturating_sub(96));
        for event in &events[begin..end] {
            let age = self.ms - event.ms;
            let miss = matches!(event.result, Grade::Miss | Grade::Drop);
            let small = matches!(event.result, Grade::Hit | Grade::Drop);
            let time = age / if small { 190. } else { 480. };
            let a = (2. - 2. * time).clamp(0., 1.);
            if a == 0. {
                continue;
            }
            let pos = P(
                event.pos.0,
                event.pos.1 + if miss { 26. * time * time } else { -9. * time },
            );
            let (name, label, hex) = match event.result {
                Grade::Great => ("hit300", "300", 0x68d8ff),
                Grade::Ok => ("hit100", "100", 0x66f2ab),
                Grade::Meh => ("hit50", "50", 0xf6c665),
                Grade::Miss => ("hit0", "×", 0xff5f80),
                Grade::Hit if event.part == Part::Tick => ("sliderpoint10", "", WHITE),
                Grade::Hit => ("sliderpoint30", "", WHITE),
                Grade::Drop => ("hit0", "×", 0xff5f80),
            };
            let scale = r / 64.
                * if small {
                    0.68
                } else {
                    1. + 0.22 * (1. - (time * 4.).min(1.))
                };
            let style = SpriteStyle {
                radians: if miss { time * 0.4 } else { 0. },
                ..tint(WHITE, a)
            };
            if !small && !miss && age < 160. {
                self.sprite(
                    "lighting",
                    event.pos,
                    age,
                    r / 64.,
                    SpriteStyle {
                        additive: true,
                        ..tint(hex, 1. - age / 160.)
                    },
                );
            }
            if self.skin.is_some()
                && !small
                && let Some(special) = combo_burst(chart, judgements, event)
                && self.sprite(special, pos, age, scale, style)
            {
                continue;
            }
            if self.sprite(name, pos, age, scale, style) {
                continue;
            }
            if label.is_empty() || event.result == Grade::Great {
                self.ring(
                    event.pos,
                    r * (if small { 0.27 } else { 0.74 } + time),
                    1.8,
                    hex,
                    0.8 * a * (1. - time),
                );
            } else {
                let size = r * if small { 0.54 } else { 0.74 };
                self.label_color(pos, label.into(), size, a, hex);
            }
        }
    }

    fn hud(&mut self, rec: &Recording) {
        let Some(skin) = self.skin else { return };
        let stats = rec.judgement.at(self.ms);
        let combo = format!("{}x", stats.combo);
        if !self.digits(Typeface::Combo, &combo, P(436., 412.), 0.43, 1.) {
            self.digits(
                Typeface::Combo,
                &stats.combo.to_string(),
                P(436., 412.),
                0.43,
                1.,
            );
        }
        self.digits(
            Typeface::Score,
            &format!("{:.2}%", stats.accuracy * 100.),
            P(528., 412.),
            0.37,
            1.,
        );
        let Some(bar) = skin.frame("scorebar-colour", self.ms) else {
            return;
        };
        let hp = rec.replay.health();
        let i = hp.partition_point(|&(ms, _)| ms <= self.ms);
        if i == 0 {
            return;
        }
        let fraction = hp[i - 1].1;
        let p = P(256., 412.);
        let factor = (161. / bar.width).min(15. / bar.height);
        let width = bar.width * factor;
        let left = p.0 - width * 0.5;
        if let Some(bg) = skin.frame("scorebar-bg", self.ms) {
            // 有些皮肤把装饰画做成整屏背景。在紧凑 HUD 中只保留血条附近的区域。
            let anchor = if bg.height > bar.height * 2. {
                P(
                    left + bg.width * factor * 0.5,
                    p.1 + (bg.height - bar.height) * factor * 0.5,
                )
            } else {
                p
            };
            let center = self.field.point(anchor);
            let bounds = Bounds::new(
                self.field.point(P(left - 5., p.1 - 12.)),
                size(
                    px((width + 10.) * self.field.scale),
                    px(24. * self.field.scale),
                ),
            );
            self.win
                .with_content_mask(Some(ContentMask { bounds }), |win| {
                    skin.paint(win, bg, center, factor * self.field.scale, tint(WHITE, 1.));
                });
        }
        let bounds = Bounds::new(
            self.field.point(P(left, p.1 - 10.)),
            size(
                px(width * fraction * self.field.scale),
                px(20. * self.field.scale),
            ),
        );
        let center = self.field.point(p);
        self.win
            .with_content_mask(Some(ContentMask { bounds }), |win| {
                skin.paint(win, bar, center, factor * self.field.scale, tint(WHITE, 1.));
            });
        let mark = P(left + fraction * width, p.1);
        let danger = if fraction < 0.2 {
            "scorebar-kidanger2"
        } else if fraction < 0.5 {
            "scorebar-kidanger"
        } else {
            "scorebar-ki"
        };
        if !self.sprite("scorebar-marker", mark, self.ms, factor, tint(WHITE, 1.)) {
            self.sprite(danger, mark, self.ms, factor, tint(WHITE, 1.));
        }
    }

    fn recorded_cursor(&mut self, replay: &Replay, primary: Option<u32>) {
        if self.ms < replay.first_ms || self.ms > replay.last_ms {
            return;
        }
        // .osr 的坐标已经是玩家实际看到的位置。HR/MR 不应对它进行二次翻转。
        let state = replay.sample(self.ms);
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
            && state.press_count > 0
            && let Some(press) = replay.presses().get(state.press_count - 1)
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

    fn fade(&self, distance: f32) -> f32 {
        if self.mods.hidden {
            ((distance - 0.17) * 4.).clamp(0., 1.)
        } else {
            1.
        }
    }

    fn mania(&mut self, chart: &Chart) {
        let keys = chart.cs.round().clamp(1., 18.) as usize;
        let width = (440. / keys as f32).min(66.);
        let left = 256. - width * keys as f32 / 2.;
        let view = self.mods.approach(7.);
        for i in 0..keys {
            self.rect(
                P(left + width * i as f32, -48.),
                width - 1.,
                480.,
                0.,
                color(0x080916, 0.78),
            );
        }
        self.rect(
            P(left, 357.),
            width * keys as f32,
            3.,
            0.,
            color(WHITE, 0.88),
        );
        for (_, n) in chart.visible(self.ms, view).take(MAX_VISIBLE) {
            let col = ((n.pos.0 / 512. * keys as f32) as usize).min(keys - 1);
            let col = if self.mods.mirror {
                keys - 1 - col
            } else {
                col
            };
            let x = left + width * col as f32 + 2.;
            let d = (n.start - self.ms) / view;
            let a = self.fade(d);
            let hex = if keys % 2 == 1 && col == keys / 2 {
                COLORS[4]
            } else {
                COLORS[col.min(keys - col - 1) % 2]
            };
            let top = (357. - (n.end - self.ms) / view * 405.).max(-48.);
            let bottom = (357. - d * 405.).min(357.);
            if n.end >= self.ms {
                self.rect(
                    P(x, top),
                    width - 4.,
                    bottom - top,
                    3.,
                    color(hex, a * 0.58),
                );
                self.rect(P(x, bottom - 12.), width - 4., 12., 3., color(hex, a));
            }
            if d < 0. && self.ms - n.end < 120. {
                self.rect(
                    P(x, 361.),
                    width - 4.,
                    38.,
                    4.,
                    color(hex, 0.85 * (1. - (self.ms - n.end).max(0.) / 120.)),
                );
            }
        }
    }

    fn taiko(&mut self, chart: &Chart) {
        let view = self.mods.approach(5.);
        let mirror = self.mods.mirror;
        let x = move |v: f32| if mirror { 512. - v } else { v };
        self.rect(P(-64., 123.), 640., 115., 8., color(0x090913, 0.82));
        self.ring(P(x(20.), 180.), 38., 3., WHITE, 0.62);
        self.ring(P(x(20.), 180.), 29., 1., WHITE, 0.52);
        for (_, n) in chart.visible(self.ms, view).rev().take(MAX_VISIBLE) {
            let progress = (n.start - self.ms) / view;
            let p = x(20. + progress.max(0.) * 556.);
            let a = self.fade(progress) * (1. - (self.ms - n.end) / 135.).clamp(0., 1.);
            let r = if n.big { 33. } else { 22. };
            if n.end > n.start {
                let end = x(20. + ((n.end - self.ms) / view).clamp(0., 1.) * 556.);
                self.rect(
                    P(p.min(end), 166.),
                    (end - p).abs(),
                    28.,
                    12.,
                    color(0xffbc55, a),
                );
            }
            self.circle(
                P(p, 180.),
                r,
                color(if n.rim { 0x63cdff } else { 0xff6967 }, a),
                3.,
                color(WHITE, a),
            );
            self.ring(P(p, 180.), r * 0.6, 1.5, WHITE, a * 0.65);
        }
    }

    fn catch(&mut self, chart: &Chart) {
        let view = self.mods.approach(chart.ar);
        let radius = self.mods.radius(chart.cs) * 0.58;
        for (_, n) in chart.visible(self.ms, view).take(MAX_VISIBLE) {
            let count = if n.spinner {
                0
            } else {
                ((n.end - n.start) / 95.).clamp(0., 100.) as usize
            };
            for i in 0..=count {
                let time = n.start + (n.end - n.start) * i as f32 / count.max(1) as f32;
                let d = (time - self.ms) / view;
                if !(0.0..=1.).contains(&d) {
                    continue;
                }
                let x = n.at(time).flip(self.mods).0;
                let r = if i == 0 || i == count {
                    radius
                } else {
                    radius * 0.46
                };
                let y = 360. - d * 408.;
                self.circle(
                    P(x, y),
                    r,
                    color(COLORS[n.combo % COLORS.len()], self.fade(d)),
                    1.8,
                    color(WHITE, self.fade(d)),
                );
                self.dot(
                    P(x - r * 0.29, y - r * 0.36),
                    r * 0.23,
                    WHITE,
                    self.fade(d) * 0.8,
                );
            }
        }
        let x = chart.cursor(self.ms).flip(self.mods).0;
        self.rect(
            P(x - radius * 2.6, 368.),
            radius * 5.2,
            11.,
            5.,
            color(WHITE, 1.),
        );
        self.rect(
            P(x - radius * 1.8, 380.),
            radius * 3.6,
            6.,
            3.,
            color(COLORS[0], 1.),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::{Ghost, P, Replay};
    use std::sync::Arc;

    fn ghost() -> Ghost {
        let bytes = crate::replay::test_osr("0123456789abcdef0123456789abcdef");
        Ghost {
            data: Arc::new(Replay::parse(&bytes).unwrap()),
            relative_flip: (false, false),
            color: 0x68cdff,
            primary: 0xff80ac,
            visible: true,
            trail: true,
        }
    }

    #[test]
    fn ghost_flips_only_the_difference_between_player_views() {
        let mut g = ghost();
        for (flip, expected) in [
            ((false, false), P(140., 85.)),
            ((true, false), P(372., 85.)),
            ((false, true), P(140., 299.)),
            ((true, true), P(372., 299.)),
        ] {
            g.relative_flip = flip;
            assert_eq!(g.at(600.), Some((expected, true)));
            assert_eq!(g.point(256., 192.), Some(P(256., 192.)));
        }
        assert_eq!(g.at(700.), Some((P(332., 264.), false)));
        assert_eq!(g.at(800.), Some((P(332., 264.), true)));
    }

    #[test]
    fn ghost_disappears_outside_the_recorded_interval_and_never_clamps_invalid_points() {
        let mut g = ghost();
        assert!(g.at(g.data.first_ms).is_some());
        assert!(g.at(g.data.last_ms).is_some());
        assert!(g.at(g.data.first_ms - 1.).is_none());
        assert!(g.at(g.data.last_ms + 1.).is_none());
        assert!(g.at(f32::NAN).is_none());
        for (x, y) in [
            (-256., -256.),
            (513., 100.),
            (10., 385.),
            (f32::NAN, 0.),
            (0., f32::INFINITY),
        ] {
            assert!(g.point(x, y).is_none());
        }
        assert_eq!(g.point(512., 384.), Some(P(512., 384.)));
        g.visible = false;
        assert!(g.at(600.).is_none());
    }

    #[test]
    fn ghost_ramp_changes_trail_age_but_not_the_aligned_cursor_or_rewind() {
        let mut g = ghost();
        let replay = Arc::get_mut(&mut g.data).unwrap();
        replay.mods = vec![serde_json::json!({"acronym":"WU"})];
        replay.configure_ramp(0., 1000.);
        let tip = g.at(600.).unwrap().0;
        assert_eq!(tip, P(140., 85.));
        let mut count = 0;
        g.draw_trail(600., tip, |p, fade| {
            count += 1;
            let t = g.data.advance(600., -4. * count as f32);
            let (x, y) = g.data.cursor(t);
            assert!((p.0 - x).abs() < 0.001 && (p.1 - y).abs() < 0.001);
            assert!((0. ..1.).contains(&fade));
        });
        assert_eq!(count, 18);
        assert!(g.at(4000.).is_some());
        assert_eq!(g.at(600.).unwrap().0, tip);
        g.trail = false;
        g.draw_trail(600., tip, |_, _| panic!("关闭拖尾时不能提交绘制"));
        assert_eq!(g.at(600.).unwrap().0, tip);
    }
}
