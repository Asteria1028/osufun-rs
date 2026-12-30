use super::*;
use std::sync::atomic::AtomicBool;

fn example() -> Frame {
    Frame {
        options: Settings::default(),
        fade: None,
        colors: [[0.94, 0.24, 0.57], [0.3, 0.46, 0.94]],
        seconds: 2.6,
        ratio: 1.9,
        anchor: [0.306, 0.37],
        pulse: 0.32,
        kiai: 0.,
        levels: std::array::from_fn(|i| 0.2 + 0.1 * (i as f32 * 1.9).sin()),
        bass_treble: [0.7, 0.4],
    }
}

#[test]
fn visuals_migrate_and_keep_background_work_bounded() {
    let legacy = serde_json::from_str::<super::super::effects::Visuals>(
        r#"{"video":true,"rhythm":false,"dim":40}"#,
    )
    .unwrap();
    assert!(legacy.video && !legacy.rhythm);
    assert_eq!(legacy.ambience, Settings::default());
    let mut frame = example();
    frame.ratio = 12.;
    frame.pulse = 2.;
    frame.kiai = -1.;
    frame.levels[0] = f32::NAN;
    frame.levels[1] = f32::INFINITY;
    let p = frame.parameters();
    assert_eq!(p[0][1], 3.);
    assert_eq!(p[2][3], 1.);
    assert_eq!(p[3][0], 0.);
    assert!(p.iter().flatten().all(|v| v.is_finite()));
    assert_eq!(frame.options.fps(false), 12);
    assert_eq!(frame.options.fps(true), 30);
}

#[test]
#[ignore = "使用实际设备检查三种背景、颜色变化与取消"]
fn local_music_ambience_gpu() -> anyhow::Result<()> {
    let renderer = Renderer::new()?;
    let flag = AtomicBool::new(false);
    let mut frame = example();
    let mut last = None;
    for mode in [Scene::Aurora, Scene::Orbit, Scene::Waves] {
        frame.options.scene = mode;
        let mut a = renderer.draw(frame, &flag)?;
        assert!(a.pixels().all(|p| p.0[3] == 255));
        let mut next = frame;
        next.seconds += 1.25;
        let b = renderer.draw(next, &flag)?;
        assert!(a != b && last.as_ref() != Some(&a));
        next = frame;
        next.levels = [0.; 32];
        next.pulse = 1.;
        assert!(a != renderer.draw(next, &flag)?);
        next = frame;
        next.bass_treble = [0., 0.];
        assert!(a != renderer.draw(next, &flag)?);
        assert!(a == renderer.draw(frame, &flag)?);
        if let Some(path) = std::env::var_os("OSUFUN_TEST_AMBIENT") {
            for v in a.pixels_mut() {
                v.0.swap(0, 2);
            }
            a.save(std::path::PathBuf::from(path).join(format!("stage-{mode:?}.png")))?;
        }
        last = Some(b);
    }
    let start = std::time::Instant::now();
    for n in 0..120 {
        frame.seconds += 1. / 30.;
        frame.options.scene = [Scene::Aurora, Scene::Orbit, Scene::Waves][n % 3];
        let pixels = renderer.draw(frame, &flag)?;
        assert_eq!(pixels.dimensions(), (W, H));
    }
    println!("120 frames including readback: {:?}", start.elapsed());
    assert!(renderer.draw(frame, &AtomicBool::new(true)).is_err());
    Ok(())
}
