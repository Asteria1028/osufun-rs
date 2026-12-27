use super::*;
use crate::preview::{
    Point2,
    recording::judgement::{Event, Grade, Part},
};
use image::{Rgba, RgbaImage};
use std::fmt::Write as _;

fn parse(source: &str, health: &[(f32, f32)]) -> Document {
    let mut doc = Document::default();
    doc.parse(
        source.as_bytes(),
        14,
        &mut Triggers::new(&Beatmap::default(), &Judgements::default(), health),
        &AtomicBool::new(false),
    )
    .unwrap();
    doc
}

fn close(a: f32, b: f32) {
    assert!((a - b).abs() < 0.001, "{a} != {b}");
}

#[test]
fn variables_quoted_paths_and_seekable_transforms() {
    let doc = parse(
        r#"
[Variables]
$dir=Sb\
$dir2=$dirTest,
$fade=F,0
[Events]
Sprite,Foreground,BottomRight,"$dir2 Dot.PNG",320,240
 $fade,100,200,0,1,0
 M,0,100,300,0,50,200,150
 MX,0,200,300,400,600
 S,0,100,,2
 V,0,200,300,3,1,5,3
 R,0,100,300,0,2
 C,0,100,300,0,40,120,200,120,0
 P,0,150,190,H
 P,0,210,,A
"#,
        &[],
    );
    assert!(doc.issues == Issues::default());
    let spec = &doc.sprites[0];
    assert_eq!(spec.name, "sb/test, dot.png");
    assert_eq!(spec.origin, [1., 1.]);
    let time = &spec.timeline;
    let later = time.sample(250.).unwrap();
    close(later.alpha, 0.5);
    close(later.x, 500.);
    close(later.y, 125.);
    close(later.sx, 4.);
    close(later.sy, 2.);
    assert!(later.additive && !later.flip_x);
    let early = time.sample(150.).unwrap();
    close(early.alpha, 0.5);
    close(early.x, 50.);
    close(early.y, 75.);
    close(early.rotation, 0.5);
    close(early.sx, 2.);
    close(early.sy, 2.);
    assert_eq!(early.tint, 0x323c5a);
    assert!(early.flip_x && !early.additive);
    assert!(time.sample(99.).is_none() && time.sample(300.).is_none());
}

#[test]
fn loops_are_evaluated_without_materialising_repetitions() {
    let doc = parse(
        r#"
[Events]
4,0,1,"x.png",320,240
_L,500,1000000
__MX,0,50,150,0,100
__MY,0,50,100,0,200
_F,0,500,610,1
"#,
        &[],
    );
    assert!(doc.issues == Issues::default());
    let time = &doc.sprites[0].timeline;
    close(time.sample(625.).unwrap().x, 75.);
    close(time.sample(650.).unwrap().x, 0.);
    close(time.sample(605.).unwrap().y, 200.);
    close(time.sample(5675.).unwrap().x, 25.);
    assert!(time.sample(499.).is_none());
    assert!(time.sample(100_001_000.).is_none());
}

#[test]
fn hp_layers_filter_samples_and_trigger_windows() {
    let doc = parse(
        r#"
[Events]
5,20,1,"fail.wav",25
Sample,20,Pass,"start.wav",40
Sample,150,Fail,"low.ogg",80
Sample,300,Pass,"back.wav"
Sprite,Foreground,1,"x.png",0,0
 T,Failing,50,300
  MX,0,0,40,0,80
 T,Passing,200,500
  MY,0,0,80,0,160
"#,
        &[
            (0., 1.),
            (100., 0.49),
            (220., 0.1),
            (300., 0.5),
            (600., 0.4),
        ],
    );
    assert!(doc.issues == Issues::default());
    assert_eq!(doc.samples.len(), 3);
    assert_eq!(doc.samples[0].name, "start.wav");
    close(doc.samples[0].volume, 0.4);
    close(doc.samples[1].volume, 0.8);
    close(doc.samples[2].volume, 1.);
    let t = &doc.sprites[0].timeline;
    close(t.sample(110.).unwrap().x, 20.);
    assert!(t.sample(210.).is_none());
    close(t.sample(330.).unwrap().y, 60.);
    assert!(t.sample(610.).is_none());
}

