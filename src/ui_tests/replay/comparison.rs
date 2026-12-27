//! 从练习室、拖放和文件选择器打开对照局，验证切换、释放与淘汰回看。
use super::*;

#[gpui_kit::test]
fn practice_loads_selected_native_comparison_paused_and_releases_both(cx: &mut TestAppContext) {
    use crate::lazer::{
        file_id,
        practice::{Inventory, attempt_fixture},
    };
    use gpui_kit::WindowVisibility;
    use std::sync::{Arc, Mutex};
    cx.update(gpui_kit::init);
    cx.background_executor.allow_parking();
    let temp = tempfile::tempdir().unwrap();
    let (store, files) = attempt_fixture(temp.path()).unwrap();
    let (handle, view) = profile(cx, 930., 600.);
    cx.update(|cx| {
        view.update(cx, |s, cx| {
            s.tab = Tab::Practice;
            s.library.data_dir = Some(temp.path().to_owned());
            s.library.settings.live = false;
            s.practice.accounts = store.accounts().unwrap();
            s.practice.filter.actor = "id:42".into();
            s.practice.db = Some(Arc::new(Mutex::new(store)));
            s.practice.inventory = Some(Inventory {
                maps: 1,
                scores: 3,
                ..Default::default()
            });
            s.query_practice(false, cx);
        });
    });
    cx.run_until_parked();
    // PP 已经算好时，从同一首歌的分析页返回也要保留两项录像对照。
    let before = cx
        .update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            let p = &view.read(cx).practice;
            let row = p.selected.as_ref().unwrap();
            assert!(p.comparisons.previous.is_some() && p.comparisons.highest.is_some());
            let before = (row.score_key, row.fc.unwrap(), p.comparisons);
            w.click("practice-skills", cx);
            before
        })
        .unwrap();
    cx.run_until_parked();
    cx.update_window(handle.into(), |_, w, cx| {
        w.render_frame(cx);
        w.click("skills-back", cx);
        let p = &view.read(cx).practice;
        let row = p.selected.as_ref().unwrap();
        assert_eq!((row.score_key, row.fc.unwrap(), p.comparisons), before);
        assert!(!p.projecting);
    })
    .unwrap();
    for (id, index) in [("practice-previous", 1), ("practice-highest", 2)] {
        let requests = crate::test_audio::preview_requests();
        cx.update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            let last = w.find("practice-previous");
            let best = w.find("practice-highest");
            assert!(last.visible() && best.visible());
            assert!(
                last.bounds().right() < best.bounds().left() && best.bounds().right() <= px(930.)
            );
            w.click(id, cx);
        })
        .unwrap();
        if index == 1 {
            cx.simulate_window_visibility_change(handle.into(), WindowVisibility::Hidden);
        }
        let start = Instant::now();
        while !cx.update(|cx| view.read(cx).preview.is_open()) {
            cx.run_until_parked();
            assert!(start.elapsed() < Duration::from_secs(5), "未打开练习回放");
            std::thread::sleep(Duration::from_millis(5));
        }
        wait_for_load(cx, &view);
        cx.run_until_parked();
        if index == 1 {
            cx.simulate_window_visibility_change(handle.into(), WindowVisibility::Visible);
            cx.run_until_parked();
        }
        let weak = cx
            .update_window(handle.into(), |_, w, cx| {
                w.render_frame(cx);
                let state = &view.read(cx).preview;
                if let PreviewState::Failed(msg) = state.state() {
                    panic!("{msg}");
                }
                let v = state.playback().unwrap().read(cx);
                let first = &v.player.replay.as_ref().unwrap().data;
                let comparison = v.comparison.as_ref().unwrap();
                let second = &comparison
                    .companion()
                    .unwrap_or_else(|| panic!("{:?}", comparison.error))
                    .data;
                assert_eq!(file_id(&files[0]), Some(first.file_hash));
                assert_eq!(file_id(&files[index]), Some(second.file_hash));
                assert!(!v.player.playing);
                // 即使回放具备本机打击音素材，也不能在首次播放前请求输出设备。
                assert_eq!(crate::test_audio::preview_requests(), requests);
                let weak = [Arc::downgrade(first), Arc::downgrade(second)];
                if index == 2 {
                    w.click("compare-change", cx);
                    assert!(
                        view.read(cx)
                            .preview
                            .playback()
                            .unwrap()
                            .read(cx)
                            .comparison
                            .as_ref()
                            .unwrap()
                            .busy
                            .is_some()
                    );
                }
                w.click("replay-back", cx);
                w.render_frame(cx);
                weak
            })
            .unwrap();
        cx.run_until_parked();
        assert!(weak.iter().all(|w| w.upgrade().is_none()));
    }
    cx.update_window(handle.into(), |_, w, _| w.remove_window())
        .unwrap();
}

