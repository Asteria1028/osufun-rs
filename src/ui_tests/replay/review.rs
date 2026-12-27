//! 标准模式复盘，覆盖失分定位、皮肤变换、曲线和关闭时的任务取消。
use super::*;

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
fn selection_survives_coincident_judgements_and_review_filters(cx: &mut TestAppContext) {
    use md5::{Digest, Md5};
    cx.update(gpui_kit::init);
    let temp = tempfile::tempdir().unwrap();
    let map = temp.path().join("overlap.osu");
    let replay = temp.path().join("overlap.osr");
    // 1020 ms 点中第二个圆，第一拍同时判 Miss。后面两个圆又在同一时刻超时。
    let raw = b"osu file format v14\n[General]\nMode:0\n[Metadata]\nTitle:Overlap\nArtist:Example\nVersion:A\n[Difficulty]\nCircleSize:4\nOverallDifficulty:5\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n96,100,1000,1,0\n256,100,1100,1,0\n160,100,1500,1,0\n360,100,1500,1,0\n";
    std::fs::write(&map, raw).unwrap();
    std::fs::write(
        &replay,
        crate::replay::test_frames_osr(
            &format!("{:x}", Md5::digest(raw)),
            "0|0|0|0,1020|256|100|1,30|256|100|0,1200|100|100|0,",
        ),
    )
    .unwrap();
    let (handle, view) = profile(cx, 1180., 1000.);
    drop_files(cx, handle, vec![replay, map]);
    wait_for_load(cx, &view);
    let child = cx
        .update_window(handle.into(), |_, w, cx| {
            let child = view.read(cx).preview.playback().unwrap().clone();
            w.render_frame(cx);
            w.click(("mistake-jump", 0usize), cx);
            let p = &child.read(cx).player;
            assert!(!p.playing && p.position() == 1020.);
            let j = &p.replay.as_ref().unwrap().judgements;
            assert_eq!(j.events[0].ms, j.events[1].ms);
            assert_eq!(j.events[2].ms, j.events[3].ms);
            w.click("replay-analysis", cx);
            child
        })
        .unwrap();
    cx.run_until_parked();
    cx.update_window(handle.into(), |_, w, cx| {
        let check = |cx: &gpui_kit::App, object| {
            let s = child.read(cx);
            let track = s.player.replay.as_ref().unwrap();
            let ms = s.player.position();
            let id = s.review.selected_at(track, ms).unwrap();
            assert_eq!(track.judgements.events[id].object, object);
            if s.review.open {
                let index = s.review.ordinal(track, ms).unwrap();
                assert_eq!(s.review.indices()[index], id);
            }
        };
        w.render_frame(cx);
        check(cx, 0);
        // render_frame 会强制刷新整个窗口。这里必须检查普通绘制路径，以覆盖暂停时的子视图缓存。
        let row_background = |w: &gpui_kit::Window, i: usize| {
            let bounds = w.find(("review-jump", i)).bounds().scale(w.scale_factor());
            w.painted_quads()
                .into_iter()
                .find(|q| q.bounds == bounds)
                .expect("失分行背景")
                .background
        };
        let selected = row_background(w, 0);
        let idle = row_background(w, 1);
        assert_ne!(selected, idle);
        for i in [1, 0, 1, 0] {
            child.update(cx, |s, cx| {
                s.review.locate(&mut s.player, i);
                cx.notify();
            });
            // 新选择的第一帧和随后连续两帧的缓存命中都要保持相同结果。
            for _ in 0..3 {
                w.draw(cx).clear(cx);
                check(cx, i);
                assert_eq!(row_background(w, i), selected);
                assert_eq!(row_background(w, 1 - i), idle);
            }
        }
        w.click("review-next", cx);
        check(cx, 1);
        w.click(("review-filter", 1usize), cx);
        check(cx, 1);
        w.click(("review-filter", 0usize), cx);
        check(cx, 1);
        w.click(("review-filter", 1usize), cx);
        w.click("replay-analysis", cx);
        w.click("replay-mistake-next", cx);
        check(cx, 2);
        w.click("replay-mistake-next", cx);
        check(cx, 3);
        w.click("replay-mistake-prev", cx);
        check(cx, 2);
        w.click("replay-analysis", cx);
        check(cx, 2);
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
    for (width, height) in [
        (930., 600.),
        (1120., 725.),
        (930., 872.),
        (1420., 908.),
        (2560., 1392.),
    ] {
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
            assert!(w.try_find("review-nearby").is_none());
            w.click(("review-filter", 3usize), cx);
            let s = child.read(cx);
            assert_eq!(s.review.filter, Filter::Miss);
            assert!(s.review.indices().len() > 1);
            assert!(!s.player.playing && w.find("review-aim-overlay").visible());
            let first = s.player.position();
            if height >= 872. {
                let nearby = w.find("review-nearby").bounds();
                let timing = w.find("review-timing").bounds();
                assert!(nearby.top() >= w.find("review-detail").bounds().bottom());
                assert!(timing.top() >= nearby.bottom() && timing.bottom() <= controls.top());
                assert!((px(95.)..=px(360.)).contains(&timing.size.height));
                assert!(w.try_find(("review-jump", 12usize)).is_none());
                let first_index = s
                    .review
                    .ordinal(s.player.replay.as_ref().unwrap(), first)
                    .unwrap();
                let target = (0usize..12)
                    .rev()
                    .find(|&i| w.try_find(("review-jump", i)).is_some())
                    .unwrap();
                assert!(target > first_index);
                let event =
                    s.player.replay.as_ref().unwrap().judgements.events[s.review.indices()[target]];
                assert!(w.find(("review-jump", target)).visible());
                let row_before = w.find(("review-jump", target)).bounds();
                w.hover(("review-jump", target), cx);
                w.click(("review-jump", target), cx);
                assert_eq!(child.read(cx).player.position(), event.ms);
                assert!(!child.read(cx).player.playing);
                assert_eq!(w.find(("review-jump", target)).bounds(), row_before);
                w.click(("review-jump", first_index), cx);
                assert_eq!(child.read(cx).player.position(), first);
                w.click(("review-jump", target), cx);
                w.hover("review-timing", cx);
                w.render_frame(cx);
                assert!(w.find(("review-jump", target)).bounds().top() < row_before.top());
                for _ in first_index..target {
                    w.click("review-prev", cx);
                }
                assert_eq!(child.read(cx).player.position(), first);
            } else {
                assert!(w.try_find("review-nearby").is_none());
            }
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
            w.click("review-aim", cx);
            assert_eq!(w.try_find("review-nearby").is_some(), height >= 872.);
            w.click("replay-back", cx);
            w.remove_window();
        })
        .unwrap();
        let weak = child.downgrade();
        drop(child);
        cx.run_until_parked();
        assert!(weak.upgrade().is_none());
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
