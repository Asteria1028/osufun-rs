//! 回放加载、换肤、播放时钟和变速的跨模块测试。涉及音频设备或本机录像的用例需显式运行。
use super::*;
use serde_json::json;

#[test]
fn export_loads_only_requested_media_and_keeps_skin_dependencies() -> Result<()> {
    use crate::preview::{
        export::{Settings, Style},
        sounds::Mix,
    };
    use std::{fs, io::Write};
    let dir = tempfile::tempdir()?;
    let cancel = AtomicBool::new(false);
    let folder = dir.path().join("skin");
    fs::create_dir(&folder)?;
    fs::write(folder.join("skin.ini"), "[General]\nLayeredHitSounds: 0\n")?;
    let circle = folder.join("hitcircle.png");
    image::RgbaImage::from_pixel(8, 8, image::Rgba([5, 20, 80, 255])).save(&circle)?;
    // 64 个单声道静音采样。若错误使用默认打击音，下方会读到非零值。
    let mut wav = b"RIFF\xa4\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0".to_vec();
    wav.extend(44100u32.to_le_bytes());
    wav.extend(88200u32.to_le_bytes());
    wav.extend(b"\x02\0\x10\0data\x80\0\0\0");
    wav.resize(44 + 128, 0);
    fs::write(folder.join("normal-hitnormal.wav"), &wav)?;
    let sounds = Skin::load_parts(
        &folder,
        Parts {
            images: false,
            samples: true,
            mod_icons: [None; 6],
        },
        &cancel,
    )?;
    assert!(sounds.frame("hitcircle", 0.).is_none());
    assert!(!sounds.layered_hitsounds());
    assert_eq!(sounds.sample("normal-hitnormal").as_deref(), Some(&wav));
    let images = Skin::load_parts(
        &folder,
        Parts {
            images: true,
            samples: false,
            mod_icons: [None; 6],
        },
        &cancel,
    )?;
    assert!(images.frame("hitcircle", 0.).is_some());
    assert!(images.sample("normal-hitnormal").is_none());

    let raw = br#"osu file format v14
[General]
AudioFilename: song.wav
UseSkinSprites:1
[Events]
0,0,"back.png",0,0
Video,800,"clip.mp4"
Sprite,Overlay,Centre,"hitcircle.png",320,240
 F,0,0,2000,1
[TimingPoints]
0,500,4,1,0,100,1,0
[HitObjects]
100,50,500,1,0,1:1:0:100:
"#;
    let path = dir.path().join("map.osz");
    let mut zip = zip::ZipWriter::new(fs::File::create(&path)?);
    let png = fs::read(&circle)?;
    for (name, bytes) in [
        ("map.osu", raw.as_slice()),
        ("back.png", png.as_slice()),
        ("song.wav", wav.as_slice()),
        ("clip.mp4", b"placeholder".as_slice()),
    ] {
        zip.start_file(name, zip::write::SimpleFileOptions::default())?;
        zip.write_all(bytes)?;
    }
    zip.finish()?;
    let bytes = crate::replay::test_osr(&crate::beatmap::md5_hex(raw));
    let options = ReplayOptions {
        skin: ReplaySkin::File(folder),
        storyboard: false,
        video: false,
        hits: false,
        dim: Some(100),
        ..Default::default()
    };
    let read = |settings: Option<&Settings>| {
        Recording::read(
            &bytes,
            Location::default(),
            Some(&path),
            options.clone(),
            settings,
            &cancel,
        )
    };
    let live = read(None)?;
    assert!(live.media.audio.is_some() && live.media.background.is_some());
    assert!(live.track.skin.is_some() && live.track.video.is_some());
    assert!(live.track.sound_count() > 0);
    assert!(
        live.track
            .storyboard
            .as_ref()
            .is_some_and(|s| s.has_sprites() && !s.has_visuals())
    );

    let mut job = Settings {
        music: false,
        hits: false,
        style: Style {
            skin: false,
            story: false,
            video: false,
            dim: 100,
            ..Default::default()
        },
        ..Default::default()
    };
    let bare = read(Some(&job))?;
    assert!(bare.media.audio.is_none() && bare.media.background.is_none());
    assert!(bare.track.storyboard.is_none() && bare.track.video.is_none());
    assert!(bare.track.skin.is_none() && bare.track.sound_count() == 0);
    assert_eq!(bare.track.options.skin, ReplaySkin::Native);
    assert_eq!(live.track.judgements.events, bare.track.judgements.events);

    job.style.video = true;
    job.style.dim = 50;
    let clip = read(Some(&job))?;
    assert!(clip.track.video.is_some() && clip.track.storyboard.is_none());
    assert!(clip.media.background.is_some() && clip.media.audio.is_none());
    job.style.dim = 100;
    job.style.story = true;
    job.music = true;
    let overlay = read(Some(&job))?;
    assert!(overlay.media.audio.is_some() && overlay.media.background.is_none());
    assert!(overlay.track.skin.is_none() && overlay.track.video.is_none());
    assert!(
        overlay
            .track
            .storyboard
            .as_ref()
            .is_some_and(|s| s.has_visuals())
    );
    job.style.story = false;
    job.hits = true;
    job.music = false;
    let hits = read(Some(&job))?;
    assert!(hits.media.audio.is_none() && hits.track.skin.is_none());
    assert!(hits.track.sound_count() > 0);
    assert!(Mix::new(hits.track.sounds.clone(), 500., 510., None).all(|v| v == 0.));
    job.style.skin = true;
    job.hits = false;
    let visuals = read(Some(&job))?;
    assert!(visuals.track.skin.is_some() && visuals.track.sound_count() == 0);
    Ok(())
}

