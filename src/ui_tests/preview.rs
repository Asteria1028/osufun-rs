//! 无音频的选图预览，覆盖窗口可见性、资源释放和 Mods 星级。
use super::*;

fn preview_window(
    cx: &mut TestAppContext,
    temp: &tempfile::TempDir,
    animations: bool,
) -> (gpui_kit::WindowHandle<Root>, gpui_kit::Entity<Studio>) {
    use crate::preview::{Media, Mods, Player, ratings::sample_set};
    cx.update(gpui_kit::init);
    let path = temp.path().join("sample.osz");
    let mut detail = sample_set(&path);
    // Returning from preview should not start an Internet cover request
    // on the in-memory test runtime.
    detail.set.sid = 0;
    let media = Media::load(&path, &detail.bid_data[0]).unwrap();
    let mut view = None;
    let handle = cx.open_window(size(px(930.), px(600.)), |window, cx| {
        let mut lib = Library {
            dir: temp.path().into(),
            data_dir: Some(temp.path().join("empty")),
            lazer: None,
            ..Default::default()
        };
        lib.settings.animations = animations;
        let content = cx.new(|cx| {
            let mut s = Studio::from_library(window, cx, Ok(lib), false);
            s.library.settings.onboarded = true;
            s.tab = Tab::Discover;
            s.images.isolate_cover_cache();
            let pane = s.inspector_mut(s.tab);
            pane.selected = Some(detail.set.clone());
            pane.detail = Some(detail);
            let mut player = Player::new(media, Mods::default(), true);
            player.toggle_play();
            s.install_player(player, cx);
            s
        });
        view = Some(content.clone());
        Root::new(content, window, cx)
    });
    (handle, view.unwrap())
}

#[gpui_kit::test]
fn preview_expands_in_place_and_respects_custom_keys(cx: &mut TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let (handle, view) = preview_window(cx, &temp, false);
    cx.update_window(handle.into(), |_, w, cx| {
        let player = view.read(cx).preview.playback().unwrap().clone();
        player.update(cx, |v, cx| {
            v.player.seek(1500.);
            cx.notify();
        });
        w.render_frame(cx);
        let small = w.find("preview-field").bounds();
        w.click("viewer-expand", cx);
        w.render_frame(cx);
        assert!(player.read(cx).expanded());
        assert!(w.try_find("preview-download").is_none());
        let wide = w.find("preview-field").bounds();
        assert!(
            wide.size.width > small.size.width + px(350.) && wide.size.height > small.size.height
        );
        assert!(w.find("viewer-title").visible() && w.find("play").visible());
        w.press("escape", cx);
        w.render_frame(cx);
        assert!(!player.read(cx).expanded());
        assert_eq!(player.read(cx).player.position(), 1500.);
        assert_eq!(w.find("preview-field").bounds(), small);
        w.press("f", cx);
        assert!(view.read(cx).expanded_playback(cx));
        w.render_frame(cx);
        w.press("ctrl-k", cx);
        w.render_frame(cx);
        assert!(!player.read(cx).expanded() && view.read(cx).preview.is_open());
        view.update(cx, |s, cx| {
            s.library.settings.shortcuts[crate::preferences::NAV_KEYS + 2] = "f".into();
            w.focus(&s.focus, cx);
            cx.notify();
        });
        w.press("f", cx);
        assert!(!player.read(cx).expanded());
        assert_eq!(player.read(cx).player.position(), 6500.);
        w.remove_window();
    })
    .unwrap();
}

