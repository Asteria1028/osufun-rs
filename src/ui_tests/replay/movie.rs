//! 录像编辑、区间裁剪及真实编码队列。FFmpeg 集成测试需显式运行。
use super::*;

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
            !editor.loading && !editor.rendering && editor.thumbnail.is_some()
        }) {
            return;
        }
        assert!(Instant::now() < deadline, "预览超时");
        std::thread::sleep(Duration::from_millis(7));
    }
}

#[gpui_kit::test]
fn movie_library_imports_and_returns_without_starting_audio(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    cx.background_executor.allow_parking();
    let temp = tempfile::tempdir().unwrap();
    let osr = temp.path().join("timeline.osr");
    let osz = temp.path().join("map.osz");
    std::fs::write(&osr, fixture(&osz)).unwrap();
    for (width, height) in [(888., 558.), (930., 600.), (1280., 600.), (1420., 908.)] {
        let (handle, view) = profile(cx, width, height);
        cx.update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            let entry = w.find(("tab", 7usize)).bounds();
            let status = w.find("library-status").bounds();
            assert!(
                entry.bottom() < status.top() && status.bottom() <= px(height),
                "{width} {entry:?} {status:?}"
            );
            w.click(("tab", 7usize), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(view.read(cx).tab as usize, Tab::Movies as usize);
            assert!(w.find("footage-file").bounds().right() <= px(width));
            w.click("footage-queue", cx);
            w.render_frame(cx);
            w.click("leave-movies", cx);
            w.render_frame(cx);
            assert!(w.find("footage-file").visible());
        })
        .unwrap();
        let requests = crate::test_audio::preview_requests();
        drop_files(cx, handle, vec![osr.clone(), osz.clone()]);
        wait_for_load(cx, &view);
        wait_movie(cx, &view);
        cx.update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            let state = &view.read(cx).preview;
            assert!(state.direct_edit && !state.playback().unwrap().read(cx).player.playing);
            assert_eq!(requests, crate::test_audio::preview_requests());
            w.click("exit-movie", cx);
            w.render_frame(cx);
            assert!(!view.read(cx).preview.is_open());
            w.remove_window();
        })
        .unwrap();
    }
}

