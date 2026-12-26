//! 通过原生文件拖放、文件选择器与控件测试解析到画布的完整链路，使用无音频的临时谱面。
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
fn replay_drop_controls_and_layout(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let temp = tempfile::tempdir().unwrap();
    let osr = temp.path().join("test.osr");
    let osz = temp.path().join("map.osz");
    std::fs::write(&osr, fixture(&osz)).unwrap();
    for (width, height) in [(930., 600.), (1280., 720.), (1420., 908.)] {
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
            assert!((child.read(cx).player.position - 1500.).abs() < 20.);
            w.click("replay-timeline", cx);
            assert!(
                (child.read(cx).player.position - 2500.).abs() < 20.,
                "{}",
                child.read(cx).player.position
            );
            w.click("replay-prev", cx);
            assert_eq!(child.read(cx).player.position, 1700.);
            w.click("replay-loop-a", cx);
            w.click("replay-next", cx);
            w.click("replay-loop-b", cx);
            assert_eq!(child.read(cx).player.loop_end, Some(5000.));
            assert_eq!(child.read(cx).player.position, 1700.);
            w.click("replay-loop-clear", cx);
            assert_eq!(child.read(cx).player.loop_start, None);
            w.click("replay-mute", cx);
            assert!(child.read(cx).player.muted);
        })
        .unwrap();
        cx.simulate_keystrokes(handle.into(), ",");
        cx.update(|cx| assert_eq!(child.read(cx).player.position, 1500.));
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
            let saved = (p.position, track.data.clone(), track.video.clone().unwrap());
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
            assert!(!p.playing && p.position == time);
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
    use std::io::Write;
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
            cx.notify()
        });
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
            (p.position, p.loop_start, p.loop_end, p.watch_rate),
            (1900., Some(500.), Some(2500.), 0.5)
        );
        let track = p.replay.as_ref().unwrap();
        assert_eq!(track.skin.as_ref().unwrap().name, "Timing Test");
        w.click("replay-back", cx);
        w.remove_window();
    })
    .unwrap();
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
        assert!((p.position - p.media.chart.duration * markers[0]).abs() < 0.1);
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
