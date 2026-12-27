use crate::{
    download::Library,
    studio::{Studio, Tab},
};
use gpui_kit::{AppContext, TestAppContext, base::Root, px, size, test::TestWindowExt};

#[gpui_kit::test]
fn speed_both_charts_visible_and_keyboard_rounds_cancel_cleanly(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    for (width, height) in [(930., 600.), (1220., 768.), (1420., 908.)] {
        let mut view = None;
        let handle = cx.open_window(size(px(width), px(height)), |w, cx| {
            let mut library = Library::default();
            library.settings.onboarded = true;
            library.catalog.ignore_config = true;
            library.settings.animations = width > 1000.;
            let content = cx.new(|cx| {
                let mut s = Studio::from_library(w, cx, Ok(library), false);
                s.tab = Tab::Speed;
                s
            });
            view = Some(content.clone());
            Root::new(content, w, cx)
        });
        let view = view.unwrap();
        cx.update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            let speed = w.find("speed-plot").bounds();
            let stability = w.find("stability-plot").bounds();
            assert_eq!(speed.top(), stability.top());
            assert!(speed.right() < stability.left());
            assert!(speed.bottom() <= px(height) && stability.bottom() <= px(height));
            for id in ["tap-focus", "reset-taps", "speed-plot", "stability-plot"] {
                let el = w.find(id);
                assert!(
                    el.visible() && el.bounds().right() <= px(width),
                    "{width}: {id}"
                );
            }
            w.click(("duration", 0usize), cx);
            w.click(("bind-key", 0usize), cx);
            w.press("v", cx);
            assert_eq!(view.read(cx).library.tapping.keys[0], "v");
            w.press("v", cx);
            w.press("x", cx);
            assert_eq!(view.read(cx).tap.counts, [1, 1]);
            assert!(view.read(cx).tap.running());
            w.click(("duration", 3usize), cx);
            assert_eq!(view.read(cx).library.tapping.seconds, 5);
            w.press("escape", cx);
            assert!(!view.read(cx).tap.running());
            w.press("x", cx);
            w.click("reset-taps", cx);
            assert_eq!(view.read(cx).tap.total(), 0);
            w.press("x", cx);
            w.press("ctrl-3", cx);
            assert!(view.read(cx).tab == Tab::Downloads);
            assert!(!view.read(cx).tap.running());
            assert!(view.read(cx).library.tapping.history.is_empty());
            w.remove_window();
        })
        .unwrap();
        drop(view);
        cx.run_until_parked();
    }
}