#[test]
fn version_check_precedes_playback_and_end_follows_last_input() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("original.osz");
    let bytes = fixture(&path);
    let load = |bytes: &[u8], cancel| {
        Recording::load(
            bytes,
            Location::default(),
            Some(&path),
            &AtomicBool::new(cancel),
        )
    };
    assert!(load(&bytes, true).is_err());
    assert!(load(&crate::replay::test_osr(&"a".repeat(32)), false).is_err());
    let mut p = load(&bytes, false).unwrap().into_player(true, false);
    assert!(!p.has_audio());
    assert_eq!(p.media.chart.duration, 5000.);
    assert_eq!(p.replay.as_ref().unwrap().title, "Test");
    p.advance_to(5001.);
    assert!(!p.playing);
    assert_eq!(p.position(), 5000.);
    p.toggle_play();
    assert_eq!(p.position(), 0.);
}

#[test]
fn playback_rate_is_separate_from_recorded_mods_and_loop_uses_map_time() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("original.osz");
    let bytes = fixture(&path);
    let mut rec = Recording::load(
        &bytes,
        Location::default(),
        Some(&path),
        &AtomicBool::new(false),
    )
    .unwrap();
    Arc::get_mut(&mut rec.track.data).unwrap().clock_rate = 1.25;
    let mut p = rec.into_player(true, false);
    p.toggle_play();
    p.set_watch_rate(0.5);
    assert_eq!(p.playback_rate(), 0.625);
    p.set_watch_rate(f32::NAN);
    p.set_mods(Mods {
        hard: true,
        ..Default::default()
    });
    assert_eq!(p.playback_rate(), 0.625);
    assert!(!p.mods.hard);
    p.seek(500.);
    p.mark_a();
    p.seek(510.);
    p.mark_b();
    assert!(p.loop_end.is_none());
    p.seek(1200.);
    p.mark_b();
    assert_eq!(p.position(), 500.);
    assert!(!p.playing);
    p.toggle_play();
    p.advance_to(1199.);
    assert_eq!(p.position(), 1199.);
    p.advance_to(1201.);
    assert_eq!(p.position(), 500.);
    assert!(p.playing);
    p.step_frame(true);
    assert_eq!(p.position(), 700.);
    assert!(!p.playing);
    p.step_frame(false);
    assert_eq!(p.position(), 500.);
    p.seek(2000.);
    assert!(p.loop_end.is_none() && p.loop_start.is_none());
    p.mark_b();
    assert_eq!(p.loop_start, Some(0.));
    p.clear_loop();
    assert!(p.loop_end.is_none());
}

// 人工谱面包含三次偏早点击和一次 Miss，刻意不带音乐，以便隔离混音时钟。
fn dynamic_recording(acronym: &str) -> Result<Recording> {
    use std::io::Write;
    let root = tempfile::tempdir()?;
    let path = root.path().join("speed.osz");
    let map=b"osu file format v14\n[Difficulty]\nCircleSize:4\nOverallDifficulty:5\n[TimingPoints]\n0,500,4,2,1,75,1,0\n[HitObjects]\n100,50,500,1,0\n180,120,820,1,0\n240,180,1230,1,0\n256,192,1530,1,0\n434,250,3900,1,0\n";
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&path)?);
    zip.start_file("speed.osu", zip::write::SimpleFileOptions::default())?;
    zip.write_all(map)?;
    zip.finish()?;
    let extra = json!({"mods":[{"acronym":acronym}]}).to_string();
    let osr = crate::replay::test_modded_osr(&crate::beatmap::md5_hex(map), &extra);
    Recording::load(
        &osr,
        Location::default(),
        Some(&path),
        &AtomicBool::new(false),
    )
}

