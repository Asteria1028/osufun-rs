//! 发现谱面的筛选同步、曲库清理预览和取消。
use super::*;

#[gpui_kit::test]
fn both_search_clear_buttons_immediately_restore_the_selected_feed(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let mut view = None;
    let handle = cx.open_window(size(px(1120.), px(720.)), |window, cx| {
        let content = cx.new(|cx| {
            let mut lib = Library::default();
            lib.catalog.ignore_config = true;
            // Defer network work until the vault is ready, as on a cold start.
            lib.settings.network.preference = crate::network::Preference::Official;
            let mut s = Studio::from_library(window, cx, Ok(lib), false);
            s.library.settings.onboarded = true;
            s.hub.loading_vault = true;
            s.tab = Tab::Discover;
            s
        });
        view = Some(content.clone());
        Root::new(content, window, cx)
    });
    let view = view.unwrap();
    cx.update_window(handle.into(), |_, window, cx| {
        for clear in ["clear", "clear-query"] {
            view.update(cx, |s, cx| {
                s.query.mode = Some(3);
                s.query.newest = true;
                s.query.text = "quaver".into();
                s.search
                    .update(cx, |input, cx| input.set_value("quaver", window, cx));
                s.feed.items = vec![crate::api::Set::from_id(0)];
                s.feed.error = Some("old error".into());
                cx.notify();
            });
            window.render_frame(cx);
            window.click(clear, cx);
            let s = view.read(cx);
            assert!(s.query.text.is_empty() && s.search.read(cx).value().is_empty());
            assert!(s.feed.items.is_empty() && s.feed.has_more() && s.feed.error.is_none());
            assert_eq!(s.query.mode, Some(3));
            assert!(s.query.newest);
        }
        window.remove_window();
    })
    .unwrap();
}

#[gpui_kit::test]
fn queue_filters_follow_real_job_numbers_and_keep_global_actions_separate(cx: &mut TestAppContext) {
    use crate::{api::Set, download::Status, studio::QueueScope};
    cx.update(gpui_kit::init);
    let mut app = None;
    let handle = cx.open_window(size(px(888.), px(558.)), |w, cx| {
        let content = cx.new(|cx| {
            let mut s = offline_page(Tab::Downloads, false, w, cx);
            s.library.enqueue(
                (1..=30).map(|sid| {
                    let mut m = Set::from_id(sid);
                    m.title = if sid % 2 == 0 { "Sky" } else { "Moon" }.into();
                    m
                }),
                false,
            );
            for (i, j) in s.library.jobs.iter_mut().enumerate() {
                j.status = if i % 3 == 0 {
                    Status::Failed("offline".into())
                } else {
                    Status::Canceled
                };
            }
            s
        });
        app = Some(content.clone());
        Root::new(content, w, cx)
    });
    let app = app.unwrap();
    cx.update_window(handle.into(), |_, w, cx| {
        w.render_frame(cx);
        assert!(w.find("clear-jobs").visible());
        let label = w.find(("error", 29usize)).bounds();
        let job = w.find(("queue-job", 29usize)).bounds();
        assert!(label.size.width > px(170.) && label.bottom() < job.bottom());
        let last = w
            .find(("queue-scope", QueueScope::Canceled as usize))
            .bounds();
        assert!(last.right() < px(530.));
        w.click(("queue-scope", QueueScope::Failed as usize), cx);
        w.render_frame(cx);
        assert!(w.find(("queue-job", 27usize)).visible());
        assert!(w.try_find(("queue-job", 29usize)).is_none());
        assert!(w.try_find("clear-jobs").is_none() && w.try_find("import-all").is_none());
        w.press("ctrl-k", cx);
        w.input("Moon", cx);
        w.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle.into(), |_, w, cx| {
        w.render_frame(cx);
        let s = app.read(cx);
        assert!(s.tab == Tab::Downloads);
        assert_eq!(s.downloads.filter.len(), 5);
        assert_eq!(s.downloads.filter.retry_count(), 5);
        assert!(w.find(("queue-job", 24usize)).visible());
        w.click(("queue-scope", QueueScope::Done as usize), cx);
        w.render_frame(cx);
        assert!(w.try_find("retry-all").is_none());
        w.click("show-all-jobs", cx);
        w.render_frame(cx);
        assert!(w.find(("queue-job", 29usize)).visible());
        assert!(w.find("clear-jobs").visible());
        assert!(app.read(cx).search_field().read(cx).value().is_empty());
        w.click(("queue-scope", QueueScope::Done as usize), cx);
        app.update(cx, |s, cx| s.show_map_jobs(1, w, cx));
        w.render_frame(cx);
        assert_eq!(app.read(cx).downloads.filter.len(), 1);
        assert!(w.find(("queue-job", 0usize)).visible());
        assert_eq!(app.read(cx).search_field().read(cx).value().as_ref(), "#1");
        w.remove_window();
    })
    .unwrap();
}

#[gpui_kit::test]
fn cleanup_explains_automatic_protection_and_clears_only_the_query(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let mut view = None;
    let handle = cx.open_window(size(px(930.), px(600.)), |w, cx| {
        let content = cx.new(|cx| {
            let mut s = offline_page(Tab::Cleanup, false, w, cx);
            s.cleanup.snapshot = Some(std::sync::Arc::new(crate::lazer::cleanup::fixture()));
            s.cleanup.filter.mode = Some(0);
            s.cleanup.refilter();
            s
        });
        view = Some(content.clone());
        Root::new(content, w, cx)
    });
    let view = view.unwrap();
    cx.update_window(handle.into(), |_, w, cx| {
        w.press("ctrl-k", cx);
        w.input("example 8", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle.into(), |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(view.read(cx).cleanup.protected.scored, 1);
        assert!(view.read(cx).cleanup.rows.is_empty());
        w.click("view-protection", cx);
        w.render_frame(cx);
        w.render_frame(cx);
        assert!(w.find("protection-title").visible());
        assert!(view.read(cx).cleanup.filter.keep_scores);
        w.click("delete-maps", cx);
        assert!(view.read(cx).hub.confirmed.is_none());
        w.press("ctrl-k", cx);
        w.input("zzz", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle.into(), |_, w, cx| {
        w.render_frame(cx);
        w.click("cleanup-clear-search", cx);
        w.render_frame(cx);
        let state = &view.read(cx).cleanup;
        assert!(state.filter.query.is_empty());
        assert_eq!(state.filter.mode, Some(0));
        assert_eq!(state.rows, vec![0, 9]);
        w.remove_window();
    })
    .unwrap();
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
