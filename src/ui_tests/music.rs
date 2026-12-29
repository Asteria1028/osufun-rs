//! 播放器、试听、键盘操作、圆形按钮和减少动效。
use super::*;

fn assert_round_hover(window: &gpui_kit::Window, id: &'static str) {
    let bounds = window.find(id).bounds().scale(window.scale_factor());
    // GPUI paints a rectangular interior separately. Only the layers whose
    // masks reach the corner determine the silhouette of the button.
    let layers: Vec<_> = window
        .painted_quads()
        .into_iter()
        .filter(|q| q.bounds == bounds && q.content_mask.bounds.contains(&bounds.origin))
        .collect();
    assert!(!layers.is_empty(), "{id} has no painted background");
    let radius = bounds.size.width / 2.;
    for layer in layers {
        assert_eq!(layer.corner_radii, gpui_kit::Corners::all(radius), "{id}");
    }
}

#[gpui_kit::test]
fn immersive_lyrics_keep_text_metrics_stable_during_line_animation(cx: &mut TestAppContext) {
    use std::time::Duration;
    cx.update(gpui_kit::init);
    let mut view = None;
    let handle = cx.open_window(size(px(2560.), px(1440.)), |w, cx| {
        let app = cx.new(|cx| {
            let mut s = offline_page(Tab::Music, true, w, cx);
            s.music.immersive = true;
            s.music.current = Some(0);
            s.music.ready = true;
            s.music.words.sheet = Some(
                crate::lyrics::Sheet::parse("[00:00]第一行\n[00:03]第二行\n[00:06]第三行")
                    .unwrap()
                    .into(),
            );
            s
        });
        view = Some(app.clone());
        Root::new(app, w, cx)
    });
    let heights = |cx: &mut TestAppContext| {
        cx.update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            [0usize, 1].map(|i| w.find(("lyric-original", i)).bounds().size.height)
        })
        .unwrap()
    };
    let [active, idle] = heights(cx);
    assert!(active > idle);
    cx.update(|cx| {
        view.unwrap().update(cx, |s, cx| {
            s.music.position = Duration::from_secs(3);
            cx.notify();
        });
    });
    // 换行时可以移动、淡入，但不应每帧排出新字号并把字形留在图集里。
    for _ in 0..16 {
        cx.executor().advance_clock(Duration::from_millis(16));
        assert_eq!(heights(cx), [idle, active]);
    }
    cx.update_window(handle.into(), |_, w, _| w.remove_window())
        .unwrap();
}