#[gpui_kit::test]
fn playback_commands_follow_user_bindings_and_close_only_the_top_layer(cx: &mut TestAppContext) {
    use crate::studio::PlaybackCommand as Cmd;
    let temp = tempfile::tempdir().unwrap();
    let (handle, view) = preview_window(cx, &temp, false);
    cx.update_window(handle.into(), |_, w, cx| {
        let child = view.read(cx).preview.playback().unwrap().clone();
        view.update(cx, |s, cx| {
            s.library.settings.shortcuts[crate::preferences::NAV_KEYS + 2] = "f".into();
            w.focus(&s.focus, cx);
            cx.notify();
        });
        w.render_frame(cx);
        w.press("f1", cx);
        w.render_frame(cx);
        assert!(w.find("viewer-command-panel").visible());
        assert!(
            w.try_find(("viewer-keycap", Cmd::Layout as usize))
                .is_none()
        );
        assert!(
            w.try_find(("viewer-command", Cmd::NextFrame as usize))
                .is_none()
        );
        assert!(w.find(("viewer-keycap", Cmd::Forward as usize)).visible());
        w.click(("viewer-command", Cmd::Layout as usize), cx);
        w.render_frame(cx);
        assert!(!view.read(cx).preview.keys_open && child.read(cx).expanded());
        w.click("viewer-keys", cx);
        w.render_frame(cx);
        w.press("escape", cx);
        w.render_frame(cx);
        assert!(w.try_find("viewer-commands").is_none() && child.read(cx).expanded());
        assert!(!child.read(cx).player.playing);
        w.press("f1", cx);
        w.render_frame(cx);
        w.click("viewer-keys-close", cx);
        w.render_frame(cx);
        assert!(!view.read(cx).preview.keys_open);
        w.press("escape", cx);
        assert!(!child.read(cx).expanded());
        w.render_frame(cx);
        w.press("ctrl-k", cx);
        w.press("f", cx);
        assert_eq!(child.read(cx).player.position(), 0.);
        w.press("escape", cx);
        w.render_frame(cx);
        assert!(view.read(cx).preview.is_open());
        w.press("f", cx);
        assert_eq!(child.read(cx).player.position(), 5000.);
        w.press("r", cx);
        assert!(child.read(cx).player.playing);
        assert!(child.read(cx).player.position() < 100.);
        w.remove_window();
    })
    .unwrap();
}

#[gpui_kit::test]
fn performance_panel_changes_the_view_and_preferences_without_seeking(cx: &mut TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let (handle, view) = preview_window(cx, &temp, false);
    cx.update_window(handle.into(), |_, w, cx| {
        let child = view.read(cx).preview.playback().unwrap().clone();
        let focus = view.read(cx).focus.clone();
        w.focus(&focus, cx);
        w.render_frame(cx);
        assert!(w.try_find("playback-monitor").is_none());
        #[cfg(windows)]
        {
            let minimize = w.find("minimize").bounds();
            let maximize = w.find("maximize").bounds();
            let close = w.find("close").bounds();
            assert!(minimize.right() <= maximize.left() && maximize.right() <= close.left());
            assert!(close.right() <= px(930.) && close.size.width >= px(32.));
        }
        w.press("f2", cx);
        w.render_frame(cx);
        assert!(w.find("playback-monitor").visible());
        w.click("playback-monitor", cx);
        w.render_frame(cx);
        assert!(w.find("viewer-command-panel").visible());
        w.click(("viewer-limit", 6usize), cx);
        w.render_frame(cx);
        assert_eq!(child.read(cx).frames.settings.limit, 320);
        assert_eq!(view.read(cx).library.settings.playback_display.limit, 320);
        w.click("viewer-fps-toggle", cx);
        w.press("escape", cx);
        w.render_frame(cx);
        assert!(w.try_find("playback-monitor").is_none());
        assert!(!child.read(cx).player.playing);
        assert_eq!(child.read(cx).player.position(), 0.);
        w.remove_window();
    })
    .unwrap();
}

#[gpui_kit::test]
fn playback_tracks_display_rate_changes_while_paused(cx: &mut TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let (handle, view) = preview_window(cx, &temp, false);
    let screen = cx
        .update_window(handle.into(), |_, w, cx| w.display(cx).unwrap().id())
        .unwrap();
    for hz in [160, 320, 160] {
        cx.simulate_display_refresh_interval_change(
            screen,
            Some(std::time::Duration::from_secs(1) / hz),
        );
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            let playback = view.read(cx).preview.playback().unwrap().read(cx);
            assert!(!playback.player.playing);
            assert!((playback.frames.hz.unwrap() - hz as f32).abs() < 0.01);
            assert!(playback.frames.report().is_none());
        })
        .unwrap();
    }
    cx.update_window(handle.into(), |_, w, _| w.remove_window())
        .unwrap();
}

