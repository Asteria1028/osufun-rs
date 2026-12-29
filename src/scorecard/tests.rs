use super::*;
use crate::profile::{Judgments, Map, Song};
use std::fs;

fn example() -> (Vec<Play>, Analysis) {
    let mut first = Play {
        rank: "A".into(),
        ended_at: "2026-12-24T16:28:00+08:00".into(),
        accuracy: 0.9718,
        passed: true,
        pp: Some(328.62),
        max_combo: 1228,
        total_score: 927_830,
        mods: vec![
            serde_json::json!({"acronym": "HD"}),
            serde_json::json!({"acronym": "DT"}),
        ],
        beatmapset: Song {
            title: "Clouds over the Railway".into(),
            artist: "夜明け / 彩色の空".into(),
            creator: "Skyline".into(),
            ..Song::default()
        },
        beatmap: Map {
            id: 24680,
            version: "山间夏日  •  Insane".into(),
            difficulty_rating: 5.2,
            bpm: 154.,
            total_length: 297,
            ..Map::default()
        },
        statistics: Judgments {
            great: 1386,
            ok: 45,
            meh: 3,
            miss: 1,
            ..Judgments::default()
        },
        ..Play::default()
    };
    let mut rows = vec![first.clone()];
    for n in 0..7 {
        first.rank = ["S", "XH", "S", "A", "B", "C", "F"][n].into();
        first.passed = first.rank != "F";
        first.max_combo = 1624 - 50 * n as u32;
        first.total_score = 977_443 - 8500 * n as u64;
        first.accuracy = 0.9874 - 0.03 * n as f64;
        first.pp = Some(415.3 - 18. * n as f64);
        first.statistics.miss = n as u32;
        first.ended_at = format!("2026-12-24T14:2{n}:00+08:00");
        rows.push(first.clone());
    }
    let analysis = Analysis {
        pp: 328.62,
        fc: 475.43,
        perfect: 539.99,
        rate: 1.5,
        stars: 7.32,
        max_combo: 1721,
        stats: [4., 9.6, 9.8, 6.],
        density: (0..96u32).map(|i| (i % 9) + (i * 5 % 7) + i % 21).collect(),
        ..Analysis::default()
    };
    (rows, analysis)
}

fn card<'a>(plays: &'a [Play], a: &'a Analysis) -> Card<'a> {
    Card {
        cache: None,
        template: Template::Detailed,
        palette: Palette::Auto,
        layout: Layout::Standard,
        play: &plays[0],
        analysis: Some(a),
        username: "Summer 夜",
        avatar: None,
        background: None,
        anonymous: false,
        best_rank: Some(9),
        compare: Some(&plays[1]),
        compare_estimate: None,
        daily: plays,
    }
}

#[test]
fn texts_are_bounded_escaped_and_do_not_open_paths() -> Result<()> {
    let (mut plays, a) = example();
    plays[0].beatmapset.title = format!(
        "</text><image href='file:///bad.svg'/>&\0{}",
        "日本語中文".repeat(500)
    );
    let mut c = card(&plays, &a);
    let opts = usvg::Options::default();
    for template in Template::ALL {
        c.template = template;
        let svg = layout::compose(&c, false)?;
        assert!(svg.len() < 32_768);
        assert!(!svg.contains("<image") && !svg.contains('\0'));
        assert!(!svg.contains("file:///") || svg.contains("&lt;"));
        usvg::Tree::from_str(&svg, &opts, &usvg::Resolvers::default())?;
    }
    Ok(())
}

#[test]
fn every_layout_and_palette_preserves_content_and_identity_controls() -> Result<()> {
    let (plays, a) = example();
    let mut card = card(&plays, &a);
    card.anonymous = true;
    for palette in Palette::ALL {
        card.palette = palette;
        for template in Template::ALL {
            card.template = template;
            for layout in Layout::ALL {
                card.layout = layout;
                let svg = layout::compose(&card, false)?;
                assert!(svg.contains("匿名玩家") && !svg.contains(card.username));
                assert_eq!(svg.contains("matrix(-1 0 0 1"), layout == Layout::Mirrored);
                assert_eq!(svg.matches("<g").count(), svg.matches("</g>").count());
                if template != Template::Daily {
                    assert!(svg.contains("Clouds over the Railway"));
                }
            }
        }
    }
    Ok(())
}

