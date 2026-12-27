//! 预览画布。每帧传入共享的谱面数据、当前毫秒数和 Mods。
//! 画笔只负责当前帧，播放、暂停和跳转都由 [`crate::preview::Player`] 管理。

mod modes;
mod standard;

use crate::preview::{
    Chart, Mods, Point2 as P,
    recording::{ghost::Spectators, judgement::Judgements},
};
use crate::replay::{Replay, Sample};
use crate::skin::{Skin, Typeface, sprite::SpriteStyle};
use gpui_kit::*;
use std::sync::Arc;

const COLORS: [u32; 5] = [0xff679f, 0x69d8ff, 0xb395ff, 0xffb560, 0x5fe2c0];
const WHITE: u32 = 0xffffff;
// 只限制极端重叠时的绘制工作量，判定和计分仍包含全部物件。
const MAX_VISIBLE: usize = 512;

pub fn field(chart: Arc<Chart>, ms: f32, mods: Mods, dance: bool) -> impl IntoElement {
    scene(chart, ms, mods, None, dance)
}

pub(crate) fn replay_field(
    chart: Arc<Chart>,
    sample: Sample,
    mods: Mods,
    track: &crate::preview::recording::ReplayTrack,
    ghost: Option<Spectators>,
) -> impl IntoElement + use<> {
    scene(
        chart,
        sample.ms,
        mods,
        Some(Recording {
            sample,
            replay: track.data.clone(),
            skin: track.skin.clone(),
            judgement: track.judgements.clone(),
            score: track.score.at(sample.ms),
            hud: track.hud_skin().is_some(),
            ghost,
        }),
        false,
    )
}

struct Recording {
    sample: Sample,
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
            font: crate::platform::ui_font(self.cx).bold(),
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
}
