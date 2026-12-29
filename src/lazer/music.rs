//! 本机音乐索引。先批量读取曲目元数据，等到播放或加载封面时才解析文件关联。
//! 谱面中的文件名只用于匹配，实际磁盘路径由曲库中的文件标识确定。
mod links;
mod resume;
use super::{
    Location,
    realm::{NamedFiles, Table, catalog, path_for, snapshot},
};
use anyhow::{Context, Result, ensure};
pub(crate) use links::{Charts, audio_files};
pub use resume::{Bookmark, Resume};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Clone, Debug, Default)]
pub struct Track {
    pub sid: u32,
    pub added: i64,
    pub title: String,
    pub artist: String,
    // 仅为原文与罗马音不同的歌曲保留另一组名称。歌词查询和切歌共用这一份数据。
    pub native: Option<Arc<(String, String)>>,
    pub search: String,
    set: i64,
    audio: String,
    background: String,
}

/// 与续播记录使用相同的曲目标识。文件路径、入库日期和排序位置都可能改变。
/// 同一 SID 下可能有多首歌，无 SID 的本地图还需要区分 Realm 谱面集。
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SongId(u128);

impl SongId {
    fn copy_in(self, set: i64) -> Self {
        let mut hash = Sha256::new();
        hash.update(self.0.to_le_bytes());
        hash.update(set.to_le_bytes());
        Self(u128::from_le_bytes(
            hash.finalize()[..16].try_into().unwrap(),
        ))
    }
}

impl Track {
    pub(crate) fn song_id(&self) -> SongId {
        let mut hash = Sha256::new();
        hash.update(self.sid.to_le_bytes());
        if self.sid == 0 {
            hash.update(self.set.to_le_bytes());
        }
        for s in [&self.audio, &self.title, &self.artist] {
            hash.update((s.len() as u64).to_le_bytes());
            hash.update(s.as_bytes());
        }
        SongId(u128::from_le_bytes(
            hash.finalize()[..16].try_into().unwrap(),
        ))
    }
}

pub struct Collection {
    pub root: PathBuf,
    pub tracks: Arc<[Track]>,
    pub recent: Vec<usize>,
    keys: Vec<SongId>,
    index: HashMap<SongId, usize>,
}

impl Collection {
    pub fn new(root: PathBuf, tracks: Vec<Track>) -> Self {
        let mut recent: Vec<_> = (0..tracks.len()).collect();
        recent.sort_unstable_by_key(|&i| (std::cmp::Reverse(tracks[i].added), i));
        let mut keys: Vec<_> = tracks.iter().map(Track::song_id).collect();
        let mut index = HashMap::<SongId, usize>::with_capacity(tracks.len());
        for i in 0..tracks.len() {
            let key = keys[i];
            if let Some(primary) = index.get_mut(&key) {
                // lazer 允许同一线上谱面集存在多份本机副本。保留最小 Realm 键的
                // 通用标识，其余副本加上本机键，避免重排后互换，或重启时被队列去重。
                let copy = if tracks[*primary].set > tracks[i].set {
                    std::mem::replace(primary, i)
                } else {
                    i
                };
                keys[copy] = key.copy_in(tracks[copy].set);
                index.insert(keys[copy], copy);
            } else {
                index.insert(key, i);
            }
        }
        Self {
            root,
            tracks: tracks.into(),
            recent,
            keys,
            index,
        }
    }

    pub fn key(&self, index: usize) -> SongId {
        self.keys[index]
    }

    pub fn find(&self, key: SongId) -> Option<usize> {
        self.index.get(&key).copied()
    }
}

pub struct Files {
    pub audio: PathBuf,
    pub background: Option<PathBuf>,
}

pub(crate) fn normalized(name: &str) -> String {
    name.trim()
        .replace('\\', "/")
        .trim_start_matches("./")
        .to_lowercase()
}

// 不重复保存相同的歌手或曲名。空字段在匹配时回退到显示名称。
fn alternate<'a>(original: &'a str, display: &str) -> &'a str {
    let original = original.trim();
    if original == display { "" } else { original }
}

