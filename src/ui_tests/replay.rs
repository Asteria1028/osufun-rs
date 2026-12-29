//! 通过原生文件拖放、文件选择器与控件测试解析到画布的完整链路，使用无音频的临时谱面。
mod clips;
mod comparison;
mod inputs;
mod media;
mod movie;
mod review;
use super::*;
use crate::{preview::recording::fixture, studio::PreviewState};
use gpui_kit::{Entity, ExternalPaths, FileDropEvent, PlatformInput, WindowHandle, point};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

fn profile(
    cx: &mut TestAppContext,
    width: f32,
    height: f32,
) -> (WindowHandle<Root>, Entity<Studio>) {
    let mut view = None;
    let handle = cx.open_window(size(px(width), px(height)), |window, cx| {
        let content = cx.new(|cx| {
            let mut lib = Library::default();
            lib.catalog.ignore_config = true;
            lib.settings.animations = false;
            // 故意提供一个不存在的目录，以免测试访问用户曲库。
            lib.data_dir = Some(PathBuf::from("missing-replay-library"));
            let mut s = Studio::from_library(window, cx, Ok(lib), false);
            s.library.settings.onboarded = true;
            s.tab = Tab::Profile;
            s
        });
        view = Some(content.clone());
        Root::new(content, window, cx)
    });
    (handle, view.unwrap())
}

fn wait_for_load(cx: &mut TestAppContext, view: &Entity<Studio>) {
    let start = Instant::now();
    loop {
        cx.run_until_parked();
        // 练习室先异步查询两局的文件，期间播放器仍是 Closed。
        // 每次调度后先检查最终状态，避免已完成的任务在繁忙机器上被误报为超时。
        if cx.update(|cx| {
            matches!(
                view.read(cx).preview.state(),
                PreviewState::Ready(_) | PreviewState::Failed(_)
            )
        }) {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(8), "回放任务超时");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn drop_files(cx: &mut TestAppContext, handle: WindowHandle<Root>, paths: Vec<PathBuf>) {
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        let position = point(px(410.), px(284.));
        let paths = ExternalPaths(paths.into_iter().collect());
        for event in [
            FileDropEvent::Entered { position, paths },
            FileDropEvent::Pending { position },
            FileDropEvent::Submit { position },
        ] {
            window.dispatch_event(PlatformInput::FileDrop(event), cx);
            window.render_frame(cx);
        }
    })
    .unwrap();
}

#[gpui_kit::test]
fn replay_import_when_library_missing_then_match_archive_and_return(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let temp = tempfile::tempdir().unwrap();
    let osr = temp.path().join("test.OSR");
    let osz = temp.path().join("map.osz");
    std::fs::write(&osr, fixture(&osz)).unwrap();
    let (handle, view) = profile(cx, 930., 600.);
    cx.update_window(handle.into(), |_, w, cx| {
        w.render_frame(cx);
        assert!(w.find("import-replay").visible());
        w.click("import-replay", cx);
    })
    .unwrap();
    assert!(cx.did_prompt_for_paths());
    cx.simulate_path_prompt_response(move |opts| {
        assert!(opts.files && !opts.multiple);
        Some(vec![osr])
    });
    wait_for_load(cx, &view);
    cx.update(|cx| {
        assert!(matches!(
            view.read(cx).preview.state(),
            PreviewState::Failed(_)
        ))
    });
    cx.update_window(handle.into(), |_, w, cx| {
        w.render_frame(cx);
        w.click("recording-map", cx);
    })
    .unwrap();
    cx.simulate_path_prompt_response(move |_| Some(vec![osz]));
    wait_for_load(cx, &view);
    cx.update(|cx| assert!(view.read(cx).preview.playback().is_some()));
    cx.simulate_keystrokes(handle.into(), "escape");
    cx.update(|cx| {
        assert!(!view.read(cx).preview.is_open());
        assert!(view.read(cx).tab == Tab::Profile);
    });
    cx.update_window(handle.into(), |_, w, _| w.remove_window())
        .unwrap();
}

