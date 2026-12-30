mod live;
use super::*;
use crate::preview::{recording::judgement::Part, visibility::Visibility};

/// 轨迹是整条滑条最昂贵的部分。交给各后端按自身纹理和显存预算缓存。
#[derive(Clone, Copy)]
pub(crate) struct Body<'a> {
    pub note: &'a Note,
    pub index: usize,
    pub radius: f32,
    pub border: u32,
    pub width: f32,
    pub track: u32,
    pub alpha: f32,
    pub light: u8,
    /// 裁剪区间始终沿原路径正方向，反向折返只改变端点。
    pub extent: [u16; 2],
}

const FULL: [u16; 2] = [0, u16::MAX];

/// 动画由实际跟随区间决定，跳播和运动模糊可以任意顺序采样。
fn follow_pose(ms: f32, start: f32, end: f32) -> Option<(f32, f32)> {
    if ms < start || ms >= end + 180. || end <= start {
        return None;
    }
    let enter = ((ms.min(end) - start) / 90.).clamp(0., 1.);
    let leave = ((ms - end) / 180.).clamp(0., 1.);
    let size = (1. - 0.33 * (1. - enter).powi(2)) * (0.69 + 0.31 * (1. - leave).powi(2));
    let alpha = (0.36 + enter * 1.6).min(1.) * (1. - leave * leave);
    Some((size, alpha))
}

fn extent(ms: f32, n: &Note, preempt: f32, look: Look) -> [u16; 2] {
    let encode = |v: f32| (v.clamp(0., 1.) * f32::from(u16::MAX)).round() as u16;
    if ms < n.start && look.snake_in {
        let t = ((ms - n.start + preempt) / (preempt * 0.5).max(1.)).clamp(0., 1.);
        return [0, encode(1. - (1. - t).powi(2)).max(1)];
    }
    if look.snake_out {
        let spans = n.spans.max(1);
        let remaining = (n.end - ms) / (n.end - n.start).max(0.01) * spans as f32;
        if remaining < 1. {
            let left = encode(remaining);
            return if spans % 2 == 1 {
                [u16::MAX - left, u16::MAX]
            } else {
                [0, left]
            };
        }
    }
    FULL
}

impl<'a> Body<'a> {
    pub fn moving(self) -> bool {
        self.extent != FULL
    }

    /// 谱面路径按等距采样。只插值首尾两个点，中间直接借用原始折线，
    /// 避免在每个曝光采样中重新分配或复制整条轨迹。
    pub fn points(self) -> impl Iterator<Item = P> + 'a {
        let path = self.note.path.as_slice();
        let last = path.len() - 1;
        let [from, to] = self
            .extent
            .map(|x| f32::from(x) / f32::from(u16::MAX) * last as f32);
        let sample = |x: f32| {
            let i = x as usize;
            path[i].lerp(path[(i + 1).min(last)], x.fract())
        };
        let begin = (from as usize + 1).min(path.len());
        let end = (to.ceil() as usize).max(begin);
        std::iter::once(sample(from))
            .chain(path[begin..end].iter().copied())
            .chain(std::iter::once(sample(to)))
    }
}

