use super::*;

#[test]
fn long_hud_animation_reuses_frames_and_keeps_its_period() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    std::fs::write(root.join("skin.ini"), "[General]\nAnimationFramerate:60").unwrap();
    std::fs::write(root.join("scorebar-bg.png"), png(32, 8)).unwrap();
    std::fs::write(root.join("scorebar-bg@2x.png"), png(96, 16)).unwrap();
    let repeat = png(7, 3);
    let last = png(6, 3);
    for i in 0..150 {
        std::fs::write(
            root.join(format!("scorebar-colour-{i}.png")),
            if i == 149 { &last } else { &repeat },
        )
        .unwrap();
    }
    let skin = Skin::load(root, &AtomicBool::new(false)).unwrap();
    assert_eq!(skin.frame("scorebar-bg", 0.).unwrap().width, 48.);
    let at = |ms| skin.frame("scorebar-colour", ms).unwrap();
    assert!(Arc::ptr_eq(&at(0.).image, &at(2400.).image));
    assert_eq!(at(2495.).width, 6.);
    assert_eq!(at(2501.).width, 7.);
}

#[test]
fn only_full_screen_layouts_constrain_the_playfield() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let load = || {
        Skin::load(root, &AtomicBool::new(false))
            .unwrap()
            .frame_width
    };
    let bg = root.join("scorebar-bg.png");
    let layout = root.join("MainHUDComponents.json");
    std::fs::write(
        &layout,
        br#"[{"Type":"LegacyHealthDisplay","Anchor":9,"Origin":9}]"#,
    )
    .unwrap();
    std::fs::write(&bg, png(1366, 80)).unwrap();
    assert_eq!(load(), None);
    image::RgbaImage::new(1366, 786).save(&bg).unwrap();
    assert_eq!(load(), None);
    std::fs::write(&bg, png(1366, 786)).unwrap();
    assert_eq!(load(), Some(1366.));
    std::fs::write(
        layout,
        br#"[{"Type":"LegacyHealthDisplay","Position":{"x":35,"y":0}}]"#,
    )
    .unwrap();
    assert_eq!(load(), None);
}

#[test]
fn slider_uses_cover_only_from_the_selected_base_layer() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let cancel = AtomicBool::new(false);
    for name in ["hitcircle", "hitcircleoverlay", "sliderstartcircleoverlay"] {
        std::fs::write(root.join(format!("{name}.png")), png(16, 16)).unwrap();
    }
    image::RgbaImage::new(400, 400)
        .save(root.join("sliderendcircle@2x.png"))
        .unwrap();
    let skin = Skin::load(root, &cancel).unwrap();
    let (base, cover) = CirclePart::Tail.layers(Some(&skin));
    let tail = skin.frame(base, 0.).unwrap();
    assert_eq!((tail.width, tail.height), (200., 200.));
    assert_eq!(tail.image.as_bytes(0).unwrap(), &[0, 0, 0, 0]);
    assert!(skin.frame(cover, 0.).is_none());
    assert_eq!(
        CirclePart::Head.layers(Some(&skin)),
        ("hitcircle", "hitcircleoverlay")
    );
    assert_eq!(
        CirclePart::Tail.layers(None),
        ("hitcircle", "hitcircleoverlay")
    );
    std::fs::write(root.join("sliderendcircleoverlay.png"), png(24, 24)).unwrap();
    let skin = Skin::load(root, &cancel).unwrap();
    let (_, cover) = CirclePart::Tail.layers(Some(&skin));
    assert_eq!(skin.frame(cover, 0.).unwrap().width, 24.);
}

#[test]
fn refuses_paths_outside_skin() {
    for name in [
        "C:\\outside.png",
        "/outside.png",
        "../outside.png",
        "path\\..\\file",
    ] {
        assert!(files::normalized(name).is_none());
    }
}

fn png(w: u32, h: u32) -> Vec<u8> {
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(w, h, image::Rgba([23, 42, 99, 190]))
        .write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap();
    bytes.into_inner()
}