pub fn scan(location: Location, cancel: &AtomicBool) -> Result<Collection> {
    let root = location.resolve()?;
    let tracks = snapshot(&root, |f, version| {
        let (names, tables) = catalog(f, version)?;
        let sets = Table::new(f, &names, &tables, "class_BeatmapSet")?;
        let maps = Table::new(f, &names, &tables, "class_Beatmap")?;
        let meta = Table::new(f, &names, &tables, "class_BeatmapMetadata")?;
        let check = || -> Result<()> {
            ensure!(!cancel.load(Ordering::Relaxed), "已取消曲库读取");
            Ok(())
        };
        let mut installed = HashMap::new();
        sets.visit(f, |f, node, keys| {
            check()?;
            let deleted = sets.column(f, &node, "DeletePending", 1)?;
            let ids = sets.column(f, &node, "OnlineID", 0)?;
            let dates = sets.column(f, &node, "DateAdded", 8)?.child(f, 0)?;
            for (i, &key) in keys.iter().enumerate() {
                if deleted.int(i)? == 0 {
                    installed.insert(
                        key,
                        (
                            u32::try_from(ids.int(i)?).unwrap_or_default(),
                            dates.int(i + 1)?,
                        ),
                    );
                }
            }
            Ok(())
        })?;
        let mut owners = HashMap::new();
        for node in maps.leaves(f)? {
            check()?;
            let links = maps.column(f, &node, "BeatmapSet", 12)?;
            let metadata = maps.column(f, &node, "Metadata", 12)?;
            for i in 0..links.count {
                let set = links.int(i)?;
                if let Some(&(sid, added)) = installed.get(&set) {
                    owners.insert(metadata.int(i)?, (set, sid, added));
                }
            }
        }
        let mut seen = HashSet::new();
        let mut tracks = Vec::with_capacity(installed.len());
        meta.visit(f, |f, node, keys| {
            check()?;
            let mut read = |name| meta.column(f, &node, name, 2)?.strings(f, keys.len());
            let audio = read("AudioFile")?;
            let mut rows = Vec::new();
            for (i, key) in keys.iter().enumerate() {
                let Some(&(set, sid, added)) = owners.get(key) else {
                    continue;
                };
                let name = normalized(&audio[i]);
                if !name.is_empty() && seen.insert((set, name.clone())) {
                    rows.push((i, set, sid, added, name));
                }
            }
            if rows.is_empty() {
                return Ok(());
            }
            let titles = read("Title")?;
            let artists = read("Artist")?;
            let native_titles = read("TitleUnicode")?;
            let native_artists = read("ArtistUnicode")?;
            let backgrounds = read("BackgroundFile")?;
            for (i, set, sid, added, audio) in rows {
                let title = if titles[i].trim().is_empty() {
                    &audio
                } else {
                    &titles[i]
                };
                let artist = &artists[i];
                let original_title = alternate(&native_titles[i], title);
                let original_artist = alternate(&native_artists[i], artist);
                let native = (!original_title.is_empty() || !original_artist.is_empty())
                    .then(|| Arc::new((original_title.to_owned(), original_artist.to_owned())));
                tracks.push(Track {
                    sid,
                    added,
                    set,
                    search: format!(
                        "{title} {artist} {} {} {sid}",
                        native_titles[i], native_artists[i]
                    )
                    .to_lowercase(),
                    title: title.clone(),
                    artist: artist.clone(),
                    native,
                    audio,
                    background: normalized(&backgrounds[i]),
                });
            }
            Ok(())
        })?;
        Ok(tracks)
    })?;
    let mut tracks = tracks;
    tracks.sort_unstable_by(|a, b| (&a.search, a.set, &a.audio).cmp(&(&b.search, b.set, &b.audio)));
    Ok(Collection::new(root, tracks))
}

/// Resolve a single installed set on a worker. Only hashes stored by lazer
/// become disk paths. Names from the chart are case-insensitive lookup keys.
#[derive(Clone)]
pub struct Lookup {
    pub location: Location,
    pub index: super::Index,
}
impl Lookup {
    pub fn files(&self, sid: u32, cancel: &AtomicBool) -> Result<HashMap<String, PathBuf>> {
        let root = self.location.resolve()?;
        ensure!(
            sid > 0 && self.index.load(&root)?.contains(&sid),
            "本机未安装该谱面"
        );
        snapshot(&root, |f, version| {
            let (names, tables) = catalog(f, version)?;
            let sets = Table::new(f, &names, &tables, "class_BeatmapSet")?;
            let mut links = Vec::new();
            for leaf in sets.leaves(f)? {
                ensure!(!cancel.load(Ordering::Relaxed), "已取消");
                let ids = sets.column(f, &leaf, "OnlineID", 0)?;
                for i in 0..ids.count {
                    if ids.int(i)? == i64::from(sid)
                        && sets.column(f, &leaf, "DeletePending", 1)?.int(i)? == 0
                    {
                        links = sets.file_links(f, &leaf, i, cancel)?;
                        break;
                    }
                }
                if !links.is_empty() {
                    break;
                }
            }
            let files = NamedFiles::new(f, &names, &tables)?;
            let mut paths = HashMap::new();
            for key in links {
                ensure!(!cancel.load(Ordering::Relaxed), "已取消");
                let entry = files.entry(f, key)?;
                paths.insert(normalized(&entry.name), path_for(&root, &entry.hash(f)?)?);
            }
            ensure!(!paths.is_empty(), "本机谱面文件缺失");
            Ok(paths)
        })
    }
}