#[test]
fn privacy_skips_the_player_and_avatar_and_writes_an_opaque_png() -> Result<()> {
    let Some(resolvers) = art::resolvers() else {
        return Ok(());
    };
    assert!(std::ptr::eq(resolvers.font, art::resolvers().unwrap().font));
    let (plays, a) = example();
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("avatar.png");
    image::RgbaImage::from_pixel(20, 20, image::Rgba([19, 222, 99, 255])).save(&path)?;
    let mut c = card(&plays, &a);
    c.avatar = Some(&path);
    c.anonymous = true;
    assert!(!layout::compose(&c, false)?.contains(c.username));
    let output = preview(&c, true)?;
    let small = output.thumbnail;
    assert!(!output.has_background);
    assert_eq!(small.dimensions(), (800, 450));
    assert!(small.pixels().all(|p| p[3] == 255));
    let image = image::load_from_memory(&output.png)?.into_rgba8();
    assert!(output.original.as_ref() == Some(&image));
    assert_eq!(image.dimensions(), (WIDTH, HEIGHT));
    let (x, y, _) = art::AVATAR;
    assert_ne!(image.get_pixel(x, y).0, [19, 222, 99, 255]);
    assert!(image.pixels().all(|p| p[3] == 255));
    for (x, y) in [(0, 0), (34, 291), (721, 67), (790, 432)] {
        for i in 0..3 {
            let sum = [(0, 0), (0, 1), (1, 0), (1, 1)]
                .iter()
                .map(|&(dx, dy)| u16::from(image.get_pixel(x * 2 + dx, y * 2 + dy)[i]))
                .sum::<u16>();
            assert_eq!(small.get_pixel(x, y)[i], ((sum + 2) / 4) as u8);
        }
    }
    let mut pixels = Pixmap::new(WIDTH, HEIGHT).unwrap();
    art::avatar(&mut pixels, Some(&path), None);
    let offset = (y * WIDTH + x) as usize * 4;
    assert_eq!(&pixels.data()[offset..offset + 3], &[19, 222, 99]);
    Ok(())
}

#[test]
fn comparison_uses_recorded_pp_before_an_explicit_estimate() -> Result<()> {
    let (mut rows, analysis) = example();
    let mut c = card(&rows, &analysis);
    c.template = Template::Compare;
    c.compare_estimate = Some(432.1);
    assert!(!layout::compose(&c, false)?.contains("432.1"));
    rows[1].pp = None;
    let mut c = card(&rows, &analysis);
    c.template = Template::Compare;
    c.compare_estimate = Some(432.1);
    assert!(layout::compose(&c, false)?.contains("≈432.1 PP"));
    assert_eq!(rows[1].pp, None);
    Ok(())
}

#[test]
fn long_titles_density_and_background_keep_their_meaning() -> Result<()> {
    let (mut plays, mut analysis) = example();
    plays[0].beatmapset.title = "雨の中で星を探して & Watching the evening sky <Overture>".into();
    let mut c = card(&plays, &analysis);
    let svg = layout::compose(&c, false)?;
    assert!(svg.contains("雨の中で星を探して") && svg.contains("Watching"));
    assert!(svg.contains("&amp;") && !svg.contains("&amp;amp;"));
    assert!(svg.contains("物件密度") && svg.contains("<polyline"));
    // 自选照片不添加插画。汇总和对比也不使用单张谱面的密度图。
    assert!(svg.contains("harbour") && !layout::compose(&c, true)?.contains("harbour"));
    for template in [Template::Compare, Template::Daily] {
        c.template = template;
        assert!(!layout::compose(&c, false)?.contains("物件密度"));
    }
    analysis.density.fill(0);
    assert!(!layout::compose(&card(&plays, &analysis), false)?.contains("物件密度"));
    Ok(())
}

#[test]
fn score_types_and_summary_follow_the_selected_mode() -> Result<()> {
    let (mut plays, a) = example();
    for (mode, marker) in [(0, "300"), (1, "良"), (2, "漏滴"), (3, "MAX")] {
        for p in &mut plays {
            p.ruleset_id = mode;
        }
        let mut c = card(&plays, &a);
        assert!(layout::compose(&c, false)?.contains(marker));
        c.template = Template::Daily;
        let svg = layout::compose(&c, false)?;
        assert!(svg.contains("8 次游玩") && svg.contains("通过 7 次") && svg.contains("415.3"));
    }
    Ok(())
}

