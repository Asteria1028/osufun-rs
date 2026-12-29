//! 无音频双局操作图。通过拖放、候选切换和键盘跳转覆盖三种玩法。
use super::*;
use md5::{Digest, Md5};
use std::{io::Write, sync::Arc};

fn input_pair(root: &std::path::Path, mode: u8, columns: usize) -> [PathBuf; 3] {
    let (objects, first, second) = match mode {
        1 => (
            "64,192,500,1,0\n64,192,800,1,2\n64,192,1100,1,0",
            (
                "0|0|0|0,500|0|0|1,40|0|0|0,260|0|0|1,40|0|0|0,260|0|0|4,400|0|0|0,",
                r#"{"mods":[],"statistics":{"great":2,"miss":1}}"#,
            ),
            (
                "0|0|0|0,500|0|0|2,40|0|0|0,260|0|0|8,40|0|0|0,260|0|0|4,400|0|0|0,",
                r#"{"mods":[{"acronym":"DT"}],"statistics":{"great":2,"miss":1}}"#,
            ),
        ),
        2 => (
            "100,192,500,1,0\n250,192,1000,1,0\n100,192,1500,1,0\n250,192,1500,1,0",
            (
                "0|100|0|0,500|100|0|1,500|100|0|0,500|100|0|1,500|100|0|0,",
                r#"{"mods":[],"statistics":{"great":2,"miss":2}}"#,
            ),
            (
                "0|250|0|0,500|250|0|0,500|250|0|1,500|400|0|0,500|400|0|0,",
                r#"{"mods":[],"statistics":{"great":1,"miss":3}}"#,
            ),
        ),
        _ => (
            "64,192,500,1,0\n192,192,500,1,0\n320,192,1000,1,0\n448,192,1500,1,0",
            (
                "0|0|0|0,500|1|0|0,20|0|0|0,480|4|0|0,20|0|0|0,480|8|0|0,500|0|0|0,",
                r#"{"mods":[],"statistics":{"perfect":3,"miss":1}}"#,
            ),
            (
                "250|0|0|0,250|4|0|0,20|0|0|0,980|1|0|0,",
                r#"{"mods":[{"acronym":"WU"},{"acronym":"MR"}],"statistics":{"perfect":2,"miss":2}}"#,
            ),
        ),
    };
    let raw = format!(
        "osu file format v14\n[General]\nMode:{mode}\n[Metadata]\nTitle:Four views\nArtist:Example\nVersion:Test\n[Difficulty]\nCircleSize:4\nOverallDifficulty:5\nSliderMultiplier:1\nSliderTickRate:1\n[TimingPoints]\n0,200,4,1,0,100,1,0\n[HitObjects]\n{objects}\n"
    );
    let raw = raw.replace("CircleSize:4", &format!("CircleSize:{columns}"));
    let map = root.join(format!("{mode}.osz"));
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&map).unwrap());
    zip.start_file("notes.osu", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(raw.as_bytes()).unwrap();
    zip.finish().unwrap();
    let hash = format!("{:x}", Md5::digest(raw.as_bytes()));
    let save = |suffix: &str, (frames, extra): (&str, &str)| {
        let frames = if columns == 20 {
            frames.replace("|8|0|0,", "|524288|0|0,")
        } else {
            frames.to_owned()
        };
        let mut data = crate::replay::test_modded_frames(&hash, &frames, extra);
        data[0] = mode;
        let path = root.join(format!("{mode}-{suffix}.osr"));
        std::fs::write(&path, data).unwrap();
        path
    };
    [save("a", first), save("b", second), map]
}

