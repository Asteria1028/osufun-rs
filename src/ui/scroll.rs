//! 普通列表和虚拟列表共用的平滑滚动。滚动句柄记录当前显示位置，
//! 动画目标单独保存在 Motion 中，保证滚动条、布局和预取使用同一坐标。
use super::*;
use crate::{preferences::Scrolling, studio::Playback};
use gpui_kit::component::scroll::{Scrollbar, ScrollbarHandle, ScrollbarMode};
use std::{cell::Cell, rc::Rc, time::Instant};

const TRACK_WIDTH: f32 = 14.;
/// 滚动条覆盖在视口上层。列表行的右边距需留出整条命中区和 2 像素间隔，
/// 只避开默认的细滑块，悬停时仍会盖住卡片边缘或挡住按钮。
pub(super) const GUTTER: f32 = TRACK_WIDTH + 2.;

impl Studio {
    pub(super) fn scroll_frame(
        &self,
        id: &'static str,
        handle: &(impl ScrollbarHandle + Clone),
        viewport: impl IntoElement,
    ) -> Div {
        frame(id, handle, viewport, self.library.settings.scroll, None)
    }
}

impl Playback {
    pub(super) fn scroll_frame(
        &self,
        id: &'static str,
        handle: &(impl ScrollbarHandle + Clone),
        viewport: impl IntoElement,
        cx: &App,
    ) -> Div {
        let settings = self
            .owner
            .upgrade()
            .map(|s| s.read(cx).library.settings.scroll)
            .unwrap_or_default();
        frame(id, handle, viewport, settings, None)
    }
}

// 滚动条和内容区是同级元素，否则拖动时滑块也会跟着列表内容一起移动，被视口裁掉。
fn with_scrollbar(
    id: &'static str,
    handle: &(impl ScrollbarHandle + Clone),
    viewport: impl IntoElement,
) -> Div {
    div()
        .relative()
        .flex_1()
        .min_h_0()
        .min_w_0()
        .overflow_hidden()
        .child(viewport)
        .child(
            Scrollbar::vertical(handle)
                .id(id)
                .mode(ScrollbarMode::Always)
                .styles(|s| {
                    s.track(|t| {
                        t.width(px(TRACK_WIDTH))
                            .bg(transparent_black())
                            .border_color(transparent_black())
                    })
                    .track_hover(|t| t.bg(transparent_black()))
                    .track_active(|t| t.bg(transparent_black()))
                    .thumb(|t| {
                        t.bg(rgb(0x56596e))
                            .width(px(6.))
                            .radius(px(5.))
                            .min_length(px(38.))
                    })
                    .thumb_hover(|t| t.bg(rgb(0x959ab0)).width(px(9.)))
                    .thumb_active(|t| t.bg(rgb(PINK)).width(px(9.)))
                }),
        )
}

pub(super) fn frame(
    id: &'static str,
    handle: &(impl ScrollbarHandle + Clone),
    child: impl IntoElement,
    settings: Scrolling,
    destination: Option<Pixels>,
) -> Div {
    with_scrollbar(
        id,
        handle,
        Viewport {
            id,
            handle: Rc::new(handle.clone()),
            child: child.into_any_element(),
            settings,
            destination,
        },
    )
}

#[derive(Clone, Copy)]
struct Motion {
    start: Instant,
    from: f32,
    target: f32,
    last: f32,
    stretch: f32,
    duration: Duration,
    programmatic: bool,
}

impl Motion {
    fn new(now: Instant, y: f32, target: f32, settings: Scrolling) -> Self {
        Self {
            start: now,
            from: y,
            target,
            last: y,
            duration: Duration::from_millis(settings.duration_ms.into()),
            stretch: 0.,
            programmatic: false,
        }
    }

    // Same-direction ticks preserve all remaining distance. A direction
    // change or a wheel tick during a jump starts at the displayed position.
    fn wheel(
        previous: Option<Self>,
        now: Instant,
        y: f32,
        delta: f32,
        max: f32,
        settings: Scrolling,
    ) -> Self {
        let continuing =
            previous.filter(|m| m.last == y && !m.programmatic && (m.target - y) * delta > 0.);
        let base = continuing.map_or(y, |m| m.target);
        let wanted = base + delta * f32::from(settings.speed_percent) / 100.;
        let target = wanted.clamp(-max, 0.);
        // A burst at the edge should produce one rebound, not restart it on every tick.
        if let Some(m) = previous
            && m.last == y
            && m.target == target
            && m.stretch * delta > 0.
            && now.saturating_duration_since(m.start) < m.duration
        {
            return m;
        }
        // Account for time between packets even if several arrive in one frame.
        let from = continuing.map_or(y, |m| m.sample(now).0);
        let mut next = Self::new(now, from, target, settings);
        next.last = y;
        if settings.bounce {
            next.stretch = ((wanted - target) * 0.25).clamp(-22., 22.);
        }
        next
    }