#[test]
fn hitsound_triggers_require_real_hits_and_match_banks() {
    let map = Beatmap::from_bytes(b"osu file format v14\n[HitObjects]\n64,64,200,1,8,1:2:2:80:\n")
        .unwrap();
    let mut j = Judgements::default();
    for (t, result) in [(200., Grade::Great), (350., Grade::Miss), (600., Grade::Ok)] {
        j.events.push(Event {
            frame: 0,
            ms: t,
            object: 0,
            part: Part::Circle,
            result,
            sound: result != Grade::Miss,
            legacy_end_value: false,
            offset_ms: None,
            pos: Point2(0., 0.),
            node: 0,
        });
    }
    let mut tr = Triggers::new(&map, &j, &[]);
    for name in [
        "HitObjectHit",
        "HitSound",
        "HitSoundSoftClap",
        "HitSoundNormalSoftClap2",
        "HitSoundAllSoft",
    ] {
        assert_eq!(&*tr.events(name).unwrap(), &[200., 600.], "{name}");
    }
    for name in [
        "HitSoundNormalClap",
        "HitSoundWhistle",
        "HitSoundDrum",
        "HitSoundSoftClap3",
    ] {
        assert!(tr.events(name).unwrap().is_empty(), "{name}");
    }
    let mut doc = Document::default();
    doc.parse(
        b"[Events]\nSprite,3,1,x.png,0,0\n T,HitSound,250,700\n  S,0,0,80,0,2",
        14,
        &mut tr,
        &AtomicBool::new(false),
    )
    .unwrap();
    let t = &doc.sprites[0].timeline;
    assert!(t.sample(210.).is_none());
    close(t.sample(640.).unwrap().sx, 1.);
}

#[test]
fn malformed_or_unsafe_entries_do_not_break_siblings() {
    let doc = parse(
        r#"
[Events]
Sprite,0,1,"..\bad.png",80,80
 F,0,0,10,1
Animation,0,1,x.png,320,240,8000000,1
 F,0,0,100,1
Sprite,0,1,"ok.png",0,0
 T,Unknown
  V,0,0,1000,10,10
 M,0,0,100,NaN,32
 R,0,0,100,1
Sample,0,0,"C:\bad.wav"
"#,
        &[],
    );
    assert!(doc.issues.commands);
    assert!(doc.samples.is_empty());
    assert_eq!(doc.sprites.len(), 1);
    let pose = doc.sprites[0].timeline.sample(1.).unwrap();
    close(pose.sx, 1.);
    close(pose.x, 0.);
    close(pose.rotation, 1.);
}

#[test]
fn easing_endpoints_and_overshoot() {
    for code in 0..=34 {
        close(timeline::ease(code, 0.), 0.);
        close(timeline::ease(code, 1.), 1.);
        for i in 1..100 {
            assert!(timeline::ease(code, i as f32 / 100.).is_finite());
        }
    }
    close(timeline::ease(3, 0.5), 0.25);
    close(timeline::ease(4, 0.5), 0.75);
    assert!(timeline::ease(29, 0.2) < 0.);
    assert!(timeline::ease(30, 0.8) > 1.);
}

#[test]
fn interval_index_preserves_layer_then_file_order_when_seeking() {
    let mut text = "[Events]\nSprite,0,1,constant.png,0,0\n F,0,-1,99999,1\n".to_owned();
    for i in 0..400 {
        let start = (i * 149) % 919;
        writeln!(
            text,
            "Sprite,{},1,{i}.png,0,0\n F,0,{start},{},1",
            i % 4,
            start + (i % 30)
        )
        .unwrap();
    }
    let mut specs = parse(&text, &[]).sprites;
    specs.sort_by_key(|s| s.layer);
    let expected: Vec<_> = specs
        .iter()
        .map(|s| (s.timeline.first, s.timeline.last))
        .collect();
    let scene = Scene::new(
        specs
            .into_iter()
            .map(|spec| Sprite {
                spec: Arc::new(spec),
                frames: Arc::from([Some(0)]),
            })
            .collect(),
    );
    for ms in [0., 800., 3., 1000., 401., 90., 555., 321., -25.] {
        let brute: Vec<_> = expected
            .iter()
            .enumerate()
            .filter_map(|(i, &(a, b))| (a <= ms && ms <= b).then_some(i))
            .collect();
        assert_eq!(scene.active(ms), brute);
    }
}

