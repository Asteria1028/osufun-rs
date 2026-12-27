//! GPUI 的内存窗口测试。用稳定的元素 ID 模拟输入，再检查状态和布局。
//! `cargo test --features ui-tests` 可以验证交互，真实显示器上的帧率需要单独测量。
use crate::{
    download::Library,
    studio::{Section, Studio, Tab},
};
use gpui_kit::{AppContext, TestAppContext, base::Root, px, size, test::TestWindowExt};
mod cards;
mod practice;
mod replay;

/// 启动时就标记为已引导会自动打开「发现谱面」，其真实网络线程不可由测试时钟调度。
/// 需要静态页面的用例等 Studio 初始化完再切换，保持与线上环境、玩家数据隔离。
pub(crate) fn offline_page(
    tab: Tab,
    animations: bool,
    window: &mut gpui_kit::Window,
    cx: &mut gpui_kit::Context<Studio>,
) -> Studio {
    let mut library = Library {
        data_dir: Some("missing-test-library".into()),
        lazer: None,
        ..Default::default()
    };
    library.catalog.ignore_config = true;
    library.settings.animations = animations;
    let mut studio = Studio::from_library(window, cx, Ok(library), false);
    studio.images.isolate_cover_cache();
    studio.library.settings.onboarded = true;
    studio.tab = tab;
    studio
}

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
fn best_scores_and_recent_history_are_independent(cx: &mut TestAppContext) {
    use crate::profile::{self, Play, Source};
    cx.update(gpui_kit::init);
    for (w, h) in [(930., 600.), (1440., 900.)] {
        let mut view = None;
        let handle = cx.open_window(size(px(w), px(h)), |window, cx| {
            let content = cx.new(|cx| {
                let mut lib = Library::default();
                lib.catalog.ignore_config = true;
                let mut s = Studio::from_library(window, cx, Ok(lib), false);
                s.library.settings.onboarded = true;
                s.tab = Tab::Profile;
                let d = &mut s.dashboard;
                d.overview = Some(profile::compose("player", Source::Combined, None, &[]));
                d.best = Some(vec![Play {
                    id: 17,
                    pp: Some(456.),
                    passed: true,
                    rank: "A".into(),
                    ..Default::default()
                }]);
                d.selected = Some(0);
                d.chart_error = Some("test unavailable".into());
                s
            });
            view = Some(content.clone());
            Root::new(content, window, cx)
        });
        let view = view.unwrap();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(view.read(cx).dashboard.current().unwrap().id, 17);
            let best = window.find("profile-best");
            assert!(best.visible() && best.bounds().bottom() < px(h));
            window.click("profile-best", cx);
            assert!(view.read(cx).dashboard.best.is_some());
            window.click("profile-recent", cx);
            let d = &view.read(cx).dashboard;
            assert!(d.best.is_none() && d.current().is_none() && d.plays().is_empty());
            window.remove_window();
        })
        .unwrap();
    }
}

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
            s.tab = Tab::Discover;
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