#[gpui_kit::test]
fn preview_requests_frames_only_while_playing_and_visible(cx: &mut TestAppContext) {
    use gpui_kit::WindowVisibility;
    let temp = tempfile::tempdir().unwrap();
    // 关闭装饰动效，确保下一帧请求来自预览本身。
    let (handle, view) = preview_window(cx, &temp, false);
    let check = |cx: &mut TestAppContext, playing, visible| {
        cx.update_window(handle.into(), |_, window, cx| {
            // 先消费上一轮的回调，再检查这一次 render 是否为后续播放申请了新帧。
            window.simulate_next_frame(cx);
            window.render_frame(cx);
            assert_eq!(
                view.read(cx)
                    .preview
                    .playback()
                    .unwrap()
                    .read(cx)
                    .player
                    .playing,
                playing
            );
            assert_eq!(window.is_visible(), visible);
            assert_eq!(window.simulate_next_frame(cx) > 0, playing && visible);
        })
        .unwrap()
    };
    check(cx, false, true);
    cx.update(|cx| {
        let playback = view.read(cx).preview.playback().unwrap().clone();
        playback.update(cx, |v, cx| {
            v.player.toggle_play();
            cx.notify();
        });
    });
    check(cx, true, true);
    cx.simulate_window_visibility_change(handle.into(), WindowVisibility::Hidden);
    cx.run_until_parked();
    check(cx, true, false);
    cx.simulate_window_visibility_change(handle.into(), WindowVisibility::Visible);
    cx.run_until_parked();
    check(cx, true, true);
    cx.update_window(handle.into(), |_, w, _| w.remove_window())
        .unwrap();
}

#[gpui_kit::test]
fn preview_seek_hovers_drags_and_releases_outside_without_starting_playback(
    cx: &mut TestAppContext,
) {
    use gpui_kit::{InputEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, point};
    let temp = tempfile::tempdir().unwrap();
    let (handle, view) = preview_window(cx, &temp, false);
    cx.update_window(handle.into(), |_, w, cx| {
        w.render_frame(cx);
        let player = view.read(cx).preview.playback().unwrap().clone();
        let initial = player.read(cx).player.position();
        let duration = player.read(cx).player.media.chart.duration;
        let bar = w.find("timeline").bounds();
        let at = |t: f32| point(bar.left() + bar.size.width * t, bar.center().y);
        for t in [0.02, 0.91, 0.50] {
            w.dispatch_event(
                MouseMoveEvent {
                    position: at(t),
                    pressed_button: None,
                    modifiers: Default::default(),
                }
                .to_platform_input(),
                cx,
            );
            w.draw(cx).clear(cx);
            let hint = w.find("timeline-time").bounds();
            assert!(hint.left() >= bar.left() && hint.right() <= bar.right());
            assert!(hint.bottom() <= bar.top());
            assert_eq!(player.read(cx).player.position(), initial);
        }
        w.dispatch_event(
            MouseDownEvent {
                position: at(0.15),
                button: MouseButton::Left,
                click_count: 1,
                modifiers: Default::default(),
                first_mouse: false,
            }
            .to_platform_input(),
            cx,
        );
        w.render_frame(cx);
        w.dispatch_event(
            MouseMoveEvent {
                position: at(0.65),
                pressed_button: Some(MouseButton::Left),
                modifiers: Default::default(),
            }
            .to_platform_input(),
            cx,
        );
        w.render_frame(cx);
        assert!((player.read(cx).scrub.unwrap() - duration * 0.65).abs() < 2.);
        assert_eq!(player.read(cx).player.position(), initial);
        w.dispatch_event(
            MouseUpEvent {
                position: at(1.1),
                button: MouseButton::Left,
                click_count: 1,
                modifiers: Default::default(),
            }
            .to_platform_input(),
            cx,
        );
        w.render_frame(cx);
        assert!(player.read(cx).scrub.is_none());
        assert_eq!(player.read(cx).player.position(), duration);
        assert!(!player.read(cx).player.playing);
        w.hover("preview-field", cx);
        assert!(w.try_find("timeline-time").is_none());
        w.click("preview-field", cx);
        assert!(player.read(cx).player.playing);
        w.click("preview-field", cx);
        assert!(!player.read(cx).player.playing);
        w.remove_window();
    })
    .unwrap();
}