fn fixture(cancel: bool) -> Result<Storyboard> {
    let dir = tempfile::tempdir()?;
    let image = dir.path().join("fixture.png");
    RgbaImage::from_pixel(200, 150, Rgba([80, 50, 40, 255])).save(&image)?;
    let pixel = dir.path().join("pixel.png");
    RgbaImage::from_pixel(1, 1, Rgba([255; 4])).save(&pixel)?;
    let osb = dir.path().join("demo.osb");
    std::fs::write(
        &osb,
        r#"[Events]
Animation,0,1,"Sb\frame.png",320,240,2,50,LoopOnce
 F,0,0,1000,0.5
Sprite,Overlay,TopLeft,"Sb/frame0.png",20,10
 R,0,0,1000,0.25
Sprite,Background,Centre,"pixel.png",320,240
 V,0,0,1000,80,16
 C,0,0,1000,127,255,0
 F,0,0,1000,0.25
Sample,400,0,"pong.ogg",75
"#,
    )?;
    let files = HashMap::from([
        ("demo.osb".to_owned(), osb),
        ("sb/frame0.png".to_owned(), image.clone()),
        ("sb/frame1.png".to_owned(), image),
        ("ping.wav".to_owned(), pixel.clone()),
        ("pong.ogg".to_owned(), pixel.clone()),
        ("pixel.png".to_owned(), pixel),
    ]);
    let raw = b"osu file format v14\n[General]\nWidescreenStoryboard:1\n[Events]\nSprite,2,1,sb/frame0.png,320,240\n F,0,0,1000,1\nSample,100,0,ping.wav,100\n";
    Storyboard::load(
        raw,
        &Beatmap::from_bytes(raw)?,
        &mut Reader::Library(&files),
        &Replay::parse(&crate::replay::test_osr("1234567890abcdef1234567890abcdef"))?,
        &Judgements::default(),
        &AtomicBool::new(cancel),
    )
}

#[test]
fn load_merges_external_and_inline_sorts_samples_and_shares_images() {
    let board = fixture(false).unwrap();
    assert!(board.has_visuals() && !board.incomplete());
    assert_eq!(board.images.len(), 3);
    assert_eq!(board.scenes[0].active(400.), [0, 1, 2]);
    assert_eq!(board.scenes[1].active(400.), [0]);
    assert_eq!(
        board.samples().iter().map(|s| s.ms).collect::<Vec<_>>(),
        [100., 400.]
    );
    assert!(fixture(true).is_err());
}

#[test]
fn animation_playback_looping_and_missing_frames_are_seekable() {
    let mut doc = parse(
        "[Events]\nAnimation,0,1,test.png,0,0,3,100,LoopForever\n F,0,100,1000,1",
        &[],
    );
    let mut sprite = Sprite {
        spec: Arc::new(doc.sprites.pop().unwrap()),
        frames: Arc::from([Some(7), None, Some(9)]),
    };
    assert_eq!(sprite.frame(300.), Some(7));
    assert_eq!(sprite.frame(140.), None);
    assert_eq!(sprite.frame(220.), Some(9));
    Arc::get_mut(&mut sprite.spec).unwrap().once = true;
    assert_eq!(sprite.frame(300.), Some(9));
}

