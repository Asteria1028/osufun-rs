//! 通过原生文件拖放、文件选择器与控件测试解析到画布的完整链路，使用无音频的临时谱面。
mod inputs;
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
        if cx.update(|cx| !matches!(view.read(cx).preview.state(), PreviewState::Loading(_))) {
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
        (1280., 720.),
        (1420., 908.),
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
            assert!(
                plot.size.height >= px(32.)
                    && plot.top() >= w.find("replay-keys").bounds().bottom(),
                "{width}×{height} {plot:?}"
            );
            assert!(w.find("replay-timeline").bounds().size.width > px(140.));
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
fn practice_loads_selected_native_comparison_paused_and_releases_both(cx: &mut TestAppContext) {
    use crate::lazer::{
        file_id,
        practice::{Inventory, attempt_fixture},
    };
    use gpui_kit::WindowVisibility;
    use std::sync::{Arc, Mutex};
    cx.update(gpui_kit::init);
    cx.background_executor.allow_parking();
    let temp = tempfile::tempdir().unwrap();
    let (store, files) = attempt_fixture(temp.path()).unwrap();
    let (handle, view) = profile(cx, 930., 600.);
    cx.update(|cx| {
        view.update(cx, |s, cx| {
            s.tab = Tab::Practice;
            s.library.data_dir = Some(temp.path().to_owned());
            s.library.settings.live = false;
            s.practice.accounts = store.accounts().unwrap();
            s.practice.filter.actor = "id:42".into();
            s.practice.db = Some(Arc::new(Mutex::new(store)));
            s.practice.inventory = Some(Inventory {
                maps: 1,
                scores: 3,
                ..Default::default()
            });
            s.query_practice(false, cx);
        });
    });
    cx.run_until_parked();
    // PP 已经算好时，从同一首歌的分析页返回也要保留两项录像对照。
    let before = cx
        .update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            let p = &view.read(cx).practice;
            let row = p.selected.as_ref().unwrap();
            assert!(p.comparisons.previous.is_some() && p.comparisons.highest.is_some());
            let before = (row.score_key, row.fc.unwrap(), p.comparisons);
            w.click("practice-skills", cx);
            before
        })
        .unwrap();
    cx.run_until_parked();
    cx.update_window(handle.into(), |_, w, cx| {
        w.render_frame(cx);
        w.click("skills-back", cx);
        let p = &view.read(cx).practice;
        let row = p.selected.as_ref().unwrap();
        assert_eq!((row.score_key, row.fc.unwrap(), p.comparisons), before);
        assert!(!p.projecting);
    })
    .unwrap();
    for (id, index) in [("practice-previous", 1), ("practice-highest", 2)] {
        let requests = crate::test_audio::preview_requests();
        cx.update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            let last = w.find("practice-previous");
            let best = w.find("practice-highest");
            assert!(last.visible() && best.visible());
            assert!(
                last.bounds().right() < best.bounds().left() && best.bounds().right() <= px(930.)
            );
            w.click(id, cx);
        })
        .unwrap();
        if index == 1 {
            cx.simulate_window_visibility_change(handle.into(), WindowVisibility::Hidden);
        }
        let start = Instant::now();
        while !cx.update(|cx| view.read(cx).preview.is_open()) {
            cx.run_until_parked();
            assert!(start.elapsed() < Duration::from_secs(5), "未打开练习回放");
            std::thread::sleep(Duration::from_millis(5));
        }
        wait_for_load(cx, &view);
        cx.run_until_parked();
        if index == 1 {
            cx.simulate_window_visibility_change(handle.into(), WindowVisibility::Visible);
            cx.run_until_parked();
        }
        let weak = cx
            .update_window(handle.into(), |_, w, cx| {
                w.render_frame(cx);
                let state = &view.read(cx).preview;
                if let PreviewState::Failed(msg) = state.state() {
                    panic!("{msg}");
                }
                let v = state.playback().unwrap().read(cx);
                let first = &v.player.replay.as_ref().unwrap().data;
                let comparison = v.comparison.as_ref().unwrap();
                let second = &comparison
                    .companion()
                    .unwrap_or_else(|| panic!("{:?}", comparison.error))
                    .data;
                assert_eq!(file_id(&files[0]), Some(first.file_hash));
                assert_eq!(file_id(&files[index]), Some(second.file_hash));
                assert!(!v.player.playing);
                // 即使回放具备本机打击音素材，也不能在首次播放前请求输出设备。
                assert_eq!(crate::test_audio::preview_requests(), requests);
                let weak = [Arc::downgrade(first), Arc::downgrade(second)];
                if index == 2 {
                    w.click("compare-change", cx);
                    assert!(
                        view.read(cx)
                            .preview
                            .playback()
                            .unwrap()
                            .read(cx)
                            .comparison
                            .as_ref()
                            .unwrap()
                            .busy
                            .is_some()
                    );
                }
                w.click("replay-back", cx);
                w.render_frame(cx);
                weak
            })
            .unwrap();
        cx.run_until_parked();
        assert!(weak.iter().all(|w| w.upgrade().is_none()));
    }
    cx.update_window(handle.into(), |_, w, _| w.remove_window())
        .unwrap();
}

