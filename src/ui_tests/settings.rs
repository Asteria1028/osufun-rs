//! 首次启动、设置导航和缓存清理只使用临时目录。
use super::*;
use crate::studio::Section;

#[gpui_kit::test]
fn settings_and_onboarding(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let temp = tempfile::tempdir().unwrap();
    for (width, height) in [(930., 600.), (1420., 908.)] {
        let mut view = None;
        let handle = cx.open_window(size(px(width), px(height)), |window, cx| {
            let mut lib = Library {
                dir: temp.path().join("downloads"),
                data_dir: Some(temp.path().join("unavailable")),
                lazer: None,
                ..Default::default()
            };
            lib.settings.start = 2;
            lib.settings.animations = width > 1100.;
            let content = cx.new(|cx| {
                let mut s = Studio::from_library(window, cx, Ok(lib), false);
                s.hub.cache_root = temp.path().join("cache");
                s
            });
            view = Some(content.clone());
            Root::new(content, window, cx)
        });
        let view = view.unwrap();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(view.read(cx).tab == Tab::Welcome);
            let start = window.find("guide-start");
            assert!(
                start.visible() && start.bounds().bottom() <= px(height),
                "{width} guide {start:?}"
            );
            window.click("guide-settings", cx);
            assert_eq!(view.read(cx).hub.section, Section::Lazer);
            window.render_frame(cx);
            let directory = window.find("data-path");
            assert!(directory.visible() && directory.bounds().bottom() < px(height));
            let edit = window.find("edit-path").bounds();
            let auto = window.find("auto-dir").bounds();
            assert!(
                edit.size.width >= px(86.) && edit.right() < auto.left(),
                "edit={edit:?}, auto={auto:?}"
            );
            window.click("edit-path", cx);
            window.render_frame(cx);
            assert!(window.try_find("edit-path").is_none());
            assert!(window.find("cancel-dir").visible());
            window.press("escape", cx);
            window.render_frame(cx);
            assert!(window.find("data-path").visible());
            assert!(view.read(cx).tab == Tab::Settings);
            for section in Section::ALL {
                let id = ("category", section as usize);
                let target = window.find(id);
                assert!(target.visible() && target.bounds().bottom() <= px(height));
                window.click(id, cx);
                assert_eq!(view.read(cx).hub.section, section);
                if section == Section::About {
                    window.render_frame(cx);
                    let license = window.find("project-license");
                    assert!(license.visible() && license.bounds().right() <= px(width));
                }
            }
            window.click(("category", Section::Network as usize), cx);
            assert_eq!(
                view.read(cx).library.settings.network.preference,
                crate::network::Preference::Domestic
            );
            window.click(("source-order", 2usize), cx);
            assert_eq!(
                view.read(cx).library.settings.network.preference,
                crate::network::Preference::Official
            );
            window.click(("source-order", 0usize), cx);
            window.click("data-fallback", cx);
            assert!(!view.read(cx).library.settings.network.fallback);
            window.click("reset-section", cx);
            window.click("accept-confirm", cx);
            assert_eq!(view.read(cx).library.settings.network, Default::default());
            window.click(("category", 0usize), cx);
            window.click(("palette", 1usize), cx);
            assert_eq!(view.read(cx).library.settings.palette, 1);
            window.click("reset-section", cx);
            assert!(view.read(cx).hub.confirmed.is_some());
            window.press("escape", cx);
            assert!(view.read(cx).hub.confirmed.is_none());
            assert_eq!(view.read(cx).library.settings.palette, 1);
            if width > 1000. {
                view.update(cx, |s, _| s.hub.login = false);
                window.click(("scroll-speed", 3usize), cx);
                window.click(("scroll-duration", 1usize), cx);
                window.click("scroll-bounce", cx);
                let scroll = view.read(cx).library.settings.scroll;
                assert!(scroll.smooth && scroll.bounce);
                assert_eq!((scroll.speed_percent, scroll.duration_ms), (150, 140));
                window.click("smooth-scroll", cx);
                assert!(!view.read(cx).library.settings.scroll.smooth);
                window.click("reset-section", cx);
                window.click("accept-confirm", cx);
                assert_eq!(view.read(cx).library.settings.scroll, Default::default());
                view.read(cx).hub.scroll.scroll_to_bottom();
                window.click(("start-page", 2usize), cx);
            }
            window.click("settings-back", cx);
            assert!(view.read(cx).tab == Tab::Welcome);
            window.click("guide-start", cx);
            assert!(view.read(cx).library.settings.onboarded);
            assert!(view.read(cx).tab == Tab::Downloads);
            assert!(window.find("open-settings").bounds().right() <= px(width));
            window.click(("package", 2usize), cx);
            assert_eq!(view.read(cx).bulk.kind, crate::download::Package::Mini);
            assert_eq!(view.read(cx).library.kind, crate::download::Package::Full);
            if width > 1000. {
                window.click("queue-settings-link", cx);
                assert_eq!(view.read(cx).hub.section, Section::Downloads);
                window.click(("primary", 1usize), cx);
                assert!(view.read(cx).library.settings.direct_first);
                window.click("reset-section", cx);
                window.click("accept-confirm", cx);
                assert!(!view.read(cx).library.settings.direct_first);
                assert!(view.read(cx).hub.confirmed.is_none());
                window.click("settings-back", cx);
            }
            window.click("open-settings", cx);
            assert!(view.read(cx).tab == Tab::Settings);
            window.click(("category", Section::Account as usize), cx);
            window.click(("profile-source", 1usize), cx);
            assert_eq!(
                view.read(cx).library.profile.source,
                crate::profile::Source::Local
            );
            window.click(("category", Section::Shortcuts as usize), cx);
            window.click(("bind", 0usize), cx);
            window.press("j", cx);
            assert_eq!(view.read(cx).library.settings.shortcuts[0], "j");
            window.click("settings-back", cx);
            assert!(view.read(cx).tab == Tab::Downloads);
            window.press("ctrl-5", cx);
            assert!(view.read(cx).tab == Tab::Speed);
            window.press("ctrl-3", cx);
            assert!(view.read(cx).tab == Tab::Downloads);
            window.remove_window();
        })
        .unwrap();
        drop(view);
        cx.run_until_parked();
    }
}