#[cfg(feature = "ui-tests")]
#[gpui_kit::test]
fn layered_canvas_paints_alpha_and_releases_transforms(cx: &mut gpui_kit::TestAppContext) {
    use gpui_kit::{
        AppContext, Context, IntoElement, ParentElement, Render, Styled, Window, div, px, size,
        test::TestWindowExt,
    };
    struct View(Arc<Storyboard>);
    impl Render for View {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .child(layer(self.0.clone(), 300., false))
                .child(layer(self.0.clone(), 300., true))
        }
    }
    cx.update(gpui_kit::init);
    let board = Arc::new(fixture(false).unwrap());
    let window = cx.open_window(size(px(960.), px(540.)), |_, _| View(board.clone()));
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(board.transforms.bytes() > 0);
        assert!(window.painted_quads().iter().any(|quad| {
            quad.bounds.size == size(px(90.), px(18.)).scale(window.scale_factor())
        }));
        board.release(cx);
        assert_eq!(board.transforms.bytes(), 0);
    })
    .unwrap();
}

#[test]
fn trigger_restarts_nested_loops_at_its_own_hit_time() {
    let doc = parse(
        r#"
[Events]
Sprite,0,1,loop.png,320,240
  T,Failing,0,900
    L,40,2
      L,10,3
        MX,0,0,20,0,100
      MY,0,10,70,0,120
"#,
        &[(100., 0.3), (500., 0.7), (600., 0.4)],
    );
    assert!(doc.issues == Issues::default());
    let time = &doc.sprites[0].timeline;
    close(time.first, 150.);
    close(time.last, 770.);
    for (ms, x, y) in [
        (665., 75., 30.),
        (205., 75., 110.),
        (210., 0., 0.),
        (270., 100., 120.),
        (165., 75., 30.),
        (735., 25., 50.),
        (150., 0., 0.),
    ] {
        let pose = time.sample(ms).unwrap();
        close(pose.x, x);
        close(pose.y, y);
    }
    for ms in [149., 271., 599., 625., 771.] {
        assert!(time.sample(ms).is_none(), "{ms}");
    }
}

#[test]
fn nested_trigger_uses_each_loop_window_only_once() {
    let doc = parse(
        r#"
[Events]
4,0,1,x.png,320,240
_L,0,2
__F,0,0,200,1
__T,Failing,50,120
___MX,0,0,40,0,160
"#,
        &[(70., 0.2), (145., 0.9), (300., 0.1)],
    );
    assert!(doc.issues == Issues::default());
    let time = &doc.sprites[0].timeline;
    for (ms, x) in [
        (310., 40.),
        (202., 320.),
        (80., 40.),
        (272., 320.),
        (127., 320.),
    ] {
        close(time.sample(ms).unwrap().x, x);
    }
}

#[test]
fn same_trigger_number_cancels_prior_commands_even_after_new_one_ends() {
    let doc = parse(
        r#"
[Events]
Sprite,0,1,x.png,320,240
 T,Failing,0,500,7
  MX,0,0,300,0,300
 T,Passing,0,500,7
  MY,0,0,50,0,100
Sprite,0,1,y.png,320,240
 T,Failing,0,500
  MX,0,0,300,0,300
 T,Passing,0,500
  MY,0,0,50,0,100
"#,
        &[(100., 0.3), (220., 0.8)],
    );
    assert!(doc.issues == Issues::default());
    let grouped = &doc.sprites[0].timeline;
    let independent = &doc.sprites[1].timeline;
    assert!(grouped.sample(275.).is_none());
    close(grouped.sample(170.).unwrap().x, 70.);
    close(grouped.sample(240.).unwrap().x, 320.);
    close(grouped.sample(240.).unwrap().y, 40.);
    close(independent.sample(240.).unwrap().x, 140.);
    close(independent.sample(275.).unwrap().x, 175.);
}

#[test]
fn deep_or_invalid_group_skips_its_body_but_not_siblings() {
    let mut source = "[Events]\nSprite,0,1,x.png,320,240\n".to_owned();
    for i in 1..=128 {
        writeln!(source, "{}L,0,1000000", "_".repeat(i)).unwrap();
    }
    writeln!(source, "{}MX,0,0,100,0,10", "_".repeat(129)).unwrap();
    source.push_str("_L,0,2\n__T,Failing\n___MX,0,0,50,5\n__MY,0,0,50,0,200\n_F,0,0,100,1");
    let doc = parse(&source, &[(0., 0.4)]);
    assert!(doc.issues.limit && doc.issues.commands);
    let pose = doc.sprites[0].timeline.sample(75.).unwrap();
    close(pose.x, 320.);
    close(pose.y, 100.);
}