#[gpui_kit::test]
fn native_rounding_warning_cycles_through_borderline_hits_paused(cx: &mut TestAppContext) {
    use md5::{Digest, Md5};
    cx.update(gpui_kit::init);
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("limits.osu");
    let replay = temp.path().join("limits.osr");
    let raw = b"osu file format v14\n[General]\nMode:0\n[Metadata]\nTitle:Edges\nArtist:Example\nVersion:A\n[Difficulty]\nCircleSize:4\nOverallDifficulty:5\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n100,50,500,1,0\n200,100,1000,1,0\n300,100,1500,1,0\n";
    let mut bytes = crate::replay::test_modded_frames(
        &format!("{:x}", Md5::digest(raw)),
        "0|0|0|0,450|100|50|1,50|100|50|0,550|200|100|1,100|200|100|0,401|300|100|2,200|300|100|0,",
        r#"{"client_version":"2025.424.0-lazer","mods":[],"statistics":{"great":1,"ok":2}}"#,
    );
    bytes[1..5].copy_from_slice(&30_000_016_i32.to_le_bytes());
    std::fs::write(&path, raw).unwrap();
    std::fs::write(&replay, bytes).unwrap();
    let (handle, view) = profile(cx, 930., 600.);
    drop_files(cx, handle, vec![replay, path]);
    wait_for_load(cx, &view);
    cx.update_window(handle.into(), |_, w, cx| {
        let child = view.read(cx).preview.playback().unwrap().clone();
        child.update(cx, |v, cx| {
            v.player.pause_replay();
            v.player.seek(0.);
            cx.notify();
        });
        for ms in [450., 1050., 450.] {
            w.render_frame(cx);
            let item = w.find("replay-alignment");
            assert!(item.visible() && item.bounds().right() <= px(930.));
            w.click("replay-alignment", cx);
            let p = &child.read(cx).player;
            assert!(!p.playing);
            assert_eq!(p.position(), ms);
        }
        w.click("replay-back", cx);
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
fn replay_storyboard_reloads_only_visuals_and_discards_late_frames(cx: &mut TestAppContext) {
    use std::{
        io::{Cursor, Write},
        sync::Arc,
    };
    cx.update(gpui_kit::init);
    let temp = tempfile::tempdir().unwrap();
    let osr = temp.path().join("test.osr");
    let osz = temp.path().join("map.osz");
    std::fs::write(&osr, fixture(&osz)).unwrap();
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&osz)
        .unwrap();
    let mut zip = zip::ZipWriter::new_append(file).unwrap();
    let opts = zip::write::SimpleFileOptions::default();
    zip.start_file("test.osb", opts).unwrap();
    zip.write_all(b"[Events]\nSprite,Background,Centre,layer.png,320,240\n F,0,0,5000,1\nVideo,90000,film.mp4\n").unwrap();
    let mut image = Cursor::new(Vec::new());
    image::RgbaImage::new(64, 64)
        .write_to(&mut image, image::ImageFormat::Png)
        .unwrap();
    zip.start_file("layer.png", opts).unwrap();
    zip.write_all(image.get_ref()).unwrap();
    drop(zip.finish().unwrap());
    let (handle, view) = profile(cx, 1280., 720.);
    cx.update(|cx| view.update(cx, |s, _| s.library.settings.replay.storyboard = false));
    drop_files(cx, handle, vec![osr, osz]);
    wait_for_load(cx, &view);
    let child = cx.update(|cx| view.read(cx).preview.playback().unwrap().clone());
    let (time, data, video) = cx
        .update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            w.click("replay-play", cx);
            w.click("replay-settings", cx);
            let p = &child.read(cx).player;
            let track = p.replay.as_ref().unwrap();
            let story = track.storyboard.as_ref().unwrap();
            assert!(story.has_sprites() && !story.has_visuals());
            let saved = (
                p.position(),
                track.data.clone(),
                track.video.clone().unwrap(),
            );
            w.click("replay-story", cx);
            w.click("replay-story", cx);
            saved
        })
        .unwrap();
    cx.run_until_parked();
    cx.update_window(handle.into(), |_, w, cx| {
        let track = child.read(cx).player.replay.as_ref().unwrap();
        assert!(!track.storyboard.as_ref().unwrap().has_visuals());
        w.click("replay-story", cx);
    })
    .unwrap();
    cx.run_until_parked();
    let loaded = cx
        .update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            let p = &child.read(cx).player;
            assert!(!p.playing && p.position() == time);
            let track = p.replay.as_ref().unwrap();
            assert!(Arc::ptr_eq(&data, &track.data));
            assert!(Arc::ptr_eq(&video, track.video.as_ref().unwrap()));
            let story = track.storyboard.as_ref().unwrap();
            assert!(story.has_visuals());
            let weak = Arc::downgrade(story);
            w.click(("replay-dim", 4usize), cx);
            assert!(
                !child
                    .read(cx)
                    .player
                    .replay
                    .as_ref()
                    .unwrap()
                    .options
                    .video_visible()
            );
            w.click("replay-story", cx);
            w.render_frame(cx);
            w.render_frame(cx);
            weak
        })
        .unwrap();
    cx.run_until_parked();
    assert!(loaded.upgrade().is_none());
}

#[gpui_kit::test]
fn replay_skin_drop_preserves_paused_time_and_loop(cx: &mut TestAppContext) {
    use crate::preview::recording::{aim::Filter, analysis::Metric};
    use std::{io::Write, sync::Arc};
    cx.update(gpui_kit::init);
    let temp = tempfile::tempdir().unwrap();
    let osr = temp.path().join("test.osr");
    let osz = temp.path().join("map.osz");
    let osk = temp.path().join("test.osk");
    std::fs::write(&osr, fixture(&osz)).unwrap();
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&osk).unwrap());
    zip.start_file("skin.ini", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(b"[General]\nName: Timing Test\n[Colours]\nCombo1: 144,72,166\n")
        .unwrap();
    zip.finish().unwrap();
    let (handle, view) = profile(cx, 930., 600.);
    drop_files(cx, handle, vec![osr, osz]);
    wait_for_load(cx, &view);
    cx.update(|cx| {
        let entity = view.read(cx).preview.playback().unwrap().clone();
        entity.update(cx, |v, cx| {
            let p = &mut v.player;
            p.toggle_play();
            p.set_watch_rate(0.5);
            p.seek(500.);
            p.mark_a();
            p.seek(2500.);
            p.mark_b();
            p.seek(1900.);
            v.toggle_review(cx);
            v.choose_metric(Metric::Stability, cx);
            v.review.filter = Filter::Miss;
            v.review.zoom = 2;
            v.options_open = true;
            cx.notify()
        });
    });
    cx.run_until_parked();
    let (old_data, cache) = cx.update(|cx| {
        let v = view.read(cx).preview.playback().unwrap().read(cx);
        let t = v.player.replay.as_ref().unwrap();
        assert!(v.review.data.is_some());
        (Arc::downgrade(&t.data), Arc::downgrade(&t.pp_cache))
    });
    drop_files(cx, handle, vec![osk.clone()]);
    wait_for_load(cx, &view);
    cx.update_window(handle.into(), |_, w, cx| {
        w.render_frame(cx);
        let s = view.read(cx);
        assert_eq!(
            s.library.settings.replay.skin,
            crate::preferences::ReplaySkin::File(osk)
        );
        let p = &s.preview.playback().unwrap().read(cx).player;
        assert!(!p.playing);
        assert_eq!(
            (p.position(), p.loop_start, p.loop_end, p.watch_rate),
            (1900., Some(500.), Some(2500.), 0.5)
        );
        let track = p.replay.as_ref().unwrap();
        assert_eq!(track.skin.as_ref().unwrap().name, "Timing Test");
        let playback = s.preview.playback().unwrap().read(cx);
        assert!(playback.options_open && playback.review.open);
        assert_eq!(playback.review.metric, Metric::Stability);
        assert!(playback.review.filter == Filter::Miss);
        assert_eq!(playback.review.zoom, 2);
        assert!(Arc::ptr_eq(&cache.upgrade().unwrap(), &track.pp_cache));
        assert!(old_data.upgrade().is_none());
        w.click("replay-stats-back", cx);
        w.render_frame(cx);
        assert!(w.find("review-trends").visible());
        w.click("replay-back", cx);
        w.remove_window();
    })
    .unwrap();
    cx.run_until_parked();
    assert!(cache.upgrade().is_none());
}

#[gpui_kit::test]
fn mistake_navigation_and_marker_review_do_not_toggle_the_stage_twice(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let temp = tempfile::tempdir().unwrap();
    let osr = temp.path().join("test.osr");
    let osz = temp.path().join("map.osz");
    std::fs::write(&osr, fixture(&osz)).unwrap();
    let (handle, view) = profile(cx, 930., 600.);
    drop_files(cx, handle, vec![osr, osz]);
    wait_for_load(cx, &view);
    cx.update_window(handle.into(), |_, w, cx| {
        let child = view.read(cx).preview.playback().unwrap().clone();
        w.render_frame(cx);
        w.click("replay-mistake-next", cx);
        w.render_frame(cx);
        let p = &child.read(cx).player;
        assert!(!p.playing);
        let markers = &p.replay.as_ref().unwrap().mistakes;
        assert!(markers.len() >= 2);
        let second = markers[1];
        assert!((p.position() - p.media.chart.duration * markers[0]).abs() < 0.1);
        w.click("replay-review", cx);
        let p = &child.read(cx).player;
        assert!(p.playing && p.loop_start == Some(0.));
        let end = p.loop_end.unwrap();
        w.click("replay-loop-clear", cx);
        let bar = w.find("replay-timeline").bounds();
        let marker = point(bar.left() + bar.size.width * second, bar.bottom() - px(3.));
        w.drag(marker, marker, cx);
        let p = &child.read(cx).player;
        assert!(p.playing && p.loop_end.is_some_and(|t| t > end));
        w.click("replay-back", cx);
        w.remove_window();
    })
    .unwrap();
}