impl Frame<'_> {
    pub(super) fn slider(
        &self,
        out: &mut impl Surface,
        n: &Note,
        index: usize,
        hex: u32,
        v: Visibility,
    ) {
        let cfg = self.skin.map(|s| &s.settings);
        let r = self.mods.radius(self.chart.cs);
        let border = cfg.and_then(|s| s.slider_border).unwrap_or(0xdce6ff);
        let track = cfg.and_then(|s| s.slider_track).unwrap_or_else(|| {
            if cfg.is_some() {
                (hex & 0xfcfcfc) >> 2
            } else {
                0x262339
            }
        });
        let head = self
            .judgements
            .and_then(|j| j.first_event(index))
            .filter(|e| e.part == Part::Head)
            .map_or(n.start, |e| e.ms);
        let spans = n.spans.max(1);
        let duration = (n.end - n.start).max(1.) / spans as f32;
        let draw_ms = self.snake_time(n, index, head, duration);
        let armed = !self.look.live || self.ms >= head;
        let extent = if !armed && self.ms >= n.start {
            FULL
        } else {
            extent(
                draw_ms,
                n,
                self.mods.approach(self.chart.ar).trunc(),
                self.look,
            )
        };
        if v.body > 0. && extent[0] < extent[1] {
            out.slider_body(Body {
                note: n,
                index,
                radius: r * f32::from(self.look.slider_width) / 100.,
                border,
                track,
                width: 2.8 * f32::from(self.look.slider_border) / 100.,
                alpha: v.body,
                light: self.look.slider_light,
                extent,
            });
        }
        let age = (self.ms - n.start).max(0.);
        let span = ((age / duration) as i32).min(spans - 1);
        let reverse = span % 2 == 1;
        let extending = self.ms < n.start && extent[1] != u16::MAX;
        let end = if extending {
            n.at(n.start + f32::from(extent[1]) / f32::from(u16::MAX) * duration)
        } else if reverse {
            n.pos
        } else {
            *n.path.last().unwrap_or(&n.pos)
        }
        .flip(self.mods);
        let scale = r / 64.;
        if self.look.slider_end && v.tail > 0. && extent[0] < extent[1] {
            let (base, overlay) = CirclePart::Tail.layers(self.skin);
            if !out.sprite(base, end, age, scale, tint(hex, v.tail)) {
                out.disc(end, r * 0.72, 1.6, hex, v.tail * 0.8);
            }
            out.sprite(overlay, end, age, scale, tint(WHITE, v.tail));
        }
        let a = v.fade;
        if self.look.reverse_arrows && !extending && span < spans - 1 && n.path.len() > 1 {
            let edge = if reverse { 1 } else { n.path.len() - 2 };
            let p = n.path[edge].flip(self.mods);
            let angle = (p.1 - end.1).atan2(p.0 - end.0);
            let pulse = 1. + 0.07 * (self.ms * 0.019).cos();
            if !out.sprite(
                "reversearrow",
                end,
                age,
                scale * pulse,
                SpriteStyle {
                    radians: angle,
                    ..tint(WHITE, a)
                },
            ) {
                out.arrow(end, r * pulse, angle, a);
            }
        }
        if self.look.slider_ticks
            && let Some(j) = self.judgements
        {
            let from = j.events.partition_point(|e| e.ms <= self.ms);
            let until = n.start
                + (span as f32
                    + if extending {
                        f32::from(extent[1]) / f32::from(u16::MAX)
                    } else {
                        1.
                    })
                    * duration;
            for e in j.events[from..]
                .iter()
                .take(512)
                .take_while(|e| e.ms <= until)
            {
                if out.exhausted() {
                    break;
                }
                if e.object == index
                    && e.part == Part::Tick
                    && !out.sprite("sliderscorepoint", e.pos, age, scale, tint(WHITE, v.body))
                {
                    out.disc(e.pos, r * 0.102, 0., WHITE, v.body * 0.74);
                }
            }
        }
        if self.ms < n.start || (!armed && self.look.snake_out) {
            return;
        }
        // 部分皮肤的跟随圈带实色内纹。实况方案把它放在球上方，默认预览保持原顺序。
        let follow = self.look.slider_follow && armed;
        if follow && (!self.look.live || self.ms > n.end) {
            self.draw_follower(out, n, index, head, a);
        }
        if self.ms > n.end {
            return;
        }
        let ball = n
            .at(if spans % 2 == 1 { draw_ms } else { self.ms })
            .flip(self.mods);
        let delta = (duration * 0.01).clamp(0.1, 4.);
        let before = n.at(self.ms - delta).flip(self.mods);
        let after = n.at(self.ms + delta).flip(self.mods);
        let sign = if reverse { -1. } else { 1. };
        let angle = ((after.1 - before.1) * sign).atan2((after.0 - before.0) * sign);
        let color = if cfg.is_some_and(|c| c.ball_tint) {
            hex
        } else {
            WHITE
        };
        let style = SpriteStyle {
            radians: angle,
            flip_x: reverse && cfg.is_none_or(|c| c.ball_flip),
            ..tint(color, a)
        };
        if !out.sprite("sliderb", ball, age, scale, style) {
            let ball_color = cfg.and_then(|c| c.slider_ball).unwrap_or(hex);
            if !out.sprite("sliderb-nd", ball, age, scale, tint(ball_color, a)) {
                out.disc(ball, r * 0.81, 0., ball_color, a);
                out.disc(ball, r * 0.81, 2.4, WHITE, a);
            }
            out.sprite(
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
        if follow && self.look.live {
            self.draw_follower(out, n, index, head, a);
        }
    }

    fn draw_follower(&self, out: &mut impl Surface, n: &Note, index: usize, head: f32, a: f32) {
        let age = self.ms - n.start;
        let r = self.mods.radius(self.chart.cs);
        let scale = r / 64.;
        let pose = if self.look.follow_transition {
            let span = self
                .judgements
                .map_or(Some((n.start, n.end)), |j| j.last_tracking(index, self.ms));
            span.and_then(|(start, end)| {
                if self.look.live {
                    let (size, alpha) = self.live_follower(n, index, head, (start, end))?;
                    return Some((self.ms.min(n.end), size, alpha * a));
                }
                let stop = end.min(n.end);
                let (size, opacity) = follow_pose(self.ms, start, stop)?;
                Some((self.ms.min(stop), size, opacity))
            })
        } else {
            (self.ms <= n.end && self.judgements.is_none_or(|j| j.tracking(index, self.ms)))
                .then_some((self.ms, 1., a))
        };
        if let Some((ms, size, opacity)) = pose {
            let center = n.at(ms).flip(self.mods);
            if !out.sprite(
                "sliderfollowcircle",
                center,
                age,
                scale * size,
                tint(WHITE, opacity),
            ) {
                out.disc(center, r * 1.65 * size, 2., WHITE, opacity * 0.72);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::follow_pose;

    #[test]
    fn follow_circle_enters_then_fades_at_last_tracking_point() {
        assert_eq!(follow_pose(99., 100., 300.), None);
        let open = follow_pose(110., 100., 300.).unwrap();
        let full = follow_pose(250., 100., 300.).unwrap();
        assert!(open.0 < full.0 && open.1 < full.1);
        assert_eq!(full, (1., 1.));
        assert_eq!(follow_pose(300., 100., 300.), Some(full));
        let tail = follow_pose(370., 100., 300.).unwrap();
        assert!(tail.0 < full.0 && tail.1 < full.1);
        assert_eq!(follow_pose(480., 100., 300.), None);
        assert_eq!(follow_pose(100., 100., 100.), None);
        assert_eq!(follow_pose(110., 100., 300.), Some(open));
    }
}
