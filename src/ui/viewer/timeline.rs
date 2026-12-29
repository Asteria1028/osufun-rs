//! 谱面预览和回放共用时间轴。拖动时先改变画布上的时刻，松开时才让播放器跳转。
//! 时间提示只保存指针位置，不持有谱面、录像或窗口的强引用。
use super::*;
use crate::preview::recording::ReplayTrack;
use crate::studio::EventTarget;

#[derive(IntoElement)]
struct Pointer {
    area: Rc<Cell<Bounds<Pixels>>>,
    duration: f32,
}

#[derive(PartialEq)]
struct Target {
    x: f32,
    width: f32,
    ms: f32,
}

fn target(area: Bounds<Pixels>, position: Pixels, duration: f32) -> Target {
    let width = f32::from(area.size.width).max(1.);
    let x = f32::from(position - area.left()).clamp(0., width);
    Target {
        x,
        width,
        ms: x / width * duration,
    }
}

#[derive(Default)]
struct Hint(Option<Target>);

impl Render for Hint {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let layer = div().absolute().inset_0();
        let Some(Target { x, width, ms }) = self.0 else {
            return layer;
        };
        let label = if ms >= 3_600_000. { 100. } else { 82. };
        let left = (x - label * 0.5).clamp(0., (width - label).max(0.));
        layer
            .child(
                div()
                    .absolute()
                    .left(px(x))
                    .top_0()
                    .bottom_0()
                    .w(px(1.))
                    .bg(rgb(INK).opacity(0.58)),
            )
            .child(
                row()
                    .id("timeline-time")
                    .absolute()
                    .bottom(px(48.))
                    .left(px(left))
                    .w(px(label))
                    .justify_center()
                    .h(px(26.))
                    .rounded(px(7.))
                    .bg(rgb(RAISED))
                    .border_1()
                    .border_color(rgb(HOVER))
                    .shadow_md()
                    .child(strong(timestamp(ms), 12., INK))
                    .test_support(),
            )
    }
}

impl RenderOnce for Pointer {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        // 暂停时移动指针只通知提示层。不要再次采样回放、重绘滑条或唤醒视频解码器。
        let hint = window.use_keyed_state("timeline-hint", cx, |_, _| Hint::default());
        let leave = hint.clone();
        div()
            .id("timeline-pointer")
            .absolute()
            .inset_0()
            .child(hint.clone())
            .on_mouse_move(move |event, _, cx| {
                let next = Some(target(self.area.get(), event.position.x, self.duration));
                if hint.read(cx).0 != next {
                    hint.update(cx, |h, cx| {
                        h.0 = next;
                        cx.notify()
                    });
                }
            })
            .on_hover(move |over, _, cx| {
                if !over && leave.read(cx).0.is_some() {
                    leave.update(cx, |h, cx| {
                        h.0 = None;
                        cx.notify()
                    });
                }
            })
    }
}