#[gpui_kit::test]
fn review_crosshair_stays_on_the_note_when_the_skin_frames_the_field(cx: &mut TestAppContext) {
    use crate::skin::Skin;
    use std::sync::{Arc, atomic::AtomicBool};

    cx.update(gpui_kit::init);
    let dir = tempfile::tempdir().unwrap();
    let osr = dir.path().join("test.osr");
    let osz = dir.path().join("map.osz");
    std::fs::write(&osr, fixture(&osz)).unwrap();
    std::fs::write(
        dir.path().join("MainHUDComponents.json"),
        br#"[{"Type":"LegacyHealthDisplay","Anchor":9,"Origin":9}]"#,
    )
    .unwrap();
    image::RgbaImage::from_pixel(1366, 786, image::Rgba([23, 42, 99, 90]))
        .save(dir.path().join("scorebar-bg.png"))
        .unwrap();
    let skin = Arc::new(Skin::load(dir.path(), &AtomicBool::new(false)).unwrap());

    // 分别让宽度和高度限制装饰框的尺寸。切换 HUD 后必须按当前实际游戏区重新定位。
    for (width, height) in [(930., 850.), (1240., 725.)] {
        let (handle, view) = profile(cx, width, height);
        drop_files(cx, handle, vec![osr.clone(), osz.clone()]);
        wait_for_load(cx, &view);
        let playback = cx
            .update_window(handle.into(), |_, w, cx| {
                w.render_frame(cx);
                w.click("replay-play", cx);
                w.click("replay-analysis", cx);
                view.read(cx).preview.playback().unwrap().clone()
            })
            .unwrap();
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            w.click(("review-filter", 3usize), cx);
            for hud in [false, true, false] {
                playback.update(cx, |s, cx| {
                    let track = s.player.replay.as_mut().unwrap();
                    track.skin = Some(skin.clone());
                    track.options.skin_hud = hud;
                    cx.notify();
                });
                w.render_frame(cx);
                let bounds = w.find("replay-field").bounds();
                assert_eq!(bounds, w.find("review-aim-overlay").bounds());
                assert_eq!(w.try_find("replay-compact-hud").is_none(), hud);
                let stage = if hud {
                    skin.framed_field(bounds).unwrap()
                } else {
                    bounds
                };
                let s = playback.read(cx);
                let track = s.player.replay.as_ref().unwrap();
                let index = s.review.ordinal(track, s.player.position()).unwrap();
                let note = s
                    .review
                    .data
                    .as_ref()
                    .unwrap()
                    .aim
                    .detail(s.review.indices()[index], &track.data, &track.judgements)
                    .unwrap()
                    .center;
                let scale =
                    (f32::from(stage.size.width) / 640.).min(f32::from(stage.size.height) / 480.);
                let center = stage.center()
                    + point(px((note.0 - 256.) * scale), px((note.1 - 192.) * scale));
                // 检查实际绘制的十字线，而非只比较两个图层的外框。
                let quads = w.painted_quads();
                let dpi = w.scale_factor();
                for (x, y) in [(13., 1.7), (1.7, 13.)] {
                    assert!(
                        quads.iter().any(|q| {
                            // GPUI 对每条边独立取整，宽高可能相差一个物理像素。
                            (q.bounds.size.width.0 - x * dpi).abs() <= 1.
                                && (q.bounds.size.height.0 - y * dpi).abs() <= 1.
                                && q.bounds.contains(&center.scale(dpi))
                        }),
                        "{width}×{height}, hud={hud}, expected {center:?}"
                    );
                }
            }
            w.click("replay-back", cx);
            w.remove_window();
        })
        .unwrap();
    }
}

#[gpui_kit::test]
fn review_tabs_filters_seek_and_zoom_share_the_replay_clock(cx: &mut TestAppContext) {
    use crate::preview::recording::{aim::Filter, analysis::Metric};
    cx.update(gpui_kit::init);
    let temp = tempfile::tempdir().unwrap();
    let osr = temp.path().join("test.osr");
    let osz = temp.path().join("map.osz");
    std::fs::write(&osr, fixture(&osz)).unwrap();
    for (width, height) in [(930., 600.), (1120., 725.), (1420., 908.)] {
        let (handle, view) = profile(cx, width, height);
        cx.update(|cx| {
            view.update(cx, |s, _| {
                s.library.tapping.history.push(crate::tapping::Record {
                    seconds: 10,
                    peak: 15,
                    ..Default::default()
                })
            })
        });
        drop_files(cx, handle, vec![osr.clone(), osz.clone()]);
        wait_for_load(cx, &view);
        let child = cx
            .update_window(handle.into(), |_, w, cx| {
                let child = view.read(cx).preview.playback().unwrap().clone();
                assert!(child.read(cx).review.data.is_none());
                w.render_frame(cx);
                w.click("replay-play", cx);
                w.click("replay-analysis", cx);
                child
            })
            .unwrap();
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            let s = child.read(cx);
            assert!(s.review.open && !s.review.pending && s.review.data.is_some());
            let score = w.find("replay-current-score").bounds();
            assert!(score.bottom() <= w.find("replay-field").bounds().top());
            assert!(score.size.width >= px(97.));
            let bar = w.find("review-trends").bounds();
            assert!(w.find("trend-plus").bounds().right() <= bar.right());
            let controls = w.find("replay-timeline").bounds();
            assert!(
                bar.bottom() <= controls.top()
                    && bar.top() >= w.find("replay-field").bounds().bottom() - px(1.)
            );
            assert!(
                w.find("replay-field").bounds().size.height >= px(243.),
                "{width} {height} {:?}",
                w.find("replay-field").bounds()
            );
            assert!(w.find("review-plot").bounds().size.width > px(320.));
            for id in [
                "replay-analysis",
                "review-aim",
                "review-keys",
                "review-detail",
                "review-next",
                "review-locate",
                "review-save",
                "review-loop",
                "review-timing",
                "review-plot",
                "trend-plus",
                "trend-minus",
            ] {
                let el = w.find(id);
                let b = el.bounds();
                assert!(
                    el.visible()
                        && b.left() >= px(0.)
                        && b.right() <= px(width)
                        && b.bottom() <= controls.top()
                        && b.size.height > px(0.),
                    "{width}×{height} {id} {b:?} {controls:?}"
                );
            }
            assert!(
                w.find("review-timing").bounds().top() >= w.find("review-detail").bounds().bottom()
            );
            w.click(("review-filter", 5usize), cx);
            assert!(w.find("review-no-events").visible());
            w.click(("review-filter", 3usize), cx);
            let s = child.read(cx);
            assert_eq!(s.review.filter, Filter::Miss);
            assert!(s.review.indices().len() > 1);
            assert!(!s.player.playing && w.find("review-aim-overlay").visible());
            let first = s.player.position();
            w.click("review-next", cx);
            assert!(child.read(cx).player.position() > first);
            w.click("review-prev", cx);
            assert_eq!(child.read(cx).player.position(), first);
            w.click("review-save", cx);
            let saved = child.read(cx).clips.as_ref().unwrap().entries()[0];
            assert_eq!(child.read(cx).nearby_clip(first), Some(saved));
            assert!(!child.read(cx).player.playing);
            w.click("review-loop", cx);
            assert_eq!(child.read(cx).loop_clip(), Some(saved));
            assert!(child.read(cx).player.loop_end.is_some());
            w.click("review-loop", cx);
            assert!(child.read(cx).player.loop_end.is_none());
            w.click("review-locate", cx);
            assert!(!child.read(cx).player.playing);
        })
        .unwrap();
        cx.simulate_keystrokes(handle.into(), "k");
        let after = cx.update(|cx| child.read(cx).player.position());
        cx.simulate_keystrokes(handle.into(), "j");
        cx.update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            assert!(child.read(cx).player.position() < after);
            for (i, metric) in Metric::visible(false).into_iter().enumerate() {
                w.click(("trend-category", metric.group() as usize), cx);
                w.render_frame(cx);
                assert!(
                    w.find(("trend-metric", i)).bounds().right()
                        <= w.find("trend-minus").bounds().left()
                );
                w.click(("trend-metric", i), cx);
                assert_eq!(child.read(cx).review.trace.as_ref().unwrap().metric, metric);
            }
            w.click(("trend-category", Metric::Kps.group() as usize), cx);
            assert_eq!(child.read(cx).review.metric, Metric::Timing);
            w.click(("trend-category", Metric::Density.group() as usize), cx);
            assert_eq!(child.read(cx).review.metric, Metric::SpeedPressure);
            w.click("trend-plus", cx);
            let s = child.read(cx);
            assert_eq!(s.review.zoom, 1);
            let trace = s.review.trace.as_ref().unwrap();
            let target = trace.start + (trace.end - trace.start) * 0.73;
            let graph = w.find("review-plot").bounds();
            w.drag(
                graph.center(),
                point(graph.left() + graph.size.width * 0.73, graph.center().y),
                cx,
            );
            let s = child.read(cx);
            assert!(s.scrub.is_none() && !s.review.dragging);
            assert!(
                (s.player.position() - target).abs() < 16.,
                "{} vs {target}",
                s.player.position()
            );
            w.click("trend-reset", cx);
            assert_eq!(child.read(cx).review.zoom, 0);
            w.click("review-keys", cx);
            assert_eq!(child.read(cx).review.metric, Metric::Kps);
            let bars = w.find("replay-timeline").bounds();
            for id in ["review-peak", "review-stability", "review-comparison"] {
                let el = w.find(id);
                assert!(el.visible() && el.bounds().bottom() < bars.top());
            }
            let band = w.find(("review-band", 3usize));
            assert!(
                band.visible() && band.bounds().bottom() <= bars.top(),
                "{height:?} {:?} vs {bars:?}",
                band.bounds()
            );
            w.click("review-peak", cx);
            let s = child.read(cx);
            assert!(!s.player.playing);
            assert_eq!(
                s.player.position(),
                s.review.data.as_ref().unwrap().keys.peak_ms
            );
            w.click("replay-analysis", cx);
            assert!(w.find("replay-keys").visible());
            assert!(!child.read(cx).review.open);
            w.click("replay-analysis", cx);
            assert!(w.find("review-stability").visible());
            w.click("replay-back", cx);
            w.remove_window();
        })
        .unwrap();
        drop(child);
        cx.run_until_parked();
    }
}