#[test]
fn daily_summary_distinguishes_missing_and_partial_pp() -> Result<()> {
    let (mut plays, a) = example();
    for p in &mut plays {
        p.pp = None;
        p.total_score = 654321;
    }
    let render = |rows: &[Play]| {
        let mut c = card(rows, &a);
        c.template = Template::Daily;
        layout::compose(&c, false)
    };
    let svg = render(&plays)?;
    assert!(svg.contains("最高得分") && svg.contains("654,321"));
    plays[0].pp = Some(123.);
    let partial = render(&plays)?;
    assert!(partial.contains("已知最高 PP") && partial.contains("123.0"));
    for p in &mut plays {
        p.pp = Some(if p.passed { 325.1 } else { 912.3 });
    }
    let complete = render(&plays)?;
    assert!(
        complete.contains("最高单曲 PP")
            && complete.contains("325.1")
            && !complete.contains("912.3")
    );
    Ok(())
}

#[test]
fn missing_data_and_oversized_assets_are_not_fabricated() -> Result<()> {
    let (plays, a) = example();
    let mut c = card(&plays, &a);
    c.analysis = None;
    c.best_rank = None;
    c.compare = None;
    c.daily = &[];
    for template in [
        Template::Compare,
        Template::Daily,
        Template::Fc,
        Template::Best,
    ] {
        c.template = template;
        assert!(layout::compose(&c, false).is_err());
    }
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("huge.png");
    fs::File::create(&path)?.set_len(17 * 1024 * 1024)?;
    let mut pixels = Pixmap::new(WIDTH, HEIGHT).unwrap();
    assert!(!art::background(&mut pixels, Some(&path), None));
    assert!(pixels.data().iter().all(|&v| v == 0));
    image::RgbaImage::from_pixel(8193, 1, image::Rgba([255; 4])).save(&path)?;
    assert!(!art::background(&mut pixels, Some(&path), None));
    assert_eq!(&pixels.data()[..4], &[0; 4]);
    Ok(())
}

#[test]
#[ignore = "使用虚拟成绩在 target/scorecard-preview 下生成六种模板和浅色长标题样图"]
fn local_gallery() -> Result<()> {
    let (mut plays, a) = example();
    let dir = Path::new("target/scorecard-preview");
    fs::create_dir_all(dir)?;
    let mut c = card(&plays, &a);
    for template in Template::ALL {
        c.template = template;
        let start = std::time::Instant::now();
        fs::write(dir.join(format!("{template:?}.png")), render(&c)?)?;
        println!("{template:?} {:?}", start.elapsed());
    }
    // 近白色底图、六档判定和超长标题更容易暴露对比度不足或文字越界。
    let temp = tempfile::tempdir()?;
    let bg = temp.path().join("light.png");
    image::RgbaImage::from_pixel(64, 64, image::Rgba([255; 4])).save(&bg)?;
    plays[0].ruleset_id = 3;
    plays[0].rank = "XH".into();
    plays[0].beatmapset.title =
        "星の軌跡，穿越雨季的星光与雪山之间 – The Long Road Beyond the Horizon".repeat(3);
    plays[0].beatmap.version = "A very long difficulty name with 中文・日本語 ".repeat(5);
    plays[0].statistics.perfect = 12843;
    let mut c = card(&plays, &a);
    c.background = Some(&bg);
    c.anonymous = true;
    fs::write(dir.join("Stress.png"), render(&c)?)?;
    c.palette = Palette::Aqua;
    c.layout = Layout::Mirrored;
    let output = preview(&c, false)?;
    assert!(output.has_background && output.original.is_none());
    fs::write(dir.join("Mirrored.png"), output.png)?;
    output.thumbnail.save(dir.join("Mirrored-small.png"))?;
    c.template = Template::Fc;
    c.background = None;
    c.palette = Palette::Violet;
    fs::write(dir.join("Mirrored-Fc.png"), render(&c)?)?;
    Ok(())
}
