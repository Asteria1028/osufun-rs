//! 本机可选验证。只在显式运行时创建设备，CI 没有图形驱动也能执行其余测试。
use super::super::{Clip, Style, layout::Layout, tests::silent};
use super::*;
use anyhow::ensure;
use resvg::tiny_skia::Pixmap;
use std::sync::atomic::AtomicBool;

#[test]
#[ignore = "播放器与录像同时提交，分别取消和释放各自资源"]
fn movie_gpu_concurrent_music_and_cancel() -> Result<()> {
    use crate::music::ambience;
    let (running, stopped) = (&AtomicBool::new(false), &AtomicBool::new(true));
    let ctx = Context::new()?;
    let shared = crate::graphics::Gpu::acquire()?;
    assert!(std::ptr::eq(&*ctx, &*shared));
    let music = ambience::Renderer::new()?;
    let mut input = ambience::Frame {
        options: Default::default(),
        fade: None,
        colors: [[0.95, 0.48, 0.63], [0.4, 0.63, 1.]],
        seconds: 0.,
        ratio: 1.6,
        anchor: [0.3, 0.4],
        pulse: 0.8,
        kiai: 1.,
        levels: [0.23; 32],
        bass_treble: [0.6, 0.2],
    };
    let first = music.draw(input, running)?;
    let temp = tempfile::tempdir()?;
    let rec = silent(&temp.path().join("set.osz"))?;
    let scene = Scene {
        chart: &rec.media.chart,
        track: &rec.track,
        mods: rec.mods,
        style: &Style::default(),
        ghost: None,
        pp: None,
        strain: None,
    };
    let mut canvas = Canvas::new(480, 270, &scene, None, Clip::full(scene.chart.duration))?;
    let mut movie = Renderer::new(ctx, &canvas.back, 1, scene.style.effects)?;
    let mut data = vec![0; 480 * 270 * 3 / 2];
    std::thread::scope(|scope| -> Result<()> {
        // 两个线程都会 poll 同一台设备，任何一方都可能先触发另一方的映射回调。
        let background = scope.spawn(|| -> Result<()> {
            for n in 1..=40 {
                input.seconds = n as f32 / 30.;
                let pixels = music.draw(input, running)?;
                assert!(pixels != first);
            }
            assert!(music.draw(input, stopped).is_err());
            Ok(())
        });
        for n in 0..20 {
            let time = FrameTime::new(900. + n as f32 * 33., 30);
            movie.submit(&mut canvas.layers, &scene, time, n, running)?;
            movie.output.take(n, &mut data, running)?;
            assert!(data.iter().any(|p| *p > 128));
        }
        background.join().unwrap()
    })?;
    let time = FrameTime::new(920., 30);
    movie.submit(&mut canvas.layers, &scene, time, 20, running)?;
    movie.output.take(20, &mut data, running)?;
    movie.submit(&mut canvas.layers, &scene, time, 21, running)?;
    assert!(movie.output.take(21, &mut data, stopped).is_err());
    drop(movie);
    input.seconds = 0.;
    assert!(first == music.draw(input, running)?);
    shared.check()
}

