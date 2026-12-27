use super::{Motion, Scrolling, frame};
use gpui_kit::{
    App, AppContext, Context, InteractiveElement, IntoElement, ParentElement, PlatformInput,
    Render, ScrollDelta, ScrollEvent, ScrollHandle, StatefulInteractiveElement, Styled,
    TestAppContext, TouchPhase, UniformListScrollHandle, Window, div, point, px, size,
    test::TestWindowExt, uniform_list,
};
use std::time::{Duration, Instant};

#[test]
fn wheel_preserves_distance_and_reverses_from_displayed_position() {
    let now = Instant::now();
    let settings = Scrolling::default();
    let mut m = Motion::wheel(None, now, 0., -60., 500., settings);
    assert_eq!(m.target, -60.);
    let half = now + m.duration / 2;
    assert_eq!(m.sample(half), (-52.5, 0.));
    m.last = m.sample(half).0;
    let down = Motion::wheel(Some(m), half, m.last, -60., 500., settings);
    assert_eq!(down.target, -120.);
    let up = Motion::wheel(Some(down), half, m.last, 20., 500., settings);
    assert_eq!(up.target, -32.5);
    assert_eq!(up.sample(half + up.duration), (-32.5, 0.));
}

#[test]
fn optional_bounce_never_moves_the_handle_past_an_edge() {
    let now = Instant::now();
    let settings = Scrolling {
        bounce: true,
        ..Default::default()
    };
    for (y, delta) in [(0., 500.), (-400., -500.)] {
        let m = Motion::wheel(None, now, y, delta, 400., settings);
        let (mid, stretch) = m.sample(now + m.duration / 2);
        assert_eq!(mid, y);
        assert!(stretch * delta > 0. && stretch.abs() <= 22.);
        let repeated = Motion::wheel(Some(m), now + m.duration / 2, y, delta, 400., settings);
        assert_eq!(repeated.start, m.start);
        assert_eq!(repeated.sample(now + m.duration), (y, 0.));
    }
}

#[derive(Default)]
struct Panes {
    page: ScrollHandle,
    list: UniformListScrollHandle,
    settings: Scrolling,
    top: bool,
}

impl Render for Panes {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page = div()
            .id("text")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.page)
            .child(
                div()
                    .h(px(1200.))
                    .flex_shrink_0()
                    .child(div().h(px(30.)).on_scroll(|_, _, cx| cx.stop_propagation())),
            );
        let list = uniform_list(
            "rows",
            200,
            cx.processor(|_, range: std::ops::Range<usize>, _, _| {
                range.map(|_| div().h(px(30.))).collect::<Vec<_>>()
            }),
        )
        .size_full()
        .track_scroll(&self.list);
        div()
            .size_full()
            .flex()
            .line_height(px(20.))
            .child(frame("page", &self.page, page, self.settings, None))
            .child(frame(
                "list",
                &self.list,
                list,
                self.settings,
                std::mem::take(&mut self.top).then_some(px(0.)),
            ))
    }
}

fn scroll(w: &mut Window, cx: &mut App, x: f32, y: f32, delta: ScrollDelta) {
    w.dispatch_event(
        PlatformInput::Scroll(ScrollEvent {
            position: point(px(x), px(y)),
            delta,
            touch_phase: TouchPhase::Moved,
            ..Default::default()
        }),
        cx,
    );
}
fn lines(n: f32) -> ScrollDelta {
    ScrollDelta::Lines(point(0., n))
}

#[gpui_kit::test]
fn cover_and_tint_keep_the_same_edges_while_scrolling(cx: &mut TestAppContext) {
    use gpui_kit::*;
    use std::sync::Arc;
    struct Banner(ScrollHandle, Arc<RenderImage>);
    impl Render for Banner {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let art = super::super::cover_image(self.1.clone(), 15., 15.)
                .id("artwork")
                .test_support();
            div()
                .id("scores")
                .size_full()
                .overflow_y_scroll()
                .track_scroll(&self.0)
                .child(
                    div().h(px(1200.)).child(
                        div()
                            .h(px(171.))
                            .relative()
                            .rounded(px(15.))
                            .overflow_hidden()
                            .child(
                                div()
                                    .absolute()
                                    .inset_0()
                                    .overflow_hidden()
                                    .child(super::super::fade("reveal", art)),
                            )
                            .child(div().id("tint").absolute().inset_0().test_support()),
                    ),
                )
        }
    }
    cx.update(gpui_kit::init);
    let scroll = ScrollHandle::new();
    let window = cx.open_window(size(px(857.), px(480.)), |_, _| {
        Banner(
            scroll.clone(),
            Arc::new(RenderImage::new(vec![::image::Frame::new(
                ::image::RgbaImage::from_pixel(320, 80, ::image::Rgba([245, 32, 255, 255])),
            )])),
        )
    });
    cx.update_window(window.into(), |_, w, cx| {
        for scale in [1., 1.25, 1.5, 1.75, 2.] {
            w.set_scale_factor(scale);
            w.render_frame(cx);
            for offset in [0., 1., 4., 11., 13.5, 17., 17.125, 17.5, 17.875] {
                scroll.set_offset(point(px(0.), px(-offset)));
                w.refresh();
                w.render_frame(cx);
                let art = w.find("artwork").bounds();
                assert_eq!(art, w.find("tint").bounds(), "缩放 {scale}，滚动 {offset}");
                assert!(art.top() <= px(0.5 - offset) && art.size.height > px(160.));
            }
        }
        w.remove_window();
    })
    .unwrap();
}

