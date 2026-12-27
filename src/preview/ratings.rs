//! 按当前 Mods 计算整套谱面的星级。每个结果保持与难度列表相同的下标，
//! 某个难度缺少对应的 `.osu` 时保留空位，后面的星级就不会显示到错误的难度上。
use super::{Difficulty, Metadata, Mods, Resources};
use crate::{performance, preferences::Engine};
use anyhow::{Result, ensure};
#[cfg(test)]
use std::fs::File;
use std::{
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

#[derive(Clone, Copy, Debug)]
pub struct Stars {
    pub base: f32,
    pub value: f32,
    pub estimated: bool,
}

fn mod_settings(mods: Mods, mode: u8) -> Vec<serde_json::Value> {
    let mut values: Vec<_> = Mods::OPTIONS
        .iter()
        // Mirror is a visual option only on the taiko playfield.
        .filter(|(id, _)| mods.active(id) && !(mode == 1 && *id == "MR"))
        .map(|(id, _)| serde_json::json!({ "acronym": id }))
        .collect();
    // 标准模式独有的 DA 参数不能套到同一谱面集的其他模式。
    if mode == 0 && mods.da.active() {
        values.push(serde_json::json!({"acronym":"DA","settings":mods.da.settings()}));
    }
    values
}

fn estimate(map: &rosu_pp::Beatmap, mods: &[serde_json::Value]) -> Option<Stars> {
    let settings = rosu_pp::Difficulty::new().lazer(true);
    let base = settings.calculate(map).stars() as f32;
    let value = if mods.is_empty() {
        base
    } else {
        let active = performance::game_mods(map.mode as u8, mods).ok()?;
        settings.mods(active).calculate(map).stars() as f32
    };
    (base.is_finite() && value.is_finite()).then_some(Stars {
        base,
        value,
        estimated: true,
    })
}

pub fn calculate(
    path: &Resources,
    diffs: &[Difficulty],
    mods: Mods,
    engine: Engine,
    exe: Option<&Path>,
    cancel: &AtomicBool,
) -> Result<Vec<Option<Stars>>> {
    let mut reader = path.open()?;
    let settings = std::array::from_fn::<_, 4, _>(|mode| mod_settings(mods, mode as u8));
    let mut ratings = vec![None; diffs.len()];
    let mut matched = vec![None; diffs.len()];
    // 同时限制单个文件和整套谱面的解压字节数，避免难度很多的压缩包耗尽内存。
    let mut remaining = crate::download::CHART_SCAN_LIMIT;
    let use_official = cfg!(lazer_calculator) && engine != Engine::Rust && exe.is_some();
    let mut charts = vec![None; diffs.len()];
    for name in reader.charts()? {
        ensure!(!cancel.load(Ordering::Relaxed), "已取消");
        let Ok(bytes) = reader.read(
            &name,
            remaining.min(crate::download::CHART_FILE_LIMIT),
            cancel,
        ) else {
            continue;
        };
        remaining -= bytes.len() as u64;
        let Ok(info) = rosu_map::from_bytes::<Metadata>(&bytes) else {
            continue;
        };
        // 未上传的本机难度往往共享 0 或 -1，不能凭这些占位编号抢占同组的第一行。
        let same_id = |d: &Difficulty| info.beatmap_id > 0 && d.bid == info.beatmap_id as u32;
        if !diffs
            .iter()
            .any(|d| same_id(d) || d.version == info.version)
        {
            continue;
        }
        let Ok(map) = crate::beatmap::decode::<rosu_pp::Beatmap>(&bytes, cancel) else {
            continue;
        };
        if map.hit_objects.is_empty() || crate::beatmap::check_calculation(&map, map.mode).is_err()
        {
            continue;
        }
        let mode = map.mode as u8;
        // 和预览使用相同的匹配顺序。先匹配模式和难度 ID，再尝试同模式下的难度名。
        let by_id = diffs.iter().position(|d| d.mode == mode && same_id(d));
        let Some(index) = by_id.or_else(|| {
            diffs
                .iter()
                .position(|d| d.mode == mode && d.version == info.version)
        }) else {
            continue;
        };
        // 与 Media::from_source 一致，只有正编号精确匹配可替换首个同名候选。
        if matched[index] == Some(true) || (matched[index].is_some() && by_id.is_none()) {
            continue;
        }
        matched[index] = Some(by_id.is_some());
        if use_official {
            charts[index] = Some((mode, bytes));
        } else if engine != Engine::Official {
            ratings[index] = estimate(&map, &settings[mode as usize]);
        }
    }
    #[cfg(lazer_calculator)]
    if use_official && charts.iter().any(Option::is_some) {
        let results =
            performance::official::stars(&charts, &settings, exe, cancel).unwrap_or_default();
        for (i, chart) in charts.into_iter().enumerate() {
            ensure!(!cancel.load(Ordering::Relaxed), "已取消");
            if let Some(Some([base, value])) = results.get(i).copied() {
                ratings[i] = Some(Stars {
                    base,
                    value,
                    estimated: false,
                });
            } else if engine == Engine::Auto
                && let Some((mode, bytes)) = chart
            {
                // 只为需要回退到 Rust 估算的难度重新解析谱面。
                ratings[i] = crate::beatmap::decode::<rosu_pp::Beatmap>(&bytes, cancel)
                    .ok()
                    .and_then(|map| estimate(&map, &settings[mode as usize]));
            }
        }
    }
    let exact = ratings.iter().flatten().any(|r| !r.estimated);
    let estimated = ratings.iter().flatten().any(|r| r.estimated);
    let source = match (exact, estimated) {
        (true, true) => "osu!lazer+Rust",
        (true, false) => "osu!lazer",
        (false, true) => "Rust",
        (false, false) => "unavailable",
    };
    crate::diagnostics::calculation(
        "stars",
        source,
        (estimated && engine == Engine::Auto).then_some("部分或全部难度无法使用本机规则集"),
    );
    Ok(ratings)
}

#[cfg(test)]
pub(crate) fn sample_set(path: &Path) -> crate::api::Detail {
    use std::io::Write;
    let mut zip = zip::ZipWriter::new(File::create(path).unwrap());
    let mut diffs = vec![];
    for mode in 0..4 {
        let id = mode as u32 + 1;
        zip.start_file(
            format!("{id}.osu"),
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
        writeln!(zip, "osu file format v14\n[General]\nMode:{mode}\n[Metadata]\nTitle:Test\nArtist:Test\nCreator:Test\nVersion:Same\nBeatmapID:{id}\n[Difficulty]\nCircleSize:4\nOverallDifficulty:8\nApproachRate:9\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]").unwrap();
        for n in 0..100 {
            writeln!(
                zip,
                "{},192,{},1,0,0:0:0:0:",
                64 + 128 * (n % 4),
                1000 + n * 180
            )
            .unwrap();
        }
        diffs.push(Difficulty {
            mode,
            bid: if mode == 3 { 99 } else { id },
            version: "Same".into(),
            star: 1.,
            ..Default::default()
        });
    }
    zip.finish().unwrap();
    crate::api::Detail {
        set: crate::api::Set::from_id(1),
        bpm: 120.,
        bid_data: diffs,
        source: String::new(),
    }
}

#[test]
fn standard_da_uses_the_same_extended_values_for_star_calculation() {
    use super::Parameter;
    let mut mods = Mods::default();
    for (field, value) in [
        (Parameter::Cs, 110),
        (Parameter::Ar, -100),
        (Parameter::Od, 109),
        (Parameter::Hp, 0),
    ] {
        mods.change_da(field, Some(value));
    }
    let payload = mod_settings(mods, 0);
    assert_eq!(payload[0]["acronym"], "DA");
    assert_eq!(payload[0]["settings"]["extended_limits"], true);
    for mode in 1..=3 {
        assert!(mod_settings(mods, mode).is_empty());
    }
    let active = performance::game_mods(0, &payload).unwrap();
    let map = rosu_pp::Beatmap::default();
    let attributes = map.attributes().mods(active).build();
    assert_eq!(
        (
            attributes.cs(),
            attributes.ar(),
            attributes.od(),
            attributes.hp()
        ),
        (11., -10., 10.9, 0.)
    );

    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("da.osz");
    let detail = sample_set(&path);
    let values = calculate(
        &Resources::Archive(path),
        &detail.bid_data,
        mods,
        Engine::Rust,
        None,
        &AtomicBool::new(false),
    )
    .unwrap();
    let standard = values[0].unwrap();
    assert!((standard.value - standard.base).abs() > 0.01);
    assert!(
        values[1..]
            .iter()
            .all(|v| v.is_some_and(|s| s.value == s.base))
    );
}

#[test]
#[cfg(lazer_calculator)]
#[ignore = "仅对临时合成的标准模式谱面调用本机 osu!lazer 规则集"]
fn official_da_extended_cs_changes_preview_stars() -> Result<()> {
    use super::Parameter;
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("da-extended.osz");
    // 四个位置循环，间距 128 / 384 px，每 180 ms 一击。AR −10 时同位置
    // 再次出现仍处于前一组的可见范围，覆盖叠打、跳距和缩放对星级的影响。
    let detail = sample_set(&path);
    let source = Resources::Archive(path);
    let exe = crate::preferences::environment::default_client();
    let rate = |cs| -> Result<Stars> {
        let mut mods = Mods::default();
        mods.change_da(Parameter::Cs, Some(cs));
        mods.change_da(Parameter::Ar, Some(-100));
        let values = calculate(
            &source,
            &detail.bid_data[..1],
            mods,
            Engine::Official,
            exe.as_deref(),
            &AtomicBool::new(false),
        )?;
        values[0].ok_or_else(|| anyhow::anyhow!("本机规则集未返回 CS {cs}/10 的星级"))
    };
    let normal = rate(100)?;
    let extended = rate(110)?;
    assert!(!normal.estimated && !extended.estimated);
    assert_eq!(normal.base, extended.base);
    assert!(
        (normal.value - extended.value).abs() > 0.001,
        "{normal:?} {extended:?}"
    );
    println!(
        "osu! 原谱 {:.4} ★，AR −10 时 CS 10 为 {:.4} ★，CS 11 为 {:.4} ★",
        normal.base, normal.value, extended.value
    );
    Ok(())
}

#[test]
fn local_difficulties_with_placeholder_ids_get_their_own_stars() -> Result<()> {
    use std::io::Write;
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("local.osz");
    let mut pack = zip::ZipWriter::new(File::create(&path)?);
    for (i, (version, bid, step)) in [
        ("Fast", 0, 125),
        ("Slow", 0, 500),
        ("Fast", 0, 500),
        ("Old", -1, 470),
        ("Older", -1, 150),
        ("Real", 0, 700),
        ("Renamed", 12, 130),
    ]
    .into_iter()
    .enumerate()
    {
        pack.start_file(
            format!("map{i}.osu"),
            zip::write::SimpleFileOptions::default(),
        )?;
        writeln!(
            pack,
            "osu file format v14\n[General]\nMode:0\n[Metadata]\nVersion:{version}\nBeatmapID:{bid}\n[Difficulty]\nCircleSize:4\nOverallDifficulty:6\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]"
        )?;
        for n in 0..100 {
            writeln!(pack, "{},192,{},1,0", 64 + 128 * (n % 4), 1000 + step * n)?;
        }
    }
    pack.finish()?;
    let diffs = [
        ("Slow", 0),
        ("Fast", 0),
        ("Old", u32::MAX),
        ("Older", u32::MAX),
        ("Real", 12),
    ]
    .map(|(name, bid)| Difficulty {
        mode: 0,
        bid,
        version: name.into(),
        ..Default::default()
    });
    let stars = calculate(
        &Resources::Archive(path),
        &diffs,
        Mods::default(),
        Engine::Rust,
        None,
        &AtomicBool::new(false),
    )?;
    let rating = |i: usize| stars[i].unwrap().base;
    assert!(rating(1) > rating(0));
    assert!(rating(3) > rating(2));
    assert!(rating(4) > rating(0));
    Ok(())
}

#[test]
fn ratings_follow_modes_mods_and_engine() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("sample.osz");
    let mut detail = sample_set(&path);
    detail.bid_data.reverse();
    detail.bid_data.push(Difficulty {
        bid: 100,
        version: "Missing".into(),
        ..Default::default()
    });
    let rate = |id, engine| {
        let mut mods = Mods::default();
        mods.toggle(id);
        calculate(
            &Resources::Archive(path.clone()),
            &detail.bid_data,
            mods,
            engine,
            None,
            &AtomicBool::new(false),
        )
        .unwrap()
    };
    let faster = rate("DT", Engine::Auto);
    let slower = rate("HT", Engine::Rust);
    for i in 0..4 {
        let (dt, ht) = (faster[i].unwrap(), slower[i].unwrap());
        assert!(dt.estimated && ht.estimated);
        assert_eq!(dt.base, ht.base);
        assert!(dt.value > dt.base && ht.value < ht.base, "{dt:?} {ht:?}");
    }
    assert!(faster[4].is_none());
    assert!(rate("DT", Engine::Official).iter().all(Option::is_none));
}
