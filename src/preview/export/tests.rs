use super::*;
use crate::{lazer::Location, preview::recording::fixture, replay::test_modded_osr};
mod acceleration;
mod thumbnail;

#[test]
fn movie_clock_matches_the_original_rate_at_every_frame() -> Result<()> {
    for rate in ["WU", "WD", "HT", "DT", "HD"] {
        let bytes = test_modded_osr(
            &"a".repeat(32),
            &format!(r#"{{"mods":[{{"acronym":"{rate}"}}]}}"#),
        );
        let mut data = Replay::parse(&bytes)?;
        data.configure_ramp(150., 120000.);
        for fps in FPS {
            let span = Clip {
                start: 1625.67,
                end: 68400.75,
            };
            let clock = span.clock(&data, 120000., fps)?;
            assert!((clock.frames as f64 - span.seconds(&data) * f64::from(fps)).abs() < 1.);
            for i in (0..clock.frames).step_by(31) {
                let frame = clock.at(&data, i);
                let elapsed = data.real_time(frame.into()) - data.real_time(span.start.into());
                assert!((elapsed - 1000. * i as f64 / f64::from(fps)).abs() < 0.03);
            }
            assert!(clock.at(&data, clock.frames - 1) <= span.end);
        }
        assert!(Clip::full(f32::NAN).clock(&data, 10000., 60).is_err());
        assert!(Clip::full(120000.).clock(&data, 10000., 60).is_err());
    }
    Ok(())
}

fn silent(path: &Path) -> Result<Recording> {
    let sample = fixture(path);
    let hash = Replay::parse(&sample)?.beatmap_md5;
    let data = test_modded_osr(&hash, r#"{"mods":[{"acronym":"WU"}]}"#);
    let mut rec = Recording::load(
        &data,
        Location::default(),
        Some(path),
        &AtomicBool::new(false),
    )?;
    rec.track.title = "Horizon & Lights · 光轨".into();
    rec.track.artist = "Night Shift".into();
    rec.track.version = "Practice".into();
    Ok(rec)
}

#[test]
fn offscreen_frame_is_opaque_and_seeks_without_prior_state() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let rec = silent(&temp.path().join("set.osz"))?;
    let style = Style {
        overlay: Layout::preset(2),
        ..Default::default()
    };
    let scene = Scene {
        chart: &rec.media.chart,
        track: &rec.track,
        mods: rec.mods,
        style: &style,
        ghost: None,
        pp: None,
    };
    let mut canvas = Canvas::new(640, 360, &scene, None, Clip::full(scene.chart.duration))?;
    let mut frame = Pixmap::new(640, 360).unwrap();
    let cancel = AtomicBool::new(false);
    canvas.paint(&mut frame, &scene, 1620., &cancel)?;
    let first = frame.data().to_vec();
    assert!(first.as_chunks::<4>().0.iter().all(|p| p[3] == 255));
    canvas.paint(&mut frame, &scene, 3330., &cancel)?;
    assert_ne!(first, frame.data());
    canvas.paint(&mut frame, &scene, 1620., &cancel)?;
    assert_eq!(first, frame.data());
    Ok(())
}

#[test]
#[ignore = "需要 FFmpeg。用无音乐的合成回放核对四档分辨率、三档帧率和片段边界"]
fn local_movie_pipeline() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let out = std::env::var_os("OSUFUN_TEST_MOVIE_OUT")
        .map(PathBuf::from)
        .unwrap_or_else(|| temp.path().to_path_buf());
    std::fs::create_dir_all(&out)?;
    let rec = silent(&temp.path().join("set.osz"))?;
    let ffmpeg = ffmpeg()?;
    for (name, height, fps, clip) in [
        ("full", 1080, 60, Clip::full(rec.media.chart.duration)),
        (
            "qhd",
            1440,
            30,
            Clip {
                start: 500.,
                end: 1280.,
            },
        ),
        (
            "uhd",
            2160,
            60,
            Clip {
                start: 700.,
                end: 1170.,
            },
        ),
        (
            "section",
            720,
            120,
            Clip {
                start: 850.12,
                end: 2371.65,
            },
        ),
    ] {
        let start = std::time::Instant::now();
        let target = out.join(format!("{name}.mp4"));
        let options = Settings {
            height,
            fps,
            encoder: Encoder::Software,
            music: false,
            hits: false,
            style: Style {
                overlay: Layout::preset(2),
                // 同时覆盖开场、结尾卡片的文字转义与静音视频实编码。
                intro: name == "full",
                outro: name == "full",
                ..Default::default()
            },
            ..Default::default()
        };
        let progress = Progress::default();
        let export = Export {
            options: &options,
            clip,
            target: &target,
            ffmpeg: &ffmpeg,
            progress: &progress,
        };
        export.render(rec.clone(), None)?;
        let count = clip
            .clock(&rec.track.data, rec.media.chart.duration, fps)?
            .frames;
        assert_eq!(progress.current.load(Ordering::Acquire), count);
        let bytes = std::fs::metadata(&target)?.len();
        println!(
            "{name}: {height}p{fps}, {count} frames, {bytes} bytes, elapsed {:?}",
            start.elapsed()
        );
        assert!(bytes > 2048);
        let verify = std::process::Command::new(&ffmpeg)
            .args(["-nostdin", "-hide_banner", "-loglevel", "error", "-i"])
            .arg(&target)
            .args(["-map", "0:v:0", "-f", "null", "-", "-progress", "pipe:1"])
            .output()?;
        ensure!(verify.status.success(), "回解失败");
        let numbers = String::from_utf8_lossy(&verify.stdout);
        let n = numbers
            .lines()
            .filter_map(|s| s.strip_prefix("frame="))
            .next_back()
            .context("无帧数")?;
        ensure!(n.trim().parse::<u64>()? == count, "导出后帧数有误");
    }
    Ok(())
}