#[test]
#[ignore = "需要 Vulkan 或 D3D12 显卡"]
fn movie_gpu_primary_conversion_and_read_order() -> Result<()> {
    let ctx = Context::new()?;
    let back = Pixmap::new(20, 2).unwrap();
    let mut batch = Batch::new(&ctx, &back)?;
    let frame = ctx.texture(
        batch.size,
        wgpu::TextureFormat::Rgba8Unorm,
        wgpu::TextureUsages::RENDER_ATTACHMENT,
    );
    let target = frame.create_view(&Default::default());
    let mut output = readback::Readback::new(&ctx, batch.size, &target, 3)?;
    let swatches = [
        (0x000000, [16u8, 128, 128]),
        (0xffffff, [235, 128, 128]),
        (0xff0000, [63, 102, 240]),
        (0x00ff00, [173, 42, 26]),
        (0x0000ff, [32, 240, 118]),
    ];
    let cancel = AtomicBool::new(false);
    for n in 0..12 {
        if n < 10 {
            for i in 0..5 {
                let tint = swatches[(n + i) % 5].0;
                batch.solid(
                    [i as f32 * 4. + 2., 1., 4., 2.],
                    crate::skin::sprite::SpriteStyle {
                        tint,
                        ..Default::default()
                    },
                );
            }
            let mut encoder = ctx.device.create_command_encoder(&Default::default());
            batch.render(&mut encoder, &target, true)?;
            output.submit(n as u64, encoder)?;
        }
        if n >= 2 {
            let mut frame = [0u8; 60];
            output.take((n - 2) as u64, &mut frame, &cancel)?;
            for i in 0..5 {
                let [y, u, v] = swatches[(n - 2 + i) % 5].1;
                for j in 0..4 {
                    let p = i * 4 + j;
                    for (actual, expected) in [
                        (frame[p], y),
                        (frame[p + 20], y),
                        (frame[p + 40], if j % 2 == 0 { u } else { v }),
                    ] {
                        assert!(
                            actual.abs_diff(expected) <= 1,
                            "{p} at frame {n} got {actual} expected {expected}"
                        );
                    }
                }
            }
        }
    }
    Ok(())
}

// 不比较两次有损压缩后的文件。把 CPU 画布按 BT.709 换算到同一种像素格式再算误差。
fn reference(pixels: &Pixmap) -> Vec<u8> {
    let w = pixels.width() as usize;
    let area = w * pixels.height() as usize;
    let mut data = vec![0u8; area * 3 / 2];
    let y = |r: f32, g: f32, b: f32| 0.2126 * r + 0.7152 * g + 0.0722 * b;
    let mul = 219. / 255.;
    let color = |i: usize| {
        let p = pixels.pixels()[i];
        (p.red() as f32, p.green() as f32, p.blue() as f32)
    };
    for i in 0..area {
        let (r, g, b) = color(i);
        data[i] = (16. + mul * y(r, g, b)).round() as u8;
        if i.is_multiple_of(2) && (i / w).is_multiple_of(2) {
            let (mut cb, mut cr) = (0., 0.);
            for p in [i, i + 1, i + w, i + w + 1] {
                let (r, g, b) = color(p);
                let l = y(r, g, b);
                cb += b - l;
                cr += r - l;
            }
            let j = area + (i / w / 2) * w + i % w;
            data[j] = (128. + cb * 28. / (255. * 0.9278)).round() as u8;
            data[j + 1] = (128. + cr * 28. / (255. * 0.7874)).round() as u8;
        }
    }
    data
}

pub(in crate::preview::export) fn compare(
    name: &str,
    pixels: &Pixmap,
    actual: &[u8],
) -> Result<()> {
    let expected = reference(pixels);
    assert_eq!(expected.len(), actual.len());
    let mut sum = 0usize;
    let mut outliers = 0usize;
    for (x, y) in expected.iter().zip(actual) {
        let d = x.abs_diff(*y);
        sum += d as usize;
        outliers += usize::from(d > 12);
    }
    let mean = sum as f64 / actual.len() as f64;
    let frac = outliers as f64 / actual.len() as f64;
    eprintln!("{name}: mean={mean:.4}, outliers={frac:.6}");
    if let Some(root) = std::env::var_os("OSUFUN_TEST_MOVIE_OUT") {
        let root = std::path::PathBuf::from(root);
        std::fs::create_dir_all(&root)?;
        pixels.save_png(root.join(format!("{name}-cpu.png")))?;
        std::fs::write(root.join(format!("{name}-gpu.nv12")), actual)?;
    }
    ensure!(mean < 1.25 && frac < 0.005, "同帧误差过大");
    Ok(())
}