#[gpui_kit::test]
fn playback_owns_controls_and_releases_the_child_on_close(cx: &mut TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let (handle, view) = preview_window(cx, &temp, false);
    let child = cx
        .update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            let child = view.read(cx).preview.playback().unwrap().clone();
            let bar = w.find("timeline");
            assert!(bar.visible() && bar.bounds().size.width > px(100.));
            w.click("timeline", cx);
            let p = &child.read(cx).player;
            assert!((p.position() / p.media.chart.duration - 0.5).abs() < 0.02);
            w.click("mute", cx);
            assert!(!child.read(cx).player.muted);
            w.click("restart", cx);
            assert!(child.read(cx).player.playing);
            w.click("play", cx);
            assert!(!child.read(cx).player.playing);
            let before = child.read(cx).player.position();
            assert_eq!(child.read(cx).player.dance(), Some(false));
            for expected in [true, false] {
                w.click("preview-dance", cx);
                assert_eq!(child.read(cx).player.dance(), Some(expected));
                assert_eq!(child.read(cx).player.position(), before);
                assert!(!child.read(cx).player.playing);
            }
            let weak = child.downgrade();
            w.click("back", cx);
            w.render_frame(cx);
            assert!(!view.read(cx).preview.is_open());
            weak
        })
        .unwrap();
    cx.run_until_parked();
    assert!(child.upgrade().is_none());
    cx.update_window(handle.into(), |_, w, _| w.remove_window())
        .unwrap();
}