fn load_fixture(raw: &[u8], files: &HashMap<String, std::path::PathBuf>) -> Result<Storyboard> {
    Storyboard::load(
        raw,
        &Beatmap::from_bytes(raw)?,
        &mut Reader::Library(files),
        &Replay::parse(&crate::replay::test_osr("1234567890abcdef1234567890abcdef"))?,
        &Judgements::default(),
        &AtomicBool::new(false),
    )
}

#[test]
fn fallback_warning_reports_missing_or_damaged_resources() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let bad = dir.path().join("bad.png");
    std::fs::write(&bad, b"broken")?;
    let files = HashMap::from([("bad.png".into(), bad)]);
    let board = load_fixture(
        br#"osu file format v14
[Events]
Sprite,0,1,"missing.png",320,240
 F,0,0,1000,1
Sprite,0,1,"missing.png",100,50
 F,0,0,1000,1
Sprite,0,1,"bad.png",320,240
 F,0,0,1000,1
"#,
        &files,
    )?;
    assert!(board.is_empty());
    assert_eq!(board.issues.missing, 1);
    assert_eq!(board.issues.failed, 1);
    let warning = board.warning().unwrap();
    assert!(warning.contains("谱面背景"));
    assert!(warning.contains("贴图无效") && warning.contains("缺少 1 张贴图"));
    Ok(())
}

#[test]
fn skipped_animation_frames_do_not_advance_the_next_frame() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let image = dir.path().join("frame.png");
    RgbaImage::from_pixel(2, 2, Rgba([1, 2, 3, 255])).save(&image)?;
    let files = HashMap::from([("f1.png".into(), image.clone()), ("f3.png".into(), image)]);
    let board = load_fixture(
        br#"osu file format v14
[Events]
Animation,0,1,f.png,320,240,4,50,LoopForever
 F,0,0,1000,1
Sample,10,0,unavailable.wav
"#,
        &files,
    )?;
    let warning = board.warning().unwrap();
    assert!(warning.contains("缺少 2 张贴图") && warning.contains("缺少 1 个音效"));
    assert!(board.has_visuals() && !warning.contains("回退"));
    assert_eq!(board.images.len(), 2);
    let mut doc = parse(
        "[Events]\nAnimation,0,1,f.png,320,240,4,50,LoopForever\n F,0,0,1000,1",
        &[],
    );
    let spec = doc.sprites.remove(0);
    let mut textures = Textures {
        names: files.keys().cloned().map(|s| (s.clone(), s)).collect(),
        ..Default::default()
    };
    let frames = textures
        .frames(&spec, &mut Reader::Library(&files), &AtomicBool::new(false))?
        .unwrap();
    assert_eq!(&*frames, &[Some(0), Some(0), Some(0), Some(1)]);
    Ok(())
}

#[test]
fn same_layer_appends_the_matching_shared_script_without_drafts() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let external = dir.path().join("main.osb");
    std::fs::write(
        &external,
        b"[General]\nWidescreenStoryboard:1\n[Events]\nSample,100,0,$sample\n",
    )?;
    let unused = dir.path().join("draft.osb");
    std::fs::write(&unused, b"[Events]\nSample,100,0,draft.wav\n")?;
    let raw = b"osu file format v14\n[General]\nWidescreenStoryboard:0\n[Metadata]\nArtist:Test\nTitle:Demo\nCreator:Author\n[Variables]\n$sample=shared.wav\n[Events]\nSample,100,0,local.wav\n";
    let mut files = HashMap::from([
        ("draft.osb".into(), unused.clone()),
        ("test - demo (author).osb".into(), external),
        ("local.wav".into(), unused.clone()),
        ("shared.wav".into(), unused.clone()),
    ]);
    let board = load_fixture(raw, &files)?;
    assert_eq!(board.warning(), None);
    assert!(board.script.widescreen);
    assert_eq!(
        board
            .samples()
            .iter()
            .map(|s| s.name.as_str())
            .collect::<Vec<_>>(),
        ["local.wav", "shared.wav"]
    );
    files.remove("test - demo (author).osb");
    files.insert("second.osb".into(), unused);
    let fallback = load_fixture(raw, &files)?;
    assert_eq!(fallback.samples().len(), 1);
    assert!(fallback.warning().unwrap().contains("未匹配到主文件"));
    Ok(())
}

