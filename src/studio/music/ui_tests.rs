use super::{Collection, Duration, MusicPanel, Order, Studio, Tab, Track, music};
use crate::download::Library;
use crate::music::{Signal, Stage};
use gpui_kit::{AppContext, TestAppContext, base::Root, point, px, size, test::TestWindowExt};

#[gpui_kit::test]
fn missing_library_and_filtered_playback_have_a_way_back(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let temp = tempfile::tempdir().unwrap();
    let mut app = None;
    let handle = cx.open_window(size(px(888.), px(558.)), |w, cx| {
        let content = cx.new(|cx| crate::ui_tests::offline_page(Tab::Music, false, w, cx));
        app = Some(content.clone());
        Root::new(content, w, cx)
    });
    let app = app.unwrap();
    cx.update_window(handle.into(), |_, w, cx| {
        w.render_frame(cx);
        let open = w.find("music-library-path").bounds();
        let rescan = w.find("music-library-scan").bounds();
        assert!(open.right() < rescan.left() && rescan.right() < px(888.));
        app.update(cx, |s, cx| {
            let tracks = (1..=24)
                .map(|sid| {
                    let mut track = Track::default();
                    track.sid = sid;
                    track.search = format!("track {sid}");
                    track.title = track.search.clone();
                    track
                })
                .collect();
            s.music.collection = Some(Collection::new(temp.path().to_path_buf(), tracks));
            s.filter_music(cx);
            s.music.restore(music::Resume {
                index: 20,
                position: Duration::from_secs(50),
                duration: Some(Duration::from_secs(180)),
                art: None,
            });
            cx.notify();
        });
        w.render_frame(cx);
        w.press("ctrl-k", cx);
        w.input("nowhere", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle.into(), |_, w, cx| {
        w.render_frame(cx);
        assert!(w.find("music-clear-filters").visible());
        w.click("music-locate", cx);
        w.render_frame(cx);
        let music = &app.read(cx).music;
        assert!(music.panel == MusicPanel::Queue);
        assert_eq!(music.search.read(cx).value().as_ref(), "nowhere");
        assert!(music.rows.is_empty());
        assert_eq!(music.queued()[music.queue.cursor], 20);
        w.click("library-tab", cx);
        w.click("music-favorites", cx);
        w.click("music-clear-filters", cx);
        w.render_frame(cx);
        let music = &app.read(cx).music;
        assert_eq!(music.rows.len(), 24);
        assert!(music.search.read(cx).value().is_empty() && !music.favorites_only);
        assert!(music.paused && music.current == Some(20));
        assert_eq!(music.position, Duration::from_secs(50));
        assert_eq!(music.queued().len(), 24);
        w.remove_window();
    })
    .unwrap();
}

#[gpui_kit::test]
fn automatic_skip_respects_queue_bookmark_and_user_actions(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    // 即使手动注入了加载结果，播放器仍会启动真实工作线程并异步报告空目录。
    cx.background_executor.allow_parking();
    let temp = tempfile::tempdir().unwrap();
    let handle = cx.open_window(size(px(1190.), px(765.)), |window, cx| {
        let content = cx.new(|cx| {
            let mut lib = Library::default();
            lib.catalog.ignore_config = true;
            let mut s = Studio::from_library(window, cx, Ok(lib), false);
            s.tab = Tab::Music;
            s.music.collection = Some(Collection::new(
                temp.path().to_path_buf(),
                vec![Track::default(); 3],
            ));
            s.music.rows = vec![1, 0, 2];
            // 在同一次 UI 更新内模拟工作线程事件，无需音频设备或真实曲库。
            let ready = || Signal::Ready(Some(Duration::from_secs(60)), None);
            let failed = || Signal::Failed(Stage::Decode, "解码错误".into());
            s.play_track(1, cx);
            s.audio_event(s.music.token, ready(), cx);
            s.audio_event(
                s.music.token,
                Signal::Progress(Duration::from_secs(35), 0.),
                cx,
            );
            s.remember_music(cx);
            let bookmark = s.library.settings.music_resume.clone();
            assert!(bookmark.is_some());
            s.music.rows = vec![1];
            s.audio_event(s.music.token, Signal::Finished, cx);
            assert_eq!(s.music.current, Some(0));
            let stale = s.music.token;
            s.audio_event(stale, failed(), cx);
            assert_eq!(s.music.current, Some(2));
            assert_eq!(s.music.queued(), [1, 0, 2]);
            assert_eq!(s.library.settings.music_resume, bookmark);
            s.audio_event(stale, failed(), cx);
            assert_eq!(s.music.current, Some(2));
            s.audio_event(s.music.token, ready(), cx);
            assert!(s.music.ready && s.music.auto_skipped.is_none());
            assert!(s.toast.as_ref().unwrap().text.contains("跳过 1 首"));

            // 设备错误保留当前行和重试入口，不把整条队列判为坏歌。
            s.audio_event(s.music.token, Signal::Finished, cx);
            s.audio_event(
                s.music.token,
                Signal::Failed(Stage::Output, "设备错误".into()),
                cx,
            );
            assert_eq!(s.music.current, Some(1));
            assert!(s.music.failed() && s.music.paused);
            assert_eq!(s.music.queued(), [1, 0, 2]);
            s.toggle_music(cx);
            assert!(s.music.handle.is_some() && !s.music.paused);
            s.audio_event(s.music.token, ready(), cx);
            s.audio_event(s.music.token, Signal::Finished, cx);
            s.toggle_music(cx);
            s.audio_event(s.music.token, failed(), cx);
            assert_eq!(s.music.current, Some(0));
            assert!(s.music.failed() && s.music.paused);

            // 主动切歌不会继承自动跳过的次数。全部失败时走完一轮就停止。
            s.skip_track(true, cx);
            s.audio_event(s.music.token, failed(), cx);
            assert_eq!(s.music.current, Some(2));
            assert!(s.music.failed());
            s.toggle_music(cx);
            s.audio_event(s.music.token, ready(), cx);
            s.audio_event(s.music.token, Signal::Finished, cx);
            for i in [1, 0, 2] {
                assert_eq!(s.music.current, Some(i));
                s.audio_event(s.music.token, failed(), cx);
            }
            assert_eq!(s.music.current, Some(2));
            assert!(s.music.failed() && s.music.paused);
            assert!(!s.capture_music());
            assert!(s.library.settings.music_resume.is_some());
            // 与窗口按钮共用切歌路径，切歌时保留已经安排好的定时。
            use crate::platform::media::Command;
            s.toggle_music(cx);
            s.audio_event(s.music.token, ready(), cx);
            s.set_sleep_timer(super::Sleep::Minutes(30), cx);
            s.media_command(Command::Next, cx);
            assert_eq!(s.music.current, Some(1));
            s.audio_event(s.music.token, ready(), cx);
            s.media_command(Command::Previous, cx);
            assert_eq!(s.music.current, Some(2));
            assert_eq!(s.music.sleep.mode, super::Sleep::Minutes(30));
            s.music.stop();
            s
        });
        Root::new(content, window, cx)
    });
    cx.update_window(handle.into(), |_, w, _| w.remove_window())
        .unwrap();
}

#[gpui_kit::test]
fn resumed_song_locates_in_both_lists_and_first_skip_advances(cx: &mut TestAppContext) {
    // 推进动画时钟也会触发延迟读取节拍，允许曲库和音频线程唤醒调度器。
    cx.background_executor.allow_parking();
    cx.update(gpui_kit::init);
    let temp = tempfile::tempdir().unwrap();
    let mut view = None;
    let handle = cx.open_window(size(px(1190.), px(765.)), |window, cx| {
        let content = cx.new(|cx| {
            let mut lib = Library::default();
            lib.catalog.ignore_config = true;
            lib.settings.music_order = Order::One;
            lib.settings.music_volume = 0;
            let mut s = Studio::from_library(window, cx, Ok(lib), false);
            s.tab = Tab::Music;
            s.library.settings.onboarded = true;
            s.music.collection = Some(Collection::new(
                temp.path().to_path_buf(),
                (1..=200)
                    .map(|sid| {
                        let mut t = Track::default();
                        t.sid = sid;
                        t.title = format!("Track {sid}");
                        t
                    })
                    .collect(),
            ));
            s.filter_music(cx);
            s.music.restore(music::Resume {
                index: 121,
                position: Duration::from_secs(33),
                duration: Some(Duration::from_secs(180)),
                art: None,
            });
            assert_eq!(s.music.order(), Order::One);
            assert!(
                s.music.paused
                    && s.music.ready
                    && s.music.handle.is_none()
                    && s.music.engine.is_none()
            );
            assert_eq!(s.music.position, Duration::from_secs(33));
            s.music.seek(0.5);
            assert!(s.capture_music());
            assert_eq!(
                s.library.settings.music_resume,
                Some(s.music.track().unwrap().bookmark(Duration::from_secs(90)))
            );
            s
        });
        view = Some(content.clone());
        Root::new(content, window, cx)
    });
    let view = view.unwrap();
    let advance = |cx: &mut TestAppContext, ms| {
        cx.executor().advance_clock(Duration::from_millis(ms));
        cx.update_window(handle.into(), |_, w, cx| {
            w.simulate_next_frame(cx);
            w.render_frame(cx);
        })
        .unwrap();
    };
    advance(cx, 0);
    for queued in [false, true] {
        let list = cx
            .update_window(handle.into(), |_, w, cx| {
                if queued {
                    w.click("queue-tab", cx);
                    w.render_frame(cx);
                }
                let m = &view.read(cx).music;
                let list = if queued { &m.queue_list } else { &m.list };
                let list = list.0.borrow().base_handle.clone();
                list.set_offset(point(px(0.), px(0.)));
                view.update(cx, |_, cx| cx.notify());
                w.render_frame(cx);
                w.click("music-locate", cx);
                w.render_frame(cx);
                list
            })
            .unwrap();
        assert_eq!(list.offset().y, px(0.));
        advance(cx, 110);
        let halfway = list.offset().y;
        advance(cx, 410);
        let end = list.offset().y;
        assert!(
            halfway < px(0.) && halfway > end,
            "queue={queued} midway={halfway:?} end={end:?}"
        );
        cx.update_window(handle.into(), |_, w, cx| {
            let current = w.find(("track", 121usize));
            assert!(current.visible());
            let delta = f32::from(current.bounds().center().y - list.bounds().center().y);
            assert!(delta.abs() < 4., "center offset {delta}");
            list.set_offset(point(px(0.), px(0.)));
            cx.set_reduce_motion(true);
            w.click("music-locate", cx);
            w.render_frame(cx);
            assert_eq!(list.offset().y, end);
            cx.set_reduce_motion(false);
        })
        .unwrap();
    }
    cx.update_window(handle.into(), |_, w, cx| {
        w.click("music-stop", cx);
        assert!(view.read(cx).library.settings.music_resume.is_none());
        view.update(cx, |s, cx| {
            s.music_panel(MusicPanel::Library, cx);
            // 临时目录没有音频，切歌的同步部分只需验证选曲，随即取消后台加载。
            assert_eq!(s.music.shown(), Some(0));
            s.skip_track(true, cx);
            assert_eq!(s.music.current, Some(1));
            s.music.stop();
            s.skip_track(false, cx);
            assert_eq!(s.music.current, Some(199));
            s.music.stop();
            s.music.scanning = true;
            s.skip_track(true, cx);
            assert_eq!(s.music.skip_after_scan, Some(true));
        });
        w.remove_window();
    })
    .unwrap();
}

fn music_library(ids: impl Iterator<Item = u32>) -> Collection {
    Collection::new(
        "missing-test-library".into(),
        ids.map(|sid| {
            let mut t = Track::default();
            t.sid = sid;
            t.title = format!("Song {sid}");
            t.artist = "Band".into();
            t.search = format!("song {sid}");
            t
        })
        .collect(),
    )
}

#[gpui_kit::test]
fn playlist_controls_work_on_small_and_large_windows(cx: &mut TestAppContext) {
    use crate::music::library::Shelf;
    cx.update(gpui_kit::init);
    for (width, height) in [(888., 558.), (930., 600.), (1420., 908.)] {
        let mut app = None;
        let handle = cx.open_window(size(px(width), px(height)), |w, cx| {
            let content = cx.new(|cx| {
                let mut s = crate::ui_tests::offline_page(Tab::Music, false, w, cx);
                s.music.collection = Some(music_library(1..=8));
                s.filter_music(cx);
                s
            });
            app = Some(content.clone());
            Root::new(content, w, cx)
        });
        let app = app.unwrap();
        cx.update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            assert!(
                w.find("lyrics-tab").bounds().right() <= w.find("music-select").bounds().left()
            );
            assert!(w.find("refresh-music").bounds().right() < px(width));
            w.click(("like-song", 0usize), cx);
            assert_eq!(app.read(cx).library.player.liked.len(), 1);
            assert!(
                app.read(cx).library.favorites.is_empty() && app.read(cx).music.current.is_none()
            );
            w.click("music-select", cx);
            w.click(("track", 1usize), cx);
            w.click(("track", 0usize), cx);
            w.click("add-selected", cx);
            w.render_frame(cx);
            w.input("My playlist", cx);
            w.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            let s = app.read(cx);
            assert_eq!(s.library.player.playlists.len(), 1);
            assert_eq!(s.library.player.playlists[0].name, "My playlist");
            assert!(s.music.current.is_none());
            w.click("playlists-tab", cx);
            w.click("liked-songs", cx);
            assert_eq!(app.read(cx).music.browsing(), [0]);
            w.click("playlist-back", cx);
            w.click(("playlist", 0usize), cx);
            assert_eq!(app.read(cx).music.browsing(), [0, 1]);
            w.render_frame(cx);
            let from = w.find(("drag-song", 1usize)).bounds().center();
            let to = w.find(("track", 0usize)).bounds().center();
            w.drag(from, to, cx);
            w.render_frame(cx);
            assert_eq!(app.read(cx).music.browsing(), [1, 0]);
            w.click("playlist-rename", cx);
            w.render_frame(cx);
            w.press("ctrl-a", cx);
            w.input("New", cx);
            w.click("music-confirm", cx);
            assert_eq!(app.read(cx).library.player.title(Shelf::List(0)), "New");
            w.click("music-select", cx);
            w.click("music-all", cx);
            w.click("enqueue-selected", cx);
            assert_eq!(app.read(cx).music.queued(), [1, 0]);
            assert!(app.read(cx).music.paused && app.read(cx).music.handle.is_none());
            w.click("playlist-delete", cx);
            w.click("music-cancel", cx);
            assert_eq!(app.read(cx).library.player.playlists.len(), 1);
            w.click("playlist-delete", cx);
            w.click("music-confirm", cx);
            assert!(app.read(cx).library.player.playlists.is_empty());
            w.click("queue-tab", cx);
            w.click(("remove-song", 1usize), cx);
            assert_eq!(app.read(cx).music.current, Some(0));
            assert!(app.read(cx).music.paused && app.read(cx).music.handle.is_none());
            w.click("queue-save", cx);
            w.render_frame(cx);
            w.input("Queue", cx);
            w.click("music-confirm", cx);
            assert_eq!(app.read(cx).library.player.playlists[0].songs.len(), 1);
            w.click("queue-clear", cx);
            w.click("music-confirm", cx);
            let s = app.read(cx);
            assert!(s.music.queued().is_empty() && s.library.player.queue.original.is_empty());
            assert!(
                s.library.player.history.is_empty() && s.library.settings.music_resume.is_none()
            );
            assert_eq!(s.music.tracks().len(), 8);
            w.remove_window();
        })
        .unwrap();
    }
}

