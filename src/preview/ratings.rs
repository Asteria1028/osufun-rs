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
    Mods::OPTIONS
        .iter()
        // Mirror is a visual option only on the taiko playfield.
        .filter(|(id, _)| mods.active(id) && !(mode == 1 && *id == "MR"))
        .map(|(id, _)| serde_json::json!({ "acronym": id }))
        .collect()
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
    let mut exact = vec![false; diffs.len()];
    // 同时限制单个文件和整套谱面的解压字节数，避免难度很多的压缩包耗尽内存。
    let mut remaining = 64 * 1024 * 1024;
    let use_official = cfg!(lazer_calculator) && engine != Engine::Rust && exe.is_some();
    let mut charts = vec![None; diffs.len()];
    for name in reader.charts()? {
        ensure!(!cancel.load(Ordering::Relaxed), "已取消");
        let Ok(bytes) = reader.read(&name, remaining.min(16 * 1024 * 1024), cancel) else {
            continue;
        };
        remaining -= bytes.len() as u64;
        let Ok(info) = rosu_map::from_bytes::<Metadata>(&bytes) else {
            continue;
        };
        let Ok(map) = rosu_pp::Beatmap::from_bytes(&bytes) else {
            continue;
        };
        if map.hit_objects.is_empty() || map.check_suspicion().is_err() {
            continue;
        }
        let mode = map.mode as u8;
        // 和预览使用相同的匹配顺序。先匹配模式和难度 ID，再尝试同模式下的难度名。
        let by_id = diffs
            .iter()
            .position(|d| d.mode == mode && d.bid == info.beatmap_id as u32);
        let Some(index) = by_id.or_else(|| {
            diffs
                .iter()
                .position(|d| d.mode == mode && d.version == info.version)
        }) else {
            continue;
        };
        if exact[index] {
            continue;
        }
        exact[index] = by_id.is_some();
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
                ratings[i] = rosu_pp::Beatmap::from_bytes(&bytes)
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