#[test]
fn animation_phase_and_variable_indentation_reset_on_retrigger() {
    let mut doc = parse(
        r#"
[Variables]
$trigger=_T,Failing
$loop=__L,10,2
$fade=___F,0,0,100,1
[Events]
Animation,0,1,frame.png,320,240,3,50,LoopOnce
$trigger
$loop
$fade
"#,
        &[(100., 0.2), (170., 0.8), (220., 0.2)],
    );
    assert!(doc.issues == Issues::default());
    let sprite = Sprite {
        spec: Arc::new(doc.sprites.remove(0)),
        frames: Arc::from([Some(0), Some(1), Some(2)]),
    };
    for (ms, id) in [(290., 1), (212., 2), (230., 0), (115., 0), (350., 2)] {
        let pose = sprite.spec.timeline.sample(ms).unwrap();
        assert_eq!(sprite.frame(ms - pose.animation_start), Some(id), "{ms}");
    }
    assert!(sprite.spec.timeline.sample(225.).is_none());
}

#[test]
fn legacy_video_tag_with_a_static_image_needs_no_video_warning() {
    let doc = parse("[Events]\n1,0,\"backdrop.JPG\",0,0", &[]);
    assert!(doc.issues == Issues::default());
}

#[test]
fn video_layer_selects_existing_script_with_offsets_and_valid_names() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let osb = dir.path().join("scene.osb");
    std::fs::write(
        &osb,
        br#"[Events]
Video,-150,"movies\outro, 1.mp4",10,-15
Video,0,missing.webm
"#,
    )?;
    // 视频层自行处理字节，这里只测试资源名解析和声明顺序。
    let mut files = HashMap::from([
        ("scene.osb".into(), osb.clone()),
        ("Movies/Outro, 1.MP4".into(), osb.clone()),
        ("main.avi".into(), osb.clone()),
    ]);
    let raw = b"osu file format v14\n[Events]\n1,700,main.avi\n";
    let board = load_fixture(raw, &files)?;
    assert!(!board.is_empty() && !board.has_visuals());
    let video = board.video().unwrap();
    assert_eq!(video.name, "Movies/Outro, 1.MP4");
    assert_eq!((video.ms, video.x, video.y), (-150., 10., -15.));
    assert_eq!(board.warning(), None);
    files.remove("Movies/Outro, 1.MP4");
    let board = load_fixture(raw, &files)?;
    assert_eq!(board.video().unwrap().name, "main.avi");
    files.remove("main.avi");
    let board = load_fixture(raw, &files)?;
    assert_eq!(board.video().unwrap().name, "missing.webm");
    assert_eq!(board.warning(), None);
    let blocked = load_fixture(
        br#"osu file format v14
[Events]
1,0,"C:\x.mp4"
Video,0,"../video.avi"
Video,NaN,bad.mp4
1,0,bg.jpg
"#,
        &HashMap::new(),
    )?;
    assert!(blocked.is_empty() && blocked.video().is_none());
    assert!(blocked.issues.commands);
    Ok(())
}

