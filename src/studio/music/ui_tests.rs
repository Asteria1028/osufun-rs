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
            s
        });
        Root::new(content, window, cx)
    });
    cx.update_window(handle.into(), |_, w, _| w.remove_window())
        .unwrap();
}

#[gpui_kit::test]
fn resumed_song_locates_in_both_lists_and_first_skip_advances(cx: &mut TestAppContext) {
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
    // 上面的滚动动画只推进测试时钟。下面实际发起切歌，允许音频线程唤醒测试调度器。
    cx.background_executor.allow_parking();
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