#[gpui_kit::test]
fn input_misses_can_be_located_and_looped_without_shortcuts(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let temp = tempfile::tempdir().unwrap();
    for (width, height) in [(930., 600.), (1120., 725.), (930., 840.), (1420., 908.)] {
        let (handle, view) = profile(cx, width, height);
        for mode in [1, 2, 3] {
            let [a, _, map] = input_pair(temp.path(), mode, 4);
            drop_files(cx, handle, vec![a, map]);
            wait_for_load(cx, &view);
            cx.update_window(handle.into(), |_, w, cx| {
                let child = view.read(cx).preview.playback().unwrap().clone();
                let at = child.update(cx, |s, cx| {
                    s.player.seek(0.);
                    cx.notify();
                    s.player
                        .replay
                        .as_ref()
                        .unwrap()
                        .lanes
                        .as_ref()
                        .unwrap()
                        .missed[0]
                        .0
                });
                w.render_frame(cx);
                let bottom = w.find("replay-timeline").bounds().top();
                let chart = w.find("input-history").bounds();
                w.click("viewer-expand", cx);
                w.render_frame(cx);
                assert!(w.find("input-history").bounds().size.width > chart.size.width + px(250.));
                assert!(w.try_find("input-miss-next").is_none());
                w.click("replay-tools", cx);
                w.render_frame(cx);
                assert!(w.find("replay-loop-b").visible());
                assert!(w.find(("replay-speed", 5usize)).visible());
                w.click("viewer-expand", cx);
                w.render_frame(cx);
                assert!(!child.read(cx).tools_open() && w.try_find("replay-tools-panel").is_none());
                assert_eq!(w.find("input-history").bounds(), chart);
                let legend = w.find("input-legend").bounds();
                let focus = w.find("input-miss-locate").bounds();
                assert!(legend.bottom() <= focus.top() && focus.size.width >= px(115.));
                for id in [
                    "input-miss-prev",
                    "input-miss-locate",
                    "input-miss-next",
                    "input-miss-loop",
                    "replay-loop-a",
                    "replay-loop-b",
                ] {
                    let e = w.find(id);
                    let b = e.bounds();
                    assert!(
                        e.visible()
                            && b.right() <= px(width)
                            && b.bottom() <= bottom
                            && b.size.height >= px(28.),
                        "{mode} {width}x{height} {id}: {b:?}"
                    );
                }
                w.click("input-miss-next", cx);
                let p = &child.read(cx).player;
                assert!(!p.playing && p.position() == at);
                child.update(cx, |s, cx| {
                    s.player.seek(0.);
                    cx.notify();
                });
                w.render_frame(cx);
                w.click("input-miss-locate", cx);
                assert_eq!(child.read(cx).player.position(), at);
                w.click("input-miss-loop", cx);
                assert!(child.read(cx).player.playing && child.read(cx).loop_clip().is_some());
                w.click("replay-loop-clear", cx);
                if height >= 840. {
                    let graph = w.find("input-activity-plot").bounds();
                    assert!(
                        graph.size.height >= px(36.)
                            && graph.top() > focus.bottom()
                            && graph.bottom() < w.find("replay-loop-a").bounds().top(),
                        "{mode} {width}x{height} {graph:?}"
                    );
                    let p = &child.read(cx).player;
                    let input = p.replay.as_ref().unwrap().lanes.as_ref().unwrap();
                    let peak = input.activity.peak;
                    let target = input.activity.point_at(0.5).ms;
                    w.click("input-peak", cx);
                    let p = &child.read(cx).player;
                    assert!(!p.playing && p.position() == peak.ms);
                    w.click("input-activity-plot", cx);
                    assert!((child.read(cx).player.position() - target).abs() < 1.);
                } else {
                    assert!(w.try_find("input-activity-plot").is_none());
                }
                w.click("replay-back", cx);
            })
            .unwrap();
        }
        cx.update_window(handle.into(), |_, w, _| w.remove_window())
            .unwrap();
    }
}

