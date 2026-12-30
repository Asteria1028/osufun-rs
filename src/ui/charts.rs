//! 纯绘制组件，调用者决定什么时候更新数据以及是否播放过渡动画。
use super::*;

/// 画圆时拆成两段弧，避免 100% 的首尾同点导致整条弧消失。
pub(super) fn arc(value: f32, color: u32, light: f32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |b, _, w, _| {
            let fraction = value.clamp(0., 1.);
            if !fraction.is_finite() || fraction < 0.001 {
                return;
            }
            let mid = b.center();
            let radius = b.size.width * 0.5 - px(2.);
            if radius <= px(0.) {
                return;
            }
            let radii = point(radius, radius);
            let mut path = PathBuilder::stroke(px(3.));
            let top = point(mid.x, mid.y - radius);
            path.move_to(top);
            if fraction > 0.5 {
                path.arc_to(radii, px(0.), false, true, point(mid.x, mid.y + radius));
            }
            let (sin, cos) = (std::f32::consts::TAU * fraction).sin_cos();
            let end = if fraction >= 1. {
                top
            } else {
                point(mid.x + radius * sin, mid.y - radius * cos)
            };
            path.arc_to(radii, px(0.), false, true, end);
            if let Ok(path) = path.build() {
                w.paint_path(path, rgb(color));
                // 亮点沿同一条弧移动，复用倒计时和准确率的已有刷新节奏。
                if light > 0. && fraction < 1. {
                    for (r, alpha) in [(7., 0.13), (4.5, 0.36), (2.4, 1.)] {
                        let radius = px(r);
                        let bounds = Bounds::new(
                            end - point(radius, radius),
                            size(radius * 2., radius * 2.),
                        );
                        let tint = if r < 3. { 0xffffff } else { color };
                        w.paint_quad(quad(
                            bounds,
                            radius,
                            rgb(tint).opacity(alpha * light),
                            px(0.),
                            transparent_black(),
                            BorderStyle::default(),
                        ));
                    }
                }
            }
        },
    )
    .size_full()
}

/// 普通数值和含空档的序列共用折线图，空档不插值，也不为包一层 Option 复制整条曲线。
pub(super) fn line_plot<T: Copy + Into<Option<f32>> + 'static>(
    values: Vec<T>,
    samples: usize,
    max: f32,
    hex: u32,
) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, win, _| {
            let pos = |x: f32, y: f32| {
                bounds.origin + point(bounds.size.width * x, bounds.size.height * y)
            };
            for i in 0..=4 {
                let mut rule = PathBuilder::stroke(px(1.));
                let y = i as f32 / 4.;
                rule.move_to(pos(0., y));
                rule.line_to(pos(1., y));
                if let Ok(path) = rule.build() {
                    win.paint_path(path, rgba(0xffffff12));
                }
            }
            let mut start = 0;
            for run in values.split(|v| (*v).into().is_none()) {
                if run.is_empty() {
                    start += 1;
                    continue;
                }
                let x = |i: usize| i as f32 / samples.saturating_sub(1).max(1) as f32;
                let points = run
                    .iter()
                    .copied()
                    .filter_map(Into::into)
                    .enumerate()
                    .map(|(i, value)| pos(x(start + i), 1. - (value / max.max(1.)).clamp(0., 1.)));
                let mut fill = PathBuilder::fill();
                let mut stroke = PathBuilder::stroke(px(2.5));
                let mut last = None;
                for pt in points {
                    if last.is_none() {
                        fill.move_to(point(pt.x, bounds.bottom()));
                        stroke.move_to(pt);
                    } else {
                        stroke.line_to(pt);
                    }
                    fill.line_to(pt);
                    last = Some(pt);
                }
                if let Some(p) = last {
                    if run.len() == 1 {
                        stroke.line_to(point(p.x + px(1.), p.y))
                    }
                    fill.line_to(point(p.x, bounds.bottom()));
                    fill.close();
                    if let Ok(path) = fill.build() {
                        win.paint_path(
                            path,
                            linear_gradient(
                                180.,
                                linear_color_stop(rgb(hex).opacity(0.32), 0.),
                                linear_color_stop(rgb(hex).opacity(0.024), 1.),
                            ),
                        )
                    }
                    if let Ok(path) = stroke.build() {
                        win.paint_path(path, rgb(hex))
                    }
                }
                start += run.len() + 1;
            }
        },
    )
    .size_full()
}