#[test]
fn overlapping_last_note_keeps_the_longer_object_in_the_ramp() -> Result<()> {
    use std::io::Write;
    let root = tempfile::tempdir()?;
    let cancel = AtomicBool::new(false);
    for mode in [0, 3] {
        let path = root.path().join(format!("ramp-{mode}.osz"));
        let long = if mode == 0 {
            "256,192,500,8,0,4500"
        } else {
            "64,192,500,128,0,4500:0:0:0:0:"
        };
        let map = format!(
            "osu file format v14\n[General]\nMode:{mode}\n[Difficulty]\nCircleSize:4\n[HitObjects]\n{long}\n300,192,2300,1,0\n"
        );
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&path)?);
        zip.start_file("original.osu", zip::write::SimpleFileOptions::default())?;
        zip.write_all(map.as_bytes())?;
        zip.finish()?;
        let mut data = crate::replay::test_modded_osr(
            &crate::beatmap::md5_hex(map.as_bytes()),
            r#"{"mods":[{"acronym":"WU"}]}"#,
        );
        data[0] = mode;
        let rec = Recording::load(&data, Location::default(), Some(&path), &cancel)?;
        assert_eq!(rec.track.data.rate_at(2000.), 1.25);
        assert_eq!(rec.track.data.rate_at(3500.), 1.5);
        if mode == 0 {
            let mut partner = Replay::parse(&data)?;
            rec.restore_guest_clock(&mut partner, &cancel)?;
            assert_eq!(partner.rate_at(2000.), 1.25);
        }
    }
    Ok(())
}

#[test]
fn replay_mod_rates_feed_timing_and_samples() -> Result<()> {
    for id in ["WU", "WD", "AS"] {
        let recording = dynamic_recording(id)?;
        let t = &recording.track;
        ensure!(t.sound_count() == 4);
        ensure!(t.judgements.at(4999.).miss == 1);
        ensure!(t.judgements.ur(1530.).is_some());
        let rate = t.data.rate_at(3000.);
        ensure!(if id == "WD" { rate < 0.8 } else { rate > 1. });
        ensure!(t.warning.is_some() == (id == "AS"));
        let at = t.data.advance(1500., 300.);
        ensure!((t.data.advance(at, -300.) - 1500.).abs() < 0.01);
    }
    Ok(())
}

#[test]
fn paused_open_keeps_tracks_idle_until_actual_playback() -> Result<()> {
    let requests = crate::test_audio::preview_requests();
    let recording = dynamic_recording("WU")?;
    let sounds = Arc::downgrade(&recording.track.sounds);
    let mut p = recording.into_player(false, true);
    p.pause_replay();
    p.replay_visibility(true);
    assert!(!p.playing && p.has_audio());
    for ms in 1..=1000 {
        p.seek(ms as f32);
    }
    p.set_watch_rate(0.75);
    p.toggle_mute();
    assert!(p.audio_pending && p.audio.is_none());
    assert_eq!(crate::test_audio::preview_requests(), requests);
    assert_eq!(sounds.strong_count(), 1);
    p.toggle_play();
    // 普通单元测试在申请设备前返回失败，只尝试一次，媒体仍可静音播放。
    assert!(!p.audio_pending && p.audio.is_none());
    assert!(p.playing && p.muted);
    assert_eq!((p.position(), p.watch_rate), (1000., 0.75));
    p.toggle_play();
    p.seek(2000.);
    p.toggle_play();
    assert!(p.audio.is_none() && !p.has_audio());
    assert_eq!(crate::test_audio::preview_requests(), requests + 1);
    drop(p);
    assert!(sounds.upgrade().is_none());
    Ok(())
}

#[test]
fn ordinary_replay_tests_keep_hit_samples_off_the_output_device() -> Result<()> {
    let recording = dynamic_recording("WU")?;
    assert!(recording.track.sound_count() > 0);
    let mut player = recording.into_player(false, false);
    assert!(player.audio.is_none());
    player.toggle_mute();
    player.toggle_mute();
    assert!(!player.has_audio());
    Ok(())
}

