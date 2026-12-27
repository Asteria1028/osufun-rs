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