#[gpui_kit::test]
fn preview_da_adjustments_at_minimum_width(cx: &mut TestAppContext) {
    use crate::preview::{Mods, Parameter};
    let temp = tempfile::tempdir().unwrap();
    let (handle, view) = preview_window(cx, &temp, false);
    let settle = |cx: &mut TestAppContext| {
        cx.run_until_parked();
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(250));
        cx.run_until_parked();
    };
    let first = cx
        .update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            window.click("HR", cx);
            window.render_frame(cx);
            window.click("DA", cx);
            window.render_frame(cx);
            let da_badge = ("preview-active-mod", Mods::OPTIONS.len());
            assert!(window.try_find(da_badge).is_none());
            // 合成接口没有难度参数，而原谱含 CS 4、AR 9。连续微调从原谱值开始。
            for _ in 0..7 {
                window.click("da-plus-one", cx);
            }
            window.render_frame(cx);
            window.click("da-ar", cx);
            window.render_frame(cx);
            for _ in 0..19 {
                window.click("da-minus-one", cx);
            }
            window.render_frame(cx);
            let mods = view.read(cx).preview.mods();
            assert!(mods.active("DA") && !mods.hard && !mods.easy);
            assert!(window.find(da_badge).visible());
            let ar = window.find("preview-ar").bounds();
            assert!(ar.right() <= window.find("DA").bounds().left());
            assert_eq!(mods.da.get(Parameter::Cs), Some(11.));
            assert_eq!(mods.da.get(Parameter::Ar), Some(-10.));
            assert_eq!(
                view.read(cx)
                    .preview
                    .playback()
                    .unwrap()
                    .read(cx)
                    .player
                    .mods,
                mods
            );
            // 930 × 600 时参数条、至少一行难度、下载入口都能完整显示。
            let panel = window.find("da-controls").bounds();
            let diffs = window.find("diff-list").bounds();
            let download = window.find("preview-download").bounds();
            assert!(panel.bottom() <= diffs.top() && diffs.size.height >= px(43.));
            assert!(diffs.bottom() <= download.top() && download.bottom() <= px(600.));
            for id in [
                "da-cs",
                "da-ar",
                "da-od",
                "da-hp",
                "da-minus-one",
                "da-minus",
                "da-plus",
                "da-plus-one",
                "da-reset",
            ] {
                let button = window.find(id);
                assert!(
                    button.visible() && button.bounds().right() <= px(930.),
                    "{id}"
                );
            }
            mods
        })
        .unwrap();
    settle(cx);
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        let ratings = view.read(cx).preview.ratings(first).unwrap();
        let standard = ratings[0].unwrap();
        assert!((standard.value - standard.base).abs() > 0.01);
        assert!(
            ratings[1..]
                .iter()
                .all(|v| v.is_some_and(|s| s.base == s.value))
        );
        window.click("da-reset", cx);
        window.render_frame(cx);
        let partial = view.read(cx).preview.mods();
        assert_eq!(partial.da.get(Parameter::Ar), None);
        assert_eq!(partial.da.get(Parameter::Cs), Some(11.));
        window.click("da-od", cx);
        window.render_frame(cx);
        window.click("da-plus", cx);
        window.render_frame(cx);
        assert_eq!(
            view.read(cx).preview.mods().da.get(Parameter::Od),
            Some(8.1)
        );
    })
    .unwrap();
    settle(cx);
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        let p = &view.read(cx).preview;
        assert!(p.ratings(first).is_none());
        assert!(p.ratings(p.mods()).is_some() && p.ratings(Mods::default()).is_some());
        window.click("reset-mods", cx);
        let p = &view.read(cx).preview;
        assert_eq!(p.mods(), Mods::default());
        assert!(p.da_edit.is_none());
        window.render_frame(cx);
        assert!(
            window
                .try_find(("preview-active-mod", Mods::OPTIONS.len()))
                .is_none()
        );
        window.remove_window();
    })
    .unwrap();
}

#[gpui_kit::test]
fn preview_mod_ratings(cx: &mut TestAppContext) {
    use crate::preview::Mods;
    let temp = tempfile::tempdir().unwrap();
    let (handle, view) = preview_window(cx, &temp, true);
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
        assert!(s.preview.mods().dt && !s.preview.mods().ht);
        assert!(s.preview.ratings(Mods::default()).is_some());
        let dt = s.preview.ratings(s.preview.mods()).unwrap()[0].unwrap();
        assert!(dt.value > dt.base);
        let badge = window.find("preview-stars");
        assert!(
            badge.visible() && badge.bounds().right() < window.find("reset-mods").bounds().left()
        );
        window.click("reset-mods", cx);
        let s = view.read(cx);
        assert_eq!(
            s.preview.playback().unwrap().read(cx).player.mods,
            Mods::default()
        );
        assert_eq!(
            s.preview.ratings(s.preview.mods()).unwrap()[0]
                .unwrap()
                .value,
            dt.base
        );
        window.click("back", cx);
        let s = view.read(cx);
        assert!(!s.preview.is_open() && s.preview.ratings(Mods::default()).is_none());
        assert_eq!(s.diff().unwrap().star, 1.);
        view.update(cx, |s, cx| {
            let passed = s.diff().unwrap().bid;
            s.inspector_mut(s.tab).passes = Some([passed].into_iter().collect());
            cx.notify();
        });
        window.render_frame(cx);
        let progress = window.find("check-passes");
        let next = window.find("next-unpassed");
        assert!(progress.visible() && next.visible() && progress.bounds().right() <= px(930.));
        assert!(next.bounds().right() <= progress.bounds().left());
        window.remove_window();
    })
    .unwrap();
    drop(view);
    cx.run_until_parked();
}