#[gpui_kit::test]
fn closing_during_review_does_not_retain_the_player(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let temp = tempfile::tempdir().unwrap();
    let osr = temp.path().join("test.osr");
    let osz = temp.path().join("test.osz");
    std::fs::write(&osr, fixture(&osz)).unwrap();
    let (handle, view) = profile(cx, 930., 600.);
    drop_files(cx, handle, vec![osr, osz]);
    wait_for_load(cx, &view);
    let weak = cx
        .update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            let weak = view.read(cx).preview.playback().unwrap().downgrade();
            w.click("replay-analysis", cx);
            w.click("replay-back", cx);
            w.render_frame(cx);
            w.render_frame(cx);
            weak
        })
        .unwrap();
    cx.run_until_parked();
    assert!(weak.upgrade().is_none());
    cx.update(|cx| assert!(!view.read(cx).preview.is_open()));
}

#[gpui_kit::test]
fn compare_replay_drag_seek_shortcuts_and_release(cx: &mut TestAppContext) {
    use md5::{Digest, Md5};
    use std::{io::Write, sync::Arc};
    cx.update(gpui_kit::init);
    cx.background_executor.allow_parking();
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("shared.osz");
    let raw=b"osu file format v14\n[Metadata]\nTitle:Two views\nArtist:Example\nVersion:Test\n[Difficulty]\nCircleSize:4\nOverallDifficulty:5\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n100,50,500,1,0\n180,120,820,1,0\n240,180,1230,1,0\n256,192,1530,1,0\n434,250,3900,1,0\n";
    let hash = format!("{:x}", Md5::digest(raw));
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
    zip.start_file("test.osu", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(raw).unwrap();
    zip.finish().unwrap();
    let a = temp.path().join("a.osr");
    let b = temp.path().join("b.osr");
    let wrong = temp.path().join("wrong.osr");
    std::fs::write(&a, crate::replay::test_osr(&hash)).unwrap();
    std::fs::write(
        &b,
        crate::replay::test_modded_osr(&hash, r#"{"mods":[{"acronym":"DT"},{"acronym":"HR"}]}"#),
    )
    .unwrap();
    std::fs::write(&wrong, crate::replay::test_osr(&"e".repeat(32))).unwrap();
    for (width, height) in [(930., 600.), (1420., 908.)] {
        let (handle, view) = profile(cx, width, height);
        drop_files(cx, handle, vec![a.clone(), path.clone()]);
        wait_for_load(cx, &view);
        let child = cx.update(|cx| view.read(cx).preview.playback().unwrap().clone());
        cx.update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            w.click("replay-compare", cx);
            w.render_frame(cx);
            assert!(w.find("compare-file").visible());
            w.click("compare-file", cx);
        })
        .unwrap();
        cx.simulate_path_prompt_response(|_| Some(vec![wrong.clone()]));
        cx.run_until_parked();
        cx.update(|cx| {
            let s = child.read(cx);
            assert!(s.comparison.as_ref().unwrap().error.is_some());
            assert!(s.player.replay.is_some());
            assert!(!s.player.playing);
        });
        drop_files(cx, handle, vec![b.clone()]);
        cx.run_until_parked();
        let previous = cx.update(|cx| {
            child.update(cx, |v, _| {
                let c = v.comparison.as_mut().unwrap();
                c.trail = false;
                v.options_open = true;
                Arc::downgrade(&c.companion().unwrap().data)
            })
        });
        drop(child);
        cx.update(|cx| {
            view.update(cx, |s, cx| {
                s.apply_skin(crate::preferences::ReplaySkin::Native, cx)
            })
        });
        wait_for_load(cx, &view);
        let child = cx.update(|cx| view.read(cx).preview.playback().unwrap().clone());
        cx.update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            assert!(child.read(cx).options_open);
            let session = child.read(cx).comparison.as_ref().unwrap();
            assert!(!session.trail);
            assert!(Arc::ptr_eq(
                &previous.upgrade().unwrap(),
                &session.companion().unwrap().data
            ));
            w.click("replay-stats-back", cx);
        })
        .unwrap();
        let (weak, primary_curve, when) = cx
            .update_window(handle.into(), |_, w, cx| {
                w.render_frame(cx);
                let c = child.read(cx).comparison.as_ref().unwrap();
                let other = c.companion().unwrap();
                assert_eq!(other.relative_flip, (false, true));
                assert!(other.differences.len() >= 2);
                let times = other.differences.iter().map(|d| d.ms).collect::<Vec<_>>();
                let weak = Arc::downgrade(&other.data);
                let curve = Arc::downgrade(&other.primary_pp);
                for id in [
                    "replay-compare",
                    "compare-loop",
                    "compare-next",
                    "compare-change",
                    "replay-timeline",
                ] {
                    let element = w.find(id);
                    assert!(
                        element.visible()
                            && element.bounds().right() <= px(width)
                            && element.bounds().bottom() <= px(height),
                        "{id}: {:?}",
                        element.bounds()
                    );
                }
                child.update(cx, |v, cx| {
                    v.player.seek(0.);
                    cx.notify()
                });
                w.render_frame(cx);
                w.click("compare-next", cx);
                assert_eq!(child.read(cx).player.position(), times[0]);
                (weak, curve, times)
            })
            .unwrap();
        cx.simulate_keystrokes(handle.into(), "k");
        cx.update(|cx| assert_eq!(child.read(cx).player.position(), when[1]));
        cx.simulate_keystrokes(handle.into(), "j");
        cx.update(|cx| assert_eq!(child.read(cx).player.position(), when[0]));
        cx.update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            w.click("compare-loop", cx);
            assert!(child.read(cx).player.loop_end.is_some());
            w.render_frame(cx);
            assert!(w.find("compare-scope").visible());
            assert!(w.find("compare-segment").visible());
            let stats = child
                .read(cx)
                .comparison
                .as_ref()
                .unwrap()
                .segment()
                .unwrap();
            assert!(stats.shared > 0);
            let range = stats.range;
            w.click("compare-scope", cx);
            w.render_frame(cx);
            assert!(w.try_find("compare-segment").is_none());
            assert!(child.read(cx).comparison.as_ref().unwrap().cumulative);
            w.click("compare-scope", cx);
            w.click("replay-clips", cx);
            w.click("clip-save", cx);
            w.click(("clip-play", 0usize), cx);
            w.render_frame(cx);
            let stats = child
                .read(cx)
                .comparison
                .as_ref()
                .unwrap()
                .segment()
                .unwrap();
            assert_eq!(stats.range, range);
            assert!(w.find("compare-segment").visible());
            if width > 1000. {
                w.click("compare-visible", cx);
                // 换肤后保留了关闭的拖尾。先打开验证响应，再关闭。
                w.click("compare-trail", cx);
                assert!(child.read(cx).comparison.as_ref().unwrap().trail);
                w.click("compare-trail", cx);
                w.click(("cursor-b", 2usize), cx);
                let s = child.read(cx).comparison.as_ref().unwrap();
                assert!(!s.visible && !s.trail);
                assert_eq!(s.color, 0x75e9b6);
            }
            w.click("compare-change", cx);
            w.render_frame(cx);
            w.render_frame(cx);
            assert!(
                child
                    .read(cx)
                    .comparison
                    .as_ref()
                    .unwrap()
                    .selected_range()
                    .is_none()
            );
            assert!(weak.upgrade().is_none());
            assert!(primary_curve.upgrade().is_some());
            w.click("compare-file", cx);
            w.click("replay-compare", cx);
        })
        .unwrap();
        cx.simulate_path_prompt_response(|_| Some(vec![b.clone()]));
        cx.run_until_parked();
        cx.update(|cx| assert!(child.read(cx).comparison.is_none()));
        child.update(cx, |v, cx| v.toggle_review(cx));
        cx.run_until_parked();
        cx.update(|cx| {
            let data = child.read(cx).review.data.as_ref().unwrap();
            assert!(Arc::ptr_eq(
                data.pp.as_ref().unwrap(),
                &primary_curve.upgrade().unwrap()
            ));
        });
        drop(child);
        drop_files(cx, handle, vec![a.clone(), b.clone(), path.clone()]);
        wait_for_load(cx, &view);
        cx.run_until_parked();
        assert!(primary_curve.upgrade().is_none());
        cx.update(|cx| {
            let pair = view.read(cx).preview.playback().unwrap().read(cx);
            assert!(pair.comparison.as_ref().unwrap().companion().is_some());
            assert!(!pair.player.playing);
        });
        drop_files(cx, handle, vec![b.clone(), b.clone(), wrong.clone()]);
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            let current = view.read(cx).preview.playback().unwrap().read(cx);
            let race = current.comparison.as_ref().unwrap().race().unwrap();
            assert_eq!(race.data.group.len(), 2);
            assert_eq!(race.rows.len(), 2);
            assert_ne!(race.rows[0].player, race.rows[1].player);
            assert!(race.rows[0].result.contains(" 分"));
            assert_eq!(race.data.skipped, 2);
            let weak = Arc::downgrade(&race.data);
            assert!(w.find(("race-runner", 1usize)).visible());
            w.click("race-back", cx);
            w.render_frame(cx);
            w.render_frame(cx);
            assert!(weak.upgrade().is_none());
        })
        .unwrap();
        cx.update_window(handle.into(), |_, w, _| w.remove_window())
            .unwrap();
    }
}

