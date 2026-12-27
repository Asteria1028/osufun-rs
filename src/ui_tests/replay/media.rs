//! 故事板和皮肤重载，验证旧资源的释放和播放器状态的保留。
use super::*;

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
            let saved = (
                p.position(),
                track.data.clone(),
                track.video.clone().unwrap(),
            );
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
            assert!(!p.playing && p.position() == time);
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
    use crate::preview::recording::{aim::Filter, analysis::Metric};
    use std::{io::Write, sync::Arc};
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
            v.toggle_review(cx);
            v.choose_metric(Metric::Stability, cx);
            v.review.filter = Filter::Miss;
            v.review.zoom = 2;
            v.options_open = true;
            cx.notify()
        });
    });
    cx.run_until_parked();
    let (old_data, cache) = cx.update(|cx| {
        let v = view.read(cx).preview.playback().unwrap().read(cx);
        let t = v.player.replay.as_ref().unwrap();
        assert!(v.review.data.is_some());
        (Arc::downgrade(&t.data), Arc::downgrade(&t.pp_cache))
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
            (p.position(), p.loop_start, p.loop_end, p.watch_rate),
            (1900., Some(500.), Some(2500.), 0.5)
        );
        let track = p.replay.as_ref().unwrap();
        assert_eq!(track.skin.as_ref().unwrap().name, "Timing Test");
        let playback = s.preview.playback().unwrap().read(cx);
        assert!(playback.options_open && playback.review.open);
        assert_eq!(playback.review.metric, Metric::Stability);
        assert!(playback.review.filter == Filter::Miss);
        assert_eq!(playback.review.zoom, 2);
        assert!(Arc::ptr_eq(&cache.upgrade().unwrap(), &track.pp_cache));
        assert!(old_data.upgrade().is_none());
        w.click("replay-stats-back", cx);
        w.render_frame(cx);
        assert!(w.find("review-trends").visible());
        w.click("replay-back", cx);
        w.remove_window();
    })
    .unwrap();
    cx.run_until_parked();
    assert!(cache.upgrade().is_none());
}