#[gpui_kit::test]
fn unpaired_recording_keeps_inputs_and_restores_the_same_file_after_pairing(
    cx: &mut TestAppContext,
) {
    cx.update(gpui_kit::init);
    let temp = tempfile::tempdir().unwrap();
    let osr = temp.path().join("input-only.osr");
    let osz = temp.path().join("original.osz");
    let (handle, view) = profile(cx, 930., 600.);
    for mode in [3, 2, 1, 0] {
        let bytes = if mode == 0 {
            fixture(&osz)
        } else {
            crate::replay::test_input_osr(&"d".repeat(32), mode, true)
        };
        std::fs::write(&osr, bytes).unwrap();
        drop_files(cx, handle, vec![osr.clone()]);
        wait_for_load(cx, &view);
        cx.update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            assert!(view.read(cx).preview.allow_input_only);
            assert!(w.find("recording-inputs").bounds().right() <= px(930.));
            w.click("recording-inputs", cx);
        })
        .unwrap();
        wait_for_load(cx, &view);
        let weak = cx
            .update_window(handle.into(), |_, w, cx| {
                w.render_frame(cx);
                assert!(!view.read(cx).preview.allow_input_only);
                let child = view.read(cx).preview.playback().unwrap().clone();
                let p = &child.read(cx).player;
                let track = p.replay.as_ref().unwrap();
                let lanes = track.lanes.as_ref().unwrap();
                assert_eq!(lanes.mode, mode);
                assert_eq!(lanes.lanes.len(), [2, 4, 1, 4][mode as usize]);
                assert!(lanes.input_only && !lanes.checked && lanes.progress(1000.).is_none());
                assert!(w.try_find("replay-clips").is_none());
                assert!(track.mistakes.is_empty() && track.judgements.events.is_empty());
                assert!(!p.has_audio() && p.media.chart.notes.is_empty());
                let weak = std::sync::Arc::downgrade(lanes);
                for id in [
                    "input-map",
                    "input-history",
                    "replay-play",
                    "replay-timeline",
                ] {
                    let b = w.find(id).bounds();
                    assert!(
                        w.find(id).visible() && b.right() <= px(930.) && b.bottom() <= px(600.),
                        "{id}"
                    );
                }
                if mode == 0 {
                    child.update(cx, |v, cx| {
                        let player = &mut v.player;
                        if player.playing {
                            player.toggle_play();
                        }
                        player.set_watch_rate(0.5);
                        player.seek(800.);
                        player.mark_a();
                        player.seek(1800.);
                        player.mark_b();
                        player.seek(1400.);
                        cx.notify();
                    });
                    w.render_frame(cx);
                    w.click("input-map", cx);
                } else {
                    w.click("replay-back", cx);
                }
                weak
            })
            .unwrap();
        if mode == 0 {
            assert!(cx.did_prompt_for_paths());
            let wrong = temp.path().join("wrong.osz");
            std::fs::write(&wrong, b"not a zip").unwrap();
            cx.simulate_path_prompt_response(move |_| Some(vec![wrong]));
            wait_for_load(cx, &view);
            cx.update(|cx| assert!(view.read(cx).preview.allow_input_only));
            // 单文件的难度版本不符也要保留同一场录像的操作记录和恢复点。
            let direct = temp.path().join("original.OSU");
            std::fs::write(&direct, b"osu file format v14\n").unwrap();
            drop_files(cx, handle, vec![direct.clone()]);
            wait_for_load(cx, &view);
            cx.update(|cx| assert!(view.read(cx).preview.allow_input_only));
            let mut source = zip::ZipArchive::new(std::fs::File::open(&osz).unwrap()).unwrap();
            let mut correct = std::fs::File::create(&direct).unwrap();
            std::io::copy(&mut source.by_name("1.osu").unwrap(), &mut correct).unwrap();
            drop(correct);
            // 补谱失败后改用单个难度重试，仍能恢复之前的时刻和循环。
            drop_files(cx, handle, vec![direct]);
            wait_for_load(cx, &view);
            cx.update(|cx| {
                let p = &view.read(cx).preview.playback().unwrap().read(cx).player;
                assert!(p.replay.as_ref().unwrap().lanes.is_none());
                assert_eq!(p.position(), 1400.);
                assert_eq!(p.loop_start, Some(800.));
                assert_eq!(p.loop_end, Some(1800.));
                assert!(!p.playing && p.watch_rate == 0.5);
            });
        }
        cx.update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            w.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert!(weak.upgrade().is_none());
    }
    std::fs::write(&osr, b"bad replay").unwrap();
    drop_files(cx, handle, vec![osr]);
    wait_for_load(cx, &view);
    cx.update(|cx| {
        let preview = &view.read(cx).preview;
        assert!(matches!(preview.state(), PreviewState::Failed(_)));
        assert!(!preview.allow_input_only);
    });
    cx.update_window(handle.into(), |_, w, _| w.remove_window())
        .unwrap();
}