#[test]
fn wrapped_archive_uses_custom_font_retina_frames_and_samples() {
    use std::io::Write;
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("wrapped.osk");
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
    let ini = r#"[General]
Name: 测试皮肤
Version: latest
CursorRotate: 0
CursorCentre: 0
CursorExpand: 0
LayeredHitSounds: 0
AnimationFramerate: 5
HitCircleOverlayAboveNumer: 0
[Colours]
Combo4: 11,12,13
Combo2: 4,5,6
Combo1: 1,2,3 // ignored comment
Combo3: 500,1,2
SliderTrackOverride: 4,5,6
SliderBorder: 70,80,90
[Fonts]
HitCirclePrefix: font\Numbers
HitCircleOverlap: 1
[Mania]
Name: 不生效
"#;
    for (name, bytes) in [
        ("Wrapper/SKIN.INI", ini.as_bytes().to_vec()),
        ("Wrapper/hitcircle.png", png(1, 1)),
        ("Wrapper/HitCircle@2X.PNG", png(12, 16)),
        ("Wrapper/HitCircleOverlay-0.png", png(4, 3)),
        ("Wrapper/HitCircleOverlay-1.png", png(2, 3)),
        ("Wrapper/FONT/Numbers-1.png", png(3, 8)),
        ("Wrapper/sliderb0.png", png(4, 1)),
        ("Wrapper/sliderb1.png", png(6, 1)),
        ("Wrapper/HIT100-0.png", png(8, 9)),
        ("Wrapper/HIT100-1.png", png(4, 9)),
        ("Wrapper/normal-hitclap.WAV", vec![1, 2, 3]),
        ("../hit0.png", png(3, 3)),
        ("Wrapper/../cursor.png", png(1, 1)),
    ] {
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(&bytes).unwrap();
    }
    zip.finish().unwrap();
    let mut skin = Skin::load(&path, &AtomicBool::new(false)).unwrap();
    assert_eq!(skin.name, "测试皮肤");
    assert!(!skin.settings.legacy);
    assert!(
        !skin.settings.cursor_rotate
            && !skin.settings.cursor_expand
            && !skin.settings.cursor_center
    );
    assert!(!skin.settings.overlay_above);
    assert_eq!(skin.settings.slider_track, Some(0x040506));
    assert_eq!(skin.settings.slider_border, Some(0x46505a));
    assert_eq!(skin.color(0), Some(0x040506));
    assert_eq!(skin.color(1), Some(0x0b0c0d));
    assert_eq!(skin.color(2), Some(0x010203));
    assert!(!skin.layered_hitsounds());
    assert_eq!(skin.sample("normal-hitclap").unwrap().as_slice(), [1, 2, 3]);
    assert_eq!(
        skin.sample("NORMAL-HITCLAP.wav").unwrap().as_slice(),
        [1, 2, 3]
    );
    let before = skin.bytes();
    let raw = Arc::downgrade(&skin.sample("normal-hitclap").unwrap());
    skin.discard_samples();
    assert!(raw.upgrade().is_none());
    assert_eq!(skin.bytes(), before - 3);
    let main = skin.frame("hitcircle", 0.).unwrap();
    assert_eq!((main.width, main.height), (6., 8.));
    assert_eq!(&main.image.as_bytes(0).unwrap()[..4], &[99, 42, 23, 190]);
    assert_eq!(skin.frame("hitcircleoverlay", 199.).unwrap().width, 4.);
    assert_eq!(skin.frame("hitcircleoverlay", 200.).unwrap().width, 2.);
    assert_eq!(skin.frame("hitcircleoverlay", 400.).unwrap().width, 4.);
    assert_eq!(skin.frame("sliderb", 200.).unwrap().width, 6.);
    assert_eq!(skin.frame("hit100", 400.).unwrap().width, 4.);
    assert_eq!(skin.font(Typeface::Circle).measure("111"), Some((7., 8.)));
    assert!(skin.font(Typeface::Circle).measure("12").is_none());
    assert!(skin.frame("cursor", 0.).is_none());
    assert!(skin.frame("hit0", 0.).is_none());
    assert_eq!(std::fs::read_dir(temp.path()).unwrap().count(), 1);
}

#[test]
fn directory_and_lazer_resolve_case_and_recover_from_broken_hd_file() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path();
    let ini = "[General]\r\nName: 測試\r\nSliderBallFlip: 0";
    let utf16 = std::iter::once(0xfeff)
        .chain(ini.encode_utf16())
        .flat_map(u16::to_le_bytes)
        .collect::<Vec<_>>();
    std::fs::write(path.join("Skin.ini"), utf16).unwrap();
    std::fs::write(path.join("cursor@2x.png"), b"corrupt").unwrap();
    let image = path.join("cUrSoR.png");
    std::fs::write(&image, png(7, 5)).unwrap();
    let cancel = AtomicBool::new(false);
    let skin = Skin::load(path, &cancel).unwrap();
    assert_eq!(skin.name, "測試");
    assert!(!skin.settings.ball_flip);
    assert!(skin.layered_hitsounds());
    assert_eq!(skin.frame("cursor", 100.).unwrap().width, 7.);
    assert_eq!(skin.bytes(), 7 * 5 * 4);
    let files = HashMap::from([("score-1.png".to_owned(), image)]);
    let skin = Skin::from_library(&files, &cancel).unwrap();
    assert_eq!(skin.font(Typeface::Combo).measure("1"), Some((7., 5.)));
    assert_eq!(skin.font(Typeface::Score).measure("1"), Some((7., 5.)));
    assert_eq!(skin.bytes(), 7 * 5 * 4, "相同前缀共享贴图");
}