#[test]
#[ignore = "离屏显卡验证不同 AR、变速、回跳和输出尺寸"]
fn movie_gpu_speed_changes_and_rewind() -> Result<()> {
    use crate::{
        lazer::Location,
        preview::{export::Settings, recording::Recording},
        replay::test_modded_osr,
    };
    let root = tempfile::tempdir()?;
    let cancel = AtomicBool::new(false);
    let path = root.path().join("motion.osu");
    let ctx = Context::new()?;
    for (ar, speed, fps, height) in [
        (3., "HT", 30, 540),
        (7., "DT", 160, 720),
        (9.5, "WU", 320, 1080),
        (10., "WD", 60, 2160),
    ] {
        let raw = format!(
            "osu file format v14\n[General]\nMode:0\n[Metadata]\nTitle:Test\nArtist:Test\nCreator:Test\nVersion:Test\n[Difficulty]\nCircleSize:4\nOverallDifficulty:7\nApproachRate:{ar}\nSliderMultiplier:1\nSliderTickRate:2\n[TimingPoints]\n0,300,4,1,0,100,1,0\n[HitObjects]\n100,50,500,1,0\n180,120,800,1,0\n240,180,1200,2,0,B|310:80|270:160,2,120\n260,210,2500,1,0\n100,175,3600,1,0\n"
        );
        std::fs::write(&path, &raw)?;
        let mods = serde_json::json!({"mods":[{"acronym":speed},{"acronym":"HD"}]});
        let osr = test_modded_osr(&crate::beatmap::md5_hex(raw.as_bytes()), &mods.to_string());
        let mut config = Settings::default();
        config.apply_live();
        config.music = false;
        config.hits = false;
        config.style.look.pp_decimals = 2;
        config.style.look.ur_decimals = 1;
        config.style.look.show_great = true;
        config.style.effects.samples = 2;
        let rec = Recording::read(
            &osr,
            Location::default(),
            Some(&path),
            Default::default(),
            Some(&config),
            &cancel,
        )?;
        let data = &rec.track.data;
        let start_rate = data.rate_at(500.);
        let end_rate = data.rate_at(3500.);
        match speed {
            "WU" => assert!(end_rate > start_rate),
            "WD" => assert!(end_rate < start_rate),
            "HT" => assert!(start_rate < 1.),
            _ => assert!(start_rate > 1.),
        }
        let scene = Scene {
            chart: &rec.media.chart,
            track: &rec.track,
            mods: rec.mods,
            style: &config.style,
            ghost: None,
            pp: None,
            strain: None,
        };
        let clip = Clip {
            start: 420.,
            end: 3550.,
        };
        let clock = clip.clock(data, scene.chart.duration, fps)?;
        // 软件 Vulkan 只检查着色器结果，避免占用多份 UHD 主存。
        let height = if ctx.info.device_type == wgpu::DeviceType::Cpu {
            540
        } else {
            height
        };
        let width = height / 9 * 16;
        let mut canvas = Canvas::new(width, height, &scene, None, clip)?;
        let mut gpu = Renderer::new(ctx.clone(), &canvas.back, 1, config.style.effects)?;
        let mut raster = Pixmap::new(width, height).unwrap();
        let mut pixels = vec![0; (width * height) as usize * 3 / 2];
        let mut first = Vec::new();
        let start = clock.frames / 4;
        for (n, index) in [start, clock.frames - 1, 0, start].into_iter().enumerate() {
            let ms = clock.at(data, index);
            let elapsed = data.real_time(ms.into()) - data.real_time(clip.start.into());
            assert!((elapsed - index as f64 * 1000. / f64::from(fps)).abs() < 0.02);
            let time = FrameTime::new(ms, fps);
            gpu.submit(&mut canvas.layers, &scene, time, n as u64, &cancel)?;
            gpu.output.take(n as u64, &mut pixels, &cancel)?;
            match n {
                0 => {
                    first.clone_from(&pixels);
                    canvas.paint(&mut raster, &scene, time, &cancel)?;
                    compare(&format!("motion-{speed}-{height}p{fps}"), &raster, &pixels)?;
                }
                3 => assert!(pixels == first, "回跳到同一时刻必须相同 {speed}"),
                _ => assert!(pixels != first),
            }
        }
    }
    Ok(())
}