#[gpui_kit::test]
fn rescanning_preserves_a_live_session_and_counts_only_unpaused_progress(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    cx.background_executor.allow_parking();
    let handle = cx.open_window(size(px(1024.), px(720.)), |w, cx| {
        let content = cx.new(|cx| {
            let mut s = crate::ui_tests::offline_page(Tab::Music, false, w, cx);
            s.library.settings.music_volume = 0;
            s.music.collection = Some(music_library(1..=5));
            s.filter_music(cx);
            let id = s.music.song_id(2).unwrap();
            s.play_track(2, cx);
            let token = s.music.token;
            s.audio_event(
                token,
                Signal::Ready(Some(Duration::from_secs(100)), None),
                cx,
            );
            let progress = |ms| Signal::Progress(Duration::from_millis(ms), 0.);
            s.audio_event(token, progress(500), cx);
            s.toggle_music(cx);
            s.music.seek(0.6);
            s.audio_event(token, progress(60000), cx);
            s.toggle_music(cx);
            s.audio_event(token, progress(60600), cx);
            s.replace_music(music_library((2..=6).rev()), None, Default::default(), cx);
            assert_eq!(s.music.token, token);
            assert!(s.music.handle.is_some() && !s.music.paused);
            assert_eq!(s.music.queued(), [4, 3, 2, 1]);
            assert_eq!(s.music.current, Some(3));
            assert_eq!(s.music.position, Duration::from_millis(60600));
            assert_eq!(s.library.player.history[&id].plays, 1);
            assert_eq!(s.library.player.history[&id].millis, 1100);
            s.skip_track(true, cx);
            assert_eq!(s.music.current, Some(2));
            let active = s.music.token;
            s.replace_music(
                music_library([5, 3, 2, 6].into_iter()),
                None,
                Default::default(),
                cx,
            );
            assert!(s.music.paused && s.music.handle.is_none());
            assert_ne!(active, s.music.token);
            assert_eq!(s.music.queued(), [2, 1, 0]);
            assert_eq!(s.music.current, Some(0));
            s.music.stop();
            s
        });
        Root::new(content, w, cx)
    });
    cx.update_window(handle.into(), |_, w, _| w.remove_window())
        .unwrap();
}