#[gpui_kit::test]
fn profile_fits_long_song_and_all_toolbar_actions(cx: &mut TestAppContext) {
    use crate::{
        performance::{Analysis, FailTimes},
        profile::{self, Play, Source},
    };
    cx.update(gpui_kit::init);
    // 侧栏在 1280 切换宽度，内容区在 1140 切换工具栏。覆盖两个断点的两侧。
    for width in [
        930., 1050., 1217., 1218., 1279., 1280., 1302., 1303., 1333., 1420., 1600.,
    ] {
        let mut view = None;
        let handle = cx.open_window(size(px(width), px(908.)), |window, cx| {
            let content = cx.new(|cx| {
                let mut lib = Library::default();
                lib.catalog.ignore_config = true;
                lib.settings.animations = width == 1333.;
                let mut s = Studio::from_library(window, cx, Ok(lib), false);
                s.library.settings.onboarded = true;
                s.tab = Tab::Profile;
                let mut overview = profile::compose("test", Source::Combined, None, &[]);
                overview.user.statistics = Some(profile::Stats::default());
                let mut p = Play {
                    id: 1,
                    mods: vec![serde_json::json!("HD")],
                    ended_at: "2026-01-10T12:00:00Z".into(),
                    ..Default::default()
                };
                p.beatmapset.title =
                    "A long song title with plenty of words to fill the score card".into();
                p.beatmapset.artist = "Artist".into();
                p.beatmapset.creator = "Mapper".into();
                p.beatmapset.favourite_count = 120;
                p.beatmapset.play_count = 100000;
                p.beatmap.id = 1234567;
                p.beatmap.version = "Extra Stage".into();
                p.beatmap.status = "loved".into();
                p.beatmap.playcount = 100000;
                p.beatmap.passcount = 5000;
                overview.plays.push(p);
                let d = &mut s.dashboard;
                d.overview = Some(overview);
                d.selected = Some(0);
                d.passed_only = false;
                d.analysis = Some(Analysis {
                    stars: 7.5,
                    density: vec![5; 100],
                    ..Default::default()
                });
                d.fail_times = Some(FailTimes {
                    fail: vec![1; 100],
                    exit: vec![3; 100],
                });
                s
            });
            view = Some(content.clone());
            Root::new(content, window, cx)
        });
        let view = view.unwrap();
        cx.update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            let profile = view.read(cx);
            assert_eq!(
                profile.search_field().entity_id(),
                profile.dashboard.input.entity_id()
            );
            let original_top = w.find("score-hero").bounds().top();
            for extra_long in [false, true] {
                if extra_long {
                    view.update(cx, |s, cx| {
                        s.dashboard.local_issue = Some("本机成绩读取失败".repeat(20));
                        let p = &mut s.dashboard.overview.as_mut().unwrap().plays[0];
                        p.beatmapset.title = "長い曲名".repeat(60);
                        p.beatmap.version = "Extra difficulty".repeat(14);
                        p.beatmapset.creator = "mapper".repeat(40);
                        p.pp = Some(1843.53);
                        let analysis = s.dashboard.analysis.as_mut().unwrap();
                        analysis.pp = 1842.12;
                        analysis.fc = 2517.3;
                        analysis.perfect = 2902.;
                        cx.notify();
                    });
                    w.render_frame(cx);
                    assert!(
                        w.find("profile-status").bounds().right()
                            <= w.find("refresh-profile").bounds().left()
                    );
                }
                assert_eq!(w.find("score-hero").bounds().top(), original_top);
                let detail = &view.read(cx).dashboard.detail;
                assert!(
                    detail.bounds().right() <= px(width) && detail.bounds().size.width > px(0.),
                    "{width} {:?}",
                    detail.bounds()
                );
                assert_eq!(
                    detail.max_offset().x,
                    px(0.),
                    "horizontal overflow at {width}"
                );
                for id in [
                    "load-profile",
                    "local-profile",
                    "refresh-profile",
                    "import-replay",
                    "open-card",
                    "grade-badge",
                    "score-title",
                    "go-score",
                    "judgment-total",
                    "plots-pass-rate",
                ] {
                    let el = w.find(id);
                    assert!(
                        el.visible()
                            && el.bounds().right() <= px(width)
                            && el.bounds().size.width > px(0.),
                        "{width} {id} {el:?}"
                    );
                }
                let title = w.find("score-title").bounds();
                let unit = w.find("pp-unit").bounds();
                let fc = w.find("fc-explain").bounds();
                let ss = w.find("ss-estimate").bounds();
                assert!(
                    unit.right() < fc.left() && fc.right() < ss.left(),
                    "PP / FC / SS at {width}"
                );
                assert!(ss.right() < w.find("judgment-total").bounds().left());
                assert!(title.right() < w.find("grade-badge").bounds().left());
                assert!(title.right() < w.find("go-score").bounds().left());
                assert!(title.size.height <= px(60.5));
                if extra_long {
                    assert!(
                        title.size.height >= px(47.),
                        "expected two lines at {width} {title:?}"
                    );
                }
            }
            w.remove_window();
        })
        .unwrap();
    }
}