fn wait_movie(cx: &mut TestAppContext, view: &Entity<Studio>) {
    let deadline = Instant::now() + Duration::from_secs(25);
    loop {
        cx.run_until_parked();
        if cx.update(|cx| {
            let editor = view
                .read(cx)
                .preview
                .editor
                .as_ref()
                .expect("录像制作页未打开");
            assert!(editor.error.is_none(), "{:?}", editor.error);
            !editor.rendering && editor.thumbnail.is_some()
        }) {
            return;
        }
        assert!(Instant::now() < deadline, "预览超时");
        std::thread::sleep(Duration::from_millis(7));
    }
}

#[gpui_kit::test]
fn movie_editor_layout_interaction_and_stale_dialog(cx: &mut TestAppContext) {
    use crate::preview::export::layout::Item;
    use std::sync::Arc;
    cx.update(gpui_kit::init);
    cx.background_executor.allow_parking();
    let temp = tempfile::tempdir().unwrap();
    let osr = temp.path().join("test.osr");
    let osz = temp.path().join("map.osz");
    std::fs::write(&osr, fixture(&osz)).unwrap();
    for (width, height) in [(930., 600.), (1420., 908.)] {
        let (handle, view) = profile(cx, width, height);
        drop_files(cx, handle, vec![osz.clone(), osr.clone()]);
        wait_for_load(cx, &view);
        cx.update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            let child = view.read(cx).preview.playback().unwrap().clone();
            child.update(cx, |v, cx| {
                v.player.seek(620.);
                v.player.mark_a();
                v.player.seek(1810.);
                v.player.mark_b();
                v.player.set_watch_rate(0.5);
                cx.notify();
            });
            w.click("movie-open", cx);
            assert!(!child.read(cx).player.playing);
        })
        .unwrap();
        wait_movie(cx, &view);
        let first = cx
            .update_window(handle.into(), |_, w, cx| {
                // 文件选择器由测试模拟，覆盖未安装和安装后两种状态，测试机不依赖 FFmpeg。
                for installed in [false, true] {
                    view.update(cx, |s, cx| {
                        s.preview.editor.as_mut().unwrap().ffmpeg_available = installed;
                        cx.notify();
                    });
                    w.render_frame(cx);
                    assert!(
                        w.find(if installed {
                            "movie-save"
                        } else {
                            "retry-ffmpeg"
                        })
                        .visible()
                    );
                }
                let e = view.read(cx).preview.editor.as_ref().unwrap();
                assert_eq!(e.clip, e.ab.unwrap());
                assert!((e.length() - 1.19).abs() < 0.001);
                let first = Arc::downgrade(e.thumbnail.as_ref().unwrap());
                for id in [
                    "movie-frame",
                    "movie-start",
                    "movie-end",
                    "movie-ab",
                    "movie-save",
                    "movie-scrub",
                    "exit-movie",
                ] {
                    let el = w.find(id);
                    let r = el.bounds();
                    assert!(
                        el.visible() && r.right() <= px(width) && r.bottom() <= px(height),
                        "{id}: {r:?}"
                    );
                }
                w.click(("movie-resolution", 720usize), cx);
                w.click(("movie-framerate", 120usize), cx);
                w.click("movie-full", cx);
                w.click("movie-scrub", cx);
                w.click("movie-end", cx);
                let e = view.read(cx).preview.editor.as_ref().unwrap();
                assert!((e.clip.end - 2500.).abs() < 30.);
                assert_eq!(e.config.height, 720);
                assert_eq!(e.config.fps, 120);
                w.render_frame(cx);
                let bar = w.find("movie-scrub").bounds();
                let at = |fraction: f32| {
                    point(
                        bar.left() + px(7.) + (bar.size.width - px(14.)) * fraction,
                        bar.center().y,
                    )
                };
                w.drag(at(0.), at(0.15), cx);
                w.drag(at(0.5), at(0.80), cx);
                let e = view.read(cx).preview.editor.as_ref().unwrap();
                assert!(!e.dragging());
                assert!((e.clip.start - 750.).abs() < 30.);
                assert!((e.clip.end - 4000.).abs() < 30.);
                w.drag(at(0.5), at(1.05), cx);
                let e = view.read(cx).preview.editor.as_ref().unwrap();
                assert!(!e.dragging() && e.playhead == e.clip.end);
                w.click("movie-ab", cx);
                let e = view.read(cx).preview.editor.as_ref().unwrap();
                assert_eq!(e.clip, e.ab.unwrap());
                w.click(("movie-tab", 1usize), cx);
                w.render_frame(cx);
                w.click(("movie-tab", 2usize), cx);
                w.click("movie-dim", cx);
                w.click(("movie-tab", 3usize), cx);
                w.click(("hud-item", Item::Song as usize), cx);
                w.render_frame(cx);
                let b = w.find("movie-frame").bounds();
                let center = b.center();
                let pos = point(
                    b.left() + b.size.width * 0.65,
                    b.top() + b.size.height * 0.48,
                );
                w.drag(center, pos, cx);
                let e = view.read(cx).preview.editor.as_ref().unwrap();
                assert!(
                    e.moving.is_none() && e.slot().x > 0.4 && e.slot().y > 0.2,
                    "{:?}",
                    e.slot()
                );
                first
            })
            .unwrap();
        wait_movie(cx, &view);
        let (last, input) = cx
            .update_window(handle.into(), |_, w, cx| {
                w.render_frame(cx);
                w.render_frame(cx);
                assert!(first.upgrade().is_none());
                let e = view.read(cx).preview.editor.as_ref().unwrap();
                let refs = (
                    Arc::downgrade(e.thumbnail.as_ref().unwrap()),
                    Arc::downgrade(&e.input),
                );
                w.click("movie-save", cx);
                w.click("exit-movie", cx);
                w.render_frame(cx);
                w.render_frame(cx);
                refs
            })
            .unwrap();
        let path = temp.path().join("late.mp4");
        cx.simulate_new_path_selection(|_| Some(path.clone()));
        cx.run_until_parked();
        assert!(!path.exists());
        assert!(last.upgrade().is_none() && input.upgrade().is_none());
        cx.update(|cx| {
            let s = view.read(cx);
            assert!(s.movies.jobs.is_empty() && s.preview.editor.is_none());
            assert_eq!(
                s.preview.playback().unwrap().read(cx).player.watch_rate,
                0.5
            );
        });
        cx.update_window(handle.into(), |_, w, _| w.remove_window())
            .unwrap();
    }
}