#[test]
fn cursor_and_notes_share_the_same_map_clock_at_high_refresh_rates() -> Result<()> {
    // 人工录像在 500 ms 时第一次按下，在 700 ms 时松开。600 ms 应在两点正中间。
    for (id, rate) in [("NM", 1.), ("HD", 1.), ("DT", 1.5), ("HT", 0.75)] {
        let mut recording = dynamic_recording(id)?;
        recording.track.sounds = Arc::default();
        let mut p = recording.into_player(true, false);
        assert_eq!(p.media.chart.notes[0].start, 500.);
        for fps in [60, 160, 320] {
            p.seek(0.);
            for _ in 0..fps {
                p.advance_to(p.predict(600. / rate / f64::from(fps)));
            }
            let input = p.replay.as_ref().unwrap().data.sample(p.position());
            assert_eq!(
                (input.ms, input.x, input.y),
                (600., 140., 85.),
                "{id} at {fps} FPS"
            );
            assert!(input.left && !input.right);
            assert_eq!(p.media.chart.notes[1].start - input.ms, 220.);
        }
    }
    Ok(())
}

#[test]
fn silent_dynamic_rates_advance_identically_across_frame_rates() -> Result<()> {
    for id in ["WU", "WD", "AS"] {
        let mut recording = dynamic_recording(id)?;
        recording.track.sounds = Arc::default();
        let track = recording.track.data.clone();
        let mut p = recording.into_player(true, false);
        assert!(!p.has_audio());
        p.set_watch_rate(0.75);
        for fps in [30, 60, 144, 160, 240, 320] {
            p.seek(800.);
            for _ in 0..fps * 2 {
                p.advance_to(p.predict(1000. / f64::from(fps)));
            }
            let expected = track.map_time(track.real_time(800.) + 1500.);
            assert!((p.time_ms - expected).abs() < 0.001, "{id} at {fps} FPS");
        }
    }
    Ok(())
}