#[gpui_kit::test]
fn immersive_controls_and_lyric_bindings_survive_a_restart(cx: &mut TestAppContext) {
    use crate::{lyrics::Sheet, music::library::LyricBinding};
    cx.update(gpui_kit::init);
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("original.lrc");
    let translation = tmp.path().join("translation.lrc");
    std::fs::write(
        &source,
        "[00:01]Start\n[00:05]Second line\n[00:10]Third line",
    )
    .unwrap();
    std::fs::write(&translation, "[00:01]开头\n[00:05]第二行\n[00:10]第三行").unwrap();
    let mut saved = Library::default();
    for (width, height) in [(888., 558.), (1420., 908.)] {
        let mut view = None;
        let main = cx.open_window(size(px(width), px(height)), |w, cx| {
            let content = cx.new(|cx| {
                let mut s = crate::ui_tests::offline_page(Tab::Music, false, w, cx);
                s.library.player = saved.player.clone();
                s.music.collection = Some(music_library(1..=3));
                s.filter_music(cx);
                s.music.restore(music::Resume {
                    index: 1,
                    position: Duration::from_millis(4800),
                    duration: Some(Duration::from_secs(60)),
                    art: None,
                });
                s
            });
            view = Some(content.clone());
            Root::new(content, w, cx)
        });
        let view = view.unwrap();
        cx.update_window(main.into(), |_, w, cx| {
            w.render_frame(cx);
            assert!(w.find("music-stop").bounds().right() < w.find("mini-window").bounds().left());
            assert!(w.find("immersive-mode").bounds().right() < px(width - 100.));
            if width < 1000. {
                w.click("lyrics-tab", cx);
                w.click("lyric-file", cx);
            } else {
                w.click("immersive-mode", cx);
            }
        })
        .unwrap();
        if width < 1000. {
            cx.simulate_path_prompt_response(|_| Some(vec![source.clone()]));
            cx.run_until_parked();
            cx.update_window(main.into(), |_, w, cx| {
                w.render_frame(cx);
                w.click("lyric-earlier", cx);
                w.click("lyric-translation-file", cx);
            })
            .unwrap();
            cx.simulate_path_prompt_response(|_| Some(vec![translation.clone()]));
            cx.run_until_parked();
            cx.update_window(main.into(), |_, w, cx| {
                w.render_frame(cx);
                let s = view.read(cx);
                assert!(matches!(
                    s.lyric_prefs().unwrap().binding,
                    Some(LyricBinding::Local {
                        translation: Some(_),
                        ..
                    })
                ));
                let bytes = serde_json::to_vec(&s.library).unwrap();
                assert!(!String::from_utf8_lossy(&bytes).contains("Second line"));
                saved = serde_json::from_slice(&bytes).unwrap();
                w.click("immersive-mode", cx);
            })
            .unwrap();
        }
        cx.run_until_parked();
        cx.update_window(main.into(), |_, w, cx| {
            w.render_frame(cx);
            let m = &view.read(cx).music;
            assert!(m.immersive && m.words.has_translation && m.words.local());
            assert_eq!(m.words.offset, 500);
            assert_eq!(m.current_line(cx), Some(1));
            assert!(matches!(m.words.sheet.as_deref(), Some(Sheet::Synced(_))));
            assert!(w.find("immersive-lyrics").visible());
            w.click("jacket-add", cx);
            w.render_frame(cx);
            assert!(w.find("music-confirm").visible());
            w.press("escape", cx);
            w.render_frame(cx);
            assert!(
                view.read(cx).music.immersive && view.read(cx).music.organizer.dialog.is_none()
            );
            assert!(w.find(("lyric-translation", 1usize)).visible());
            w.press("f11", cx);
            w.render_frame(cx);
            assert!(w.is_fullscreen());
            w.press("escape", cx);
            w.render_frame(cx);
            assert!(!view.read(cx).music.immersive && !w.is_fullscreen());
            assert_eq!(view.read(cx).music.position, Duration::from_millis(4800));
            w.click("lyrics-tab", cx);
            w.click("clear-local-lyrics", cx);
            assert!(view.read(cx).lyric_prefs().is_none());
            w.remove_window();
        })
        .unwrap();
        drop(view);
        cx.run_until_parked();
    }
}