#[test]
#[ignore = "需要 Vulkan 或 D3D12 显卡"]
fn movie_gpu_pixels_match_cpu() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let rec = silent(&temp.path().join("set.osz"))?;
    let style = Style {
        overlay: Layout::preset(2),
        intro: true,
        outro: true,
        ..Default::default()
    };
    let scene = Scene {
        chart: &rec.media.chart,
        track: &rec.track,
        mods: rec.mods,
        style: &style,
        ghost: None,
        pp: None,
        strain: None,
    };
    let clip = Clip::full(scene.chart.duration);
    let mut canvas = Canvas::new(960, 540, &scene, None, clip)?;
    let mut renderer = Renderer::new(Context::new()?, &canvas.back, 1, style.effects)?;
    let mut pixels = Pixmap::new(960, 540).unwrap();
    let mut actual = vec![0; 960 * 540 * 3 / 2];
    let cancel = AtomicBool::new(false);
    for (n, ms) in [0., 450., 920., 1760., 2690., 4090., 920.]
        .into_iter()
        .enumerate()
    {
        canvas.paint(&mut pixels, &scene, FrameTime::new(ms, 60), &cancel)?;
        renderer.submit(
            &mut canvas.layers,
            &scene,
            FrameTime::new(ms, 60),
            n as u64,
            &cancel,
        )?;
        renderer.output.take(n as u64, &mut actual, &cancel)?;
        compare(&format!("frame{n}"), &pixels, &actual)?;
    }
    for (i, (samples, glow)) in [
        (2, super::super::Glow::Off),
        (1, super::super::Glow::Bright),
        (8, super::super::Glow::Soft),
        (16, super::super::Glow::Off),
    ]
    .into_iter()
    .enumerate()
    {
        let effects = Effects { samples, glow };
        let mut options = Style {
            effects,
            ..style.clone()
        };
        if samples == 16 {
            options.overlay = Layout::preset(3);
            options.overlay.slots[super::super::layout::Item::Score as usize].color = 0x70e6c6;
            options.overlay.slots[super::super::layout::Item::Hits as usize].color = 0xff5fa4;
            options.rolling_score = true;
            options.rolling_accuracy = true;
            options.rolling_pp = true;
            options.look.particles = true;
            options.look.ripples = true;
            options.look.exposure = super::super::Exposure::Linear;
            options.look.shutter = 150;
            options.look.live = true;
            options.look.hud_motion = true;
            options.look.aim_ur = true;
            options.look.aim_normalize = true;
            options.look.trail = super::super::Trail::Long;
        }
        let alt = Scene {
            style: &options,
            ..scene
        };
        let mut canvas = Canvas::new(960, 540, &alt, None, clip)?;
        let mut gpu = Renderer::new(Context::new()?, &canvas.back, 2, effects)?;
        for (n, ms) in [910., 1790.].into_iter().enumerate() {
            let time = FrameTime::new(ms, 30);
            canvas.paint(&mut pixels, &alt, time, &cancel)?;
            gpu.submit(&mut canvas.layers, &alt, time, n as u64, &cancel)?;
            gpu.output.take(n as u64, &mut actual, &cancel)?;
            compare(&format!("fx{i}-{n}"), &pixels, &actual)?;
        }
    }
    Ok(())
}