#[gpui_kit::test]
fn paired_lazer_inputs_sync_jump_loop_and_release(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    cx.background_executor.allow_parking();
    let temp = tempfile::tempdir().unwrap();
    for (width, height) in [(930., 600.), (1420., 908.)] {
        let (handle, view) = profile(cx, width, height);
        for mode in [3, 1, 2] {
            let [a, b, map] = input_pair(temp.path(), mode, 4);
            drop_files(cx, handle, vec![a.clone(), b.clone(), map]);
            wait_for_load(cx, &view);
            cx.run_until_parked();
            let (child, weak_data, weak_inputs) = cx
                .update_window(handle.into(), |_, w, cx| {
                    w.render_frame(cx);
                    let child = view.read(cx).preview.playback().unwrap().clone();
                    let v = child.read(cx);
                    let c = v.comparison.as_ref().unwrap();
                    let pair = c
                        .lanes()
                        .unwrap_or_else(|| panic!("mode {mode} {:?}", c.error));
                    assert!(pair.comparable);
                    assert!(pair.differences.len() >= 2);
                    if mode == 3 {
                        assert_eq!(pair.differences[0].lane, 0);
                        assert_eq!(pair.differences[0].other_lane, 3);
                    }
                    let weak_data = Arc::downgrade(&pair.data);
                    let weak_inputs = Arc::downgrade(&pair.inputs);
                    let first = w.find("compare-input-a").bounds();
                    let second = w.find("compare-input-b").bounds();
                    assert_eq!(first.left(), second.left());
                    assert_eq!(first.right(), second.right());
                    assert!(second.top() > first.bottom() && first.size.height > px(95.));
                    let timeline=w.find("replay-timeline").bounds();
                    let side=w.find("compare-scroll").bounds();
                    let ab=w.find("replay-loop-b").bounds();
                    assert!(ab.top()>=side.bottom() && ab.bottom()<=timeline.top() && ab.size.height>=px(32.),
                        "{width} {mode} A/B should remain below the scroll area and above the timeline: {ab:?} {side:?}");
                    for id in [
                        "replay-compare",
                        "input-compare-stats",
                        "compare-change",
                        "compare-next",
                        "compare-loop",
                        "replay-clips",
                    ] {
                        let el = w.find(id);
                        assert!(
                            el.visible()
                                && el.bounds().right() <= px(width)
                                && el.bounds().bottom() <= px(height),
                            "{mode} {id} {el:?}"
                        );
                    }
                    assert!(!v.player.playing);
                    w.click("compare-next", cx);
                    assert_eq!(child.read(cx).player.position(), 500.);
                    (child, weak_data, weak_inputs)
                })
                .unwrap();
            cx.simulate_keystrokes(handle.into(), "k");
            cx.update_window(handle.into(), |_, w, cx| {
                w.render_frame(cx);
                let v = child.read(cx);
                let c = v.comparison.as_ref().unwrap();
                assert_eq!(c.selected_at(v.player.position()), Some(1));
                let acc = w.find("compare-accuracy");
                assert!(acc.visible() && acc.bounds().right() <= px(width));
                assert!(
                    w.find("compare-loop").bounds().top()
                        >= w.find("compare-scroll").bounds().bottom()
                );
                w.click("compare-loop", cx);
                w.render_frame(cx);
                assert!(child.read(cx).loop_clip().is_some());
                assert!(
                    w.find("replay-loop-a").bounds().bottom()
                        <= w.find("replay-timeline").bounds().top()
                );
                w.click("compare-scope", cx);
                assert!(child.read(cx).comparison.as_ref().unwrap().cumulative);
                // 新片段应当自动显示自己的数据，即使上一段手动切换过「看累计」。
                child.update(cx, |v, cx| {
                    v.player.loop_start = Some(480.);
                    v.player.loop_end = Some(720.);
                    cx.notify();
                });
                w.render_frame(cx);
                let c = child.read(cx).comparison.as_ref().unwrap();
                assert!(!c.cumulative);
                let segment = c.input_segment().unwrap();
                assert_eq!(segment.range, (480., 720.));
                assert!(segment.stats.is_some());
                w.click("compare-scope", cx);
                w.render_frame(cx);
                assert!(child.read(cx).comparison.as_ref().unwrap().cumulative);
                child.update(cx, |v, cx| {
                    v.player.clear_loop();
                    cx.notify();
                });
                w.render_frame(cx);
                assert!(
                    child
                        .read(cx)
                        .comparison
                        .as_ref()
                        .unwrap()
                        .input_segment()
                        .is_none()
                );
                assert!(w.try_find("compare-scope").is_none());
                w.click("replay-play", cx);
                w.click("compare-change", cx);
                w.render_frame(cx);
                w.render_frame(cx);
                assert!(weak_data.upgrade().is_none());
                assert!(weak_inputs.upgrade().is_none());
                assert!(w.find("compare-file").visible());
                assert!(w.try_find("race-files").is_none());
            })
            .unwrap();
            cx.run_until_parked();
            drop_files(cx, handle, vec![a]);
            cx.run_until_parked();
            cx.update(|cx| {
                let s = child.read(cx).comparison.as_ref().unwrap();
                assert!(s.lanes().is_none() && s.error.is_some());
            });
            drop_files(cx, handle, vec![b]);
            cx.run_until_parked();
            cx.update_window(handle.into(), |_, w, cx| {
                w.render_frame(cx);
                assert!(
                    child
                        .read(cx)
                        .comparison
                        .as_ref()
                        .unwrap()
                        .lanes()
                        .is_some()
                );
                w.click("replay-compare", cx);
                assert!(child.read(cx).comparison.is_none());
                w.click("replay-back", cx);
                w.render_frame(cx);
            })
            .unwrap();
            let weak = child.downgrade();
            drop(child);
            cx.run_until_parked();
            assert!(weak.upgrade().is_none());
        }
        cx.update_window(handle.into(), |_, w, _| w.remove_window())
            .unwrap();
    }
}

