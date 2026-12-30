//! 本机 GPU 压力检查。只用生成的静音图像、视频和操作，所有产物都在临时目录中。
use super::*;
use crate::{
    preferences::{ReplayOptions, ReplaySkin},
    replay::test_frames_osr,
};
use std::{fmt::Write as _, fs::File, io::Write as _, process::Command};

fn run(ffmpeg: &Path) -> Command {
    let mut cmd = Command::new(ffmpeg);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    cmd.args(["-hide_banner", "-loglevel", "error", "-nostdin", "-n"]);
    cmd
}

fn sample(root: &Path, ffmpeg: &Path, seconds: u32) -> Result<Vec<u8>> {
    scene_fixture(root, ffmpeg, seconds, false)
}

pub(in crate::preview::export) fn scene_fixture(
    root: &Path,
    ffmpeg: &Path,
    seconds: u32,
    hd: bool,
) -> Result<Vec<u8>> {
    let size = if hd { "1280x720" } else { "960x540" };
    let source = root.join("clip.mp4");
    let status = run(ffmpeg)
        .args([
            "-f",
            "lavfi",
            "-i",
            &format!("testsrc2=size={size}:rate=24:duration={seconds}"),
            "-an",
            "-c:v",
            "libx264",
            "-preset",
            "veryfast",
            "-crf",
            "27",
            "-threads",
            "3",
        ])
        .arg(&source)
        .status()?;
    ensure!(status.success(), "无法生成合成视频");
    let mut raw = String::from(
        "osu file format v14\n[General]\nMode:0\n[Metadata]\nTitle:Timing Study\nArtist:Test\nCreator:Test\nVersion:Test\n[Difficulty]\nCircleSize:4\nOverallDifficulty:8\nApproachRate:8\n[Events]\nVideo,0,\"clip.mp4\",0,0\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n",
    );
    let mut frames = String::new();
    for i in 0..=9000 {
        let x = 256 + ((i as f32 * 0.027).sin() * 175.) as i32;
        let y = 192 + ((i as f32 * 0.036).cos() * 135.) as i32;
        let t = i * 10;
        let spinning = hd && (260..350).contains(&i);
        let (x, y) = if spinning {
            let (sin, cos) = (i as f32 * 0.225).sin_cos();
            (256 + (cos * 114.) as i32, 192 + (sin * 114.) as i32)
        } else {
            (x, y)
        };
        let key = if spinning {
            1
        } else if i % 20 < 5 {
            1 + i / 20 % 2
        } else {
            0
        };
        if hd && i == 100 {
            writeln!(raw, "144,170,1000,2,0,B|169:360|270:85|415:250,2,250")?;
        } else if spinning {
            if i == 260 {
                writeln!(raw, "256,192,2600,8,0,3480")?;
            }
        } else if (60..8950).contains(&i) && i % 20 == 0 {
            writeln!(raw, "{x},{y},{t},1,0")?;
        }
        write!(frames, "{}|{x}|{y}|{key},", if i == 0 { 0 } else { 10 })?;
    }
    let osr = test_frames_osr(&crate::beatmap::md5_hex(raw.as_bytes()), &frames);
    let opts =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let mut zip = zip::ZipWriter::new(File::create(root.join("set.osz"))?);
    zip.start_file("main.osu", opts)?;
    zip.write_all(raw.as_bytes())?;
    zip.start_file("clip.mp4", opts)?;
    std::io::copy(&mut File::open(source)?, &mut zip)?;
    let mut pixel = Pixmap::new(8, 8).unwrap();
    pixel.fill(resvg::tiny_skia::Color::WHITE);
    zip.start_file("point.png", opts)?;
    zip.write_all(&pixel.encode_png()?)?;
    zip.start_file("scene.osb", opts)?;
    writeln!(zip, "[Events]")?;
    if hd {
        // 越过 4:3 边界的加色粒子和变色前景，检查裁剪、翻转和暗化顺序。
        writeln!(
            zip,
            "Sprite,Background,Centre,\"point.png\",12,230\n S,0,0,90000,18\n C,0,0,4000,230,70,20,25,80,120\n P,0,0,90000,A"
        )?;
        writeln!(
            zip,
            "Sprite,Overlay,Centre,\"point.png\",512,310\n V,0,0,90000,4,8\n C,0,0,4000,120,250,80,30,80,180\n P,0,0,90000,H"
        )?;
    }
    for i in 0..128 {
        writeln!(
            zip,
            "Sprite,Foreground,Centre,\"point.png\",{},{}\n S,0,0,90000,0.5,1.25\n F,0,0,90000,0.35,0.12\n R,0,0,90000,0,8",
            i * 31 % 640,
            i * 13 % 480
        )?;
    }
    drop(zip.finish()?);
    let mut overlay = Pixmap::new(1024, 1024).unwrap();
    for (i, p) in overlay.pixels_mut().iter_mut().enumerate() {
        let x = (i % 1024) as i32 - 512;
        let y = (i / 1024) as i32 - 512;
        if (455 * 455..480 * 480).contains(&(x * x + y * y)) {
            *p = resvg::tiny_skia::PremultipliedColorU8::from_rgba(200, 221, 251, 255).unwrap();
        }
    }
    let mut skin = zip::ZipWriter::new(File::create(root.join("test.osk"))?);
    skin.start_file("hitcircleoverlay@2x.png", opts)?;
    skin.write_all(&overlay.encode_png()?)?;
    if hd {
        skin.start_file("skin.ini", opts)?;
        skin.write_all(b"[General]\nSpinnerFadePlayfield: 1\n")?;
        skin.start_file("spinner-circle@2x.png", opts)?;
        skin.write_all(&overlay.encode_png()?)?;
        for (name, w, h) in [("spinner-metre", 124, 310), ("spinner-rpm", 206, 36)] {
            let mut bar = Pixmap::new(w, h).unwrap();
            bar.fill(resvg::tiny_skia::Color::from_rgba8(67, 192, 222, 167));
            skin.start_file(format!("{name}.png"), opts)?;
            skin.write_all(&bar.encode_png()?)?;
        }
    }
    drop(skin.finish()?);
    Ok(osr)
}