#[gpui_kit::test]
fn storage_confirmation_and_rescan(cx: &mut TestAppContext) {
    use std::fs;
    cx.update(gpui_kit::init);
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("cache");
    for dir in ["preview", "covers", "player"] {
        fs::create_dir_all(root.join(dir)).unwrap()
    }
    let preview = root.join("preview/9 - mini.osz");
    let user = root.join("preview/9 - full.osz");
    let avatar = root.join("player/avatar-44.img");
    for p in [&preview, &user, &avatar] {
        fs::write(p, b"content").unwrap()
    }
    let mut view = None;
    let handle = cx.open_window(size(px(1100.), px(740.)), |w, cx| {
        let content = cx.new(|cx| {
            let mut lib = Library {
                dir: temp.path().join("downloads"),
                lazer: None,
                data_dir: Some(temp.path().join("no-game")),
                ..Library::default()
            };
            lib.settings.animations = false;
            lib.settings.start = 2;
            lib.settings.onboarded = true;
            let mut s = Studio::from_library(w, cx, Ok(lib), false);
            s.hub.cache_root = root.clone();
            s.settings_page(Section::Storage, cx);
            s
        });
        view = Some(content.clone());
        Root::new(content, w, cx)
    });
    let view = view.unwrap();
    cx.run_until_parked();
    cx.update_window(handle.into(), |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(view.read(cx).hub.inventory.total.files, 2);
        w.click(("clear-kind", 0usize), cx);
        assert!(view.read(cx).hub.confirmed.is_some());
        w.press("escape", cx);
        assert!(preview.is_file());
        w.click(("clear-kind", 0usize), cx);
        w.click("accept-confirm", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle.into(), |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(view.read(cx).hub.inventory.total.files, 1);
        assert!(!preview.is_file() && user.is_file() && avatar.is_file());
        w.remove_window()
    })
    .unwrap();
    drop(view);
    cx.run_until_parked();
}