#[gpui_kit::test]
fn compare_replay_drag_seek_shortcuts_and_release(cx: &mut TestAppContext) {
    use md5::{Digest, Md5};
    use std::{io::Write, sync::Arc};
    cx.update(gpui_kit::init);
    cx.background_executor.allow_parking();
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("shared.osz");
    let raw=b"osu file format v14\n[Metadata]\nTitle:Two views\nArtist:Example\nVersion:Test\n[Difficulty]\nCircleSize:4\nOverallDifficulty:5\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n100,50,500,1,0\n180,120,820,1,0\n240,180,1230,1,0\n256,192,1530,1,0\n434,250,3900,1,0\n";
    let hash = format!("{:x}", Md5::digest(raw));
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
    zip.start_file("test.osu", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(raw).unwrap();
    zip.finish().unwrap();
    let a = temp.path().join("a.osr");
    let b = temp.path().join("b.osr");
    let wrong = temp.path().join("wrong.osr");
    std::fs::write(&a, crate::replay::test_osr(&hash)).unwrap();
    std::fs::write(
        &b,
        crate::replay::test_modded_osr(&hash, r#"{"mods":[{"acronym":"DT"},{"acronym":"HR"}]}"#),
    )
    .unwrap();
    std::fs::write(&wrong, crate::replay::test_osr(&"e".repeat(32))).unwrap();
    for (width, height) in [(930., 600.), (1420., 908.)] {
        let (handle, view) = profile(cx, width, height);
        drop_files(cx, handle, vec![a.clone(), path.clone()]);
        wait_for_load(cx, &view);
        let child = cx.update(|cx| view.read(cx).preview.playback().unwrap().clone());
        cx.update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            w.click("replay-compare", cx);
            w.render_frame(cx);
            assert!(w.find("compare-file").visible());
            w.click("compare-file", cx);
        })
        .unwrap();
        cx.simulate_path_prompt_response(|_| Some(vec![wrong.clone()]));
        cx.run_until_parked();
        cx.update(|cx| {
            let s = child.read(cx);
            assert!(s.comparison.as_ref().unwrap().error.is_some());
            assert!(s.player.replay.is_some());
            assert!(!s.player.playing);
        });
        drop_files(cx, handle, vec![b.clone()]);
        cx.run_until_parked();
        let previous = cx.update(|cx| {
            child.update(cx, |v, _| {
                let c = v.comparison.as_mut().unwrap();
                c.trail = false;
                v.options_open = true;
                Arc::downgrade(&c.companion().unwrap().data)
            })
        });
        drop(child);
        cx.update(|cx| {
            view.update(cx, |s, cx| {
                s.apply_skin(crate::preferences::ReplaySkin::Native, cx)
            })
        });
        wait_for_load(cx, &view);
        let child = cx.update(|cx| view.read(cx).preview.playback().unwrap().clone());
        cx.update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            assert!(child.read(cx).options_open);
            let session = child.read(cx).comparison.as_ref().unwrap();
            assert!(!session.trail);
            assert!(Arc::ptr_eq(
                &previous.upgrade().unwrap(),
                &session.companion().unwrap().data
            ));
            w.click("replay-stats-back", cx);
        })
        .unwrap();
        let (weak, primary_curve, when) = cx
            .update_window(handle.into(), |_, w, cx| {
                w.render_frame(cx);
                let c = child.read(cx).comparison.as_ref().unwrap();
                let other = c.companion().unwrap();
                assert_eq!(other.relative_flip, (false, true));
                assert!(other.differences.len() >= 2);
                let times = other.differences.iter().map(|d| d.ms).collect::<Vec<_>>();
                let weak = Arc::downgrade(&other.data);
                let curve = Arc::downgrade(&other.primary_pp);
                for id in [
                    "replay-compare",
                    "compare-loop",
                    "compare-next",
                    "compare-change",
                    "replay-timeline",
                ] {
                    let element = w.find(id);
                    assert!(
                        element.visible()
                            && element.bounds().right() <= px(width)
                            && element.bounds().bottom() <= px(height),
                        "{id}: {:?}",
                        element.bounds()
                    );
                }
                child.update(cx, |v, cx| {
                    v.player.seek(0.);
                    cx.notify()
                });
                w.render_frame(cx);
                w.click("compare-next", cx);
                assert_eq!(child.read(cx).player.position(), times[0]);
                (weak, curve, times)
            })
            .unwrap();
        cx.simulate_keystrokes(handle.into(), "k");
        cx.update(|cx| assert_eq!(child.read(cx).player.position(), when[1]));
        cx.simulate_keystrokes(handle.into(), "j");
        cx.update(|cx| assert_eq!(child.read(cx).player.position(), when[0]));
        cx.update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            w.click("compare-loop", cx);
            assert!(child.read(cx).player.loop_end.is_some());
            w.render_frame(cx);
            assert!(w.find("compare-scope").visible());
            assert!(w.find("compare-segment").visible());
            let stats = child
                .read(cx)
                .comparison
                .as_ref()
                .unwrap()
                .segment()
                .unwrap();
            assert!(stats.shared > 0);
            let range = stats.range;
            w.click("compare-scope", cx);
            w.render_frame(cx);
            assert!(w.try_find("compare-segment").is_none());
            assert!(child.read(cx).comparison.as_ref().unwrap().cumulative);
            w.click("compare-scope", cx);
            w.click("replay-clips", cx);
            w.click("clip-save", cx);
            w.click(("clip-play", 0usize), cx);
            w.render_frame(cx);
            let stats = child
                .read(cx)
                .comparison
                .as_ref()
                .unwrap()
                .segment()
                .unwrap();
            assert_eq!(stats.range, range);
            assert!(w.find("compare-segment").visible());
            if width > 1000. {
                w.click("compare-visible", cx);
                // 换肤后保留了关闭的拖尾。先打开验证响应，再关闭。
                w.click("compare-trail", cx);
                assert!(child.read(cx).comparison.as_ref().unwrap().trail);
                w.click("compare-trail", cx);
                w.click(("cursor-b", 2usize), cx);
                let s = child.read(cx).comparison.as_ref().unwrap();
                assert!(!s.visible && !s.trail);
                assert_eq!(s.color, 0x75e9b6);
            }
            w.click("compare-change", cx);
            w.render_frame(cx);
            w.render_frame(cx);
            assert!(
                child
                    .read(cx)
                    .comparison
                    .as_ref()
                    .unwrap()
                    .selected_range()
                    .is_none()
            );
            assert!(weak.upgrade().is_none());
            assert!(primary_curve.upgrade().is_some());
            w.click("compare-file", cx);
            w.click("replay-compare", cx);
        })
        .unwrap();
        cx.simulate_path_prompt_response(|_| Some(vec![b.clone()]));
        cx.run_until_parked();
        cx.update(|cx| assert!(child.read(cx).comparison.is_none()));
        child.update(cx, |v, cx| v.toggle_review(cx));
        cx.run_until_parked();
        cx.update(|cx| {
            let data = child.read(cx).review.data.as_ref().unwrap();
            assert!(Arc::ptr_eq(
                data.pp.as_ref().unwrap(),
                &primary_curve.upgrade().unwrap()
            ));
        });
        drop(child);
        drop_files(cx, handle, vec![a.clone(), b.clone(), path.clone()]);
        wait_for_load(cx, &view);
        cx.run_until_parked();
        assert!(primary_curve.upgrade().is_none());
        cx.update(|cx| {
            let pair = view.read(cx).preview.playback().unwrap().read(cx);
            assert!(pair.comparison.as_ref().unwrap().companion().is_some());
            assert!(!pair.player.playing);
        });
        drop_files(cx, handle, vec![b.clone(), b.clone(), wrong.clone()]);
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            let current = view.read(cx).preview.playback().unwrap().read(cx);
            let race = current.comparison.as_ref().unwrap().race().unwrap();
            assert_eq!(race.data.group.len(), 2);
            assert_eq!(race.rows.len(), 2);
            assert_ne!(race.rows[0].player, race.rows[1].player);
            assert!(race.rows[0].result.contains(" 分"));
            assert_eq!(race.data.skipped, 2);
            let weak = Arc::downgrade(&race.data);
            assert!(w.find(("race-runner", 1usize)).visible());
            w.click("race-back", cx);
            w.render_frame(cx);
            w.render_frame(cx);
            assert!(weak.upgrade().is_none());
        })
        .unwrap();
        cx.update_window(handle.into(), |_, w, _| w.remove_window())
            .unwrap();
    }
}