#[test]
fn invalid_files_limits_and_cancellation() {
    fn check_thread_safe<T: Send + Sync>() {}
    check_thread_safe::<Skin>();
    check_thread_safe::<Transforms>();
    let temp = tempfile::tempdir().unwrap();
    let cancel = AtomicBool::new(false);
    let path = temp.path();
    assert!(Skin::load(path, &cancel).is_err());
    std::fs::write(path.join("skin.ini"), "[Colours]\nCombo1: 12,34,56\n").unwrap();
    let skin = Skin::load(path, &cancel).unwrap();
    assert_eq!(skin.color(17), Some(0x0c2238));
    assert!(Skin::load(path, &AtomicBool::new(true)).is_err());
    assert!(sprite::decode(&png(1, 5), 4).is_err());
    assert!(sprite::decode(&png(4097, 1), 8000).is_err());
    assert!(sprite::decode(&[3, 4, 5], 4096).is_err());
    let local = path.join("voice.dat");
    std::fs::File::create(&local)
        .unwrap()
        .set_len(4 * MIB as u64)
        .unwrap();
    let files = [
        "normal-hitnormal.wav",
        "normal-hitwhistle.wav",
        "normal-hitclap.ogg",
        "soft-hitnormal.mp3",
        "soft-sliderwhistle.ogg",
    ]
    .into_iter()
    .map(|k| (k.to_owned(), local.clone()))
    .collect();
    let skin = Skin::from_library(&files, &cancel).unwrap();
    assert_eq!(skin.bytes(), SAMPLE_BYTES);
    assert!(skin.sample("soft-sliderwhistle").is_none());
}

#[cfg(feature = "ui-tests")]
#[gpui_kit::test]
fn seek_repaint_release_and_show_again(cx: &mut gpui_kit::TestAppContext) {
    use crate::{
        lazer::Location,
        preferences::{ReplayOptions, ReplaySkin},
        preview::{Player, recording::Recording},
    };
    use gpui_kit::{AppContext, Context, IntoElement, Render, base::Root, px, test::TestWindowExt};
    use std::io::Write;

    struct View(Player, f32);
    impl Render for View {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            let rec = self.0.replay.as_ref().unwrap();
            crate::playfield::replay_field(
                self.0.media.chart.clone(),
                rec.data.sample(self.1),
                self.0.mods,
                rec,
                None,
            )
        }
    }

    // 只使用无音频的临时谱面、程序生成的纯色矩形和合成输入帧。
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("preview.osz");
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
    let map = b"osu file format v14\n[General]\nMode:0\n[Metadata]\nTitle:Test\nArtist:Test\nCreator:Test\nVersion:Sample\n[Difficulty]\nCircleSize:4\nOverallDifficulty:8\nApproachRate:9\nSliderMultiplier:1.0\nSliderTickRate:2\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n100,50,500,1,0\n180,120,800,2,0,L|280:120,2,100\n256,192,2000,8,0,3100\n";
    zip.start_file("1.osu", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(map).unwrap();
    zip.finish().unwrap();
    let pixels = png(8, 4);
    for name in ELEMENTS {
        std::fs::write(temp.path().join(format!("{name}.png")), &pixels).unwrap();
    }
    for glyph in [
        "0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "dot", "percent", "x",
    ] {
        std::fs::write(temp.path().join(format!("score-{glyph}.png")), &pixels).unwrap();
    }
    let layout = serde_json::json!({"Version":1,"DrawableInfo":{
        "global":[
            {"Type":"LegacyScoreCounter","Anchor":33,"Origin":33},
            {"Type":"LegacyAccuracyCounter","Anchor":33,"Origin":33,"Position":{"y":65}},
            {"Type":"LegacySongProgress","Anchor":33,"Origin":34,"Position":{"x":-120,"y":86}},
            {"Type":"LegacyHealthDisplay"},
            {"Type":"BarHitErrorMeter","Anchor":20,"Origin":10,"Rotation":-90}
        ],
        "osu":[
            {"Type":"LegacyDefaultComboCounter","Anchor":12,"Origin":12},
            {"Type":"LegacyKeyCounterDisplay","Anchor":34,"Origin":33,"Position":{"y":-64}},
            {"Type":"DefaultJudgementCounter","Anchor":10,"Origin":10},
            {"Type":"UnstableRateCounter","Anchor":17,"Origin":17},
            {"Type":"ClicksPerSecondCounter","Anchor":18,"Origin":18}
        ]
    }});
    std::fs::write(
        temp.path().join("MainHUDComponents.json"),
        layout.to_string(),
    )
    .unwrap();
    let replay = crate::replay::test_osr(&crate::beatmap::md5_hex(map));
    let opts = ReplayOptions {
        skin: ReplaySkin::File(temp.path().into()),
        ..Default::default()
    };
    let player = Recording::with_options(
        &replay,
        Location::default(),
        Some(&path),
        opts,
        &AtomicBool::new(false),
    )
    .unwrap()
    .into_player(true, false);
    let skin = player.replay.as_ref().unwrap().skin.clone().unwrap();
    assert!(skin.has_hud());
    assert_eq!(skin.hud.len(), 10);
    let original = skin.bytes();
    cx.update(gpui_kit::init);
    let mut content = None;
    let handle = cx.open_window(size(px(800.), px(600.)), |window, cx| {
        let view = cx.new(|_| View(player, 480.));
        content = Some(view.clone());
        Root::new(view, window, cx)
    });
    let content = content.unwrap();
    for (ms, hud) in [
        (500., true),
        (820., true),
        (1250., true),
        (1450., true),
        (2140., true),
        (3100., true),
        (5000., true),
        (540., false),
    ] {
        cx.update_window(handle.into(), |_, window, cx| {
            content.update(cx, |view, cx| {
                view.1 = ms;
                view.0.replay.as_mut().unwrap().options.skin_hud = hud;
                cx.notify();
            });
            window.render_frame(cx);
        })
        .unwrap();
        assert!(skin.bytes() > original && skin.bytes() <= original + TRANSFORM_BYTES);
        cx.update(|cx| {
            skin.release(cx);
            skin.release(cx);
        });
        assert_eq!(skin.bytes(), original);
    }
}