#[gpui_kit::test]
fn replay_drop_controls_and_layout(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let temp = tempfile::tempdir().unwrap();
    let osr = temp.path().join("test.osr");
    let osz = temp.path().join("map.osz");
    std::fs::write(&osr, fixture(&osz)).unwrap();
    for (width, height) in [
        (930., 600.),
        (930., 725.),
        (930., 850.),
        (930., 940.),
        (1280., 720.),
        (1420., 908.),
        (2560., 1392.),
    ] {
        let (handle, view) = profile(cx, width, height);
        drop_files(cx, handle, vec![osz.clone(), osr.clone()]);
        wait_for_load(cx, &view);
        let child = cx.update(|cx| {
            view.read(cx)
                .preview
                .playback()
                .expect("file drop should open replay")
                .clone()
        });
        cx.update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            w.click("replay-play", cx);
            assert!(!child.read(cx).player.playing);
            for id in [
                "replay-back",
                "replay-settings",
                "replay-mistakes",
                "replay-alignment",
                "replay-accuracy",
                "replay-current-score",
                "replay-field",
                "replay-kps",
                "replay-keys",
                "replay-intervals",
                "replay-timeline",
                "replay-prev",
                "replay-next",
                "replay-mute",
                "replay-loop-a",
                "replay-loop-b",
                "replay-loop-clear",
            ] {
                let el = w.find(id);
                let b = el.bounds();
                assert!(
                    el.visible()
                        && b.left() >= px(0.)
                        && b.right() <= px(width)
                        && b.bottom() <= px(height)
                        && b.size.height > px(0.),
                    "{width}×{height} {id} {el:?}"
                );
            }
            let accuracy = w.find("replay-accuracy").bounds();
            assert!(w.try_find("replay-compact-hud").is_none());
            assert!(
                accuracy.size.width >= px(86.),
                "{width}×{height} {accuracy:?}"
            );
            let plot = w.find("replay-intervals").bounds();
            let keys = w.find("replay-keys").bounds();
            let left = w.find("replay-left-total").bounds();
            let right = w.find("replay-right-total").bounds();
            assert!(
                left.left() >= keys.left()
                    && left.right() < right.left()
                    && right.right() < keys.right()
            );
            assert!(
                plot.size.height >= px(32.)
                    && plot.top() >= w.find("replay-keys").bounds().bottom(),
                "{width}×{height} {plot:?}"
            );
            assert!(w.find("replay-timeline").bounds().size.width > px(140.));
            if height >= 940. {
                let b = w.find("replay-nearby").bounds();
                assert!(
                    b.top() > plot.bottom() && b.bottom() <= w.find("replay-loop-a").bounds().top()
                );
                let track = child.read(cx).player.replay.as_ref().unwrap();
                let hit = track.judgements.mistakes()[1];
                let ms = track.judgements.events[hit].ms;
                w.click(("mistake-jump", 1usize), cx);
                assert_eq!(child.read(cx).player.position(), ms);
                assert!(!child.read(cx).player.playing);
            } else {
                assert!(w.try_find("replay-nearby").is_none());
            }
            assert!(w.find("replay-field").bounds().size.height >= px(320.));
            assert!(
                w.find("replay-loop-b").bounds().bottom()
                    <= w.find("replay-timeline").bounds().top()
            );
            w.click("replay-settings", cx);
            w.render_frame(cx);
            let compact = w.find("replay-compact-hud").bounds();
            let field = w.find("replay-field").bounds();
            let score = w.find("replay-current-score").bounds();
            assert!(compact.bottom() <= field.top() && compact.right() < px(width));
            assert!(score.right() < compact.left() && score.size.width >= px(97.));
            assert!(w.find("replay-player-name").bounds().bottom() <= score.top());
            assert!(w.find("replay-compact-accuracy").bounds().size.width >= px(62.));
            assert!(w.try_find("replay-health").is_none());
            for id in [
                "replay-lazer",
                "replay-folder",
                "replay-osk",
                "replay-hud",
                "replay-dimming",
                "replay-native",
                "replay-sounds",
                "replay-story",
                "replay-video",
                "replay-stats-back",
            ] {
                let element = w.find(id);
                assert!(
                    element.visible()
                        && element.bounds().bottom() <= w.find("replay-timeline").bounds().top(),
                    "{width}×{height} {id}"
                );
            }
            assert!(
                w.find("replay-dimming").bounds().bottom() + px(8.)
                    < w.find("replay-field").bounds().bottom()
            );
            w.click("replay-hud", cx);
            assert!(!view.read(cx).library.settings.replay.skin_hud);
            w.click(("replay-dim", 3usize), cx);
            assert_eq!(view.read(cx).library.settings.replay.dim, Some(70));
            w.click("replay-sounds", cx);
            assert!(!view.read(cx).library.settings.replay.hits);
            w.click("replay-video", cx);
            assert!(!view.read(cx).library.settings.replay.video);
            w.click("replay-story", cx);
            assert!(
                !child
                    .read(cx)
                    .player
                    .replay
                    .as_ref()
                    .unwrap()
                    .options
                    .storyboard
            );
            w.click("replay-stats-back", cx);
            w.render_frame(cx);
            w.click(("replay-speed", 1usize), cx);
            assert_eq!(child.read(cx).player.watch_rate, 0.5);
            let bar = w.find("replay-timeline").bounds();
            w.drag(
                bar.center(),
                point(bar.left() + bar.size.width * 0.3, bar.center().y),
                cx,
            );
            assert!(child.read(cx).scrub.is_none());
            assert!((child.read(cx).player.position() - 1500.).abs() < 20.);
            w.click("replay-timeline", cx);
            assert!(
                (child.read(cx).player.position() - 2500.).abs() < 20.,
                "{}",
                child.read(cx).player.position()
            );
            w.click("replay-prev", cx);
            assert_eq!(child.read(cx).player.position(), 1700.);
            w.click("replay-loop-a", cx);
            w.click("replay-next", cx);
            w.click("replay-loop-b", cx);
            assert_eq!(child.read(cx).player.loop_end, Some(5000.));
            assert_eq!(child.read(cx).player.position(), 1700.);
            w.click("replay-loop-clear", cx);
            assert_eq!(child.read(cx).player.loop_start, None);
            w.click("replay-mute", cx);
            assert!(child.read(cx).player.muted);
        })
        .unwrap();
        cx.simulate_keystrokes(handle.into(), ",");
        cx.update(|cx| assert_eq!(child.read(cx).player.position(), 1500.));
        cx.simulate_keystrokes(handle.into(), "[ . ]");
        cx.update(|cx| {
            assert_eq!(
                (
                    child.read(cx).player.loop_start,
                    child.read(cx).player.loop_end
                ),
                (Some(1500.), Some(1700.))
            )
        });
        let weak = child.downgrade();
        drop(child);
        cx.update_window(handle.into(), |_, w, cx| {
            w.click("replay-back", cx);
            w.render_frame(cx);
            assert!(!view.read(cx).preview.is_open());
            assert!(w.find("import-replay").visible());
            w.remove_window();
        })
        .unwrap();
        cx.run_until_parked();
        assert!(weak.upgrade().is_none());
    }
}