#[gpui_kit::test]
fn player_layout_search_and_samples(cx: &mut TestAppContext) {
    use crate::{
        api::Set,
        lazer::music::{Collection, Track},
        studio::Order,
    };
    cx.update(gpui_kit::init);
    let temp = tempfile::tempdir().unwrap();
    for (width, height) in [(930., 600.), (1280., 600.), (1420., 908.)] {
        let mut view = None;
        let handle = cx.open_window(size(px(width), px(height)), |window, cx| {
            let mut lib = Library {
                dir: temp.path().into(),
                data_dir: Some(temp.path().join("missing")),
                lazer: None,
                favorites: vec![Set::from_id(2)],
                ..Default::default()
            };
            lib.settings.animations = width > 1300.;
            let content = cx.new(|cx| {
                let mut s = Studio::from_library(window, cx, Ok(lib), false);
                s.library.settings.onboarded = true;
                s.tab = Tab::Music;
                s.music.game_tab = Tab::Downloads;
                s.music.collection = Some(Collection::new(
                    temp.path().to_path_buf(),
                    (1..=200)
                        .map(|sid| {
                            let mut track = Track::default();
                            track.sid = sid;
                            track.title = format!("Song {sid}");
                            track.artist = "Test musician".into();
                            track.search = format!("song {sid} test musician");
                            track
                        })
                        .collect(),
                ));
                s.filter_music(cx);
                s
            });
            view = Some(content.clone());
            Root::new(content, window, cx)
        });
        let view = view.unwrap();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            let tab = window.find("music-mode");
            assert!(
                tab.visible()
                    && tab.bounds().bottom() < px(58.)
                    && tab.bounds().left() > px(width * 0.5)
                    && tab.bounds().right() <= window.find("open-settings").bounds().left(),
                "{width}: {tab:?}"
            );
            let track = window.find(("track", 0usize));
            let play = window.find("music-play");
            assert!(
                track.visible()
                    && play.visible()
                    && track.bounds().left() > window.find("jacket").bounds().right()
            );
            assert!(
                play.bounds().bottom() < px(height) && play.bounds().top() > px(height - 95.),
                "{width}: {play:?}"
            );
            assert!(window.find("music-stop").bounds().right() < px(width));
            window.hover("music-play", cx);
            window.render_frame(cx);
        })
        .unwrap();
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(120));
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_round_hover(window, "music-play");
            assert!(window.find("music-popular").visible());
            view.update(cx, |s, cx| {
                s.music.popular = Some(
                    [(3, 17), (2, 43), (55, 100), (4096, 500)]
                        .into_iter()
                        .collect(),
                );
                s.filter_music(cx);
            });
            window.render_frame(cx);
            assert_eq!(view.read(cx).music.rows, [54, 1, 2]);
            window.click("music-favorites", cx);
            assert_eq!(view.read(cx).music.rows, vec![1]);
            window.click("music-popular", cx);
            assert!(view.read(cx).music.popular.is_none());
            window.click("music-favorites", cx);
            window.click("music-order", cx);
            assert!(view.read(cx).music.order() == Order::One);
            window.click("music-order", cx);
            assert_eq!(view.read(cx).music.order(), Order::Shuffle);
            assert_eq!(view.read(cx).library.settings.music_order, Order::Shuffle);
            window.click("music-order", cx);
            assert_eq!(view.read(cx).music.order(), Order::Loop);
            window.click("queue-tab", cx);
            assert!(view.read(cx).music.panel == crate::studio::MusicPanel::Queue);
            window.click("library-tab", cx);
            view.update(cx, |s, cx| {
                s.music.search.update(cx, |input, cx| {
                    input.set_value("MUSICIAN 193", window, cx);
                    cx.emit(gpui_kit::component::input::InputEvent::Change);
                });
            });
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(view.read(cx).music.rows, vec![192]);
            view.update(cx, |s, cx| {
                s.music.current = Some(192);
                s.music.paused = false;
                s.music.ready = true;
                s.music.position = std::time::Duration::from_secs(9);
                s.music.duration = Some(std::time::Duration::from_secs(180));
                cx.notify();
            });
            window.render_frame(cx);
            assert_eq!(view.read(cx).music.animated, width > 1300.);
            window.hover("music-play", cx);
            window.render_frame(cx);
        })
        .unwrap();
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(120));
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_round_hover(window, "music-play");
            window.click("lyrics-tab", cx);
            assert!(window.find("allow-lyrics").visible());
            assert!(!view.read(cx).library.settings.online_lyrics);
            // 点击来源后在自动匹配的延时内打开搜索，再关闭联网。测试不向网站发出请求。
            window.click("allow-lyrics", cx);
            window.click(("lyric-source", 2usize), cx);
            assert_eq!(
                view.read(cx).library.settings.lyric_mode(),
                crate::lyrics::Source::Kugou
            );
            assert!(
                window.find(("lyric-source", 3usize)).bounds().right()
                    <= window.find("lyric-search").bounds().left()
            );
            window.click("lyric-search", cx);
            assert!(window.find("submit-lyric-search").visible());
            assert!(!view.read(cx).music.words.loading);
            assert_eq!(
                view.read(cx).music.lyric_query.read(cx).value().as_ref(),
                "Test musician Song 193"
            );
            view.update(cx, |s, cx| {
                s.music.words.candidates = vec![crate::lyrics::Candidate::example(); 18];
                cx.notify();
            });
            window.render_frame(cx);
            assert!(window.find(("lyric-choice", 0usize)).visible());
            window.click("lyric-network", cx);
            assert!(
                !view.read(cx).music.words.searching
                    && view.read(cx).music.words.candidates.is_empty()
            );
            window.click("lyric-file", cx);
        })
        .unwrap();
        let lrc = temp.path().join("test.lrc");
        std::fs::write(
            &lrc,
            "[00:01]One\n[00:08]A long second line to check the layout of a bilingual lyric\n\
             [00:08]第二行使用较长的译文，检查双语歌词换行后是否仍然完整地显示在同一个可点击区域内\n[00:12]Three",
        )
        .unwrap();
        assert!(cx.did_prompt_for_paths());
        cx.simulate_path_prompt_response(move |options| {
            assert!(options.files && !options.multiple && !options.directories);
            Some(vec![lrc])
        });
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            let line = window.find(("lyric-line", 1usize));
            let original = window.find(("lyric-original", 1usize));
            let translation = window.find(("lyric-translation", 1usize));
            assert!(line.visible() && original.visible() && translation.visible());
            assert!(line.bounds().top() <= original.bounds().top());
            assert!(original.bounds().bottom() <= translation.bounds().top());
            assert!(translation.bounds().bottom() <= line.bounds().bottom());
            assert!(window.try_find(("lyric-translation", 0usize)).is_none());
            assert!(view.read(cx).music.words.local());
            window.click("lyric-earlier", cx);
            assert_eq!(view.read(cx).music.words.offset, 500);
            window.click("toggle-lyric-translation", cx);
            assert!(!view.read(cx).library.settings.lyric_translation);
            assert!(window.try_find(("lyric-translation", 1usize)).is_none());
            assert!(window.find(("lyric-original", 1usize)).visible());
            window.click("toggle-lyric-translation", cx);
            assert!(view.read(cx).library.settings.lyric_translation);
            assert_eq!(view.read(cx).music.words.offset, 500);
            window.click(("lyric-translation", 1usize), cx);
            assert!((view.read(cx).music.position.as_secs_f32() - 7.5).abs() < 0.001);
            window.click("lyric-reset", cx);
            assert_eq!(view.read(cx).music.words.offset, 0);
            window.click("game-mode", cx);
            assert!(view.read(cx).tab == Tab::Downloads);
            assert!(view.read(cx).music.current.is_some());
            window.render_frame(cx);
            assert!(!view.read(cx).music.animated);
            let mini = window.find("mini-toggle");
            assert!(
                mini.visible()
                    && mini.bounds().right() < window.find("open-settings").bounds().left()
            );

            window.click("music-mode", cx);
            assert!(view.read(cx).tab == Tab::Music);
            window.render_frame(cx);
            assert_eq!(view.read(cx).music.animated, width > 1300.);
            assert!(view.read(cx).music.words.local());
            window.click("lyric-file", cx);
        })
        .unwrap();
        let mono = temp.path().join("original.lrc");
        std::fs::write(&mono, "[00:01]A\n[00:08]B\n[00:12]C").unwrap();
        cx.simulate_path_prompt_response(move |_| Some(vec![mono]));
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            assert!(w.find("lyric-translation-file").visible());
            assert!(w.try_find("toggle-lyric-translation").is_none());
            w.click("lyric-earlier", cx);
            w.click("lyric-translation-file", cx);
        })
        .unwrap();
        let translated = temp.path().join("second.LRC");
        std::fs::write(&translated, "[00:01.02]甲\n[00:08.035]乙\n[00:11.98]丙").unwrap();
        assert!(cx.did_prompt_for_paths());
        cx.simulate_path_prompt_response(move |_| Some(vec![translated]));
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            assert!(w.try_find("lyric-translation-file").is_none());
            assert!(w.find("toggle-lyric-translation").visible());
            assert_eq!(view.read(cx).music.words.offset, 500);
            w.click(("lyric-translation", 1usize), cx);
            assert!((view.read(cx).music.position.as_secs_f32() - 7.5).abs() < 0.001);
            w.click("lyric-file", cx);
        })
        .unwrap();
        let txt = temp.path().join("long.txt");
        std::fs::write(&txt, "Long line with no timestamps\n".repeat(3000)).unwrap();
        cx.simulate_path_prompt_response(move |_| Some(vec![txt]));
        cx.run_until_parked();
        cx.update_window(handle.into(),|_,window,cx|{
            window.render_frame(cx);
            assert!(matches!(view.read(cx).music.words.sheet.as_deref(),Some(crate::lyrics::Sheet::Plain(lines)) if lines.len()==3000));
            assert!(view.read(cx).music.words.scroll.is_some());
            assert!(window.try_find("toggle-lyric-translation").is_none());
            window.click("music-stop", cx);
            assert!(view.read(cx).music.words.scroll.is_none());
            assert_eq!(view.read(cx).music.current, None);
            view.update(cx, |s, cx| {
                // 保留收藏的真实标识，单独隔离测试窗口的外部封面请求。
                s.images.isolate_cover_cache();
                let map = s.library.favorites[0].clone();
                s.inspector_mut(Tab::Favorites).selected = Some(map);
                s.navigate(Tab::Favorites, cx);
                assert!(s.music.collection.is_none());
                s.music.clip = Some(2);
                s.music.ready = true;
                s.music.duration = Some(std::time::Duration::from_secs(10));
            });
            window.render_frame(cx);
            let sample = window.find(("card-sample", 2usize));
            let detail = window.find(("detail-sample", 2usize));
            assert!(
                sample.visible()
                    && detail.visible()
                    && sample.bounds().right() < detail.bounds().left()
            );
            window.click(("card-sample", 2usize), cx);
            assert_eq!(view.read(cx).music.clip, None);
            assert!(view.read(cx).library.jobs.is_empty());
            window.remove_window();
        })
        .unwrap();
        drop(view);
        cx.run_until_parked();
    }
}

