//! 曲库重新排序后，下标不能作为持久标识。同一个谱面集的不同难度也可能使用不同音轨。
use super::{Collection, Track};
use rodio::Source as _;
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    path::{Path, PathBuf},
    time::Duration,
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bookmark {
    sid: u32,
    set: i64,
    audio: String,
    title: String,
    artist: String,
    position_ms: u64,
}

pub struct Resume {
    pub index: usize,
    pub position: Duration,
    pub duration: Option<Duration>,
    pub art: Option<PathBuf>,
}

impl Track {
    pub fn bookmark(&self, position: Duration) -> Bookmark {
        Bookmark {
            sid: self.sid,
            set: self.set,
            audio: self.audio.clone(),
            title: self.title.clone(),
            artist: self.artist.clone(),
            position_ms: position.as_millis() as u64,
        }
    }
}

impl Bookmark {
    fn matches(&self, track: &Track) -> bool {
        self.sid == track.sid
            && (self.sid != 0 || self.set == track.set)
            && self.audio == track.audio
            && self.title == track.title
            && self.artist == track.artist
    }

    fn position(&self, duration: Option<Duration>) -> Duration {
        let saved = Duration::from_millis(self.position_ms);
        if duration.is_some_and(|total| saved < total) {
            saved
        } else {
            Duration::ZERO
        }
    }
}

impl Collection {
    fn bookmark_index(&self, bookmark: &Bookmark) -> Option<usize> {
        // 先找到用户上次听的那份副本。重新入库后本机键可能变化，再用曲目信息匹配。
        let mut fallback = None;
        for (i, track) in self.tracks.iter().enumerate() {
            if bookmark.matches(track) {
                if track.set == bookmark.set {
                    return Some(i);
                }
                fallback.get_or_insert(i);
            }
        }
        fallback
    }

    // 仅在扫描线程中读取保存曲目的时长和封面。重新进入播放器时不占用音频设备。
    pub fn resume(&self, bookmark: &Bookmark) -> Option<Resume> {
        let index = self.bookmark_index(bookmark)?;
        let mut resume = self.tracks[index].cue(&self.root, index)?;
        resume.position = bookmark.position(resume.duration);
        Some(resume)
    }
}

impl Track {
    /// 在后台读取待播曲目的时长和封面，不创建音频输出设备。
    pub(crate) fn cue(&self, root: &Path, index: usize) -> Option<Resume> {
        let files = self.files(root).ok()?;
        let decoder = crate::music::decoder::file(File::open(files.audio).ok()?).ok()?;
        let duration = decoder.total_duration();
        Some(Resume {
            index,
            position: Duration::ZERO,
            duration,
            art: files.background,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn duplicate_online_sets_keep_distinct_keys_and_restore_the_right_copy() {
        let tracks = |sets: &[i64]| {
            Collection::new(
                PathBuf::new(),
                sets.iter()
                    .map(|&set| Track {
                        sid: 21,
                        set,
                        audio: "same.mp3".into(),
                        title: "Same".into(),
                        ..Default::default()
                    })
                    .collect(),
            )
        };
        let original = tracks(&[2, 7, 3]);
        let changed = tracks(&[7, 3, 2]);
        for (i, new) in [2, 0, 1].into_iter().enumerate() {
            let key = original.key(i);
            assert_eq!(original.find(key), Some(i));
            assert_eq!(changed.find(key), Some(new));
            let mark = original.tracks[i].bookmark(Duration::from_secs(8));
            assert_eq!(changed.bookmark_index(&mark), Some(new));
            assert_eq!(tracks(&[99]).bookmark_index(&mark), Some(0));
        }
    }

    #[test]
    fn bookmarks_reject_other_audio_unrelated_local_sets_and_invalid_times() {
        let mut t = Track {
            sid: 45,
            set: 10,
            title: "Example".into(),
            audio: "track.mp3".into(),
            ..Default::default()
        };
        let mark = t.bookmark(Duration::from_millis(43210));
        t.set = 11;
        assert!(mark.matches(&t));
        t.audio = "short.mp3".into();
        assert!(!mark.matches(&t));
        t.sid = 0;
        let local = t.bookmark(Duration::ZERO);
        t.set = 12;
        assert!(!local.matches(&t));
        assert_eq!(
            mark.position(Some(Duration::from_secs(90))),
            Duration::from_millis(43210)
        );
        assert_eq!(mark.position(Some(Duration::from_secs(10))), Duration::ZERO);
        assert_eq!(mark.position(None), Duration::ZERO);
    }
}
