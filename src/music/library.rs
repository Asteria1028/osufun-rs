//! 本地听歌数据只写入 osu!fun 的配置，不修改 lazer 或谱面收藏。
//! 写盘快照与界面共享大列表，只有编辑对应列表时才会触发写时复制。
use crate::lazer::music::{Collection, SongId};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    sync::Arc,
};

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct PlayerData {
    pub collapse: bool,
    pub preferred: std::collections::BTreeSet<SongId>,
    pub daily: BTreeMap<chrono::NaiveDate, super::explore::Day>,
    pub visuals: super::effects::Visuals,
    pub sound: super::sound::Sound,
    pub media_keys_disabled: bool,
    pub liked: Arc<BTreeMap<SongId, i64>>,
    pub history: Arc<BTreeMap<SongId, Listen>>,
    pub playlists: Vec<Playlist>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub lyrics: Arc<BTreeMap<SongId, LyricPrefs>>,
    pub windows: [Option<WindowPosition>; 2],
    #[serde(skip)]
    pub queue: SavedQueue,
    pub queue_revision: Option<u64>,
    // 保存线程第一次收到的快照可能已经是“清空队列”之后的状态。
    #[serde(skip)]
    pub loaded_revision: Option<u64>,
}

/// 坐标相对于对应屏幕的可用区域，恢复时再按当前分辨率限制到屏幕内。
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub(crate) struct WindowPosition {
    pub display: String,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub(crate) struct LyricPrefs {
    pub offset: i64,
    pub binding: Option<LyricBinding>,
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) enum LyricBinding {
    Local {
        file: std::path::PathBuf,
        translation: Option<std::path::PathBuf>,
    },
    Online(crate::lyrics::Choice),
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub(crate) struct Listen {
    pub plays: u32,
    pub millis: u64,
    pub last: i64,
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Playlist {
    pub name: String,
    pub songs: Arc<Vec<SongId>>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct SavedQueue {
    pub original: Arc<Vec<SongId>>,
    // 只有随机模式才需额外保留实际播放顺序。当前歌曲与进度由 Bookmark 记录。
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub shuffled: Arc<Vec<SongId>>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Shelf {
    #[default]
    Home,
    Likes,
    History,
    List(usize),
    Smart(super::explore::Mix),
    Copies,
}

impl PlayerData {
    pub fn replace_queue(&mut self, queue: SavedQueue) {
        self.queue_revision = (!queue.original.is_empty()).then(|| fastrand::u64(..));
        self.queue = queue;
    }

    pub fn toggle_like(&mut self, id: SongId) {
        let liked = Arc::make_mut(&mut self.liked);
        if liked.remove(&id).is_none() {
            liked.insert(id, chrono::Utc::now().timestamp_millis());
        }
    }

    pub fn record(&mut self, id: SongId, new_play: bool, millis: u64) {
        self.record_day(chrono::Local::now().date_naive(), new_play, millis);
        let entry = Arc::make_mut(&mut self.history).entry(id).or_default();
        if new_play || entry.plays == 0 {
            entry.plays = entry.plays.saturating_add(1);
        }
        entry.millis = entry.millis.saturating_add(millis);
        entry.last = chrono::Utc::now().timestamp_millis();
    }

    pub fn title(&self, shelf: Shelf) -> &str {
        match shelf {
            Shelf::Home => "我的歌单",
            Shelf::Likes => "我喜欢的",
            Shelf::History => "最近播放",
            Shelf::List(i) => self.playlists.get(i).map_or("歌单", |p| &p.name),
            Shelf::Smart(mix) => mix.label(),
            Shelf::Copies => "重复音轨",
        }
    }

    pub fn rows(&self, shelf: Shelf, library: &Collection) -> Vec<usize> {
        let recent = |mut entries: Vec<(i64, usize)>| {
            entries.sort_unstable_by_key(|&(when, i)| (std::cmp::Reverse(when), i));
            entries.into_iter().map(|(_, i)| i).collect()
        };
        match shelf {
            Shelf::Home => vec![],
            Shelf::Smart(mix) => mix.rows(self, library),
            Shelf::Copies => vec![],
            Shelf::Likes => recent(
                self.liked
                    .iter()
                    .filter_map(|(&id, &time)| Some((time, library.find(id)?)))
                    .collect(),
            ),
            Shelf::History => recent(
                self.history
                    .iter()
                    .filter_map(|(&id, stats)| Some((stats.last, library.find(id)?)))
                    .collect(),
            ),
            Shelf::List(i) => self.playlists.get(i).map_or_else(Vec::new, |list| {
                list.songs
                    .iter()
                    .filter_map(|&id| library.find(id))
                    .collect()
            }),
        }
    }

    pub fn name(&mut self, edit: Option<usize>, name: &str) -> Result<usize, &'static str> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 40 {
            return Err("歌单名称需要 1 到 40 个字");
        }
        if self
            .playlists
            .iter()
            .enumerate()
            .any(|(i, p)| Some(i) != edit && p.name.eq_ignore_ascii_case(name))
        {
            return Err("已有同名歌单");
        }
        if let Some(i) = edit {
            self.playlists.get_mut(i).ok_or("歌单已删除")?.name = name.to_owned();
            Ok(i)
        } else {
            self.playlists.push(Playlist {
                name: name.to_owned(),
                songs: Default::default(),
            });
            Ok(self.playlists.len() - 1)
        }
    }
}

impl Playlist {
    pub fn add(&mut self, ids: &[SongId]) -> usize {
        let mut seen: HashSet<_> = self.songs.iter().copied().collect();
        let before = self.songs.len();
        Arc::make_mut(&mut self.songs).extend(ids.iter().copied().filter(|id| seen.insert(*id)));
        self.songs.len() - before
    }

    pub fn remove(&mut self, ids: &HashSet<SongId>) {
        Arc::make_mut(&mut self.songs).retain(|id| !ids.contains(id));
    }

    pub fn move_song(&mut self, from: SongId, to: SongId) {
        // 按歌曲定位，避免过滤掉暂时缺失的音轨后写错位置或把它从歌单删掉。
        let index = |id| self.songs.iter().position(|&key| key == id);
        if let (Some(a), Some(b)) = (index(from), index(to)) {
            let songs = Arc::make_mut(&mut self.songs);
            songs.remove(a);
            songs.insert(b, from);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{download::Library, lazer::music::Track};

    fn library(ids: &[u32]) -> Collection {
        Collection::new(
            Default::default(),
            ids.iter()
                .map(|&sid| {
                    let mut song = Track::default();
                    song.sid = sid;
                    song.title = format!("Song {sid}");
                    song
                })
                .collect(),
        )
    }

    #[test]
    fn playlists_follow_song_identity_and_preserve_missing_songs_across_restarts() {
        let original = library(&[1, 2, 3, 4]);
        let [a, b, c, d] = [0, 1, 2, 3].map(|i| original.key(i));
        let mut config: Library = serde_json::from_str("{}").unwrap();
        let data = &mut config.player;
        let i = data.name(None, "  Gym  ").unwrap();
        assert!(data.name(None, "gym").is_err() && data.name(None, " ").is_err());
        assert_eq!(data.name(Some(i), "练习").unwrap(), i);
        assert_eq!(data.playlists[i].add(&[a, b, a, c, d]), 4);
        assert_eq!(data.playlists[i].add(&[c, d]), 0);
        data.toggle_like(c);
        data.record(b, true, 200);
        data.record(b, false, 700);
        data.record(b, true, 300);
        data.replace_queue(SavedQueue {
            original: data.playlists[i].songs.clone(),
            ..Default::default()
        });
        let snapshot = config.snapshot();
        assert!(Arc::ptr_eq(
            &config.player.queue.original,
            &snapshot.player.queue.original
        ));
        config.player.playlists[i].remove(&HashSet::from([d]));
        config.player.toggle_like(c);
        assert!(config.player.liked.is_empty());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("library.json");
        let mut save = Library::writer(path.clone());
        save(&snapshot).unwrap();
        let restored = Library::load_from(&path).unwrap();
        let mut data = restored.player;
        let changed = library(&[4, 3, 1, 5]);
        assert_eq!(data.title(Shelf::List(i)), "练习");
        assert_eq!(data.rows(Shelf::List(i), &changed), [2, 1, 0]);
        assert_eq!(data.rows(Shelf::Likes, &changed), [1]);
        assert!(data.rows(Shelf::History, &changed).is_empty());
        assert_eq!(data.history[&b].plays, 2);
        assert_eq!(data.history[&b].millis, 1200);
        data.playlists[i].move_song(c, a);
        assert_eq!(data.rows(Shelf::List(i), &original), [2, 0, 1, 3]);
        assert_eq!(*data.queue.original, [a, b, c, d]);
        assert!(restored.favorites.is_empty());
    }

    #[test]
    fn large_shuffle_is_not_rewritten_when_only_playback_advances() {
        use std::{
            fs,
            time::{Duration, Instant, SystemTime},
        };
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("library.json");
        let queue_path = path.with_extension("queue.json");
        let mut save = Library::writer(path.clone());
        let mut config = Library::default();
        let songs = library(&(1..=27108).collect::<Vec<_>>());
        let original: Vec<_> = (0..songs.tracks.len()).map(|i| songs.key(i)).collect();
        let mut shuffled = original.clone();
        fastrand::shuffle(&mut shuffled);
        config.player.replace_queue(SavedQueue {
            original: Arc::new(original),
            shuffled: Arc::new(shuffled),
        });
        let started = Instant::now();
        save(&config.snapshot()).unwrap();
        let first = started.elapsed();
        let order = fs::metadata(&queue_path).unwrap().len();
        let time = SystemTime::UNIX_EPOCH + Duration::from_secs(1_500_000_000);
        fs::OpenOptions::new()
            .write(true)
            .open(&queue_path)
            .unwrap()
            .set_modified(time)
            .unwrap();
        let started = Instant::now();
        for i in 1..=10 {
            config.settings.music_resume = Some(songs.tracks[0].bookmark(Duration::from_secs(i)));
            save(&config.snapshot()).unwrap();
        }
        let bytes = fs::metadata(&path).unwrap().len();
        eprintln!(
            "27,108 tracks: queue {order} bytes, config {bytes} bytes, first {first:?}, 10 updates {:?}",
            started.elapsed()
        );
        assert!(bytes < 16 * 1024);
        assert_eq!(fs::metadata(&queue_path).unwrap().modified().unwrap(), time);
        let mut restored = Library::load_from(&path).unwrap();
        assert_eq!(restored.player.queue.shuffled, config.player.queue.shuffled);
        let mut reopened = Library::writer(path.clone());
        reopened(&restored).unwrap();
        assert_eq!(fs::metadata(&queue_path).unwrap().modified().unwrap(), time);
        fs::write(&queue_path, b"broken").unwrap();
        let recovered = Library::load_from(&path).unwrap();
        assert!(recovered.player.queue.original.is_empty());
        assert_eq!(
            recovered.settings.music_resume,
            config.settings.music_resume
        );
        restored.player.replace_queue(Default::default());
        Library::writer(path.clone())(&restored).unwrap();
        assert!(!queue_path.exists());
    }
}