#[gpui_kit::test]
fn movie_profile_and_skin_changes_keep_the_cut_and_replay_settings(cx: &mut TestAppContext) {
    use crate::preferences::ReplaySkin;
    use std::{io::Write, sync::Arc};
    cx.update(gpui_kit::init);
    cx.background_executor.allow_parking();
    let dir = tempfile::tempdir().unwrap();
    let osr = dir.path().join("film.osr");
    let osz = dir.path().join("map.osz");
    let osk = dir.path().join("private-skin.osk");
    std::fs::write(&osr, fixture(&osz)).unwrap();
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&osk).unwrap());
    zip.start_file("skin.ini", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(b"[General]\nName: Film Test\n[Colours]\nCombo1: 142,57,97\n")
        .unwrap();
    zip.finish().unwrap();
    let (handle, view) = profile(cx, 888., 558.);
    cx.update(|cx| view.update(cx, |s, _| s.tab = Tab::Movies));
    let count = crate::test_audio::preview_requests();
    drop_files(cx, handle, vec![osr.clone(), osz.clone()]);
    wait_for_load(cx, &view);
    wait_movie(cx, &view);
    let (clip, playhead, data) = cx
        .update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            w.click(("movie-tab", 4usize), cx);
            w.render_frame(cx);
            w.click(("movie-look", 2usize), cx);
            w.click("movie-scrub", cx);
            w.click("movie-start", cx);
            let e = view.read(cx).preview.editor.as_ref().unwrap();
            assert_eq!(e.config.style.effects.samples, 4);
            assert!(e.config.style.look.particles && e.config.style.overlay.game);
            assert!(e.clip.start > 0.);
            (e.clip, e.playhead, Arc::downgrade(&e.input.track.data))
        })
        .unwrap();
    cx.update_window(handle.into(), |_, w, cx| {
        use crate::studio::movie::{Page, Section};
        let state = |cx: &gpui_kit::App| {
            let editor = view.read(cx).preview.editor.as_ref().unwrap();
            assert_eq!((editor.clip, editor.playhead), (clip, playhead));
            editor.page
        };
        w.render_frame(cx);
        assert!(
            w.find(("movie-adjust", 7usize)).bounds().bottom() < w.viewport_size().height - px(20.)
        );
        w.click(("movie-adjust", 0usize), cx);
        for section in [
            Section::Field,
            Section::Cursor,
            Section::Objects,
            Section::Sliders,
            Section::Hits,
            Section::Counters,
            Section::Timing,
            Section::Blur,
        ] {
            w.render_frame(cx);
            assert!(state(cx) == Page::Adjust(section));
            assert!(
                w.find("movie-adjust-back").bounds().right()
                    < w.find("movie-prev-tool").bounds().left()
            );
            if section == Section::Sliders {
                let left = w.find("movie-slider-in").bounds();
                let right = w.find("movie-slider-out").bounds();
                assert!(left.right() < right.left());
                assert!(
                    w.find("movie-reverse-arrows").bounds().bottom()
                        < w.viewport_size().height - px(20.)
                );
            }
            if section == Section::Timing {
                w.click("movie-timing-pointer", cx);
                assert!(
                    !view
                        .read(cx)
                        .preview
                        .editor
                        .as_ref()
                        .unwrap()
                        .config
                        .style
                        .look
                        .timing_pointer
                );
            }
            w.click("movie-next-tool", cx);
        }
        assert!(state(cx) == Page::Adjust(Section::Field));
        w.render_frame(cx);
        w.click("movie-prev-tool", cx);
        w.render_frame(cx);
        assert!(state(cx) == Page::Adjust(Section::Blur));
        assert!(w.find(("movie-samples", 4usize)).visible());
        w.click("movie-adjust-back", cx);
        w.render_frame(cx);
        assert!(state(cx) == Page::Profile);
        w.click(("movie-adjust", 1usize), cx);
        w.render_frame(cx);
        assert!(state(cx) == Page::Adjust(Section::Cursor));
        w.focus(&view.read(cx).focus.clone(), cx);
    })
    .unwrap();
    cx.simulate_keystrokes(handle.into(), "escape");
    cx.update(|cx| {
        assert!(
            view.read(cx).preview.editor.as_ref().unwrap().page
                == crate::studio::movie::Page::Profile
        )
    });
    wait_movie(cx, &view);
    // Esc 后直接从资源管理器拖入，期间没有窗口内的鼠标移动。
    // 先把一份文件拖出窗口，取消的文件不能在下一次松开鼠标时误载。
    cx.update_window(handle.into(), |_, w, cx| {
        w.render_frame(cx);
        let enter = FileDropEvent::Entered {
            position: point(px(410.), px(284.)),
            paths: ExternalPaths([dir.path().join("not-selected.osk")].into_iter().collect()),
        };
        w.dispatch_event(PlatformInput::FileDrop(enter), cx);
        w.render_frame(cx);
        w.dispatch_event(PlatformInput::FileDrop(FileDropEvent::Exited), cx);
        w.render_frame(cx);
        let s = view.read(cx);
        assert!(s.preview.pending_files.is_none());
        assert!(!s.preview.editor.as_ref().unwrap().loading && s.toast.is_none());
    })
    .unwrap();
    drop_files(cx, handle, vec![osk.clone()]);
    wait_movie(cx, &view);
    let skin = cx
        .update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            let e = view.read(cx).preview.editor.as_ref().unwrap();
            assert_eq!((e.clip, e.playhead), (clip, playhead));
            assert!(view.read(cx).preview.pending_files.is_none());
            assert!(Arc::ptr_eq(&e.input.track.data, &data.upgrade().unwrap()));
            let skin = Arc::downgrade(
                e.input
                    .track
                    .skin
                    .as_ref()
                    .expect("按 Esc 后应仍可直接拖入皮肤"),
            );
            assert_eq!(skin.upgrade().unwrap().name, "Film Test");
            assert!(e.config.style.skin && e.has_skin);
            assert_eq!(
                view.read(cx).library.settings.replay.skin,
                ReplaySkin::Native
            );
            w.click("movie-default", cx);
            let prefs = &view.read(cx).library.settings;
            assert_eq!(prefs.movie_skin.as_ref(), Some(&ReplaySkin::File(osk)));
            let json = serde_json::to_string(prefs.movie.as_deref().unwrap()).unwrap();
            assert!(!json.contains("private-skin"));
            skin
        })
        .unwrap();
    drop_files(cx, handle, vec![dir.path().join("missing.osk")]);
    wait_movie(cx, &view);
    cx.update_window(handle.into(), |_, w, cx| {
        w.render_frame(cx);
        assert!(skin.upgrade().is_some());
        w.click(("movie-tab", 2usize), cx);
        w.render_frame(cx);
        let pos = w.find(("movie-skin", 3usize)).bounds();
        assert!(pos.right() <= px(888.) && pos.bottom() <= px(558.));
        w.click(("movie-skin", 0usize), cx);
    })
    .unwrap();
    wait_movie(cx, &view);
    cx.update_window(handle.into(), |_, w, cx| {
        let e = view.read(cx).preview.editor.as_ref().unwrap();
        assert!(!e.has_skin && e.input.track.skin.is_none());
        assert_eq!(e.clip, clip);
        assert_eq!(skin.strong_count(), 0);
        assert_eq!(count, crate::test_audio::preview_requests());
        w.remove_window();
    })
    .unwrap();
}