#[test]
#[ignore = "需要 FFmpeg，验证 GPUI 保存、切换回放、队列取消与完成"]
fn local_movie_queue() {
    use crate::{
        preview::export::{Clip, Encoder},
        studio::movie::Status,
    };
    let cx = &mut TestAppContext::single();
    cx.update(gpui_kit::init);
    cx.background_executor.allow_parking();
    let dir = tempfile::tempdir().unwrap();
    let osr = dir.path().join("a.osr");
    let osz = dir.path().join("a.osz");
    std::fs::write(&osr, fixture(&osz)).unwrap();
    let (handle, view) = profile(cx, 930., 600.);
    drop_files(cx, handle, vec![osr, osz]);
    wait_for_load(cx, &view);
    cx.update_window(handle.into(), |_, w, cx| {
        w.render_frame(cx);
        w.click("movie-open", cx);
        view.update(cx, |s, cx| {
            s.edit_movie(
                |e| {
                    e.config.height = 720;
                    e.config.fps = 30;
                    e.config.encoder = Encoder::Software;
                    e.choose(
                        Clip {
                            start: 150.,
                            end: 1750.,
                        },
                        150.,
                    );
                },
                cx,
            )
        });
    })
    .unwrap();
    wait_movie(cx, &view);
    for i in 0..3 {
        cx.update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            if i > 0 {
                w.click("leave-movies", cx);
                w.render_frame(cx);
            }
            w.click("movie-save", cx);
        })
        .unwrap();
        cx.simulate_new_path_selection(|_| Some(dir.path().join(format!("movie-{i}.mp4"))));
        cx.run_until_parked();
    }
    cx.update_window(handle.into(), |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(view.read(cx).movies.jobs.len(), 3);
        w.click(("cancel-movie", 2usize), cx);
        w.click("leave-movies", cx);
        w.click("exit-movie", cx);
        w.click("replay-back", cx);
    })
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(100);
    while cx.update(|cx| view.read(cx).movies.active() > 0) {
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(25));
        assert!(Instant::now() < deadline, "队列等待超时");
    }
    cx.update(|cx| {
        let s = view.read(cx);
        for (i, j) in s.movies.jobs.iter().enumerate() {
            if let Status::Failed(err) = &j.status {
                panic!("导出失败 {err}")
            }
            if i == 1 {
                assert!(matches!(j.status, Status::Cancelled) && !j.path.exists());
            } else {
                assert!(matches!(j.status, Status::Done) && j.path.is_file());
            }
        }
        assert!(!s.preview.is_open());
    });
    cx.update_window(handle.into(), |_, w, _| w.remove_window())
        .unwrap();
}