#[gpui_kit::test]
fn frame_timing_virtual_list_and_native_input(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let h = cx.open_window(size(px(800.), px(300.)), |_, _| Panes::default());
    let tick = |cx: &mut TestAppContext, ms| {
        cx.executor().advance_clock(Duration::from_millis(ms));
        cx.update_window(h.into(), |_, w, cx| {
            w.simulate_next_frame(cx);
            w.render_frame(cx);
        })
        .unwrap();
    };
    tick(cx, 0);
    let (page, list) = h
        .update(cx, |s, w, cx| {
            assert_eq!(s.page.max_offset().y, px(900.));
            scroll(w, cx, 120., 10., lines(-3.)); // nested input consumes it
            scroll(w, cx, 120., 100., lines(-3.));
            scroll(w, cx, 620., 100., lines(-3.));
            scroll(w, cx, 620., 100., lines(-3.));
            (s.page.clone(), s.list.0.borrow().base_handle.clone())
        })
        .unwrap();
    assert_eq!(page.offset().y, px(0.));
    assert_eq!(list.offset().y, px(0.));
    let half_ms = u64::from(Scrolling::default().duration_ms) / 2;
    tick(cx, half_ms);
    assert_eq!(page.offset().y, px(-52.5));
    assert_eq!(list.offset().y, px(-105.));
    h.update(cx, |s, w, cx| {
        scroll(
            w,
            cx,
            120.,
            100.,
            ScrollDelta::Pixels(point(px(0.), px(-9.))),
        );
        s.top = true;
        cx.notify();
    })
    .unwrap();
    tick(cx, 0);
    assert_eq!(page.offset().y, px(-61.5));
    tick(cx, half_ms);
    assert!(list.offset().y < px(0.) && list.offset().y > px(-105.));
    tick(cx, half_ms);
    assert_eq!(list.offset().y, px(0.));
    assert_eq!(page.offset().y, px(-61.5));
    h.update(cx, |_, w, _| w.remove_window()).unwrap();
}

#[gpui_kit::test]
fn scrollbar_drag_and_reduced_motion(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let h = cx.open_window(size(px(800.), px(300.)), |_, _| Panes::default());
    let page = h.update(cx, |s, _, _| s.page.clone()).unwrap();
    let dragged = cx
        .update_window(h.into(), |_, w, cx| {
            w.render_frame(cx);
            scroll(w, cx, 100., 90., lines(-8.));
            w.drag(point(px(394.), px(20.)), point(px(394.), px(130.)), cx);
            w.render_frame(cx);
            let dragged = page.offset().y;
            assert!(dragged < px(-200.), "expected drag, got {dragged:?}");
            dragged
        })
        .unwrap();
    cx.executor().advance_clock(Duration::from_millis(220));
    cx.update_window(h.into(), |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(page.offset().y, dragged);
        cx.set_reduce_motion(true);
        scroll(w, cx, 100., 100., lines(-1.));
        assert_eq!(page.offset().y, dragged - px(20.));
        cx.set_reduce_motion(false);
    })
    .unwrap();
    h.update(cx, |s, _, cx| {
        s.settings.smooth = false;
        s.settings.speed_percent = 150;
        cx.notify();
    })
    .unwrap();
    cx.update_window(h.into(), |_, w, cx| {
        w.render_frame(cx);
        scroll(w, cx, 100., 100., lines(1.));
        assert_eq!(page.offset().y, dragged + px(10.));
        scroll(w, cx, 100., 100., lines(1000.));
        assert_eq!(page.offset().y, px(0.));
        w.remove_window();
    })
    .unwrap();
}