#[test]
#[ignore = "需要 FFmpeg 和显卡，验证多图层、高清背景和编辑器拖动"]
fn movie_gpu_multilayer_and_video_seek() -> Result<()> {
    use crate::{
        lazer::Location,
        preferences::{ReplayOptions, ReplaySkin},
        preview::{
            export::{
                Glow, Settings, ffmpeg, tests::acceleration::scene_fixture, thumbnail::Thumbnail,
            },
            recording::Recording,
            video::offline,
        },
    };
    let tmp = tempfile::tempdir()?;
    let bin = ffmpeg()?;
    let osr = scene_fixture(tmp.path(), &bin, 4, true)?;
    let cancel = AtomicBool::new(false);
    let settings = Settings {
        height: 720,
        hd_video: true,
        music: false,
        hits: false,
        style: Style {
            dim: 35,
            intro_dim: Some(0),
            break_dim: Some(12),
            look: super::super::Look {
                snake_in: true,
                snake_out: true,
                slider_light: 16,
                slider_width: 94,
                slider_border: 150,
                ..Default::default()
            },
            effects: Effects {
                samples: 4,
                glow: Glow::Soft,
            },
            ..Default::default()
        },
        ..Default::default()
    };
    let rec = Recording::read(
        &osr,
        Location::default(),
        Some(&tmp.path().join("set.osz")),
        ReplayOptions {
            skin: ReplaySkin::File(tmp.path().join("test.osk")),
            ..Default::default()
        },
        Some(&settings),
        &cancel,
    )?;
    let clip = Clip::full(3500.);
    let scene = Scene {
        chart: &rec.media.chart,
        track: &rec.track,
        mods: rec.mods,
        style: &settings.style,
        ghost: None,
        pp: None,
        strain: None,
    };
    let video = scene.track.video.as_ref().context("缺视频")?;
    let mut software = Canvas::new(1280, 720, &scene, None, clip)?;
    let mut hardware = Canvas::new(1280, 720, &scene, None, clip)?;
    assert!(software.layers.story.is_some() && scene.track.skin.is_some());
    let decoder = || Ok::<_, anyhow::Error>(offline::open(video, &bin, &cancel)?.hd(720, 60));
    let mut verify = decoder()?;
    let raw = verify.raw(1000., &cancel)?.context("视频未输出")?;
    assert_eq!(raw.slot, 60);
    assert_eq!(raw.image.dimensions(), (1280, 720));
    drop(verify);
    software.layers.video = Some(decoder()?);
    hardware.layers.video = Some(decoder()?);
    let mut gpu = Renderer::new(Context::new()?, &hardware.back, 2, settings.style.effects)?;
    let mut pixels = Pixmap::new(1280, 720).unwrap();
    let mut actual = vec![0; 1280 * 720 * 3 / 2];
    assert!(scene.chart.notes.iter().any(|n| n.spinner));
    for (n, ms) in [
        375., 530., 983., 1000., 1510., 2100., 2240., 2490., 2930., 3410.,
    ]
    .into_iter()
    .enumerate()
    {
        let time = FrameTime::new(ms, 60);
        software.paint(&mut pixels, &scene, time, &cancel)?;
        gpu.submit(&mut hardware.layers, &scene, time, n as u64, &cancel)?;
        gpu.output.take(n as u64, &mut actual, &cancel)?;
        compare(&format!("layers-{n}"), &pixels, &actual)?;
    }
    let mut thumb = Thumbnail::default();
    let at = |ms| FrameTime::new(ms, 60);
    let a = thumb.render(&scene, None, clip, at(1510.), &cancel)?;
    let b = thumb.render(&scene, None, clip, at(1990.), &cancel)?;
    let c = thumb.render(&scene, None, clip, at(1510.), &cancel)?;
    assert!(a != b && a == c);
    let no_video = Style {
        video: false,
        ..settings.style.clone()
    };
    let still = Scene {
        style: &no_video,
        ..scene
    };
    assert!(a != thumb.render(&still, None, clip, at(1510.), &cancel)?);
    Ok(())
}