#[gpui_kit::test]
fn other_ruleset_inputs_seek_and_do_not_open_unverified_judgements(cx: &mut TestAppContext) {
    use md5::{Digest, Md5};
    use std::io::Write;
    cx.update(gpui_kit::init);
    let temp = tempfile::tempdir().unwrap();
    let (handle, view) = profile(cx, 930., 600.);
    for (mode, checked) in [
        (3, true),
        (3, false),
        (1, false),
        (1, true),
        (2, false),
        (2, true),
    ] {
        let file = temp.path().join(format!("{mode}.osz"));
        let map = format!(
            "osu file format v14\n[General]\nMode:{mode}\n[Metadata]\nTitle:Inputs\nArtist:Unit\nVersion:Test\n[Difficulty]\nCircleSize:4\nOverallDifficulty:6\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n64,192,500,1,0\n192,192,800,1,0\n320,192,1100,1,0\n448,192,1400,1,0\n"
        );
        let hash = format!("{:x}", Md5::digest(map.as_bytes()));
        let mut archive = zip::ZipWriter::new(std::fs::File::create(&file).unwrap());
        archive
            .start_file("input.osu", zip::write::SimpleFileOptions::default())
            .unwrap();
        archive.write_all(map.as_bytes()).unwrap();
        archive.finish().unwrap();
        let path = temp.path().join("input.osr");
        let data = crate::replay::test_input_osr(&hash, mode, checked);
        assert!(crate::replay::Replay::parse(&data).is_err());
        std::fs::write(&path, data).unwrap();
        drop_files(cx, handle, vec![file, path]);
        wait_for_load(cx, &view);
        let weak = cx
            .update_window(handle.into(), |_, w, cx| {
                w.render_frame(cx);
                let child = view.read(cx).preview.playback().unwrap().clone();
                let p = &child.read(cx).player;
                let track = p.replay.as_ref().unwrap();
                let input = track.lanes.as_ref().unwrap();
                assert!(p.media.chart.notes.is_empty() && p.media.background.is_none());
                assert_eq!(p.media.chart.mode, mode);
                let weak = std::sync::Arc::downgrade(input);
                assert_eq!(input.checked, checked);
                assert_eq!(input.total, if mode == 2 { 2 } else { 4 });
                assert!(input.lanes[0].at(515., -485.).0);
                assert!(!input.lanes[0].at(750., -250.).0);
                assert!(!child.read(cx).input_progress);
                if checked {
                    let counts_at = |ms| {
                        let (counts, total) = input.progress(ms).unwrap();
                        assert_eq!(total, 4);
                        counts.iter().sum::<u32>()
                    };
                    assert_eq!(counts_at(499.), 0);
                    assert_eq!(counts_at(500.), 1);
                    assert_eq!(counts_at(2000.), 4);
                    assert_eq!(counts_at(800.), 2);
                    assert!(input.progress(f32::NAN).is_none());
                } else {
                    assert!(input.progress(1200.).is_none());
                }
                for id in [
                    "input-history",
                    "replay-timeline",
                    "replay-play",
                    "replay-back",
                ] {
                    let el = w.find(id);
                    assert!(
                        el.visible()
                            && el.bounds().right() <= px(930.)
                            && el.bounds().bottom() <= px(600.),
                        "{id}"
                    );
                }
                w.click("replay-play", cx);
                if checked {
                    w.click("input-progress", cx);
                    w.render_frame(cx);
                    assert!(child.read(cx).input_progress);
                    assert!(w.find("input-progress").visible());
                }
                w.click("replay-timeline", cx);
                assert!((child.read(cx).player.position() - 1000.).abs() < 25.);
                w.render_frame(cx);
                if checked {
                    let acc = w.find("input-accuracy");
                    assert!(
                        acc.visible()
                            && acc.bounds().right() <= w.find("input-progress").bounds().left()
                    );
                } else {
                    assert!(w.try_find("input-accuracy").is_none());
                }
                w.click("replay-clips", cx);
                w.click("clip-save", cx);
                assert_eq!(child.read(cx).clips.as_ref().unwrap().entries().len(), 1);
                w.click(("clip-play", 0usize), cx);
                assert!(child.read(cx).player.playing);
                assert!(child.read(cx).loop_clip().is_some());
                w.click("replay-play", cx);
                w.click("replay-loop-clear", cx);
                if checked {
                    assert!(child.read(cx).input_progress);
                    w.click("input-progress", cx);
                    assert!(!child.read(cx).input_progress);
                }
                w.click(("replay-speed", 1usize), cx);
                assert_eq!(child.read(cx).player.watch_rate, 0.5);
                w.click("replay-back", cx);
                w.render_frame(cx);
                w.render_frame(cx);
                weak
            })
            .unwrap();
        cx.run_until_parked();
        assert!(weak.upgrade().is_none());
    }
    cx.update_window(handle.into(), |_, w, _| w.remove_window())
        .unwrap();
}