#[gpui_kit::test]
fn movie_preview_plays_steps_and_stops_when_hidden(cx: &mut TestAppContext) {
    use gpui_kit::WindowVisibility;
    cx.update(gpui_kit::init);
    cx.background_executor.allow_parking();
    let dir = tempfile::tempdir().unwrap();
    let osr = dir.path().join("test.osr");
    let osz = dir.path().join("chart.osz");
    std::fs::write(&osr, fixture(&osz)).unwrap();
    let (handle, view) = profile(cx, 1280., 810.);
    cx.update(|cx| view.update(cx, |s, _| s.tab = Tab::Movies));
    let requests = crate::test_audio::preview_requests();
    drop_files(cx, handle, vec![osr, osz]);
    wait_for_load(cx, &view);
    wait_movie(cx, &view);
    let first = cx
        .update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            let e = view.read(cx).preview.editor.as_ref().unwrap();
            let current = e.playhead;
            w.click("movie-play", cx);
            assert!(view.read(cx).preview.editor.as_ref().unwrap().playing);
            current
        })
        .unwrap();
    let start = Instant::now();
    loop {
        cx.executor().advance_clock(Duration::from_millis(10));
        cx.run_until_parked();
        if cx.update(|cx| view.read(cx).preview.editor.as_ref().unwrap().playhead > first + 20.) {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(15),
            "静音预览没有向前播放"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    cx.simulate_keystrokes(handle.into(), "space");
    let stopped = cx.update(|cx| {
        let e = view.read(cx).preview.editor.as_ref().unwrap();
        assert!(!e.playing);
        e.playhead
    });
    cx.simulate_keystrokes(handle.into(), "right");
    wait_movie(cx, &view);
    cx.update_window(handle.into(), |_, w, cx| {
        let e = view.read(cx).preview.editor.as_ref().unwrap();
        let data = &e.input.track.data;
        let dt = data.real_ms(e.playhead) - data.real_ms(stopped);
        assert!((dt - 1000. / e.config.fps as f32).abs() < 0.02);
        w.render_frame(cx);
        w.click("movie-prev-frame", cx);
    })
    .unwrap();
    wait_movie(cx, &view);
    cx.simulate_keystrokes(handle.into(), "space");
    cx.update(|cx| {
        let e = view.read(cx).preview.editor.as_ref().unwrap();
        assert!((e.playhead - stopped).abs() < 0.02 && e.playing);
    });
    cx.simulate_window_visibility_change(handle.into(), WindowVisibility::Hidden);
    cx.run_until_parked();
    cx.update_window(handle.into(), |_, w, cx| {
        assert!(!view.read(cx).preview.editor.as_ref().unwrap().playing);
        assert_eq!(requests, crate::test_audio::preview_requests());
        w.remove_window();
    })
    .unwrap();
}

#[gpui_kit::test]
fn movie_library_local_selection_is_bounded_and_quiet(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    cx.background_executor.allow_parking();
    let temp = tempfile::tempdir().unwrap();
    let (store, _) = crate::lazer::practice::attempt_fixture(temp.path()).unwrap();
    let (handle, view) = profile(cx, 930., 600.);
    cx.update(|cx| {
        view.update(cx, |s, cx| {
            s.tab = Tab::Movies;
            s.library.data_dir = Some(temp.path().to_owned());
            let accounts = store.recording_accounts().unwrap();
            s.footage.bind(store, accounts, "", Some(42));
            s.query_footage(false, cx);
        })
    });
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(120));
    cx.run_until_parked();
    cx.update_window(handle.into(), |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(view.read(cx).footage.rows.total, 3);
        w.click(("footage-row", 1usize), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(120));
    cx.run_until_parked();
    let requests = crate::test_audio::preview_requests();
    cx.update_window(handle.into(), |_, w, cx| {
        w.render_frame(cx);
        let row = view.read(cx).footage.selected.as_ref().unwrap();
        assert_eq!(row.row.score_key, 2);
        assert!(row.local.is_some(), "{:?}", row.error);
        assert!(w.find("footage-edit").bounds().bottom() <= px(600.));
        w.click("footage-edit", cx);
    })
    .unwrap();
    wait_for_load(cx, &view);
    wait_movie(cx, &view);
    assert_eq!(requests, crate::test_audio::preview_requests());
    cx.update_window(handle.into(), |_, w, cx| {
        w.render_frame(cx);
        w.click("exit-movie", cx);
        w.render_frame(cx);
        assert_eq!(
            view.read(cx)
                .footage
                .selected
                .as_ref()
                .unwrap()
                .row
                .score_key,
            2
        );
        w.click(("tab", 2usize), cx);
        assert!(view.read(cx).footage.selected.is_none());
        assert!(view.read(cx).footage.rows.rows.is_empty());
        w.remove_window();
    })
    .unwrap();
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
        // 裁剪按钮与预览图应落在同一个面板内，不能把窗口阴影当作可用宽度。
        cx.simulate_window_decorations_change(
            handle.into(),
            gpui_kit::Decorations::Client {
                tiling: Default::default(),
            },
        );
        cx.update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            let inset = w.find("exit-movie").bounds().left() + px(14.);
            assert!(w.find("movie-frame").bounds().left() >= inset);
            assert!(w.find(("movie-in", 0usize)).bounds().left() >= inset);
        })
        .unwrap();
        cx.simulate_window_decorations_change(handle.into(), gpui_kit::Decorations::Server);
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
                    "movie-play",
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
