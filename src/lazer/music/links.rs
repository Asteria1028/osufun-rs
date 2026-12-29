//! 在用户打开整理工具时才批量查文件引用。只比较同一份 Realm 快照内的 File 键，
//! 不读音频内容，也不依赖文件名或曲名推断两份音乐相同。
use super::*;

pub(crate) fn audio_files(
    root: &Path,
    tracks: &[Track],
    cancel: &AtomicBool,
) -> Result<Vec<Option<i64>>> {
    let mut wanted: HashMap<i64, Vec<usize>> = HashMap::with_capacity(tracks.len());
    let mut filenames = HashSet::with_capacity(tracks.len());
    for (i, track) in tracks.iter().enumerate() {
        wanted.entry(track.set).or_default().push(i);
        filenames.insert(track.audio.as_str());
    }
    snapshot(root, |f, header| {
        let (names, tables) = catalog(f, header)?;
        let sets = Table::new(f, &names, &tables, "class_BeatmapSet")?;
        let usages = Table::new(f, &names, &tables, "class_RealmNamedFileUsage")?;
        let mut files = HashMap::with_capacity(tracks.len());
        usages.visit(f, |f, node, keys| {
            ensure!(!cancel.load(Ordering::Acquire), "已取消");
            let links = usages.column(f, &node, "File", 12)?;
            let names = usages.column(f, &node, "Filename", 2)?;
            let mut hits = Vec::new();
            names.visit_strings(f, keys.len(), |i, raw| {
                let matched = filenames.get(raw.as_ref()).or_else(|| {
                    if raw.is_ascii() && !raw.contains(['\\', '/']) {
                        if !raw.bytes().any(|b| b.is_ascii_uppercase()) {
                            return filenames.get(raw.trim());
                        }
                        filenames.get(raw.trim().to_ascii_lowercase().as_str())
                    } else {
                        filenames.get(normalized(&raw).as_str())
                    }
                });
                if let Some(&matched) = matched {
                    hits.push((i, matched));
                }
            })?;
            for (i, name) in hits {
                let file = links.int(i)?;
                if file > 0 {
                    files.insert(keys[i], (name, file));
                }
            }
            Ok(())
        })?;
        let mut result = vec![None; tracks.len()];
        sets.visit(f, |f, node, keys| {
            ensure!(!cancel.load(Ordering::Acquire), "已取消");
            let deleted = sets.column(f, &node, "DeletePending", 1)?;
            let ids = sets.column(f, &node, "OnlineID", 0)?;
            for (i, key) in keys.iter().enumerate() {
                let Some(rows) = wanted.get(key) else {
                    continue;
                };
                if deleted.int(i)? != 0 || ids.int(i)?.max(0) as u32 != tracks[rows[0]].sid {
                    continue;
                }
                let mut remaining = rows.len();
                for link in sets.file_links(f, &node, i, cancel)? {
                    if let Some(&(name, file)) = files.get(&link) {
                        for &index in rows {
                            if tracks[index].audio == name && result[index].is_none() {
                                result[index] = Some(file);
                                remaining -= 1;
                            }
                        }
                        if remaining == 0 {
                            break;
                        }
                    }
                }
            }
            Ok(())
        })?;
        Ok(result)
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Charts {
    pub title: String,
    pub hashes: Vec<String>,
    pub modes: u8,
}

impl Track {
    // 音乐和练习室通过 .osu 的内容标识关联。一个谱面集可以有多首歌，
    // 即使没有在线 ID 或同曲存在不同版本，也只查询这一份音轨的难度。
    pub(crate) fn charts(&self, root: &Path, cancel: &AtomicBool) -> Result<Charts> {
        let paths = self.chart_files(root, false, cancel)?;
        charts(paths, &self.audio, &self.title, cancel)
    }
}

fn charts(
    paths: HashMap<String, PathBuf>,
    audio: &str,
    title: &str,
    cancel: &AtomicBool,
) -> Result<Charts> {
    let mut reader = crate::preview::Reader::Library(&paths);
    let mut budget = 64 * 1024 * 1024;
    let mut hashes = Vec::new();
    let mut modes = 0u8;
    for name in reader.charts()? {
        ensure!(!cancel.load(Ordering::Acquire), "已取消");
        let Some(hash) = paths
            .get(&name)
            .and_then(|p| p.file_name()?.to_str())
            .filter(|h| h.len() == 64 && h.bytes().all(|c| c.is_ascii_hexdigit()))
        else {
            continue;
        };
        let Ok(bytes) = reader.read(&name, budget.min(16 * 1024 * 1024), cancel) else {
            continue;
        };
        budget -= bytes.len() as u64;
        let Ok(header) = crate::beatmap::music_metadata(&bytes, cancel) else {
            continue;
        };
        if normalized(&header.audio_file) == audio {
            modes |= 1 << (header.mode as u8);
            hashes.push(hash.to_ascii_lowercase());
        }
    }
    ensure!(!hashes.is_empty(), "找不到这首歌的本机难度，请刷新曲库");
    hashes.sort_unstable();
    hashes.dedup();
    Ok(Charts {
        title: title.into(),
        hashes,
        modes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chart_filter_uses_audio_instead_of_title_or_sid() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let cancel = AtomicBool::new(false);
        let mut paths = HashMap::new();
        for (file, audio, mode) in [("a", "a.ogg", 0), ("b", "a.ogg", 3), ("c", "b.ogg", 2)] {
            let path = dir.path().join(file.repeat(64));
            std::fs::write(
                &path,
                format!("osu file format v14\n[General]\nAudioFilename: {audio}\nMode: {mode}\n"),
            )?;
            paths.insert(format!("{file}.osu"), path);
        }
        let songs = charts(paths, "a.ogg", "Song", &cancel)?;
        assert_eq!(songs.modes, 9);
        assert_eq!(songs.hashes, ["a".repeat(64), "b".repeat(64)]);
        Ok(())
    }

    #[test]
    #[ignore = "Read local lazer music files and cross-check resolved groups"]
    fn local_audio_links() -> Result<()> {
        let cancel = AtomicBool::new(false);
        let library = scan(Default::default(), &cancel)?;
        let start = std::time::Instant::now();
        let links = audio_files(&library.root, &library.tracks, &cancel)?;
        let elapsed = start.elapsed();
        let mut first = HashMap::new();
        let mut copies = 0;
        for (i, file) in links.iter().enumerate() {
            if let Some(file) = file
                && let Some(j) = first.insert(*file, i)
            {
                if copies < 16 {
                    let a = library.tracks[j].files(&library.root)?;
                    let b = library.tracks[i].files(&library.root)?;
                    assert_eq!(a.audio, b.audio);
                }
                copies += 1;
            }
        }
        let found = links.iter().flatten().count();
        let unresolved = links
            .iter()
            .enumerate()
            .filter(|(_, k)| k.is_none())
            .filter(|(i, _)| library.tracks[*i].files(&library.root).is_ok())
            .count();
        println!(
            "independently resolved {unresolved} out of {} unmatched",
            links.len() - found
        );
        ensure!(unresolved == 0, "完整路径查找和批量匹配的结果不一致");
        println!(
            "{} tracks, {found} resolved, {copies} extra copies, {elapsed:?}",
            links.len()
        );
        ensure!(found > 0, "无法匹配音轨");
        for track in library.tracks.iter().take(6) {
            let m = track.charts(&library.root, &cancel)?;
            ensure!(!m.hashes.is_empty() && m.modes > 0, "未找到本机难度");
        }
        Ok(())
    }
}