#[gpui_kit::test]
fn variable_trends_replace_unavailable_curves_and_jump_to_extrema(cx: &mut TestAppContext) {
    use crate::preview::recording::analysis::Metric;
    cx.update(gpui_kit::init);
    let temp = tempfile::tempdir().unwrap();
    let osr = temp.path().join("test.osr");
    let osz = temp.path().join("map.osz");
    let hash = crate::replay::Replay::parse(&fixture(&osz))
        .unwrap()
        .beatmap_md5;
    for (width, height, name) in [(930., 600., "WU"), (930., 908., "WD"), (1280., 725., "AS")] {
        let extra = format!(r#"{{"mods":[{{"acronym":"{name}"}}]}}"#);
        std::fs::write(&osr, crate::replay::test_modded_osr(&hash, &extra)).unwrap();
        let (handle, view) = profile(cx, width, height);
        drop_files(cx, handle, vec![osr.clone(), osz.clone()]);
        wait_for_load(cx, &view);
        let child = cx
            .update_window(handle.into(), |_, w, cx| {
                let child = view.read(cx).preview.playback().unwrap().clone();
                w.render_frame(cx);
                w.click("replay-play", cx);
                w.click("replay-analysis", cx);
                child
            })
            .unwrap();
        cx.run_until_parked();
        let (tempos, points) = cx
            .update_window(handle.into(), |_, w, cx| {
                w.render_frame(cx);
                let bar = w.find("review-trends").bounds();
                assert!(w.find("trend-plus").bounds().right() <= bar.right());
                for (i, m) in [(0usize, Metric::Rate), (8, Metric::Bpm)] {
                    w.click(("trend-category", m.group() as usize), cx);
                    w.render_frame(cx);
                    w.click(("trend-metric", i), cx);
                    let review = &child.read(cx).review;
                    let data = review.data.as_ref().unwrap();
                    assert!(!review.pending && data.pp.is_none());
                    assert_eq!(review.metric, m);
                    assert_eq!(data.estimated_tempo(), name == "AS");
                    let marks = data.tempo_range(m).unwrap();
                    let trace = review.trace.as_ref().unwrap();
                    assert!(trace.has_samples && trace.high > trace.low);
                    if name != "AS" {
                        assert!(marks[0].value < marks[1].value);
                    }
                    if marks[0].value == marks[1].value {
                        continue;
                    }
                    for k in [1usize, 0, 1] {
                        let id = ("review-tempo", k);
                        let bounds = w.find(id).bounds();
                        assert!(bounds.right() <= bar.right() && bounds.bottom() <= bar.bottom());
                        w.click(id, cx);
                        let s = child.read(cx);
                        assert!(!s.player.playing);
                        assert_eq!(s.player.position(), marks[k].ms);
                        let p = &s.player;
                        let read = m.at(
                            s.review.data.as_ref().unwrap(),
                            p.replay.as_ref().unwrap(),
                            &p.media.chart,
                            p.position(),
                        );
                        assert_eq!(read, Some(marks[k].value));
                    }
                    w.click("trend-plus", cx);
                    assert_eq!(child.read(cx).review.zoom, 1);
                    w.click("trend-reset", cx);
                }
                let s = child.read(cx);
                let tempos = std::sync::Arc::downgrade(&s.player.replay.as_ref().unwrap().tempos);
                let points = std::sync::Arc::downgrade(&s.review.trace.as_ref().unwrap().samples);
                // 先放下测试自己持有的强引用，让 GPUI 在这次窗口更新结束时回收播放器。
                drop(child);
                w.click("replay-back", cx);
                assert!(view.read(cx).preview.playback().is_none());
                w.render_frame(cx);
                w.render_frame(cx);
                (tempos, points)
            })
            .unwrap();
        cx.run_until_parked();
        assert!(tempos.upgrade().is_none(), "{name} 的变拍点仍被持有");
        assert!(points.upgrade().is_none(), "{name} 的绘图点仍被持有");
        cx.update_window(handle.into(), |_, w, _| w.remove_window())
            .unwrap();
    }
}

#[gpui_kit::test]
fn lazer_clips_persist_across_attempts_and_only_build_visible_rows(cx: &mut TestAppContext) {
    use crate::preview::recording::clips::Clip;
    cx.update(gpui_kit::init);
    let temp = tempfile::tempdir().unwrap();
    let osz = temp.path().join("two-attempts.osz");
    let first = temp.path().join("first.osr");
    let faster = temp.path().join("faster.osr");
    let data = fixture(&osz);
    let hash = crate::replay::Replay::parse(&data).unwrap().beatmap_md5;
    std::fs::write(&first, data).unwrap();
    std::fs::write(
        &faster,
        crate::replay::test_modded_osr(&hash, r#"{"mods":[{"acronym":"DT"}]}"#),
    )
    .unwrap();
    for (width, height) in [(930., 600.), (1420., 908.)] {
        let (handle, view) = profile(cx, width, height);
        drop_files(cx, handle, vec![first.clone(), osz.clone()]);
        wait_for_load(cx, &view);
        let (weak, clip) = cx
            .update_window(handle.into(), |_, w, cx| {
                w.render_frame(cx);
                let child = view.read(cx).preview.playback().unwrap().clone();
                w.click("replay-play", cx);
                w.click("replay-timeline", cx);
                w.click("replay-prev", cx);
                w.click("replay-loop-a", cx);
                w.click("replay-clips", cx);
                w.click("clip-save", cx);
                assert!(child.read(cx).clips.as_ref().unwrap().entries().is_empty());
                w.click("clips-close", cx);
                w.click("replay-next", cx);
                w.click("replay-loop-b", cx);
                w.click("loop-save", cx);
                let clip = child.read(cx).loop_clip().unwrap();
                assert_eq!((clip.start, clip.end), (1700., 5000.));
                assert!(view.read(cx).library.clips.contains(clip));
                w.click("replay-loop-clear", cx);
                w.click("replay-back", cx);
                w.render_frame(cx);
                (child.downgrade(), clip)
            })
            .unwrap();
        cx.run_until_parked();
        assert!(weak.upgrade().is_none());
        drop_files(cx, handle, vec![faster.clone(), osz.clone()]);
        wait_for_load(cx, &view);
        let (child, scroll, before) = cx
            .update_window(handle.into(), |_, w, cx| {
                w.render_frame(cx);
                let child = view.read(cx).preview.playback().unwrap().clone();
                assert_eq!(
                    child
                        .read(cx)
                        .player
                        .replay
                        .as_ref()
                        .unwrap()
                        .data
                        .clock_rate,
                    1.5
                );
                w.click("replay-play", cx);
                w.click(("replay-speed", 1usize), cx);
                w.click("replay-clips", cx);
                w.render_frame(cx);
                for id in ["clips-close", "clip-save", "clip-scroll", "replay-loop-b"] {
                    let el = w.find(id);
                    let b = el.bounds();
                    assert!(
                        el.visible()
                            && b.right() <= px(width)
                            && b.bottom() <= w.find("replay-timeline").bounds().top(),
                        "{width} {id} {b:?}"
                    );
                }
                assert!(w.find(("clip-play", 0usize)).visible());
                w.click(("clip-play", 0usize), cx);
                assert!(!child.read(cx).clips_open());
                assert_eq!(child.read(cx).loop_clip(), Some(clip));
                let p = &child.read(cx).player;
                assert_eq!(p.watch_rate, 0.5);
                assert!(p.playing && (p.position() - 1700.).abs() < 100.);
                w.click("replay-play", cx);
                w.click("replay-clips", cx);
                w.click(("clip-remove", 0usize), cx);
                assert!(!view.read(cx).library.clips.contains(clip));
                assert_eq!(child.read(cx).loop_clip(), Some(clip));
                child.update(cx, |s, cx| {
                    for i in 0..32 {
                        let start = i as f32 * 100.;
                        s.set_clip(
                            Clip::new(clip.chart, start, start + 500.).unwrap(),
                            true,
                            cx,
                        );
                    }
                });
                w.render_frame(cx);
                w.render_frame(cx);
                assert!(w.find(("clip-play", 0usize)).visible());
                assert!(w.try_find(("clip-play", 31usize)).is_none());
                child
                    .read(cx)
                    .clips
                    .as_ref()
                    .unwrap()
                    .scroll
                    .scroll_to_item(31, gpui_kit::ScrollStrategy::Center);
                w.render_frame(cx);
                w.render_frame(cx);
                assert!(w.try_find(("clip-play", 0usize)).is_none());
                assert!(w.find(("clip-play", 31usize)).visible());
                // 片段在 Playback 子实体内，滚轮也应遵循主窗口的平滑滚动选项。
                let position = w.find("clip-scroll").bounds().center();
                let scroll = child
                    .read(cx)
                    .clips
                    .as_ref()
                    .unwrap()
                    .scroll
                    .0
                    .borrow()
                    .base_handle
                    .clone();
                let from = scroll.offset().y;
                w.dispatch_event(
                    PlatformInput::Scroll(gpui_kit::ScrollEvent {
                        position,
                        delta: gpui_kit::ScrollDelta::Lines(point(0., 3.)),
                        touch_phase: gpui_kit::TouchPhase::Moved,
                        ..Default::default()
                    }),
                    cx,
                );
                assert_eq!(scroll.offset().y, from);
                (child, scroll, from)
            })
            .unwrap();
        cx.executor().advance_clock(Duration::from_millis(230));
        cx.update_window(handle.into(), |_, w, cx| {
            w.simulate_next_frame(cx);
            w.render_frame(cx);
            assert!(scroll.offset().y > before);
        })
        .unwrap();
        cx.simulate_keystrokes(handle.into(), "escape");
        cx.update(|cx| {
            assert!(!child.read(cx).clips_open());
            assert!(view.read(cx).preview.is_open());
        });
        let weak = child.downgrade();
        drop(child);
        cx.simulate_keystrokes(handle.into(), "escape");
        cx.run_until_parked();
        assert!(weak.upgrade().is_none());
        cx.update_window(handle.into(), |_, w, _| w.remove_window())
            .unwrap();
    }
}

#[gpui_kit::test]
fn practice_opens_one_loop_or_pauses_for_selection(cx: &mut TestAppContext) {
    use crate::{
        preview::recording::clips::{ChartKey, Clip},
        studio::ReplayStart,
    };
    use std::io::Read;
    cx.update(gpui_kit::init);
    let temp = tempfile::tempdir().unwrap();
    let osz = temp.path().join("practice.osz");
    let osr = temp.path().join("practice.osr");
    let bytes = fixture(&osz);
    let mut map = Vec::new();
    zip::ZipArchive::new(std::fs::File::open(&osz).unwrap())
        .unwrap()
        .by_name("1.osu")
        .unwrap()
        .read_to_end(&mut map)
        .unwrap();
    let data = crate::replay::Replay::parse(&bytes).unwrap();
    let key = ChartKey::paired(&map, &data).unwrap();
    std::fs::write(&osr, bytes).unwrap();
    let good = Clip::new(key, 1200., 3400.).unwrap();
    let late = Clip::new(key, 2200., 8200.).unwrap();
    let (handle, view) = profile(cx, 930., 600.);
    for list in [vec![good], vec![late], vec![good, late]] {
        cx.update(|cx| {
            view.update(cx, |s, cx| {
                s.library.clips = list.clone().into();
                s.open_replay_files(&[osz.clone(), osr.clone()], cx);
                s.preview.replay_start = ReplayStart::SavedClips;
            })
        });
        wait_for_load(cx, &view);
        cx.update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            let child = view.read(cx).preview.playback().unwrap().clone();
            if list == [good] {
                assert!(child.read(cx).player.playing);
                assert_eq!(child.read(cx).loop_clip(), Some(good));
            } else {
                assert!(child.read(cx).clips_open());
                assert!(!child.read(cx).player.playing);
                w.click(("clip-play", list.len() - 1), cx);
                assert!(child.read(cx).clips_open());
                assert!(child.read(cx).loop_clip().is_none());
                if list.len() == 2 {
                    w.click(("clip-play", 0usize), cx);
                    assert_eq!(child.read(cx).loop_clip(), Some(good));
                }
            }
            w.click("replay-back", cx);
        })
        .unwrap();
    }
    cx.update_window(handle.into(), |_, w, _| w.remove_window())
        .unwrap();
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