#[test]
#[ignore = "反复创建 GPU 和编码器，检查队列任务结束时是否释放素材"]
fn local_movie_repeat_releases_each_scene() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let ffmpeg = ffmpeg()?;
    let osr = scene_fixture(temp.path(), &ffmpeg, 4, true)?;
    let mut options = Settings {
        height: 1080,
        fps: 60,
        renderer: Renderer::Gpu,
        music: false,
        hits: false,
        hd_video: true,
        ..Default::default()
    };
    options.apply_live();
    options.style.effects = Effects {
        samples: 4,
        glow: Glow::Soft,
    };
    options.style.look.particles = true;
    options.style.look.ripples = true;
    let start = std::time::Instant::now();
    for i in 0..12 {
        let progress = Progress::default();
        let rec = Recording::read(
            &osr,
            Location::default(),
            Some(&temp.path().join("set.osz")),
            ReplayOptions {
                skin: ReplaySkin::File(temp.path().join("test.osk")),
                ..Default::default()
            },
            Some(&options),
            &progress.cancel,
        )?;
        let weak_skin = Arc::downgrade(rec.track.skin.as_ref().context("缺少测试皮肤")?);
        let weak_data = Arc::downgrade(&rec.track.data);
        let weak_map = Arc::downgrade(&rec.media.chart);
        let weak_story = Arc::downgrade(rec.track.storyboard.as_ref().context("缺少测试故事板")?);
        let target = temp.path().join(format!("stress-{i}.mp4"));
        let clip = Clip {
            start: 500.,
            end: 1500.,
        };
        Export {
            options: &options,
            clip,
            target: &target,
            ffmpeg: &ffmpeg,
            progress: &progress,
        }
        .render(rec, None)?;
        assert_eq!(progress.current.load(Ordering::Acquire), 60);
        assert!(target.metadata()?.len() > 2048);
        assert_eq!(
            (
                weak_skin.strong_count(),
                weak_data.strong_count(),
                weak_map.strong_count(),
                weak_story.strong_count()
            ),
            (0, 0, 0, 0)
        );
        println!("released {i} {}", start.elapsed().as_millis());
    }
    Ok(())
}

