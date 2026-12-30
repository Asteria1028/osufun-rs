//! GPUI 只负责描边，轨迹、颜色和出现时机由标准模式帧统一决定。
use super::*;

impl Painter<'_> {
    pub(super) fn path_body(&mut self, body: Body<'_>) {
        let Body {
            radius: r,
            border,
            width,
            track,
            alpha: a,
            ..
        } = body;
        for (rad, fill) in [(r, color(border, 0.81 * a)), (r - width, color(track, a))] {
            if rad <= 0. {
                continue;
            }
            let mut path = PathBuilder::stroke(px(rad * 2. * self.field.scale));
            if let PathStyle::Stroke(opts) = &mut path.style {
                opts.line_join = LineJoin::Round;
                opts.line_cap = LineCap::Round;
            }
            let mut points = body.points();
            path.move_to(self.field.point(points.next().unwrap().flip(self.mods)));
            for p in points {
                path.line_to(self.field.point(p.flip(self.mods)))
            }
            if let Ok(path) = path.build() {
                self.win.paint_path(path, fill)
            }
        }
    }
}