impl Track {
    pub fn lyric_title(&self) -> &str {
        // 标题缺失时列表用音频文件名占位。这个占位值不应作为在线检索词。
        if self.title == self.audio {
            ""
        } else {
            &self.title
        }
    }

    pub fn has_background(&self) -> bool {
        !self.background.is_empty()
    }
    pub fn files(&self, root: &Path) -> Result<Files> {
        let (audio, background) = self.visit_files::<(Option<PathBuf>, Option<PathBuf>)>(
            root,
            &AtomicBool::new(false),
            |name| name == self.audio || name == self.background,
            |(audio, background), name, path| {
                if name == self.audio {
                    *audio = Some(path);
                } else {
                    *background = Some(path);
                }
                Ok(audio.is_some() && (self.background.is_empty() || background.is_some()))
            },
        )?;
        Ok(Files {
            audio: audio.context("找不到本机谱面音轨，请刷新音乐库")?,
            background,
        })
    }

    pub(crate) fn audio_name(&self) -> &str {
        &self.audio
    }

    pub(crate) fn chart_files(
        &self,
        root: &Path,
        visuals: bool,
        cancel: &AtomicBool,
    ) -> Result<HashMap<String, PathBuf>> {
        let (paths, _) = self.visit_files::<(HashMap<String, PathBuf>, usize)>(
            root,
            cancel,
            |name| visuals || name.ends_with(".osu"),
            |(paths, bytes), name, path| {
                ensure!(paths.len() < 32768, "谱面文件过多");
                *bytes += name.len();
                ensure!(*bytes <= 8 * 1024 * 1024, "谱面文件目录过大");
                paths.insert(name, path);
                Ok(false)
            },
        )?;
        Ok(paths)
    }

