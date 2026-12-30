//! 标准模式的共用绘制逻辑。按谱面时刻对物件、滑条和录制输入取样。
//! 画面没有自己的计时器，也不需要保留上一帧。窗口、静态预览、CPU 和 GPU 导出
//! 只在画图原语上有区别，时间、图层顺序和 Mods 坐标在这里统一计算。
mod effects;
mod options;
mod pointer;
mod sliders;
mod spinner;
use super::{Chart, Mods, Note, Point2 as P, recording::judgement::Judgements};
use crate::skin::{CirclePart, Skin, sprite::SpriteStyle};
pub(crate) use options::{Exposure, Look, Trail};
pub(crate) use pointer::{Pointer, TrailPath};
pub(crate) use sliders::Body;

const WHITE: u32 = 0xffffff;
pub(crate) const COLORS: [u32; 5] = [0xff679f, 0x69d8ff, 0xb395ff, 0xffb560, 0x5fe2c0];

fn tint(tint: u32, opacity: f32) -> SpriteStyle {
    SpriteStyle {
        tint,
        opacity,
        ..Default::default()
    }
}

pub(crate) trait Surface {
    fn skin_sprite(
        &mut self,
        skin: &Skin,
        image: &crate::skin::Sprite,
        p: P,
        scale: f32,
        style: SpriteStyle,
    );
    fn hit_label(&mut self, p: P, code: &str, height: f32, a: f32, hex: u32, turn: f32);
    fn exhausted(&self) -> bool {
        false
    }
    fn end_trail(&mut self) {}
    fn sprite(&mut self, name: &str, pos: P, age: f32, scale: f32, style: SpriteStyle) -> bool;
    fn disc(&mut self, p: P, r: f32, line: f32, hex: u32, alpha: f32);
    fn digits(&mut self, value: u32, p: P, r: f32, alpha: f32);
    fn arrow(&mut self, p: P, r: f32, angle: f32, alpha: f32);
    fn shade(&mut self, alpha: f32);
    fn meter(&mut self, meter: &crate::skin::Sprite, center: P, fill: f32, alpha: f32);
    fn slider_body(&mut self, body: Body<'_>);
}

pub(crate) struct Frame<'a> {
    pub chart: &'a Chart,
    pub skin: Option<&'a Skin>,
    pub judgements: Option<&'a Judgements>,
    pub replay: Option<&'a crate::replay::Replay>,
    pub ms: f32,
    pub mods: Mods,
    pub look: Look,
}

impl Frame<'_> {
    pub fn draw(&self, dst: &mut impl Surface, limit: usize) {
        if !self.look.objects {
            return;
        }
        if self.look.judgments
            && let Some(skin) = self.skin
            && let Some(j) = self.judgements
            && skin.burst(0, 0).is_some()
        {
            self.combo_milestone(dst, skin, j);
        }
        let ar = self.mods.approach(self.chart.ar).trunc();
        let r = self.mods.radius(self.chart.cs);
        let extra = if self.judgements.is_some() { 400. } else { 0. };
        let mut sliders = 0;
        let mut spinners = 0;
        for (index, n) in self
            .chart
            .visible(self.ms - extra, ar + extra)
            .rev()
            .take(limit)
        {
            if dst.exhausted() {
                break;
            }
            let hit = self.judgements.and_then(|j| j.first_event(index));
            let mut visible = n.visibility(self.mods, ar, self.ms, hit.map_or(n.start, |e| e.ms));
            if self.look.live && !n.path.is_empty() && self.ms > n.end {
                // 实况的跟随圈有独立的 200 ms 收尾，仍受滑条整体 240 ms 淡出影响。
                visible.fade = (1. - (self.ms - n.end) / 240.).max(0.);
            }
            if visible.fade <= 0. {
                continue;
            }
            let hex = self
                .skin
                .and_then(|s| s.color(n.combo))
                .unwrap_or(COLORS[n.combo % COLORS.len()]);
            if n.spinner {
                if spinners < 3 {
                    self.spinner(dst, n, hit, hex, visible.fade);
                    spinners += 1;
                }
                continue;
            }
            if self.look.follow_points
                && self.skin.is_some()
                && (!self.mods.hidden || self.look.hidden_follow)
                && index > 0
            {
                self.follow(dst, &self.chart.notes[index - 1], n, r, visible.fade);
            }
            let slider = !n.path.is_empty();
            if slider && sliders < 16 {
                self.slider(dst, n, index, hex, visible);
                sliders += 1;
            }
            let a = visible.head;
            if a <= 0. {
                continue;
            }
            let pos = n.pos.flip(self.mods);
            let age = visible.age;
            if self.look.approach && visible.ring > 0. {
                let extent = r * visible.scale;
                if !dst.sprite(
                    "approachcircle",
                    pos,
                    age,
                    extent / 64.,
                    tint(hex, visible.ring),
                ) {
                    dst.disc(pos, extent, 2., hex, visible.ring);
                }
            }
            let radius = r * (1. + visible.after / 300.);
            let scale = radius / 64.;
            let part = if slider {
                CirclePart::Head
            } else {
                CirclePart::Hit
            };
            let (base, cover) = part.layers(self.skin);
            if !dst.sprite(base, pos, age, scale, tint(hex, a)) {
                dst.disc(pos, radius + 3., 0., 0x090b16, 0.4 * a);
                dst.disc(pos, radius, 0., hex, 0.88 * a);
                dst.disc(pos, radius, 3., WHITE, a);
                dst.disc(pos, radius * 0.8, 1., WHITE, a * 0.28);
            }
            let above = self.skin.is_none_or(|s| s.settings.overlay_above);
            if !above {
                dst.sprite(cover, pos, age, scale, tint(WHITE, a));
            }
            if self.look.numbers {
                let digit = if self.skin.is_some_and(|s| s.settings.legacy) {
                    radius
                } else {
                    r
                };
                dst.digits(n.number, pos, digit, a);
            }
            if above {
                dst.sprite(cover, pos, age, scale, tint(WHITE, a));
            }
        }
    }

    fn follow(&self, dst: &mut impl Surface, prev: &Note, n: &Note, r: f32, fade: f32) {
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
            let left = prev.end + t * (n.start - prev.end) - self.ms;
            if left <= 0. {
                continue;
            }
            // HD 连接点跟随各自的预计通过时刻，避免整条连线在同一帧同时亮起。
            let age = if self.mods.hidden {
                let ar = self.mods.approach(self.chart.ar);
                (ar + (ar * 0.89).min(400.) - left).max(0.)
            } else {
                self.ms
            };
            if !dst.sprite("followpoint", from.lerp(to, t), age, r / 64., style) {
                break;
            }
        }
    }
}