#[gpui_kit::test]
fn expanded_replay_keeps_one_session_and_restores_the_active_panel(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    cx.background_executor.allow_parking();
    let temp = tempfile::tempdir().unwrap();
    let osz = temp.path().join("map.osz");
    let osr = temp.path().join("test.osr");
    std::fs::write(&osr, fixture(&osz)).unwrap();
    let (handle, view) = profile(cx, 930., 600.);
    drop_files(cx, handle, vec![osz, osr]);
    wait_for_load(cx, &view);
    let player = cx.update(|cx| view.read(cx).preview.playback().unwrap().clone());
    cx.update_window(handle.into(), |_, w, cx| {
        player.update(cx, |v, cx| {
            v.player.pause_replay();
            v.player.set_watch_rate(0.75);
            v.player.seek(1400.);
            v.player.mark_a();
            v.player.seek(2100.);
            v.player.mark_b();
            cx.notify();
        });
        w.render_frame(cx);
        w.click("replay-settings", cx);
        w.render_frame(cx);
        assert!(player.read(cx).options_open);
        w.click("viewer-expand", cx);
    })
    .unwrap();
    for (width, height) in [(930., 600.), (1420., 908.), (888., 558.)] {
        cx.simulate_window_resize(handle.into(), size(px(width), px(height)));
        cx.update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            let field = w.find("replay-field").bounds();
            assert!(field.size.width >= px(width - 3.) && field.size.height >= px(height - 122.));
            assert!(w.try_find("replay-settings").is_none() && w.try_find("movie-open").is_none());
            assert!(w.find("replay-compact-accuracy").visible());
            assert!(w.find("replay-timeline").bounds().size.width > px(160.));
            assert!(
                w.find("replay-current-score").bounds().right()
                    < w.find("replay-mute").bounds().left()
            );
            assert_eq!(view.read(cx).preview.playback().unwrap(), &player);
            let p = &player.read(cx).player;
            assert_eq!(
                (p.position(), p.loop_start, p.loop_end),
                (1400., Some(1400.), Some(2100.))
            );
            assert_eq!(p.watch_rate, 0.75);
            assert!(!p.playing);
            w.hover("replay-timeline", cx);
            w.render_frame(cx);
            assert!(w.find("timeline-time").visible());
            w.click("replay-tools", cx);
            w.render_frame(cx);
            let tools = w.find("replay-tools-panel").bounds();
            assert!(tools.bottom() <= field.bottom() && tools.right() <= field.right());
            assert!(tools.top() >= field.top() && tools.left() >= field.left());
            w.click(("replay-speed", 0usize), cx);
            w.render_frame(cx);
            assert_eq!(player.read(cx).player.watch_rate, 0.25);
            w.click(("replay-speed", 2usize), cx);
            w.render_frame(cx);
            w.click("viewer-keys", cx);
            w.render_frame(cx);
            for command in crate::studio::PlaybackCommand::REPLAY {
                assert!(w.find(("viewer-command", command as usize)).visible());
            }
            w.press("escape", cx);
            w.render_frame(cx);
            assert!(player.read(cx).tools_open() && !view.read(cx).preview.keys_open);
            w.press("escape", cx);
            w.render_frame(cx);
            assert!(player.read(cx).expanded() && w.try_find("replay-tools-panel").is_none());
            w.click("replay-tools", cx);
            w.render_frame(cx);
            w.click("replay-tools-backdrop", cx);
            w.render_frame(cx);
            assert!(!player.read(cx).tools_open() && !player.read(cx).player.playing);
        })
        .unwrap();
    }
    cx.update_window(handle.into(), |_, w, cx| {
        w.click("replay-tools", cx);
        w.render_frame(cx);
        w.click("replay-loop-clear", cx);
        w.render_frame(cx);
        let p = &player.read(cx).player;
        assert_eq!((p.loop_start, p.loop_end), (None, None));
        assert_eq!(p.position(), 1400.);
        w.click("replay-loop-a", cx);
        w.render_frame(cx);
        assert_eq!(player.read(cx).player.loop_start, Some(1400.));
        w.press("f", cx);
        w.render_frame(cx);
        assert!(w.find("replay-stats-back").visible());
        assert!(w.try_find("replay-tools-panel").is_none());
        assert!(player.read(cx).options_open && !player.read(cx).expanded());
        w.click("replay-back", cx);
        w.render_frame(cx);
        assert!(w.try_find("viewer-expand").is_none());
        w.remove_window();
    })
    .unwrap();
}

