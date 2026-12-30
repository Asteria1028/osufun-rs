use super::*;
use crate::{
    lazer::Location,
    preview::recording::{Recording, ghost::Ghost},
};
use std::{io::Write, sync::atomic::AtomicBool};

#[test]
fn sparse_skin_keeps_bilinear_edges_and_clipping() {
    use resvg::tiny_skia::Color;
    let mut sprite = Pixmap::new(261, 257).unwrap();
    for (x, y) in [
        (0, 0),
        (15, 16),
        (48, 47),
        (128, 128),
        (239, 223),
        (260, 256),
    ] {
        let index = 4 * (y * 261 + x);
        sprite.data_mut()[index..index + 4].copy_from_slice(&[173, 95, 0, 180]);
    }
    let mut tile = Tile::image(sprite);
    assert!(tile.islands.is_some());
    assert!(tile.bytes() > tile.bitmap.data().len());
    for (pos, w, h, rotation, mirror) in [
        (P(160., 160.), 261., 257., 0., false),
        (P(164.2, 151.8), 280.3, 244.1, 0., true),
        (P(20.5, 33.3), 632.3, 591.6, 0., false),
        (P(274.5, 310.), 143.9, 182.5, 0., true),
        (P(130.2, 179.), 212.9, 214., 0.25, false),
    ] {
        let mut ink = Ink::new(WHITE, 0.87).rotate(rotation);
        ink.mirror = mirror;
        let mut sparse = Pixmap::new(320, 320).unwrap();
        sparse.fill(Color::from_rgba8(25, 17, 80, 255));
        let mut plain = sparse.clone();
        blit(&mut sparse, &tile, pos, w, h, ink);
        let blocks = tile.islands.take();
        blit(&mut plain, &tile, pos, w, h, ink);
        tile.islands = blocks;
        let delta = sparse
            .data()
            .iter()
            .zip(plain.data())
            .map(|(a, b)| a.abs_diff(*b))
            .max();
        assert_eq!(delta, Some(0), "width={w}");
    }
    tile.bitmap.fill(Color::WHITE);
    assert!(visible_blocks(&tile.bitmap).is_none());
}

#[test]
fn antialiased_annulus_preserves_the_middle_and_clips_at_the_canvas() {
    let mut pixels = Pixmap::new(16, 16).unwrap();
    radial(&mut pixels, P(8.5, 8.5), 4., 1., Ink::new(0xff0000, 1.));
    assert_eq!(pixels.pixel(8, 8).unwrap().alpha(), 0);
    let edge = pixels.pixel(12, 8).unwrap();
    assert_eq!(
        (edge.red(), edge.green(), edge.blue(), edge.alpha()),
        (128, 0, 0, 128)
    );
    radial(&mut pixels, P(-0.25, 0.25), 3., 0., Ink::new(0x00ff00, 0.5));
    assert_eq!(pixels.pixel(0, 0).unwrap().green(), 128);
    assert_eq!(pixels.pixel(15, 15).unwrap().alpha(), 0);
}

#[test]
fn user_skin_bgra_is_premultiplied_once_and_texture_count_is_bounded() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    image::RgbaImage::from_pixel(16, 16, image::Rgba([240, 80, 40, 128]))
        .save(temp.path().join("hitcircle.png"))?;
    let skin = Skin::load(temp.path(), &AtomicBool::new(false))?;
    let frame = skin.frame("hitcircle", 0.).unwrap();
    let tile = skin_tile(frame, WHITE).unwrap();
    assert_eq!(&tile.bitmap.data()[..4], &[120, 40, 20, 128]);
    let tint = skin_tile(frame, 0x00ffff).unwrap();
    assert_eq!(&tint.bitmap.data()[..4], &[0, 40, 20, 128]);
    let mut cache = Cache::default();
    for id in 0..CACHE_COUNT + 8 {
        cache
            .get(Key::Skin(id, WHITE), || skin_tile(frame, WHITE))
            .unwrap();
    }
    assert_eq!(cache.tiles.len(), CACHE_COUNT);
    assert_eq!(cache.bytes, 16 * 16 * 4 * CACHE_COUNT);
    assert!(cache.bytes <= CACHE_BYTES && !cache.tiles.contains_key(&Key::Skin(0, WHITE)));
    Ok(())
}

#[test]
fn offscreen_seek_reuses_slider_tracks_and_draws_the_secondary_cursor() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let path = temp.path().join("sample.osz");
    let map=b"osu file format v14\n[General]\nMode:0\n[Metadata]\nTitle:Test\nArtist:Test\nCreator:Test\nVersion:Sample\n[Difficulty]\nCircleSize:4\nOverallDifficulty:8\nApproachRate:9\nSliderMultiplier:1.0\nSliderTickRate:2\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n100,50,500,1,0\n180,120,800,2,0,L|280:120,2,100\n256,192,2000,8,0,3100\n";
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&path)?);
    zip.start_file("sample.osu", zip::write::SimpleFileOptions::default())?;
    zip.write_all(map)?;
    drop(zip.finish()?);
    let replay = crate::replay::test_osr(&crate::beatmap::md5_hex(map));
    let recording = Recording::load(
        &replay,
        Location::default(),
        Some(&path),
        &AtomicBool::new(false),
    )?;
    let ghost = Ghost {
        data: recording.track.data.clone(),
        relative_flip: (true, false),
        color: 0x00ffff,
        primary: 0xff0088,
        visible: true,
        trail: true,
    };
    let style = super::super::Style::default();
    let mut input = Scene {
        chart: &recording.media.chart,
        track: &recording.track,
        mods: recording.mods,
        ghost: None,
        style: &style,
        pp: None,
        strain: None,
    };
    let mut field = Field::new(640, 480);
    let paint = |field: &mut Field, input: &Scene<'_>, ms| {
        let mut pixels = Pixmap::new(640, 480).unwrap();
        field.paint(&mut pixels, input, ms);
        pixels
    };
    let head = paint(&mut field, &input, 475.);
    assert!(head.pixel(158, 102).unwrap().alpha() > 0);
    let earlier = paint(&mut field, &input, 1000.);
    assert!(
        field
            .cache
            .tiles
            .keys()
            .any(|key| matches!(key, Key::Slider(1, _, _)))
    );
    let spinner = paint(&mut field, &input, 2400.);
    assert!(spinner.pixel(320, 240).unwrap().alpha() > 0);
    let rewind = paint(&mut field, &input, 1000.);
    assert!(earlier.data() == rewind.data());
    let moving = super::super::Style {
        look: super::super::Look {
            snake_in: true,
            snake_out: true,
            slider_light: 16,
            ..Default::default()
        },
        ..style.clone()
    };
    input.style = &moving;
    let out = paint(&mut field, &input, 1570.);
    for ms in [355., 500., 820., 1300., 1470., 1720., 990.] {
        paint(&mut field, &input, ms);
    }
    assert_eq!(out.data(), paint(&mut field, &input, 1570.).data());
    assert!(
        !field
            .cache
            .tiles
            .keys()
            .any(|key| matches!(key, Key::Moving(..)))
    );
    input.style = &style;
    input.ghost = Some(&ghost);
    let compare = paint(&mut field, &input, 1000.);
    assert_ne!(earlier.pixel(376, 208), compare.pixel(376, 208));
    let ended = paint(&mut field, &input, 5100.);
    assert!(ended.data().iter().all(|&v| v == 0));
    Ok(())
}