pub(super) fn timeline(
    view: &Playback,
    position: f32,
    cx: &mut Context<Playback>,
) -> Stateful<Div> {
    let p = &view.player;
    let chart = p.media.chart.clone();
    let duration = chart.duration.max(1.);
    let replay = p.replay.is_some();
    let event = view.event_target();
    let filtered = matches!(event, EventTarget::Filtered);
    let comparing = matches!(event, EventTarget::Difference);
    let mistakes = if comparing {
        view.comparison.as_ref().map(|c| c.markers())
    } else if filtered {
        view.review
            .data
            .as_ref()
            .map(|d| d.markers(view.review.filter))
    } else {
        p.replay.as_ref().map(|track| track.mistakes.clone())
    };
    let progress = (position / duration).clamp(0., 1.);
    let counted = p
        .replay
        .as_ref()
        .and_then(ReplayTrack::end_marker)
        .filter(|end| *end < duration)
        .map(|end| (end / duration).clamp(0., 1.));
    let a = p.loop_start.map(|ms| ms / duration);
    let b = p.loop_end.map(|ms| ms / duration);
    let area = view.timeline_bounds.clone();
    let pointer = Pointer {
        area: area.clone(),
        duration,
    };
    let finish = || {
        cx.listener(move |s, e: &MouseUpEvent, _, cx| {
            if !s.review.dragging && s.scrub.take().is_some() {
                let at = target(s.timeline_bounds.get(), e.position.x, duration);
                s.player.seek(at.ms);
                if replay {
                    s.review.center(s.player.position(), duration);
                }
                cx.notify();
            }
        })
    };

    div()
        .id(if replay {
            "replay-timeline"
        } else {
            "timeline"
        })
        .relative()
        .min_w_0()
        .flex_1()
        .h(px(if replay { 46. } else { 44. }))
        .cursor_pointer()
        .child(
            canvas(
                move |bounds, _, _| {
                    area.set(bounds);
                },
                move |bounds, _, w, _| {
                    let at = |frac: f32| bounds.left() + bounds.size.width * frac;
                    let step = bounds.size.width / chart.density.len().max(1) as f32;
                    if let (Some(start), Some(end)) = (a, b) {
                        w.paint_quad(fill(
                            Bounds::new(
                                point(at(start), bounds.top()),
                                size(at(end) - at(start), bounds.size.height),
                            ),
                            rgb(MINT).opacity(0.11),
                        ));
                    }
                    for (i, &level) in chart.density.iter().enumerate() {
                        let h = px(4. + level * 30.);
                        let x = bounds.left() + step * i as f32;
                        let rect = Bounds::new(
                            point(x, bounds.center().y - h / 2.),
                            size((step - px(1.2)).max(px(1.)), h),
                        );
                        w.paint_quad(quad(
                            rect,
                            px(1.6),
                            rgb(if x < at(progress) { PINK } else { 0x484c61 }),
                            px(0.),
                            transparent_black(),
                            BorderStyle::default(),
                        ));
                    }
                    if let Some(frac) = counted {
                        let x = at(frac);
                        w.paint_quad(fill(
                            Bounds::new(
                                point(x, bounds.top()),
                                size((bounds.right() - x).max(px(0.)), bounds.size.height),
                            ),
                            rgba(0x090b1890),
                        ));
                        w.paint_quad(fill(
                            Bounds::new(
                                point(x - px(1.), bounds.top()),
                                size(px(2.), bounds.size.height),
                            ),
                            rgb(MINT),
                        ));
                    }
                    for &t in mistakes.as_deref().unwrap_or_default() {
                        w.paint_quad(fill(
                            Bounds::new(
                                point(at(t) - px(1.), bounds.bottom() - px(5.)),
                                size(px(2.), px(5.)),
                            ),
                            rgb(if comparing { BLUE } else { GOLD }),
                        ));
                    }
                    for (frac, tint) in [(a, MINT), (b, GOLD), (Some(progress), INK)] {
                        if let Some(frac) = frac {
                            let pt = point(at(frac) - px(1.), bounds.top());
                            w.paint_quad(fill(
                                Bounds::new(pt, size(px(2.), bounds.size.height)),
                                rgb(tint),
                            ));
                            w.paint_quad(fill(
                                Bounds::new(pt - point(px(2.), px(0.)), size(px(6.), px(4.))),
                                rgb(tint),
                            ));
                        }
                    }
                },
            )
            .size_full(),
        )
        .child(pointer)
        .on_mouse_down(
            MouseButton::Left,
            cx.listener({
                move |s, e: &MouseDownEvent, w, cx| {
                    w.focus(&s.focus, cx);
                    let area = s.timeline_bounds.get();
                    let Target { ms, width, .. } = target(area, e.position.x, duration);
                    // 只把最下方的失误或差异标记当作循环入口，密度柱仍可精确拖动。
                    s.review.dragging = false;
                    let radius = 4. * duration / width;
                    let marker = replay && area.bottom() - e.position.y <= px(8.);
                    if marker
                        && comparing
                        && let Some(i) = s.comparison.as_ref().and_then(|c| c.nearest(ms, radius))
                    {
                        s.locate_difference(i, true, cx);
                    } else if marker
                        && filtered
                        && let Some(t) = s
                            .player
                            .replay
                            .as_ref()
                            .and_then(|track| s.review.nearest(track, ms, radius))
                    {
                        s.scrub = None;
                        s.review.center(t, duration);
                        s.player.review_at(t);
                    } else if marker
                        && !filtered
                        && !comparing
                        && let Some(i) = s.player.nearest_mistake(ms, radius)
                    {
                        s.scrub = None;
                        s.player.review_mistake(i);
                    } else {
                        s.scrub = Some(ms);
                    }
                    cx.notify();
                }
            }),
        )
        .on_mouse_move(cx.listener({
            move |s, e: &MouseMoveEvent, _, cx| {
                if s.scrub.is_some() && !s.review.dragging {
                    s.scrub = e
                        .dragging()
                        .then(|| target(s.timeline_bounds.get(), e.position.x, duration).ms);
                    cx.notify();
                }
            }
        }))
        .on_mouse_up(MouseButton::Left, finish())
        .on_mouse_up_out(MouseButton::Left, finish())
}
