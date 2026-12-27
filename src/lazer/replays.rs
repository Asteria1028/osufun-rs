//! 将回放里的谱面 MD5 关联到本机的精确版本。即便相同 BID 或难度名，
//! 更新后的物件时间和坐标也可能不同，所以不能退回按名称匹配。
pub mod alternatives;
use super::{
    Location,
    music::normalized,
    realm::{NamedFiles, Table, catalog, check_cancel, path_for, read_stored, snapshot},
    scores::MAX_CHART,
};
use anyhow::{Result, anyhow, ensure};
use md5::{Digest, Md5};
use rosu_map::section::{events::Events, general::General};
use std::{
    collections::HashMap,
    fs::File,
    io::Read,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

pub struct Assets {
    pub resources: HashMap<String, PathBuf>,
    pub chart: Vec<u8>,
    pub chart_path: PathBuf,
    pub audio: Option<PathBuf>,
    pub background: Option<PathBuf>,
}

/// 同一份 .osu 可能被多个谱面集引用。只查命中项的资源，优先音轨和背景齐全的副本。
pub fn resolve(location: Location, md5: &str, cancel: &AtomicBool) -> Result<Assets> {
    check_cancel(cancel)?;
    ensure!(
        md5.len() == 32 && md5.bytes().all(|b| b.is_ascii_hexdigit()),
        "回放中的谱面 MD5 无效"
    );
    let root = location
        .resolve()
        .map_err(|_| anyhow!("未找到 osu!lazer 曲库，请检查数据目录设置"))?;
    snapshot(&root, |f, version| {
        let (names, tables) = catalog(f, version)?;
        let maps = Table::new(f, &names, &tables, "class_Beatmap")?;
        let sets = Table::new(f, &names, &tables, "class_BeatmapSet")?;
        let mut matched = Vec::new();
        maps.visit(f, |f, node, keys| {
            check_cancel(cancel)?;
            let mut rows = Vec::new();
            maps.column(f, &node, "MD5Hash", 2)?
                .visit_strings(f, keys.len(), |i, hash| {
                    if hash.eq_ignore_ascii_case(md5) {
                        rows.push(i);
                    }
                })?;
            if !rows.is_empty() {
                let owners = maps.column(f, &node, "BeatmapSet", 12)?;
                let hashes = maps.column(f, &node, "Hash", 2)?;
                for i in rows {
                    let set = owners.int(i)?;
                    if set > 0 {
                        ensure!(matched.len() < 512, "相同版本的谱面副本过多");
                        matched.push((set, hashes.text(f, i)?.to_ascii_lowercase()));
                    }
                }
            }
            Ok(())
        })?;
        let files = NamedFiles::new(f, &names, &tables).ok();
        let mut best = None;
        let mut error = None;
        for (set_key, hash) in matched {
            check_cancel(cancel)?;
            let (set, row) = sets.lookup(f, set_key)?;
            if sets.column(f, &set, "DeletePending", 1)?.int(row)? != 0 {
                continue;
            }
            let mut assets = match Assets::load(&root, md5, &hash, cancel) {
                Ok(assets) => assets,
                Err(e) => {
                    error = Some(e);
                    continue;
                }
            };
            if let Some(files) = &files
                && let Ok(links) = sets.file_links(f, &set, row, cancel)
            {
                assets.attach(f, &root, files, links, cancel)?;
            }
            check_cancel(cancel)?;
            if assets.audio.is_some() && assets.background.is_some() {
                return Ok(assets);
            }
            if best
                .as_ref()
                .is_none_or(|old: &Assets| assets.quality() > old.quality())
            {
                best = Some(assets);
            }
        }
        check_cancel(cancel)?;
        best.ok_or_else(|| {
            error.unwrap_or_else(|| {
                anyhow!("本机未找到回放对应版本的谱面，请先在 osu!lazer 中导入原版谱面")
            })
        })
    })
}

impl Assets {
    fn load(root: &Path, md5: &str, hash: &str, cancel: &AtomicBool) -> Result<Self> {
        let chart = read_stored(root, hash, "谱面", MAX_CHART, cancel)?;
        ensure!(
            format!("{:x}", Md5::digest(&chart)).eq_ignore_ascii_case(md5),
            "本机谱面与回放记录的版本不符"
        );
        Ok(Self {
            resources: HashMap::new(),
            chart,
            chart_path: path_for(root, hash)?,
            audio: None,
            background: None,
        })
    }

    fn quality(&self) -> (bool, bool) {
        (self.audio.is_some(), self.background.is_some())
    }

    fn attach(
        &mut self,
        f: &mut File,
        root: &Path,
        files: &NamedFiles,
        links: Vec<i64>,
        cancel: &AtomicBool,
    ) -> Result<()> {
        // 仅从已验证的 .osu 解出逻辑文件名。缺少音轨或背景时仍允许播放轨迹。
        let audio = normalized(&rosu_map::from_bytes::<General>(&self.chart)?.audio_file);
        let background = normalized(&rosu_map::from_bytes::<Events>(&self.chart)?.background_file);
        for key in links {
            check_cancel(cancel)?;
            let Ok(entry) = files.entry(f, key) else {
                continue;
            };
            let name = normalized(&entry.name);
            let Ok(path) = entry.hash(f).and_then(|hash| path_for(root, &hash)) else {
                continue;
            };
            self.resources
                .entry(name.clone())
                .or_insert_with(|| path.clone());
            let (target, limit) = if !audio.is_empty() && name == audio {
                (&mut self.audio, 128 * 1024 * 1024)
            } else if !background.is_empty() && name == background {
                (&mut self.background, 24 * 1024 * 1024)
            } else {
                continue;
            };
            if path
                .metadata()
                .is_ok_and(|m| m.is_file() && (1..=limit).contains(&m.len()))
            {
                *target = Some(path);
            }
        }
        Ok(())
    }
}

// 仅取游戏配置当前选中的皮肤。Realm 的旧 .NET Guid 与标准 UUID 的前三段字节序不同。
pub fn selected_skin(location: &Location, cancel: &AtomicBool) -> Result<HashMap<String, PathBuf>> {
    let root = location.resolve()?;
    let mut ini = String::new();
    File::open(root.join("game.ini"))?
        .take(1024 * 1024)
        .read_to_string(&mut ini)?;
    let guid = ini
        .lines()
        .filter_map(|s| s.split_once('='))
        .find(|(k, _)| k.trim() == "Skin")
        .map(|(_, v)| v.trim().replace('-', ""))
        .ok_or_else(|| anyhow!("未设置 lazer 皮肤"))?;
    ensure!(guid.len() == 32 && guid.is_ascii(), "无效的皮肤标识");
    let mut id = [0u8; 16];
    for (i, v) in id.iter_mut().enumerate() {
        *v = u8::from_str_radix(&guid[2 * i..2 * i + 2], 16)?;
    }
    let mut legacy = id;
    legacy[..4].reverse();
    legacy[4..6].reverse();
    legacy[6..8].reverse();
    snapshot(&root, |f, version| {
        let (names, tables) = catalog(f, version)?;
        let skins = Table::new(f, &names, &tables, "class_Skin")?;
        let files = NamedFiles::new(f, &names, &tables)?;
        let mut paths = HashMap::new();
        skins.visit(f, |f, node, keys| {
            check_cancel(cancel)?;
            let ids = skins.column(f, &node, "ID", 17)?;
            ensure!(
                ids.width == 1 && ids.data.len() >= keys.len() * 16 + keys.len().div_ceil(8),
                "皮肤标识列不完整"
            );
            let deleted = skins.column(f, &node, "DeletePending", 1)?;
            // Realm ArrayUUID 每 8 行前有一个空值位图，即使 ID 非空也保留。
            for row in 0..keys.len() {
                let start = 16 * row + row / 8 + 1;
                let uuid = &ids.data[start..start + 16];
                if (uuid != id && uuid != legacy) || deleted.int(row)? != 0 {
                    continue;
                }
                for key in skins.file_links(f, &node, row, cancel)? {
                    check_cancel(cancel)?;
                    let entry = files.entry(f, key)?;
                    let name = normalized(&entry.name);
                    let path = path_for(&root, &entry.hash(f)?)?;
                    paths.insert(name, path);
                }
            }
            Ok(())
        })?;
        ensure!(
            !paths.is_empty(),
            "当前为内置皮肤或缺少皮肤文件，请尝试选择 .osk"
        );
        Ok(paths)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{lazer::scores, replay::Replay};
    use anyhow::Context;

    #[test]
    #[ignore = "Reads local game.ini and the selected custom skin in client.realm"]
    fn local_selected_skin() -> Result<()> {
        let paths = selected_skin(&Location::default(), &AtomicBool::new(false))?;
        ensure!(paths.values().any(|p| p.is_file()));
        let skin = crate::skin::Skin::from_library(&paths, &AtomicBool::new(false))?;
        ensure!(skin.bytes() > 0);
        println!(
            "selected skin files: {}, decoded bytes: {}",
            paths.len(),
            skin.bytes()
        );
        Ok(())
    }

    #[test]
    #[ignore = "Reads only the local lazer score, replay and beatmap files. Does not open an output device."]
    fn local_lazer_replays() -> Result<()> {
        let location = Location::default();
        let cancel = AtomicBool::new(false);
        let root = location.resolve()?;
        let (_, plays) = scores::recent(&root, "", 0, None)?.context("no scores")?;
        let mut passed = 0;
        let mut with_audio = 0;
        let mut with_background = 0;
        for local in plays
            .iter()
            .filter_map(|p| p.local.as_ref())
            .filter(|s| s.has_replay())
            .take(6)
        {
            let bytes = local.replay_bytes(&cancel)?;
            let replay = Replay::parse(&bytes)?;
            let assets = resolve(location.clone(), &replay.beatmap_md5, &cancel)?;
            assert!(assets.chart == local.bytes()?);
            assert!(assets.chart_path.is_file());
            passed += 1;
            with_audio += usize::from(assets.audio.is_some());
            with_background += usize::from(assets.background.is_some());
        }
        ensure!(passed > 0, "no saved standard-mode replays");
        println!(
            "matched {passed} local standard replays, {with_audio} audio tracks and {with_background} backgrounds"
        );
        Ok(())
    }
}