    fn sample(&self, now: Instant) -> (f32, f32) {
        let t = (now.saturating_duration_since(self.start).as_secs_f32()
            / self.duration.as_secs_f32())
        .min(1.);
        let y = self.target + (self.from - self.target) * (1. - t).powi(3);
        // Up to the edge, move the real list and thumb together. Only the
        // overshoot is a visual displacement inside the clipped viewport.
        let painted = y + self.stretch * 4. * t * (1. - t);
        let logical = if self.stretch > 0. {
            painted.min(self.target)
        } else if self.stretch < 0. {
            painted.max(self.target)
        } else {
            y
        };
        (logical, painted - logical)
    }
}

type State = Rc<Cell<Option<Motion>>>;

struct Viewport {
    id: &'static str,
    handle: Rc<dyn ScrollbarHandle>,
    child: AnyElement,
    settings: Scrolling,
    destination: Option<Pixels>,
}

fn extent(handle: &dyn ScrollbarHandle) -> f32 {
    f32::from(handle.content_size().height - handle.viewport_bounds().size.height).max(0.)
}

impl Viewport {
    fn step(&self, state: &State, window: &mut Window, cx: &App) -> f32 {
        let mut motion = if let Some(target) = self.destination {
            state.set(None);
            let y = f32::from(self.handle.offset().y);
            Motion {
                programmatic: true,
                ..Motion::new(
                    cx.background_executor().now(),
                    y,
                    f32::from(target),
                    self.settings,
                )
            }
        } else if let Some(m) = state.take() {
            m
        } else {
            return 0.;
        };
        let now = cx.background_executor().now();
        let mut offset = self.handle.offset();
        let y = f32::from(offset.y);
        let max = extent(self.handle.as_ref());
        // A replaced handle, resize, drag or keyboard jump takes precedence.
        motion.target = motion.target.clamp(-max, 0.);
        if max <= 0. || motion.last != y || (motion.programmatic && y == motion.target) {
            return 0.;
        }
        if motion.stretch < 0. && motion.target > -max {
            // Infinite scrolling appended rows while the old bottom was visible.
            motion.stretch = 0.;
        }
        let running = self.settings.smooth
            && !cx.reduce_motion()
            && now.saturating_duration_since(motion.start) < motion.duration;
        let (next, stretch) = if running {
            motion.sample(now)
        } else {
            (motion.target, 0.)
        };
        motion.last = next.clamp(-max, 0.);
        offset.y = px(motion.last);
        self.handle.set_offset(offset);
        if running {
            state.set(Some(motion));
            window.request_animation_frame();
        }
        stretch
    }
}

impl Element for Viewport {
    type RequestLayoutState = ();
    type PrepaintState = State;

    fn id(&self) -> Option<ElementId> {
        Some((self.id, 0usize).into())
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }
    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> State {
        let state = window.with_element_state(id.unwrap(), |state: Option<State>, _| {
            let state = state.unwrap_or_default();
            (state.clone(), state)
        });
        let stretch = self.step(&state, window, cx);
        window.with_element_offset(point(px(0.), px(stretch)), |w| self.child.prepaint(w, cx));
        state
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        state: &mut State,
        window: &mut Window,
        cx: &mut App,
    ) {
        let settings = self.settings;
        let handle = self.handle.clone();
        let view = window.current_view();
        let cancel = state.clone();
        window.on_mouse_event(move |event: &MouseDownEvent, phase, _, cx| {
            if phase == DispatchPhase::Capture
                && bounds.contains(&event.position)
                && cancel.take().is_some()
            {
                cx.notify(view);
            }
        });
        // 捕获阶段记下原位置，冒泡阶段再读子元素实际接受的位移。
        // 这样内嵌输入框先处理滚轮，外层只平滑列表真正发生的滚动。
        let state = state.clone();
        let mut before = px(0.);
        window.on_mouse_event(move |event: &ScrollEvent, phase, _, cx| {
            if phase == DispatchPhase::Capture {
                before = handle.offset().y;
                if event.delta.precise()
                    && bounds.contains(&event.position)
                    && state.take().is_some()
                {
                    cx.notify(view);
                }
                return;
            }
            let mut offset = handle.offset();
            if event.delta.precise() || offset.y == before {
                return;
            }
            let max = extent(handle.as_ref());
            if max <= 0. {
                return;
            }
            let motion = Motion::wheel(
                state.take(),
                cx.background_executor().now(),
                f32::from(before),
                f32::from(offset.y - before),
                max,
                settings,
            );
            if settings.smooth && !cx.reduce_motion() {
                offset.y = before;
                if motion.target != motion.last || motion.stretch != 0. {
                    state.set(Some(motion));
                }
            } else {
                offset.y = px(motion.target);
            }
            handle.set_offset(offset);
            cx.stop_propagation();
            cx.notify(view);
        });
        self.child.paint(window, cx);
    }
}

#[cfg(all(test, feature = "ui-tests"))]
mod tests;