#[gpui_kit::test]
fn native_taiko_borderline_hits_keep_the_chart_and_hide_uncertain_scores(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let tmp = tempfile::tempdir().unwrap();
    let raw = b"osu file format v14\n[General]\nMode:1\n[Metadata]\nTitle:Drum edges\nArtist:Test\nVersion:4\n[Difficulty]\nOverallDifficulty:7\nSliderMultiplier:1\nSliderTickRate:1\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n256,192,500,1,0\n256,192,1000,1,8\n";
    let mut bytes = crate::replay::test_modded_frames(
        &format!("{:x}", Md5::digest(raw)),
        "0|0|0|0,471|0|0|1,20|0|0|0,538|0|0|8,20|0|0|0,500|0|0|0,",
        r#"{"client_version":"2025.424.0-lazer","mods":[{"acronym":"NF"}],"statistics":{"great":1,"ok":1}}"#,
    );
    bytes[0] = 1;
    bytes[1..5].copy_from_slice(&30_000_016_i32.to_le_bytes());
    let map = tmp.path().join("edge.osu");
    let play = tmp.path().join("edge.osr");
    std::fs::write(&map, raw).unwrap();
    std::fs::write(&play, bytes).unwrap();
    let (handle, view) = profile(cx, 930., 600.);
    drop_files(cx, handle, vec![play, map]);
    wait_for_load(cx, &view);
    cx.update_window(handle.into(), |_, w, cx| {
        let child = view.read(cx).preview.playback().unwrap().clone();
        let player = &child.read(cx).player;
        let input = player.replay.as_ref().unwrap().lanes.as_ref().unwrap();
        assert!(input.reference.is_some() && !input.checked);
        assert!(input.missed.is_empty() && input.score_at(1100.).is_none());
        assert_eq!(&*input.borders, &[(471., 1), (1029., 3)]);
        for ms in [471., 1029., 471.] {
            w.render_frame(cx);
            let button = w.find("input-border");
            assert!(button.visible() && button.bounds().right() <= px(930.));
            w.click("input-border", cx);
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
fn mania_rounded_releases_can_be_reviewed_without_claiming_exact_grades(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let tmp = tempfile::tempdir().unwrap();
    let raw = b"osu file format v14\n[General]\nMode:3\n[Metadata]\nTitle:Release\nArtist:Test\nVersion:4\n[Difficulty]\nCircleSize:4\nOverallDifficulty:8\n[HitObjects]\n192,192,500,128,0,1000:0:0:0:0:\n64,192,1200,128,0,1800:0:0:0:0:\n";
    let map = tmp.path().join("tail.osu");
    let play = tmp.path().join("tail.osr");
    std::fs::write(&map, raw).unwrap();
    std::fs::write(
        &play,
        crate::replay::test_mania_rounded_releases(&format!("{:x}", Md5::digest(raw))),
    )
    .unwrap();
    let (handle, view) = profile(cx, 930., 600.);
    drop_files(cx, handle, vec![play, map]);
    wait_for_load(cx, &view);
    cx.update_window(handle.into(), |_, w, cx| {
        let child = view.read(cx).preview.playback().unwrap().clone();
        for (at, combo) in [(975., 2), (1825., 4), (975., 2)] {
            w.render_frame(cx);
            let label = w.find("input-current-combo");
            assert!(label.visible() && label.bounds().right() <= px(930.));
            assert!(
                w.try_find("input-progress").is_none() && w.try_find("input-accuracy").is_none()
            );
            assert!(w.try_find("input-early-release").is_none());
            assert!(w.try_find("input-miss-locate").is_none());
            w.click("input-border", cx);
            let player = &child.read(cx).player;
            let input = player.replay.as_ref().unwrap().lanes.as_ref().unwrap();
            assert!(!player.playing && !input.checked && input.score_at(at).is_none());
            assert_eq!(player.position(), at);
            assert_eq!(input.verified_combo(at), Some(combo));
        }
        w.click("replay-back", cx);
        w.remove_window();
    })
    .unwrap();
}

#[gpui_kit::test]
fn native_catch_bananas_seek_loop_and_compare_without_changing_accuracy(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    cx.background_executor.allow_parking();
    let tmp = tempfile::tempdir().unwrap();
    let raw = b"osu file format v14\n[General]\nMode:2\n[Metadata]\nTitle:Shower\nArtist:Fixture\nVersion:Test\n[Difficulty]\nCircleSize:5\nOverallDifficulty:5\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n106,192,500,1,0\n256,192,1000,8,0,1300\n256,192,2400,1,0\n";
    let hash = format!("{:x}", Md5::digest(raw));
    let map = tmp.path().join("bonus.osu");
    std::fs::write(&map, raw).unwrap();
    let [a, b] = [(106, 2), (256, 0)].map(|(x, n)| {
        let frames = format!("0|{x}|0|0,3000|{x}|0|0,");
        let extra =
            format!(r#"{{"mods":[],"statistics":{{"great":1,"miss":1,"large_bonus":{n}}}}}"#);
        let mut bytes = crate::replay::test_modded_frames(&hash, &frames, &extra);
        bytes[0] = 2;
        let path = tmp.path().join(format!("catch-{n}.osr"));
        std::fs::write(&path, bytes).unwrap();
        path
    });
    for paired in [false, true] {
        let (handle, view) = profile(cx, 930., 600.);
        let files = if paired {
            vec![a.clone(), b.clone(), map.clone()]
        } else {
            vec![a.clone(), map.clone()]
        };
        drop_files(cx, handle, files);
        wait_for_load(cx, &view);
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            let child = view.read(cx).preview.playback().unwrap().clone();
            let v = child.read(cx);
            let input = v.player.replay.as_ref().unwrap().lanes.as_ref().unwrap();
            assert_eq!(input.bananas_between(0., 999.).unwrap().len(), 0);
            assert_eq!(input.bananas_between(0., 1000.).unwrap().len(), 1);
            assert_eq!(input.bananas_between(0., 1300.).unwrap().len(), 2);
            assert_eq!(input.progress(999.), input.progress(1300.));
            if paired {
                let pair = v.comparison.as_ref().unwrap().lanes().unwrap();
                assert_eq!(
                    pair.progress(input, 1300.).unwrap().map(|s| s.bananas),
                    [Some(2), Some(0)]
                );
                for (start, end) in [(900., 1300.), (1300., 2000.)] {
                    let section = pair.range(input, start, end).unwrap();
                    assert_eq!(section.map(|s| s.bananas), [Some(1), Some(0)]);
                    assert_eq!(pair.accuracies(input, section), [None, None]);
                }
                assert!(w.find("compare-bananas").visible());
                child.update(cx, |v, cx| {
                    v.player.loop_start = Some(900.);
                    v.player.loop_end = Some(1300.);
                    cx.notify();
                });
                w.render_frame(cx);
                assert!(w.find("compare-bananas").visible());
            } else {
                w.click("input-progress", cx);
                for at in [1000., 1300., 1000.] {
                    w.render_frame(cx);
                    let marker = w.find("input-banana");
                    assert!(marker.visible() && marker.bounds().right() <= px(930.));
                    w.click("input-banana", cx);
                    let player = &child.read(cx).player;
                    assert!(!player.playing);
                    assert_eq!(player.position(), at);
                }
            }
            w.click("replay-back", cx);
            w.remove_window();
        })
        .unwrap();
        cx.run_until_parked();
    }
}

#[gpui_kit::test]
fn paired_mania_verified_regrabs_distinguish_segment_and_current_scores(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    cx.background_executor.allow_parking();
    let tmp = tempfile::tempdir().unwrap();
    let raw = b"osu file format v14\n[General]\nMode:3\n[Metadata]\nArtist:Fixture\nTitle:Check\nVersion:Check\n[Difficulty]\nCircleSize:4\nOverallDifficulty:5\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n64,192,1000,128,0,2000:0:0:0:0:\n192,192,1300,1,0\n192,192,1700,1,0\n64,192,2500,128,0,2500:0:0:0:0:\n";
    let hash = format!("{:x}", Md5::digest(raw));
    let map = tmp.path().join("holds.osu");
    std::fs::write(&map, raw).unwrap();
    let [a, b] = [100, 120].map(|delay| {
        let path = tmp.path().join(format!("regrab-{delay}.osr"));
        std::fs::write(&path, crate::replay::test_mania_regrab(&hash, delay)).unwrap();
        path
    });
    let (handle, view) = profile(cx, 930., 600.);
    drop_files(cx, handle, vec![a, b, map]);
    wait_for_load(cx, &view);
    cx.run_until_parked();
    cx.update_window(handle.into(), |_, w, cx| {
        w.render_frame(cx);
        let child = view.read(cx).preview.playback().unwrap().clone();
        let metrics = child.read(cx).comparison.as_ref().unwrap();
        let pair = metrics
            .lanes()
            .unwrap_or_else(|| panic!("{:?}", metrics.error));
        let v = &child.read(cx).player;
        let input = v.replay.as_ref().unwrap().lanes.as_ref().unwrap();
        assert_eq!(input.score_at(1100.), Some((0, 155963)));
        assert_eq!(pair.inputs.score_at(1100.), Some((1, 155963)));
        assert_eq!(
            pair.range(input, 1100., 1120.).unwrap().map(|s| s.releases),
            [Some(1), Some(0)]
        );
        assert_eq!(
            pair.range(input, 1120., 1500.).unwrap().map(|s| s.releases),
            [Some(0), Some(1)]
        );
        assert!(w.find("compare-live-score").visible());
        assert!(w.find("compare-live-combo").visible());
        assert!(w.find("compare-releases").visible());
        child.update(cx, |v, cx| {
            v.player.loop_start = Some(1000.);
            v.player.loop_end = Some(1110.);
            cx.notify();
        });
        w.render_frame(cx);
        assert!(w.try_find("compare-live-score").is_none());
        assert!(w.try_find("compare-live-combo").is_none());
        assert!(w.find("compare-releases").visible());
        assert!(w.find("compare-accuracy").visible());
        w.click("compare-scope", cx);
        w.render_frame(cx);
        assert!(w.find("compare-live-score").visible());
        w.click("replay-back", cx);
        w.remove_window();
    })
    .unwrap();
}

#[gpui_kit::test]
fn paired_lazer_twenty_keys_keep_all_numbers_legible(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    cx.background_executor.allow_parking();
    let temp = tempfile::tempdir().unwrap();
    let files = input_pair(temp.path(), 3, 20);
    // 覆盖最小窗和切到常规布局的临界高度。
    for height in [600., 725., 908.] {
        let (handle, view) = profile(cx, 930., height);
        drop_files(cx, handle, files.to_vec());
        wait_for_load(cx, &view);
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            for (id, chart) in [
                ("lane-num-a", "compare-input-a"),
                ("lane-num-b", "compare-input-b"),
            ] {
                let area = w.find(chart).bounds();
                let mut prior = Vec::new();
                for i in 0..20usize {
                    let number = w.find((id, i));
                    let b = number.bounds();
                    assert!(number.visible() && b.left() >= px(0.) && b.right() < area.left());
                    for prev in &prior {
                        assert!(
                            !b.intersects(prev),
                            "{id} key {i} at {height}: {prev:?} {b:?}"
                        );
                    }
                    prior.push(b);
                }
            }
            w.click("replay-back", cx);
            w.remove_window();
        })
        .unwrap();
        cx.run_until_parked();
    }
}

#[gpui_kit::test]
fn other_ruleset_inputs_seek_and_do_not_open_unverified_judgements(cx: &mut TestAppContext) {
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