#[test]
fn texture_budget_preserves_layout_and_skips_alternative_assets() {
    let root = tempfile::tempdir().unwrap();
    let small = root.path().join("small");
    let large = root.path().join("large");
    std::fs::write(&small, png(6, 4)).unwrap();
    std::fs::write(&large, png(800, 200)).unwrap();
    let mut files = HashMap::from([
        ("spinner-circle.png".to_owned(), small.clone()),
        ("spinner-middle.png".to_owned(), large.clone()),
        ("scorebar-marker.png".to_owned(), small.clone()),
        ("scorebar-ki.png".to_owned(), large.clone()),
        ("comboburst-0.png".to_owned(), small.clone()),
        ("comboburst-1.png".to_owned(), large.clone()),
        ("sliderb0.png".to_owned(), small.clone()),
        ("sliderb-nd.png".to_owned(), large.clone()),
    ]);
    for index in 0..4 {
        files.insert(format!("scorebar-colour-{index}@2x.png"), large.clone());
    }
    let skin = Skin::from_library(&files, &AtomicBool::new(false)).unwrap();
    assert!(!skin.images.contains_key("spinner-middle"));
    assert!(!skin.images.contains_key("sliderb-nd"));
    assert!(!skin.images.contains_key("scorebar-ki"));
    assert_eq!(skin.burst(2, 50).unwrap().width, 6.);
    assert_eq!(skin.burst(3, 80).unwrap().width, 800.);
    let frames = &skin.images["scorebar-colour"];
    assert_eq!(frames.len(), 4);
    for frame in frames {
        assert_eq!((frame.width, frame.height), (400., 100.));
        assert!(frame.image.as_bytes(0).unwrap().len() <= element_budget("scorebar-colour"));
    }
    assert!(skin.bytes() <= IMAGE_BYTES);
}

#[test]
fn hud_only_skin_and_invalid_metadata_fallback() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("nested");
    std::fs::create_dir(&path).unwrap();
    std::fs::create_dir(path.join("Extras")).unwrap();
    std::fs::write(path.join("Extras/skin.ini"), "[General]\nName: unused").unwrap();
    std::fs::write(
        path.join("SkinInfo.json"),
        br#"{"Name":"Local HUD","Creator":"example"}"#,
    )
    .unwrap();
    let layout = path.join("MainHUDComponents.json");
    std::fs::write(&layout, br#"{"Version":1,"DrawableInfo":{"global":[{"Type":"LegacyAccuracyCounter"}],"osu":[{"Type":"LegacyDefaultComboCounter"}]}}"#).unwrap();
    let cancel = AtomicBool::new(false);
    let skin = Skin::load(root.path(), &cancel).unwrap();
    assert!(skin.has_hud());
    assert_eq!(skin.name, "Local HUD");
    assert_eq!(skin.hud.len(), 2);
    std::fs::write(path.join("hitcircle.png"), png(5, 7)).unwrap();
    std::fs::write(path.join("inputoverlay-key.png"), png(1, 1)).unwrap();
    std::fs::write(&layout, b"not json").unwrap();
    let skin = Skin::load(root.path(), &cancel).unwrap();
    assert!(!skin.has_hud());
    assert!(skin.frame("inputoverlay-key", 0.).is_none());
    assert_eq!(skin.bytes(), 5 * 7 * 4);
}