#[gpui_kit::test]
fn hidden_replay_pauses_and_only_auto_resumes_if_playing(cx: &mut TestAppContext) {
    use gpui_kit::WindowVisibility;
    cx.update(gpui_kit::init);
    let temp = tempfile::tempdir().unwrap();
    let osr = temp.path().join("test.osr");
    let osz = temp.path().join("map.osz");
    std::fs::write(&osr, fixture(&osz)).unwrap();
    let (handle, view) = profile(cx, 930., 600.);
    drop_files(cx, handle, vec![osr, osz]);
    wait_for_load(cx, &view);
    let child = cx.update(|cx| view.read(cx).preview.playback().unwrap().clone());
    for was_playing in [true, false] {
        cx.update(|cx| {
            child.update(cx, |v, _| {
                if v.player.playing != was_playing {
                    v.player.toggle_play();
                }
                v.player.seek(500.);
            })
        });
        cx.simulate_window_visibility_change(handle.into(), WindowVisibility::Hidden);
        cx.run_until_parked();
        cx.update(|cx| assert!(!child.read(cx).player.playing));
        cx.simulate_window_visibility_change(handle.into(), WindowVisibility::Visible);
        cx.run_until_parked();
        cx.update(|cx| assert_eq!(child.read(cx).player.playing, was_playing));
    }
    cx.update_window(handle.into(), |_, w, _| w.remove_window())
        .unwrap();
}

