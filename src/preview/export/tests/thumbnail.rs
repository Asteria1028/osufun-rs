use super::*;
use std::time::Instant;

fn example(temp: &Path, w: u32, h: u32) -> Result<Snapshot> {
    let rec = silent(&temp.join("demo.osz"))?;
    let mut data = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(w, h, image::Rgba([141, 120, 211, 185]))
        .write_to(&mut data, image::ImageFormat::Png)?;
    Ok(Snapshot {
        chart: rec.media.chart,
        track: rec.track,
        source: rec.media.archive,
        background: Some(Arc::new(data.into_inner())),
        mods: rec.mods,
        ghost: None,
        thumbnail: Default::default(),
        strain: Default::default(),
    })
}

#[test]
#[ignore = "大图预览压力测试，合成 6000×4000 半透明背景并反复调整 HUD"]
fn local_movie_thumbnail_budget() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let input = example(temp.path(), 6000, 4000)?;
    let mut style = Style::default();
    let clip = Clip::full(input.chart.duration);
    let cancel = AtomicBool::new(false);
    let start = Instant::now();
    let first = input.preview(
        &style,
        clip,
        FrameTime::new(1620., 60),
        None,
        false,
        &cancel,
    )?;
    println!("first thumbnail {:?}", start.elapsed());
    let start = Instant::now();
    for i in 0..100 {
        style.overlay.slots[layout::Item::Song as usize].x = i as f32 / 100.;
        let next = input.preview(
            &style,
            clip,
            FrameTime::new(1600. + i as f32, 60),
            None,
            false,
            &cancel,
        )?;
        assert_eq!(first.dimensions(), next.dimensions());
    }
    println!("100 thumbnail updates {:?}", start.elapsed());
    let cached = input.thumbnail.lock().unwrap().bitmap_bytes();
    println!("cached pixel bytes {cached}");
    assert!(cached < 8 * 1024 * 1024);
    Ok(())
}

fn direct(input: &Snapshot, style: &Style, clip: Clip, ms: f32) -> Result<image::RgbaImage> {
    let scene = Scene {
        track: &input.track,
        chart: &input.chart,
        mods: input.mods,
        ghost: None,
        style,
        pp: None,
        strain: input.strain.get().map(Vec::as_slice),
    };
    let mut canvas = Canvas::new(
        960,
        540,
        &scene,
        input.background.as_deref().map(Vec::as_slice),
        clip,
    )?;
    let mut frame = Pixmap::new(960, 540).unwrap();
    canvas.paint(
        &mut frame,
        &scene,
        FrameTime::new(ms, 60),
        &AtomicBool::new(false),
    )?;
    Ok(image::RgbaImage::from_raw(960, 540, frame.take()).unwrap())
}

#[test]
fn live_preview_reuses_the_curve_and_rebuilds_dynamic_background_after_seeking() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let mut input = example(temp.path(), 91, 52)?;
    input.track.breaks = Arc::from([(1100., 3200.)]);
    let clip = Clip::full(input.chart.duration);
    let mut settings = Settings::default();
    settings.apply_live();
    let s = &mut settings.style;
    s.intro_dim = Some(10);
    s.break_dim = Some(25);
    let cancel = AtomicBool::new(false);
    let draw = |style: &Style, ms| {
        input.preview(style, clip, FrameTime::new(ms, 60), None, false, &cancel)
    };
    let first = draw(s, 200.)?;
    assert!(input.strain.get().is_some());
    let stamp = input.strain.get().unwrap().as_ptr();
    for ms in [850., 2800., 1200., 3900., 200.] {
        assert!(
            draw(s, ms)? == direct(&input, s, clip, ms)?,
            "实况预览 {ms}ms"
        );
        assert_eq!(stamp, input.strain.get().unwrap().as_ptr());
    }
    s.intro_dim = None;
    s.break_dim = None;
    assert!(draw(s, 200.)? != first);
    s.overlay.slots[layout::Item::Density as usize].color = 0x00aa44;
    assert!(draw(s, 1620.)? == direct(&input, s, clip, 1620.)?);
    // 修改方向和精度后必须丢弃相关的历史平均值。切换 HUD 曝光也不能漏画或画两次。
    s.look.aim_normalize = true;
    s.look.aim_ur = true;
    s.look.aim_ur_decimals = 2;
    s.look.ur_decimals = 1;
    s.effects.samples = 2;
    s.look.trail = Trail::Long;
    for sampled in [false, true, false] {
        s.look.hud_motion = sampled;
        assert!(draw(s, 1560.)? == direct(&input, s, clip, 1560.)?);
    }
    assert!(input.thumbnail.lock().unwrap().bitmap_bytes() < 8 * 1024 * 1024);
    Ok(())
}

#[test]
fn preview_cache_follows_edits_and_hides_personal_details_on_the_first_frame() -> Result<()> {
    use layout::Item;
    let temp = tempfile::tempdir()?;
    let input = example(temp.path(), 61, 49)?;
    let avatar = temp.path().join("avatar.png");
    image::RgbaImage::from_pixel(14, 17, image::Rgba([232, 55, 41, 255])).save(&avatar)?;
    let mut style = Style {
        avatar: Some(avatar),
        ..Style::default()
    };
    style.overlay.slots[Item::Player as usize].enabled = true;
    let clip = Clip::full(input.chart.duration);
    let cancel = AtomicBool::new(true);
    assert!(
        input
            .preview(
                &style,
                clip,
                FrameTime::new(1620., 60),
                None,
                false,
                &cancel
            )
            .is_err()
    );
    assert_eq!(input.thumbnail.lock().unwrap().bitmap_bytes(), 0);
    cancel.store(false, Ordering::Release);
    let check = |style: &Style, ms| -> Result<image::RgbaImage> {
        let frame = input.preview(style, clip, FrameTime::new(ms, 60), None, false, &cancel)?;
        assert!(input.thumbnail.lock().unwrap().bitmap_bytes() < 8 * 1024 * 1024);
        let cold = direct(&input, style, clip, ms)?;
        assert!(frame == cold, "缓存帧和直接绘制不一致");
        Ok(frame)
    };
    let first = check(&style, 1620.)?;
    style.anonymous = true;
    let anonymous = check(&style, 1620.)?;
    assert!(first != anonymous);
    let clear = style.clone();
    style.overlay.slots[Item::Song as usize].color = 0x6a55df;
    style.overlay.slots[Item::Score as usize].x = 0.35;
    style.overlay.slots[Item::Score as usize].scale = 0.71;
    style.overlay.slots[Item::Keys as usize].enabled = false;
    style.dim = 100;
    style.intro = true;
    style.outro = true;
    check(&style, 150.)?;
    style.dim = 17;
    style.anonymous = false;
    check(&style, clip.end - 100.)?;
    assert!(check(&clear, 1620.)? == anonymous);
    cancel.store(true, Ordering::Release);
    assert!(
        input
            .preview(
                &style,
                clip,
                FrameTime::new(1000., 60),
                None,
                false,
                &cancel
            )
            .is_err()
    );
    Ok(())
}