fn skin_fixture() -> Result<(Skin, Storyboard)> {
    let dir = tempfile::tempdir()?;
    for (name, w, h) in [
        ("hitcircle@2x.png", 30, 16),
        ("sliderb0.png", 40, 30),
        ("sliderb1.png", 41, 27),
        ("default-3.png", 3, 5),
    ] {
        RgbaImage::from_pixel(w, h, Rgba([1, 2, 3, 255])).save(dir.path().join(name))?;
    }
    let cancel = AtomicBool::new(false);
    let skin = Skin::load(dir.path(), &cancel)?;
    let ordinary = dir.path().join("normal.png");
    RgbaImage::from_pixel(4, 3, Rgba([200, 9, 32, 255])).save(&ordinary)?;
    let files = HashMap::from([
        ("hitcircle.png".into(), ordinary.clone()),
        ("other.png".into(), ordinary),
    ]);
    let raw = br#"osu file format v14
[General]
UseSkinSprites:1
[Events]
Sprite,0,1,"hitcircle.png",320,240
 F,0,0,900,1
Animation,0,1,sliderb.png,320,240,5,70,LoopForever
 F,0,0,900,1
Sprite,0,1,"default-3.png",320,240
 F,0,0,900,1
Sprite,0,1,"other.png",320,240
 F,0,0,900,1
"#;
    let board = Storyboard::load_with_skin(
        raw,
        &Beatmap::from_bytes(raw)?,
        &mut Reader::Library(&files),
        &Replay::parse(&crate::replay::test_osr("1234567890abcdef1234567890abcdef"))?,
        &Judgements::default(),
        Some(&skin),
        &cancel,
    )?;
    let own = load_fixture(raw, &files)?;
    assert_eq!(own.images[0].size, [4., 3.]);
    assert!(own.incomplete());
    Ok((skin, board))
}

#[test]
fn skin_sprites_reuse_selected_atlas_and_logical_size_with_map_fallback() -> Result<()> {
    let (skin, board) = skin_fixture()?;
    assert_eq!(board.warning(), None);
    assert_eq!(board.images.len(), 5);
    assert!(board.images[..4].iter().all(|t| t.borrowed));
    assert!(!board.images[4].borrowed);
    assert_eq!(board.images[0].size, [15., 8.]);
    assert_eq!(board.images[2].size, [41., 27.]);
    assert_eq!(board.images[3].size, [3., 5.]);
    assert_eq!(board.images[4].size, [4., 3.]);
    let (borrowed, _, _) = skin.storyboard_frames("hitcircle").unwrap().next().unwrap();
    assert!(Arc::ptr_eq(&board.images[0].image, &borrowed));
    Ok(())
}

#[cfg(feature = "ui-tests")]
#[gpui_kit::test]
fn releasing_skin_and_board_multiple_times_is_safe(cx: &mut gpui_kit::TestAppContext) {
    let (skin, board) = skin_fixture().unwrap();
    cx.update(|cx| {
        board.release(cx);
        skin.release(cx);
        board.release(cx);
        skin.release(cx);
        assert_eq!(board.transforms.bytes(), 0);
    });
}

#[cfg(feature = "ui-tests")]
#[gpui_kit::test]
fn animated_tint_reuses_two_endpoints_across_seeks(cx: &mut gpui_kit::TestAppContext) {
    use gpui_kit::{
        AppContext, Context, IntoElement, Render, Window, px, size, test::TestWindowExt,
    };
    struct View(Arc<Storyboard>, f32);
    impl Render for View {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            layer(self.0.clone(), self.1, false)
        }
    }
    cx.update(gpui_kit::init);
    let dir = tempfile::tempdir().unwrap();
    let photo = dir.path().join("photo.png");
    RgbaImage::from_fn(400, 200, |x, y| Rgba([(x % 256) as u8, y as u8, 75, 255]))
        .save(&photo)
        .unwrap();
    let files = HashMap::from([("photo.png".into(), photo)]);
    let raw = br#"osu file format v14
[Events]
Sprite,0,1,photo.png,320,240
 C,0,0,1000,128,200,255,100,80,255
 F,0,0,1000,0.2,0.9
"#;
    let board = Arc::new(load_fixture(raw, &files).unwrap());
    for ms in [250., 750., 511., 16.] {
        let window = cx.open_window(size(px(960.), px(540.)), |_, _| View(board.clone(), ms));
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(board.transforms.bytes(), 2 * 400 * 200 * 4);
        })
        .unwrap();
    }
    cx.update(|cx| board.release(cx));
}
