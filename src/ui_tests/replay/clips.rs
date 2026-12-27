//! 跨录像定位收藏片段，同一难度版本才共用练习区间。
use super::*;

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