#[gpui_kit::test]
fn closing_replay_during_decode_ignores_late_result(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let temp = tempfile::tempdir().unwrap();
    let osr = temp.path().join("test.osr");
    let osz = temp.path().join("map.osz");
    std::fs::write(&osr, fixture(&osz)).unwrap();
    let (handle, view) = profile(cx, 930., 600.);
    drop_files(cx, handle, vec![osr, osz]);
    cx.update_window(handle.into(), |_, w, cx| {
        assert!(view.read(cx).preview.is_replay());
        view.update(cx, |s, cx| s.close_preview(cx));
        w.remove_window()
    })
    .unwrap();
    cx.run_until_parked();
    cx.update(|cx| assert!(!view.read(cx).preview.is_open()));
}

#[gpui_kit::test]
fn standard_replay_end_marker_pauses_at_failure_but_keeps_late_input(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let dir = tempfile::tempdir().unwrap();
    let map = dir.path().join("failure.osz");
    let osr = dir.path().join("failure.osr");
    let hash = crate::replay::Replay::parse(&fixture(&map))
        .unwrap()
        .beatmap_md5;
    let (window, studio) = profile(cx, 930., 600.);
    for nf in [false, true] {
        std::fs::write(&osr, crate::replay::test_health_osr(&hash, nf)).unwrap();
        drop_files(cx, window, vec![osr.clone(), map.clone()]);
        wait_for_load(cx, &studio);
        cx.update_window(window.into(), |_, w, cx| {
            w.render_frame(cx);
            let child = studio.read(cx).preview.playback().unwrap().clone();
            let player = &child.read(cx).player;
            assert_eq!(player.media.chart.duration, 5000.);
            let track = player.replay.as_ref().unwrap();
            assert_eq!(track.end_marker(), (!nf).then_some(2900.));
            if nf {
                assert!(w.try_find("replay-counted-until").is_none());
            } else {
                let marker = w.find("replay-counted-until");
                assert!(
                    marker.visible()
                        && marker.bounds().right() < w.find("replay-field").bounds().right()
                );
                w.click("replay-counted-until", cx);
                assert!(!child.read(cx).player.playing);
                assert_eq!(child.read(cx).player.position(), 2900.);
                assert!(w.find("replay-health").visible());
                assert!(w.try_find("replay-compact-accuracy").is_none());
                w.click("replay-settings", cx);
                let hud = w.find("replay-compact-hud").bounds();
                assert!(w.find("replay-health").visible());
                assert!(w.find("replay-compact-accuracy").visible());
                assert!(hud.bottom() < w.find("replay-counted-until").bounds().top());
                assert!(hud.right() < w.find("replay-player").bounds().right());
                let health = w.find("replay-health").bounds();
                assert!(health.bottom() < w.find("replay-field").bounds().top());
                assert!(health.left() > w.find("replay-player-name").bounds().right());
                assert!(health.right() < w.find("replay-settings").bounds().left());
                w.click("replay-stats-back", cx);
                w.click("replay-next", cx);
                assert_eq!(child.read(cx).player.position(), 5000.);
                let key = child
                    .read(cx)
                    .player
                    .replay
                    .as_ref()
                    .unwrap()
                    .clip_key
                    .unwrap();
                let clip = crate::preview::recording::clips::Clip::new(key, 3000., 4250.).unwrap();
                child.update(cx, |v, cx| {
                    v.set_clip(clip, true, cx);
                    v.start_saved_clips(cx);
                    assert!(v.clips_open());
                    assert!(v.player.loop_start.is_none() && !v.player.playing);
                });
                w.render_frame(cx);
                w.click(("clip-play", 0usize), cx);
                assert!(child.read(cx).player.playing);
                assert_eq!(child.read(cx).loop_clip(), Some(clip));
            }
            w.click("replay-back", cx);
        })
        .unwrap();
    }
    cx.update_window(window.into(), |_, w, _| w.remove_window())
        .unwrap();
}
