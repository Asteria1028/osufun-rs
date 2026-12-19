//! GPUI TestPlatform runs these interactions in memory, with no native desktop.
use crate::{
    download::Library,
    studio::{Section, Studio, Tab},
};
use gpui_kit::{AppContext, TestAppContext, base::Root, px, size, test::TestWindowExt};

#[gpui_kit::test]
fn preview_mod_ratings(cx: &mut TestAppContext) {
    use crate::preview::{Media, Mods, Player, ratings::sample_set};
    cx.update(gpui_kit::init);
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("sample.osz");
    let detail = sample_set(&path);
    let media = Media::load(&path, &detail.bid_data[0]).unwrap();
    let mut view = None;
    let handle = cx.open_window(size(px(930.), px(600.)), |window, cx| {
        let mut lib = Library {
            dir: temp.path().into(),
            data_dir: Some(temp.path().join("empty")),
            lazer: None,
            ..Default::default()
        };
        lib.settings.animations = true;
        let content = cx.new(|cx| {
            let mut s = Studio::from_library(window, cx, Ok(lib), false);
            s.tab = Tab::Discover;
            let pane = s.inspector_mut(s.tab);
            pane.selected = Some(detail.set.clone());
            pane.detail = Some(detail);
            s.preview = true;
            let mut player = Player::new(media, Mods::default(), true);
            player.toggle_play();
            s.player = Some(player);
            s
        });
        view = Some(content.clone());
        Root::new(content, window, cx)
    });
    let view = view.unwrap();
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("HT", cx);
        window.click("DT", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(150));
    cx.run_until_parked();
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        let s = view.read(cx);
        assert!(s.mods.dt && !s.mods.ht);
        assert_eq!(s.preview_ratings.len(), 2);
        let dt = s.preview_ratings[&s.mods][0].unwrap();
        assert!(dt.value > dt.base);
        let badge = window.find("preview-stars");
        assert!(
            badge.visible() && badge.bounds().right() < window.find("reset-mods").bounds().left()
        );
        window.click("reset-mods", cx);
        let s = view.read(cx);
        assert_eq!(s.player.as_ref().unwrap().mods, Mods::default());
        assert_eq!(s.preview_ratings[&s.mods][0].unwrap().value, dt.base);
        window.click("back", cx);
        let s = view.read(cx);
        assert!(!s.preview && s.preview_ratings.is_empty());
        assert_eq!(s.diff().unwrap().star, 1.);
        window.remove_window();
    })
    .unwrap();
    drop(view);
    cx.run_until_parked();
}

#[gpui_kit::test]
fn cleanup_preview_selection_and_cancel(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let tmp = tempfile::tempdir().unwrap();
    for (width, height) in [(930., 600.), (1410., 890.)] {
        let mut view = None;
        let handle = cx.open_window(size(px(width), px(height)), |window, cx| {
            let mut lib = Library {
                dir: tmp.path().into(),
                data_dir: Some(tmp.path().join("missing")),
                lazer: None,
                ..Default::default()
            };
            lib.settings.animations = false;
            let content = cx.new(|cx| {
                let mut s = Studio::from_library(window, cx, Ok(lib), false);
                s.library.settings.onboarded = true;
                s.tab = Tab::Cleanup;
                s.cleanup.snapshot = Some(std::sync::Arc::new(crate::lazer::cleanup::fixture()));
                s.cleanup.favorites.insert(10);
                s.cleanup.refilter();
                s
            });
            view = Some(content.clone());
            Root::new(content, window, cx)
        });
        let view = view.unwrap();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(view.read(cx).cleanup.rows, vec![0, 1]);
            let first = window.find(("tab", 0usize)).bounds();
            let last = window.find(("tab", 5usize));
            assert!(last.visible() && first.bottom() < last.bounds().top());
            assert!(last.bounds().right() <= px(200.) && last.bounds().bottom() <= px(height));
            // An X11 window manager or Wayland compositor can own the title bar.
            if !cfg!(target_os = "linux")
                || matches!(
                    window.window_decorations(),
                    gpui_kit::Decorations::Client { .. }
                )
            {
                let close = window.find("close");
                assert!(close.visible() && close.bounds().right() <= px(width));
                window.hover("close", cx);
            } else {
                assert!(window.find("open-settings").visible());
            }
            let theme = gpui_kit::component::Theme::global(cx);
            assert_eq!(theme.danger_foreground.to_rgb(), gpui_kit::rgb(0xffffff));
            assert!(theme.danger.to_rgb().g < 0.3);
            assert!(window.find("open-settings").bounds().right() <= px(width));
            assert!(window.find("delete-maps").bounds().bottom() <= px(height));
            window.click("delete-maps", cx);
            assert!(view.read(cx).hub.confirmed.is_none());
            window.click(("cleanup-item", 0usize), cx);
            assert_eq!(view.read(cx).cleanup.selected.len(), 1);
            window.click(("clean-mode", 1usize), cx);
            assert!(view.read(cx).cleanup.selected.is_empty());
            assert_eq!(view.read(cx).cleanup.rows, vec![0]);
            window.click("clean-reset", cx);
            window.click("select-all-maps", cx);
            assert_eq!(view.read(cx).cleanup.selected.len(), 2);
            window.click("delete-maps", cx);
            assert!(matches!(
                view.read(cx).hub.confirmed,
                Some(crate::studio::Confirm::RemoveMaps)
            ));
            assert!(window.find("accept-confirm").visible());
            window.press("escape", cx);
            assert!(view.read(cx).hub.confirmed.is_none());
            window.click(("filter-group", 1usize), cx);
            assert_eq!(view.read(cx).cleanup.selected.len(), 2);
            if width > 1000. {
                window.click(("clean-media", 1usize), cx);
                assert_eq!(view.read(cx).cleanup.rows, vec![1]);
                assert!(view.read(cx).cleanup.selected.is_empty());
                assert!(window.find("filter-summary").visible());
                window.click(("filter-group", 0usize), cx);
                assert!(window.find("filter-summary").visible());
                window.click("clean-reset", cx);
                assert_eq!(view.read(cx).cleanup.rows, vec![0, 1]);
            }
            window.click(("star-direction", 1usize), cx);
            assert!(view.read(cx).cleanup.filter.above);
            window.click(("star-direction", 0usize), cx);
            window.click(("limit", 0usize), cx);
            assert!(view.read(cx).cleanup.selected.is_empty());
            assert_eq!(view.read(cx).cleanup.rows, vec![0]);
            view.update(cx, |s, cx| {
                let old = std::sync::Arc::downgrade(s.cleanup.snapshot.as_ref().unwrap());
                s.navigate(Tab::Downloads, cx);
                assert!(old.upgrade().is_none());
                assert!(
                    s.cleanup.rows.is_empty()
                        && s.cleanup.favorites.is_empty()
                        && s.cleanup.selected.is_empty()
                );
                s.tab = Tab::Profile;
                cx.notify();
            });
            window.render_frame(cx);
            let refresh = window.find("refresh-profile");
            assert!(
                refresh.visible() && refresh.bounds().right() <= px(width),
                "{width} {refresh:?}"
            );
            window.click(("tab", 2usize), cx);
            assert!(view.read(cx).tab == Tab::Downloads);
            window.remove_window();
        })
        .unwrap();
        drop(view);
        cx.run_until_parked();
    }
}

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
            for section in Section::ALL {
                let id = ("category", section as usize);
                let target = window.find(id);
                assert!(target.visible() && target.bounds().bottom() <= px(height));
                window.click(id, cx);
                assert_eq!(view.read(cx).hub.section, section);
            }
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