#[test]
#[ignore = "Uses the local output device muted, with only synthetic hit samples"]
fn muted_dynamic_replay_clock() -> Result<()> {
    let _device = crate::test_audio::muted_device();
    use std::time::{Duration, Instant};
    for id in ["WU", "WD", "AS"] {
        let mut p = dynamic_recording(id)?.into_player(true, false);
        p.seek(600.);
        let deadline = Instant::now() + Duration::from_secs(4);
        let mut checks = 0;
        while Instant::now() < deadline && p.has_audio() {
            p.tick();
            if let Some(super::super::Position::Playing(ms)) =
                p.audio.as_ref().map(super::super::Audio::position)
            {
                ensure!((p.position() - ms).abs() < 80.);
                checks += 1;
            }
            if p.position() > 1600. {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        ensure!(checks >= 8 && p.position() > 1600., "{id} 音效时钟未推进");
        p.toggle_play();
        p.seek(0.);
        p.jump_mistake(true, None);
        ensure!(p.position() > 3900. && !p.playing);
    }
    Ok(())
}

#[test]
fn review_keeps_three_real_seconds_before_a_mistake() -> Result<()> {
    for name in ["DT", "HT", "AS", "WD", "WU"] {
        let mut p = dynamic_recording(name)?.into_player(true, true);
        p.set_watch_rate(0.5);
        p.jump_mistake(true, None);
        let at = p.position();
        assert_eq!(p.nearest_mistake(at - 5., 4.), None);
        assert_eq!(p.nearest_mistake(at + 2., 4.), Some(0));
        p.review_mistake(0);
        let r = &p.replay.as_ref().unwrap().data;
        assert!((p.position() - r.advance(at, -3000.).max(0.)).abs() < 0.01);
        assert!(p.playing && p.loop_end.is_some_and(|end| end > at));
        assert_eq!(p.watch_rate, 0.5);
        p.clear_loop();
        p.review_mistake(usize::MAX);
        assert!(p.loop_start.is_none());
    }
    Ok(())
}

#[test]
fn recorded_layout_controls_objects_only() {
    let mut map = Beatmap::default();
    let layout = layout(
        &[
            json!({"acronym":"HD"}),
            json!({"acronym":"MR","settings":{"reflection":"both"}}),
            json!({"acronym":"DA","settings":{"approach_rate":8.4,"circle_size":3.8}}),
            json!({"acronym":"NC"}),
            json!({"acronym":"FL"}),
        ],
        &mut map,
    );
    assert!(
        layout.mods.hidden
            && layout.vertical
            && layout.mods.mirror
            && layout.mods.dt
            && !layout.mods.hard
    );
    assert_eq!((map.approach_rate, map.circle_size), (8.4, 3.8));
    assert_eq!(layout.label, "HD MR DA NC FL");
    assert!(layout.warning.unwrap().contains("FL"));
}

#[test]
fn repeated_adjustments_replace_only_explicit_fields() {
    let mut map = Beatmap::default();
    let settings = [
        json!({"acronym":"DA","settings":{"approach_rate":4.0,"circle_size":4.6,"overall_difficulty":7.0}}),
        json!({"acronym":"DA","settings":{"approach_rate":9.6,"overall_difficulty":8.1}}),
    ];
    let config = layout(&settings, &mut map);
    let mut r = Replay::parse(&crate::replay::test_osr(&"a".repeat(32))).unwrap();
    r.mods = settings.to_vec();
    assert_eq!(replay_od(&r), Some(8.1));
    assert_eq!(
        (map.approach_rate, map.circle_size, map.overall_difficulty),
        (9.6, 4.6, 8.1)
    );
    let mut other = Beatmap::default();
    config.mods.da.apply(&mut other);
    assert_eq!((other.approach_rate, other.circle_size), (9.6, 4.6));
}

#[test]
#[ignore = "Read one local standard replay and exercise its real audio at zero volume"]
fn local_replay_clock() -> Result<()> {
    let _device = crate::test_audio::muted_device();
    use crate::lazer::scores;
    use std::time::{Duration, Instant};
    let location = Location::default();
    let (_, plays) =
        scores::recent(&location.resolve()?, "", 0, None)?.context("没有可测试的本机成绩")?;
    let local = plays
        .iter()
        .filter_map(|p| p.local.as_ref())
        .find(|s| s.has_replay())
        .context("无可用回放")?;
    let rec = Recording::load(
        &local.replay_bytes(&AtomicBool::new(false))?,
        location,
        None,
        &AtomicBool::new(false),
    )?;
    ensure!(rec.media.audio.is_some() && rec.media.chart.duration > 5000.);
    let mut p = rec.into_player(true, false);
    p.seek(1000.);
    let advance = |p: &mut Player, start: f32| -> Result<()> {
        let deadline = Instant::now() + Duration::from_secs(4);
        while p.has_audio() && Instant::now() < deadline {
            p.tick();
            if p.position() > start + 100. {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        bail!("回放音轨没有推进")
    };
    advance(&mut p, 1000.)?;
    // 用音轨预热后的连续区间验证原速。动态变速先还原为实际游玩时间，再对照墙钟。
    let data = p.replay.as_ref().unwrap().data.clone();
    let start_ms = p.time_ms;
    let remaining = data.real_time(f64::from(p.media.chart.duration)) - data.real_time(start_ms);
    let sample = Duration::from_secs_f64((remaining / 1000. - 0.25).clamp(1., 6.));
    let start = Instant::now();
    while start.elapsed() < sample {
        std::thread::sleep(Duration::from_millis(5));
        p.tick();
    }
    let real = start.elapsed().as_secs_f64() * 1000.;
    let played = data.real_time(p.time_ms) - data.real_time(start_ms);
    println!(
        "原速静音实测，经过 {real:.1} ms，谱面推进 {:.1} ms，原局时间推进 {played:.1} ms，实测 {:.4}×",
        p.time_ms - start_ms,
        played / real
    );
    ensure!(
        p.has_audio() && (real - played).abs() < 100.,
        "原局时钟与实测时间不符"
    );
    p.toggle_play();
    p.set_watch_rate(0.5);
    p.seek(3000.);
    p.mark_a();
    p.seek(3450.);
    p.mark_b();
    p.toggle_play();
    advance(&mut p, 3000.)?;
    let deadline = Instant::now() + Duration::from_secs(4);
    while Instant::now() < deadline {
        let previous = p.position();
        std::thread::sleep(Duration::from_millis(5));
        p.tick();
        if p.position() < previous && p.position() == 3000. {
            p.step_frame(true);
            ensure!(p.muted && !p.playing && p.has_audio());
            println!("Muted local replay: original clock, slow motion, seek, loop, step passed");
            return Ok(());
        }
    }
    bail!("未观测到回放循环")
}