#[gpui_kit::test]
fn music_motion_respects_visibility_pause_and_reduced_motion(cx: &mut TestAppContext) {
    use gpui_kit::WindowVisibility;
    cx.update(gpui_kit::init);
    let mut view = None;
    let handle = cx.open_window(size(px(1120.), px(720.)), |window, cx| {
        let content = cx.new(|cx| {
            let mut lib = Library::default();
            lib.catalog.ignore_config = true;
            lib.settings.animations = true;
            let mut s = Studio::from_library(window, cx, Ok(lib), false);
            s.tab = Tab::Music;
            s.music.current = Some(0);
            s.music.ready = true;
            s
        });
        view = Some(content.clone());
        Root::new(content, window, cx)
    });
    let view = view.unwrap();
    let check = |cx: &mut TestAppContext, animated| {
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(view.read(cx).music.animated, animated);
        })
        .unwrap()
    };
    check(cx, true);
    cx.simulate_window_visibility_change(handle.into(), WindowVisibility::Hidden);
    cx.run_until_parked();
    cx.update(|cx| assert!(!view.read(cx).music.animated));
    cx.simulate_window_visibility_change(handle.into(), WindowVisibility::Visible);
    cx.run_until_parked();
    check(cx, true);
    cx.update(|cx| cx.set_reduce_motion(true));
    check(cx, false);
    cx.update(|cx| cx.set_reduce_motion(false));
    check(cx, true);
    cx.update(|cx| {
        view.update(cx, |s, cx| {
            s.music.paused = true;
            cx.notify();
        })
    });
    check(cx, false);
    cx.update_window(handle.into(), |_, w, _| w.remove_window())
        .unwrap();
}