#[test]
#[ignore = "需要 FFmpeg 与 GPU，OSUFUN_TEST_ENCODER 可选 nvenc/qsv/amf"]
fn local_movie_acceleration() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let ffmpeg = ffmpeg()?;
    let encoder = match std::env::var("OSUFUN_TEST_ENCODER").as_deref() {
        Ok("nvenc") => Encoder::Nvenc,
        Ok("qsv") => Encoder::Qsv,
        Ok("amf") => Encoder::Amf,
        _ => anyhow::bail!("请明确指定待测 GPU 编码器"),
    };
    let renderer = match std::env::var("OSUFUN_TEST_RENDERER").as_deref() {
        Ok("cpu") => Renderer::Cpu,
        Ok("auto") => Renderer::Auto,
        _ => Renderer::Gpu,
    };
    let data = sample(temp.path(), &ffmpeg, 95)?;
    for (codec, height, fps, seconds) in [
        (Codec::H264, 1080, 60, 90),
        (Codec::Hevc, 2160, 60, 8),
        (Codec::Av1, 720, 120, 8),
    ] {
        let started = std::time::Instant::now();
        let options = Settings {
            height,
            fps,
            codec,
            encoder,
            renderer,
            music: false,
            hits: false,
            ..Default::default()
        };
        let p = Progress::default();
        let rec = Recording::read(
            &data,
            Location::default(),
            Some(&temp.path().join("set.osz")),
            ReplayOptions {
                skin: ReplaySkin::File(temp.path().join("test.osk")),
                ..Default::default()
            },
            Some(&options),
            &p.cancel,
        )?;
        ensure!(
            rec.track.video.is_some()
                && rec.track.skin.is_some()
                && rec
                    .track
                    .storyboard
                    .as_ref()
                    .is_some_and(|s| s.has_visuals()),
            "缺少合成素材"
        );
        let target = temp.path().join(format!("{height}.mp4"));
        println!("begin {renderer:?} {codec:?} {height}p{fps} {seconds}s");
        Export {
            options: &options,
            clip: Clip::full((seconds * 1000) as f32),
            target: &target,
            ffmpeg: &ffmpeg,
            progress: &p,
        }
        .render(rec, None)?;
        let expected = u64::from(fps * seconds);
        assert_eq!(p.current.load(Ordering::Acquire), expected);
        println!(
            "{codec:?} {height}p{fps} · {expected} frames · {:?} · {} bytes",
            started.elapsed(),
            target.metadata()?.len()
        );
        let check = run(&ffmpeg)
            .args(["-threads", "2", "-i"])
            .arg(&target)
            .args(["-map", "0:v:0", "-f", "null", "-", "-progress", "pipe:1"])
            .output()?;
        ensure!(check.status.success(), "验证解码失败");
        let status = String::from_utf8_lossy(&check.stdout);
        let actual = status
            .lines()
            .filter_map(|l| l.strip_prefix("frame="))
            .next_back()
            .context("无解码统计")?;
        assert_eq!(actual.trim().parse::<u64>()?, expected);
    }
    Ok(())
}

#[test]
#[ignore = "需要 FFmpeg。只读合成素材，分段统计离屏绘制时间"]
fn local_movie_raster_stages() -> Result<()> {
    use std::time::{Duration, Instant};
    let temp = tempfile::tempdir()?;
    let ffmpeg = ffmpeg()?;
    let data = sample(temp.path(), &ffmpeg, 6)?;
    let cancel = AtomicBool::new(false);
    let opt = Settings {
        music: false,
        hits: false,
        ..Default::default()
    };
    let rec = Recording::read(
        &data,
        Location::default(),
        Some(&temp.path().join("set.osz")),
        ReplayOptions {
            skin: ReplaySkin::File(temp.path().join("test.osk")),
            ..Default::default()
        },
        Some(&opt),
        &cancel,
    )?;
    let clip = Clip::full(5000.);
    let scene = Scene {
        chart: &rec.media.chart,
        track: &rec.track,
        mods: rec.mods,
        style: &opt.style,
        ghost: None,
        pp: None,
        strain: None,
    };
    for (w, h, n) in [(1920, 1080, 120), (3840, 2160, 60)] {
        let mut pixels = Pixmap::new(w, h).unwrap();
        let mut canvas = Canvas::new(w, h, &scene, None, clip)?;
        let layer = canvas.layers.story.as_mut().unwrap();
        let story = rec.track.storyboard.as_ref().unwrap();
        let mut movie = crate::preview::video::offline::open(
            rec.track.video.as_deref().unwrap(),
            &ffmpeg,
            &cancel,
        )?;
        let mut elapsed = [Duration::ZERO; 5];
        for i in 0..=n {
            let ms = (i + 30) as f32 * 1000. / 60.;
            let start = Instant::now();
            assert!(movie.blit(&mut pixels, ms, 0, &cancel)?);
            let bg = Instant::now();
            layer.paint(&mut pixels, story, ms, false, opt.style.dim);
            let field = Instant::now();
            canvas.layers.field.paint(&mut pixels, &scene, ms);
            let front = Instant::now();
            layer.paint(&mut pixels, story, ms, true, opt.style.dim);
            let hud = Instant::now();
            canvas.layers.hud.paint(&mut pixels, &scene, clip, ms);
            let done = Instant::now();
            if i > 0 {
                for (index, s) in [start, bg, field, front, hud, done].windows(2).enumerate() {
                    elapsed[index] += s[1] - s[0];
                }
            }
        }
        println!(
            "{h}p mean video/back/field/front/hud {:?}",
            elapsed.map(|t| t / n)
        );
    }
    Ok(())
}
