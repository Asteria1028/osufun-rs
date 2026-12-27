use crate::{
    download::Library,
    studio::{Section, Studio, Tab},
};
use gpui_kit::{AppContext, TestAppContext, base::Root, px, size, test::TestWindowExt};

#[gpui_kit::test]
fn settings_long_copy_keeps_actions_inside_the_window(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    for (width, height) in [(930., 600.), (951., 644.), (1050., 710.), (1420., 908.)] {
        let mut view = None;
        let handle = cx.open_window(size(px(width), px(height)), |w, cx| {
            let mut library = Library::default();
            library.settings.onboarded = true;
            library.settings.animations = width > 1000.;
            library.catalog.ignore_config = true;
            let content = cx.new(|cx| {
                let mut s = Studio::from_library(w, cx, Ok(library), false);
                s.tab = Tab::Settings;
                s.hub.section = Section::About;
                s.hub.update_status = Some("等待检查".repeat(48));
                s
            });
            view = Some(content.clone());
            Root::new(content, w, cx)
        });
        let view = view.unwrap();
        cx.update_window(handle.into(), |_, w, cx| {
            let inside = |w: &gpui_kit::Window, id: &'static str| {
                let el = w.find(id);
                let b = el.bounds();
                assert!(
                    el.visible() && b.right() < px(width) && b.bottom() <= px(height),
                    "{width}x{height} {id}: {b:?}"
                );
            };
            w.render_frame(cx);
            inside(w, "check-update");
            view.read(cx).hub.scroll.scroll_to_bottom();
            w.render_frame(cx);
            inside(w, "copy-diag");
            w.click(("category", Section::Network as usize), cx);
            w.click("network-account", cx);
            w.render_frame(cx);
            inside(w, "api-save");
            inside(w, "api-create");
            w.click(("category", Section::Account as usize), cx);
            w.click("jump-official", cx);
            w.render_frame(cx);
            inside(w, "api-save");
            view.update(cx, |s, cx| s.navigate(Tab::Downloads, cx));
            w.render_frame(cx);
            w.click(("source", 1usize), cx);
            w.render_frame(cx);
            inside(w, "batch-add");
            assert!(w.try_find("config-path").is_none());
            w.click(("source", 0usize), cx);
            w.render_frame(cx);
            inside(w, "config-path");
            w.click("config-path", cx);
            w.render_frame(cx);
            inside(w, "api-save");
            assert_eq!(view.read(cx).hub.section, Section::Account);
            assert!(view.read(cx).hub.back == Tab::Downloads);
            w.remove_window();
        })
        .unwrap();
        drop(view);
        cx.run_until_parked();
    }
}
