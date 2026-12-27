use crate::{
    download::Library,
    studio::{Section, Studio, Tab},
};
use gpui_kit::{AppContext, TestAppContext, base::Root, px, size, test::TestWindowExt};

#[gpui_kit::test]
fn package_choice_preserves_an_active_scan_and_a_custom_batch(cx: &mut TestAppContext) {
    use crate::download::Package;
    cx.update(gpui_kit::init);
    let mut view = None;
    let handle = cx.open_window(size(px(930.), px(600.)), |w, cx| {
        let mut library = Library::default();
        library.settings.onboarded = true;
        library.settings.animations = false;
        library.catalog.ignore_config = true;
        let content = cx.new(|cx| {
            let mut s = Studio::from_library(w, cx, Ok(library), false);
            s.tab = Tab::Settings;
            s.hub.section = Section::Downloads;
            s.bulk.kind = Package::Mini;
            s.bulk.scan = Some(Default::default());
            s.bulk.summary = Some("扫描中".into());
            s
        });
        view = Some(content.clone());
        Root::new(content, w, cx)
    });
    let view = view.unwrap();
    cx.update_window(handle.into(), |_, w, cx| {
        w.render_frame(cx);
        w.click(("package", 1usize), cx);
        let s = view.read(cx);
        assert_eq!(s.library.kind, Package::OPTIONS[1]);
        assert_eq!(s.bulk.kind, Package::Mini);
        assert_eq!(s.bulk.summary.as_deref(), Some("扫描中"));
        view.update(cx, |s, cx| {
            s.tab = Tab::Downloads;
            s.select_package(Package::Full, cx);
            assert_eq!(s.bulk.kind, Package::Mini);
            s.bulk.stop();
            s.tab = Tab::Settings;
            s.select_package(Package::Full, cx);
            assert_eq!(s.bulk.kind, Package::Mini);
            s.tab = Tab::Downloads;
            s.select_package(Package::Full, cx);
            assert_eq!(s.bulk.kind, Package::Full);
            assert!(s.bulk.summary.is_none());
        });
        w.remove_window();
    })
    .unwrap();
}

#[gpui_kit::test]
fn player_notice_opens_the_right_settings_without_changing_the_source(cx: &mut TestAppContext) {
    use crate::{api::player::Setup, profile::Source};
    cx.update(gpui_kit::init);
    let mut view = None;
    let handle = cx.open_window(size(px(930.), px(600.)), |w, cx| {
        let mut library = Library::default();
        library.settings.onboarded = true;
        library.settings.animations = false;
        library.catalog.ignore_config = true;
        library.profile.source = Source::Local;
        let content = cx.new(|cx| {
            let mut s = Studio::from_library(w, cx, Ok(library), false);
            s.tab = Tab::Favorites;
            s
        });
        view = Some(content.clone());
        Root::new(content, w, cx)
    });
    let view = view.unwrap();
    cx.update_window(handle.into(), |_, w, cx| {
        view.update(cx, |s, cx| s.player_lookup_failed(Setup::Player.into(), cx));
        w.render_frame(cx);
        w.click("notice-close", cx);
        assert!(view.read(cx).toast.is_none());
        view.update(cx, |s, cx| s.player_lookup_failed(Setup::Source.into(), cx));
        w.render_frame(cx);
        w.click("notice-action", cx);
        w.render_frame(cx);
        let s = view.read(cx);
        assert_eq!(s.hub.section, Section::Account);
        assert!(s.hub.back == Tab::Favorites && s.library.profile.source == Source::Local);
        assert!(s.toast.is_none());
        assert!(w.find(("profile-source", 1usize)).visible());
        view.update(cx, |s, cx| {
            s.leave_settings(cx);
            s.player_lookup_failed(anyhow::Error::new(Setup::Official).context("osu!"), cx);
        });
        w.render_frame(cx);
        w.click("notice-action", cx);
        w.render_frame(cx);
        assert!(w.find("api-save").visible());
        view.update(cx, |s, cx| {
            s.player_lookup_failed(Setup::Player.into(), cx);
            s.message("已完成", cx);
        });
        w.render_frame(cx);
        assert!(w.try_find("notice-action").is_none());
    })
    .unwrap();
    cx.run_until_parked();
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(4));
    cx.run_until_parked();
    cx.update_window(handle.into(), |_, w, cx| {
        assert!(view.read(cx).toast.is_none());
        w.remove_window();
    })
    .unwrap();
}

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