#[gpui_kit::test]
fn exploration_copies_stats_and_shelves_fit_small_and_large_windows(cx: &mut TestAppContext) {
    use crate::music::{
        explore::{Copies, Mix},
        library::Shelf,
    };
    cx.update(gpui_kit::init);
    for (width, height) in [(888., 558.), (1420., 908.)] {
        let mut view = None;
        let window = cx.open_window(size(px(width), px(height)), |w, cx| {
            let content = cx.new(|cx| {
                let mut s = crate::ui_tests::offline_page(Tab::Music, false, w, cx);
                let library = music_library(1..=6);
                s.library.player.record(library.key(1), true, 4500);
                s.library.player.record(library.key(0), true, 3000);
                let mut copies =
                    Copies::build(vec![Some(1), Some(1), Some(3), Some(4), None, None]);
                copies.refresh(&library, &s.library.player);
                s.music.explore.copies = Some(copies);
                s.music.collection = Some(library);
                s.filter_music(cx);
                s
            });
            view = Some(content.clone());
            Root::new(content, w, cx)
        });
        let view = view.unwrap();
        cx.update_window(window.into(), |_, w, cx| {
            w.render_frame(cx);
            assert!(
                w.find("explore-tab").bounds().right() <= w.find("music-select").bounds().left()
            );
            w.click("explore-tab", cx);
            w.render_frame(cx);
            assert_eq!(view.read(cx).music.panel, MusicPanel::Explore);
            assert!(view.read(cx).music.explore.stats.get().is_none());
            assert!(w.find("music-practice").visible());
            assert!(w.find("music-practice").bounds().right() < px(width));
            w.click("music-stats", cx);
            w.render_frame(cx);
            assert_eq!(
                view.read(cx)
                    .music
                    .explore
                    .stats
                    .get()
                    .unwrap()
                    .totals
                    .millis,
                7500
            );
            assert!(w.find(("listen-day", 6usize)).visible());
            w.click("music-stats", cx);
            w.render_frame(cx);
            w.click(("music-mix", 0usize), cx);
            assert_eq!(view.read(cx).music.shelf(), Shelf::Smart(Mix::Most));
            w.click("playlist-back", cx);
            assert_eq!(view.read(cx).music.panel, MusicPanel::Explore);
            view.update(cx, |s, cx| s.find_copies(super::AfterScan::Inspect, cx));
            w.render_frame(cx);
            assert_eq!(view.read(cx).music.browsing(), [0, 1]);
            w.press("ctrl-k", cx);
            w.input("Song 6", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window.into(), |_, w, cx| {
            w.render_frame(cx);
            assert!(view.read(cx).music.browsing().is_empty());
            w.press("ctrl-a", cx);
            w.input("1", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window.into(), |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(view.read(cx).music.browsing(), [0, 1]);
            assert!(view.read(cx).music.search.read(cx).value().is_empty());
            w.click("music-collapse", cx);
            w.click(("choose-audio", 1usize), cx);
            assert!(view.read(cx).music.current.is_none());
            assert_eq!(view.read(cx).music.rows, [1, 2, 3, 4, 5]);
            w.click("library-tab", cx);
            view.update(cx, |s, cx| {
                s.music
                    .search
                    .update(cx, |input, cx| input.set_value("Song 1", w, cx));
                s.filter_music(cx);
                assert_eq!(s.music.rows, [0]);
                s.music_shelf(Shelf::History, cx);
                s.music_dialog(super::MusicDialog::ClearHistory, w, cx);
                s.confirm_music(w, cx);
                assert!(s.library.player.history.is_empty() && s.library.player.daily.is_empty());
                assert!(s.music.explore.stats.get().is_none());
            });
            w.remove_window();
        })
        .unwrap();
        drop(view);
        cx.run_until_parked();
    }
}

#[gpui_kit::test]
fn sleep_timer_and_media_controls_preserve_the_queue_in_background(cx: &mut TestAppContext) {
    use super::Sleep;
    use crate::{music::Handle, platform::media::Command};
    cx.update(gpui_kit::init);
    let mut view = None;
    let window = cx.open_window(size(px(888.), px(558.)), |w, cx| {
        let content = cx.new(|cx| {
            let mut s = crate::ui_tests::offline_page(Tab::Downloads, false, w, cx);
            s.music.collection = Some(music_library(1..=3));
            s.filter_music(cx);
            s.music.restore(music::Resume {
                index: 1,
                position: Duration::from_secs(37),
                duration: Some(Duration::from_secs(100)),
                art: None,
            });
            s.music.handle = Some(Handle::silent());
            s.music.set_order(Order::One);
            s
        });
        view = Some(content.clone());
        Root::new(content, w, cx)
    });
    let view = view.unwrap();
    let update = |cx: &mut TestAppContext, run: fn(&mut Studio, &mut gpui_kit::Context<Studio>)| {
        cx.update_window(window.into(), |_, _, cx| view.update(cx, run))
            .unwrap();
    };
    update(cx, |s, cx| {
        s.media_command(Command::Play, cx);
        s.media_command(Command::Play, cx);
        assert!(!s.music.paused);
        s.media_command(Command::Pause, cx);
        s.media_command(Command::Pause, cx);
        assert!(s.music.paused);
        s.toggle_media_keys(cx);
        s.media_command(Command::Play, cx);
        assert!(s.music.paused);
        s.toggle_media_keys(cx);
        s.media_command(Command::Play, cx);
        s.set_sleep_timer(Sleep::Minutes(1), cx);
        s.set_sleep_timer(Sleep::Minutes(2), cx);
    });
    let advance = |cx: &mut TestAppContext, seconds| {
        cx.executor().advance_clock(Duration::from_secs(seconds));
        cx.run_until_parked();
    };
    advance(cx, 61);
    update(cx, |s, _| assert!(!s.music.paused));
    advance(cx, 60);
    update(cx, |s, cx| {
        assert!(s.music.paused && s.music.sleep.label.is_none());
        assert_eq!(s.music.queued(), [0, 1, 2]);
        assert_eq!(s.music.position, Duration::from_secs(37));
        assert_eq!(
            s.library.settings.music_resume,
            Some(s.music.track().unwrap().bookmark(s.music.position))
        );
        s.media_command(Command::Play, cx);
        s.set_sleep_timer(Sleep::End, cx);
        s.audio_event(s.music.token, Signal::Finished, cx);
        assert!(s.music.paused && s.music.handle.is_none());
        assert_eq!(s.music.queued(), [0, 1, 2]);
        assert_eq!(s.music.current, Some(1));
        assert_eq!(s.music.position, Duration::ZERO);
        assert_eq!(s.music.sleep.mode, Sleep::Off);
        s.music.handle = Some(Handle::silent());
        s.media_command(Command::Play, cx);
        s.set_sleep_timer(Sleep::Minutes(1), cx);
        s.set_sleep_timer(Sleep::Off, cx);
    });
    advance(cx, 61);
    update(cx, |s, cx| {
        assert!(!s.music.paused);
        s.media_command(Command::Stop, cx);
        assert!(s.music.handle.is_none() && s.music.paused);
        assert_eq!(s.music.queued(), [0, 1, 2]);
    });
    cx.update_window(window.into(), |_, w, _| w.remove_window())
        .unwrap();
}

#[gpui_kit::test]
fn music_windows_share_controls_and_end_with_the_owner(cx: &mut TestAppContext) {
    use crate::{lyrics::Sheet, studio::MusicWindow};
    use std::sync::Arc;
    cx.update(gpui_kit::init);
    let mut view = None;
    let main = cx.open_window(size(px(1200.), px(740.)), |w, cx| {
        let content = cx.new(|cx| {
            let mut s = crate::ui_tests::offline_page(Tab::Music, false, w, cx);
            s.music.collection = Some(music_library(1..=3));
            s.filter_music(cx);
            s.music.restore(music::Resume {
                index: 0,
                position: Duration::from_secs(6),
                duration: Some(Duration::from_secs(60)),
                art: None,
            });
            s.music.words.sheet = Some(Arc::new(
                Sheet::parse("[00:01]First\n[00:05]Second\n[00:05]第二行").unwrap(),
            ));
            s.music.words.has_translation = true;
            s
        });
        view = Some(content.clone());
        Root::new(content, w, cx)
    });
    let view = view.unwrap();
    cx.update_window(main.into(), |_, w, cx| {
        w.render_frame(cx);
        w.click("mini-window", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(cx.windows().len(), 2);
    let mini = cx
        .windows()
        .into_iter()
        .find(|h| h.window_id() != main.window_id())
        .unwrap();
    cx.simulate_window_resize(mini, size(px(338.), px(172.)));
    cx.update_window(mini, |_, w, cx| {
        w.render_frame(cx);
        assert!(w.find("companion-play").visible());
        assert!(w.find("companion-desktop").bounds().right() < px(338.));
        w.click("companion-like", cx);
        assert_eq!(view.read(cx).library.player.liked.len(), 1);
        w.click("companion-order", cx);
        assert_eq!(view.read(cx).music.order(), Order::One);
        w.click("companion-desktop", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(cx.windows().len(), 3);
    let desktop = cx
        .windows()
        .into_iter()
        .find(|h| *h != mini && h.window_id() != main.window_id())
        .unwrap();
    cx.update_window(desktop, |_, w, cx| {
        w.render_frame(cx);
        assert!(w.find("desktop-original").visible());
        assert!(w.find("desktop-subtitle").visible());
        let x = w.find("desktop-original").bounds().center().x;
        assert!(
            (f32::from(x - w.viewport_size().width / 2.)).abs() < 4.,
            "center: {x:?}"
        );
        assert!(w.find("companion-close").bounds().right() > w.viewport_size().width - px(42.));
        w.click("companion-close", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(cx.windows().len(), 2);
    cx.update(|cx| {
        let windows = &view.read(cx).music.windows;
        assert!(!windows.open(MusicWindow::Lyrics) && windows.open(MusicWindow::Mini));
        view.update(cx, |s, cx| s.navigate(Tab::Speed, cx));
    });
    // 测试后端将激活和可见性分开模拟，检查小窗唤回的仍然是原来的主窗。
    cx.simulate_window_visibility_change(main.into(), gpui_kit::WindowVisibility::Hidden);
    cx.update_window(mini, |_, w, cx| {
        w.activate_window();
        w.render_frame(cx);
        w.click("show-music", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update(|cx| {
        assert_eq!(cx.active_window(), Some(main.into()));
        assert!(view.read(cx).tab == Tab::Music);
        assert!(view.read(cx).music.paused);
    });
    cx.simulate_window_visibility_change(main.into(), gpui_kit::WindowVisibility::Visible);
    cx.update_window(main.into(), |_, w, cx| {
        w.render_frame(cx);
        w.click("desktop-lyrics", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(cx.windows().len(), 3);
    let weak = view.downgrade();
    drop(view);
    cx.update_window(main.into(), |_, w, _| w.remove_window())
        .unwrap();
    cx.run_until_parked();
    assert!(weak.upgrade().is_none());
    assert!(cx.windows().is_empty());
}

#[gpui_kit::test]
fn delayed_lyrics_cannot_replace_a_missing_binding_on_the_next_song(cx: &mut TestAppContext) {
    use crate::music::library::{LyricBinding, LyricPrefs};
    use std::sync::Arc;
    cx.update(gpui_kit::init);
    let temp = tempfile::tempdir().unwrap();
    let first = temp.path().join("first.lrc");
    std::fs::write(&first, "[00:01]Track one").unwrap();
    let missing = temp.path().join("missing.lrc");
    let mut view = None;
    let main = cx.open_window(size(px(930.), px(600.)), |w, cx| {
        let app = cx.new(|cx| {
            let mut s = crate::ui_tests::offline_page(Tab::Music, false, w, cx);
            let library = music_library(1..=2);
            for (index, file) in [first, missing].into_iter().enumerate() {
                Arc::make_mut(&mut s.library.player.lyrics).insert(
                    library.key(index),
                    LyricPrefs {
                        offset: 500,
                        binding: Some(LyricBinding::Local {
                            file,
                            translation: None,
                        }),
                    },
                );
            }
            s.music.collection = Some(library);
            s.filter_music(cx);
            let saved = |index| music::Resume {
                index,
                position: Duration::from_secs(3),
                duration: Some(Duration::from_secs(120)),
                art: None,
            };
            s.music.restore(saved(0));
            s.music_panel(MusicPanel::Lyrics, cx);
            assert!(s.music.words.loading);
            // 同步切歌，确保第一首的后台读取无论何时返回，都无法更改新一首的状态。
            s.music.stop();
            s.music.restore(saved(1));
            s.sync_lyrics(cx);
            s
        });
        view = Some(app.clone());
        Root::new(app, w, cx)
    });
    let view = view.unwrap();
    cx.run_until_parked();
    cx.update_window(main.into(), |_, w, cx| {
        w.render_frame(cx);
        let state = view.read(cx);
        assert!(state.music.words.sheet.is_none() && !state.music.words.loading);
        assert!(state.music.words.error.is_some() && !state.library.settings.online_lyrics);
        w.click("forget-missing-lyrics", cx);
        let state = view.read(cx);
        assert!(state.lyric_prefs().is_none());
        assert_eq!(state.library.player.lyrics.len(), 1);
        assert!(state.music.words.sheet.is_none());
        w.remove_window();
    })
    .unwrap();
}

#[gpui_kit::test]
fn ambience_panel_is_persistent_and_does_not_start_rendering_with_motion_off(
    cx: &mut TestAppContext,
) {
    use crate::music::ambience::{Rate, Scene, Strength};
    cx.update(gpui_kit::init);
    for (width, height, immersive) in [(888., 558., false), (1440., 930., true)] {
        let mut app = None;
        let handle = cx.open_window(size(px(width), px(height)), |window, cx| {
            let view = cx.new(|cx| {
                let mut s = crate::ui_tests::offline_page(Tab::Music, false, window, cx);
                s.music.collection = Some(music_library(1..=4));
                s.filter_music(cx);
                s.music.restore(music::Resume {
                    index: 1,
                    position: Duration::from_secs(15),
                    duration: Some(Duration::from_secs(90)),
                    art: None,
                });
                s.music.immersive = immersive;
                s
            });
            app = Some(view.clone());
            Root::new(view, window, cx)
        });
        let app = app.unwrap();
        cx.update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            w.click("music-effects", cx);
            w.render_frame(cx);
            let panel = w.find("effects-panel").bounds();
            w.click("atmosphere-page", cx);
            w.render_frame(cx);
            assert!(w.find(("ambience-scene", 3usize)).bounds().right() < panel.right());
            assert!(w.find("ambience-dust").bounds().bottom() < panel.bottom());
            for i in 0usize..4 {
                w.click(("ambience-scene", i), cx);
                w.render_frame(cx);
                assert_eq!(w.try_find("ambience-rim").is_some(), i != 0);
                assert_eq!(w.try_find(("ambience-rate", 0usize)).is_some(), i != 0);
            }
            w.click(("ambience-strength", 2usize), cx);
            w.render_frame(cx);
            w.click(("ambience-rate", 0usize), cx);
            w.render_frame(cx);
            w.click("ambience-rim", cx);
            w.render_frame(cx);
            w.click("ambience-dust", cx);
            w.render_frame(cx);
            let s = app.read(cx);
            assert!(s.music.paused && s.music.position == Duration::from_secs(15));
            assert!(
                !s.music.backdrop.read(cx).active() && s.music.backdrop.read(cx).frame.is_none()
            );
            let saved: Library =
                serde_json::from_slice(&serde_json::to_vec(&s.library).unwrap()).unwrap();
            let settings = saved.player.visuals.ambience;
            assert_eq!(
                (settings.scene, settings.strength, settings.rate),
                (Scene::Waves, Strength::Rich, Rate::Low)
            );
            assert!(!settings.dust && !settings.rim);
            w.click("atmosphere-reset", cx);
            w.render_frame(cx);
            assert_eq!(
                app.read(cx).library.player.visuals.ambience,
                Default::default()
            );
            w.click("audio-page", cx);
            w.render_frame(cx);
            assert!(w.find("sound-reset").visible());
            w.remove_window();
        })
        .unwrap();
    }
}

#[gpui_kit::test]
fn effects_work_in_both_layouts_without_moving_lyrics_or_song_position(cx: &mut TestAppContext) {
    use crate::music::{
        Tuning,
        effects::{Presentation, Rhythm, Visuals},
    };
    use rosu_map::section::timing_points::TimingPoints;
    cx.update(gpui_kit::init);
    for (width, height, immersive) in [(888., 558., false), (1420., 908., true)] {
        let mut view = None;
        let main = cx.open_window(size(px(width), px(height)), |w, cx| {
            let content = cx.new(|cx| {
                let mut s = crate::ui_tests::offline_page(Tab::Music, false, w, cx);
                s.music.collection = Some(music_library(1..=3));
                s.filter_music(cx);
                s.music.restore(music::Resume {
                    index: 0,
                    position: Duration::from_secs(2),
                    duration: Some(Duration::from_secs(60)),
                    art: None,
                });
                s.music.immersive = immersive;
                s
            });
            view = Some(content.clone());
            Root::new(content, w, cx)
        });
        let view = view.unwrap();
        cx.update_window(main.into(), |_, w, cx| {
            w.render_frame(cx);
            w.click("music-effects", cx);
            w.render_frame(cx);
            assert!(w.find("effects-panel").visible());
            let panel_before = w.find("effects-panel").bounds();
            w.click("rate-faster", cx);
            w.click("pitch-down", cx);
            let m = &view.read(cx).music;
            assert_eq!(
                m.tuning,
                Tuning {
                    percent: 150,
                    semitones: -1,
                    follow: false
                }
            );
            assert!(m.paused);
            assert_eq!(m.position, Duration::from_secs(2));
            w.click("pitch-follow", cx);
            assert!(view.read(cx).music.tuning.follow);
            w.click("music-video", cx);
            w.click("music-story", cx);
            w.click("pulse-effect", cx);
            w.render_frame(cx);
            let panel = w.find("effects-panel").bounds();
            assert_eq!(panel_before, panel);
            assert!(
                panel.top() >= px(58.) && panel.bottom() <= px(height - 110.),
                "{panel:?}"
            );
            assert!(
                w.find("music-effects").bounds().right() < w.find("music-order").bounds().left()
            );
            assert_eq!(
                view.read(cx).library.player.visuals,
                Visuals {
                    rhythm: false,
                    video: true,
                    storyboard: true,
                    dim: 65,
                    ..Default::default()
                }
            );
            let prefs: Library =
                serde_json::from_slice(&serde_json::to_vec(&view.read(cx).library).unwrap())
                    .unwrap();
            assert_eq!(prefs.player.visuals, view.read(cx).library.player.visuals);
            view.update(cx, |s, cx| {
                let chart = b"osu file format v14\n[TimingPoints]\n0,500,4,2,1,100,1,0\n\
                    12779,-100,4,2,1,100,0,1\n13700,-100,4,2,1,100,0,0\n\
                    23245.5,-100,4,2,1,100,0,1\n";
                let points: TimingPoints = rosu_map::from_bytes(chart).unwrap();
                let rhythm = Rhythm::new(points.control_points);
                s.music.effects.data = Some(Presentation {
                    rhythm,
                    ..Default::default()
                });
                cx.notify();
            });
            w.render_frame(cx);
            assert_eq!(view.read(cx).music.beat().unwrap().bpm, 180.);
            assert_eq!(panel_before, w.find("effects-panel").bounds());
            w.click("next-kiai", cx);
            assert_eq!(view.read(cx).music.lyric_time(cx), 12779);
            assert!(view.read(cx).music.beat().unwrap().kiai);
            w.click("next-kiai", cx);
            assert_eq!(view.read(cx).music.lyric_time(cx), 23245);
            w.click("next-kiai", cx);
            assert_eq!(view.read(cx).music.lyric_time(cx), 12779);
            view.update(cx, |s, _| s.music.jump_line(12345));
            assert_eq!(view.read(cx).music.lyric_time(cx), 12345);
            w.click("tuning-reset", cx);
            assert_eq!(view.read(cx).music.tuning, Tuning::default());
            w.click("audio-page", cx);
            w.render_frame(cx);
            assert_eq!(panel, w.find("effects-panel").bounds());
            assert!(w.find("sleep-90").bounds().bottom() < panel.bottom());
            assert!(w.find("sleep-90").bounds().right() < panel.right());
            assert!(w.find(("eq-slider", 4usize)).bounds().right() < panel.right());
            w.click("sound-level", cx);
            w.click("sound-fade", cx);
            w.click(("eq-preset", 2usize), cx);
            w.click("media-keys", cx);
            w.click("sleep-30", cx);
            w.render_frame(cx);
            let player = &view.read(cx).library.player;
            let saved: crate::music::library::PlayerData =
                serde_json::from_slice(&serde_json::to_vec(player).unwrap()).unwrap();
            assert!(
                saved.sound.normalize
                    && saved.sound.fade
                    && saved.sound.equalizer
                    && saved.media_keys_disabled
            );
            assert_eq!(saved.sound.bands, crate::music::sound::PRESETS[2].1);
            assert_eq!(view.read(cx).music.bands[2].read(cx).value().end(), 3.);
            assert_eq!(view.read(cx).music.sleep.mode, super::Sleep::Minutes(30));
            assert!(
                w.find("music-effects").bounds().right() < w.find("music-order").bounds().left()
            );
            w.click("sound-reset", cx);
            assert_eq!(view.read(cx).library.player.sound, Default::default());
            w.click("sleep-off", cx);
            assert_eq!(view.read(cx).music.sleep.mode, super::Sleep::Off);
            w.press("escape", cx);
            assert!(!view.read(cx).music.effects.panel);
            assert_eq!(view.read(cx).music.immersive, immersive);
            view.update(cx, |s, cx| {
                s.music.stop();
                cx.notify();
            });
            w.render_frame(cx);
            let effects = &view.read(cx).music.effects;
            assert!(effects.data.is_none() && !effects.loading);
            w.remove_window();
        })
        .unwrap();
        drop(view);
        cx.run_until_parked();
    }
}