    // 使用索引里的本地行号。未上架和重复导入的谱面不能只按在线 ID 查找。
    fn visit_files<T: Default>(
        &self,
        root: &Path,
        cancel: &AtomicBool,
        matches: impl Fn(&str) -> bool,
        visit: impl Fn(&mut T, String, PathBuf) -> Result<bool>,
    ) -> Result<T> {
        snapshot(root, |f, version| {
            let mut result = T::default();
            let (names, tables) = catalog(f, version)?;
            let sets = Table::new(f, &names, &tables, "class_BeatmapSet")?;
            let files = NamedFiles::new(f, &names, &tables)?;
            let (set, i) = sets.lookup(f, self.set)?;
            ensure!(
                sets.column(f, &set, "DeletePending", 1)?.int(i)? == 0
                    && u32::try_from(sets.column(f, &set, "OnlineID", 0)?.int(i)?)
                        .unwrap_or_default()
                        == self.sid,
                "谱面已变更，请刷新音乐库"
            );
            for key in sets.file_links(f, &set, i, cancel)? {
                ensure!(!cancel.load(Ordering::Relaxed), "已取消");
                let entry = files.entry(f, key)?;
                let name = normalized(&entry.name);
                if matches(&name) && visit(&mut result, name, path_for(root, &entry.hash(f)?)?)? {
                    break;
                }
            }
            Ok(result)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::bail;
    use std::fs::File;

    #[test]
    fn song_identity_ignores_sort_order_but_distinguishes_audio_and_local_sets() {
        let mut track = Track {
            sid: 42,
            set: 20,
            audio: "song.mp3".into(),
            ..Default::default()
        };
        let original = track.song_id();
        track.set = 6;
        track.added = 100;
        assert_eq!(original, track.song_id());
        track.audio = "short.mp3".into();
        assert_ne!(original, track.song_id());
        track.sid = 0;
        let local = track.song_id();
        track.set += 1;
        assert_ne!(local, track.song_id());
    }

    #[test]
    fn compares_names_without_building_paths_from_them() {
        assert_eq!(normalized(r".\MUSIC\Track.MP3"), "music/track.mp3");
        assert!(path_for(Path::new("root"), "../not-a-hash").is_err());
    }

    #[test]
    #[ignore = "Read one installed set for offline audio, preview and mod ratings without an output device"]
    fn local_discovery_media() -> Result<()> {
        use crate::{
            api::Difficulty,
            preferences::Engine,
            preview::{Media, Mods, Resources, ratings},
        };
        let cancel = AtomicBool::new(false);
        let lookup = Lookup {
            location: Location::default(),
            index: Default::default(),
        };
        let root = lookup.location.resolve()?;
        let sets = lookup.index.load(&root)?;
        for &sid in sets.iter().take(12) {
            let Ok(source) = Resources::local(&lookup, sid, &cancel) else {
                continue;
            };
            let Ok((path, _)) = source.sample(&cancel) else {
                continue;
            };
            let mut audio = crate::music::decoder::file(File::open(path)?)?;
            ensure!(audio.next().is_some(), "empty local sample");
            let Resources::Library(entries) = &source else {
                unreachable!()
            };
            let chart = entries
                .iter()
                .find(|(name, _)| name.ends_with(".osu"))
                .unwrap();
            let bytes = std::fs::read(chart.1)?;
            let meta = rosu_map::from_bytes::<rosu_map::section::metadata::Metadata>(&bytes)?;
            let general = rosu_map::from_bytes::<rosu_map::section::general::General>(&bytes)?;
            let diff = Difficulty {
                bid: meta.beatmap_id as u32,
                version: meta.version,
                mode: general.mode as u8,
                ..Default::default()
            };
            let media = Media::from_source(source, &diff, &cancel)?;
            let mut mods = Mods::default();
            mods.toggle("DT");
            let stars =
                ratings::calculate(&media.archive, &[diff], mods, Engine::Rust, None, &cancel)?;
            ensure!(stars[0].is_some(), "missing local mod rating");
            return Ok(());
        }
        bail!("未发现可试听的本地谱面")
    }

    #[test]
    #[ignore = "Reads the configured local lazer library without writing it"]
    fn local_music_library() -> Result<()> {
        use rodio::Source;
        let start = std::time::Instant::now();
        let library = scan(Location::default(), &AtomicBool::new(false))?;
        println!(
            "{} tracks scanned in {:?}",
            library.tracks.len(),
            start.elapsed()
        );
        ensure!(!library.tracks.is_empty(), "empty music library");
        let mut unique = HashSet::new();
        for (i, track) in library.tracks.iter().enumerate() {
            assert!(unique.insert((track.set, &track.audio)));
            assert_eq!(library.find(library.key(i)), Some(i));
        }
        let mut backgrounds = 0;
        let mut resumed_count = 0;
        let tracks: Vec<_> = if let Ok(ids) = std::env::var("OSUFUN_TEST_MUSIC_SIDS") {
            let ids = ids
                .split(',')
                .map(|s| s.trim().parse())
                .collect::<Result<HashSet<u32>, _>>()?;
            let tracks: Vec<_> = library
                .tracks
                .iter()
                .filter(|t| ids.contains(&t.sid))
                .collect();
            ensure!(
                tracks.iter().map(|t| t.sid).collect::<HashSet<_>>() == ids,
                "missing test tracks"
            );
            tracks
        } else {
            library
                .tracks
                .iter()
                .step_by((library.tracks.len() / 12).max(1))
                .take(12)
                .collect()
        };
        for track in &tracks {
            let files = track.files(&library.root)?;
            let mut source = crate::music::decoder::file(File::open(files.audio)?)?;
            ensure!(source.next().is_some(), "empty audio stream");
            if let Some(duration) = source.total_duration() {
                source
                    .try_seek(duration / 2)
                    .map_err(|e| anyhow::anyhow!("{e}"))?;
                ensure!(source.next().is_some(), "seek failed");
                let mark = track.bookmark(duration / 2);
                let resumed = library.resume(&mark).context("resume failed")?;
                assert_eq!(resumed.duration, Some(duration));
                assert!(
                    resumed.position.abs_diff(duration / 2) < std::time::Duration::from_millis(1)
                );
                resumed_count += 1;
            }
            backgrounds += usize::from(files.background.is_some_and(|p| p.is_file()));
        }
        println!(
            "checked {} tracks, verified {resumed_count} seeks and resumes, found {backgrounds} backgrounds after {:?}",
            tracks.len(),
            start.elapsed()
        );
        Ok(())
    }
}
