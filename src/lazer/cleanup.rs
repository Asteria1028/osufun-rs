//! 以谱面集为单位筛选和清理。辅助进程只处理临时快照，
//! 原库的备份、校验和最终替换由 Rust 存储模块负责。
use super::Location;
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::{collections::HashSet, sync::Arc};

#[cfg(lazer_library)]
mod storage;

#[derive(Deserialize, Debug, Clone, Default)]
pub struct Entry {
    pub id: String,
    pub sid: u32,
    pub title: String,
    pub artist: String,
    pub mapper: String,
    pub status: i32,
    pub count: usize,
    pub modes: u8,
    pub stars: f64,
    pub lowest: f64,
    pub bpm: Option<f64>,
    pub added: i64,
    pub keys: u8,
    pub video: bool,
    pub storyboard: bool,
    #[serde(skip)]
    pub bytes: Option<u64>,
    pub length: f64,
    pub played: Option<i64>,
    pub scored: bool,
    pub collected: bool,
    #[serde(skip)]
    pub search: String,
}

#[derive(Default)]
pub struct Snapshot {
    pub total: usize,
    pub measured: bool,
    pub entries: Vec<Entry>,
    #[cfg(lazer_library)]
    pub root: std::path::PathBuf,
    #[cfg(lazer_library)]
    digest: [u8; 32],
}

#[derive(Clone)]
pub struct Filter {
    pub threshold: String,
    pub above: bool,
    pub added: usize,
    pub count: usize,
    pub bpm: usize,
    pub keys: usize,
    pub media: usize,
    pub size: usize,
    pub query: String,
    pub mode: Option<u8>,
    pub status: usize,
    pub history: usize,
    pub length: usize,
    pub keep_scores: bool,
    pub keep_collections: bool,
    pub keep_favorites: bool,
}

impl Default for Filter {
    fn default() -> Self {
        Self {
            threshold: "3.00".into(),
            above: false,
            added: 0,
            count: 0,
            bpm: 0,
            keys: 0,
            media: 0,
            size: 0,
            query: String::new(),
            mode: None,
            status: 0,
            history: 0,
            length: 0,
            keep_scores: true,
            keep_collections: true,
            keep_favorites: true,
        }
    }
}

pub const SIZE_MIB: [u64; 5] = [0, 5, 10, 20, 50];

/// 只统计通过当前筛选的谱面。一套可以同时命中多种保留规则，总数只加一次。
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Protection {
    pub total: usize,
    pub scored: usize,
    pub collected: usize,
    pub favorite: usize,
}

impl Filter {
    pub fn standard_count(&self) -> usize {
        usize::from(self.mode.is_some())
            + [self.status, self.history, self.length]
                .into_iter()
                .filter(|v| *v != 0)
                .count()
    }

    pub fn advanced_count(&self) -> usize {
        [
            self.added, self.count, self.bpm, self.keys, self.media, self.size,
        ]
        .into_iter()
        .filter(|v| *v != 0)
        .count()
    }

    pub fn matches_size(&self, bytes: Option<u64>) -> bool {
        self.size == 0
            || SIZE_MIB
                .get(self.size)
                .is_some_and(|mib| bytes.is_some_and(|n| n >= mib * 1024 * 1024))
    }

    fn extra_matches(&self, e: &Entry, now: i64) -> bool {
        let age = now.saturating_sub(e.added);
        let added = match self.added {
            0 => true,
            _ if e.added <= 0 || age < 0 => false,
            1 => age <= 7 * 86400,
            2 => age <= 30 * 86400,
            3 => age > 90 * 86400,
            4 => age > 365 * 86400,
            _ => false,
        };
        let count = match self.count {
            0 => true,
            1 => e.count == 1,
            2 => (2..=3).contains(&e.count),
            3 => (4..=6).contains(&e.count),
            4 => e.count >= 7,
            _ => false,
        };
        let bpm = self.bpm == 0
            || e.bpm.is_some_and(|v| {
                v.is_finite()
                    && v > 0.
                    && match self.bpm {
                        1 => v < 120.,
                        2 => (120.0..180.).contains(&v),
                        3 => (180.0..220.).contains(&v),
                        4 => v >= 220.,
                        _ => false,
                    }
            });
        let keys = self.keys == 0
            || (e.modes == 8 && (1..=4).contains(&self.keys) && e.keys as usize == self.keys + 3);
        let media = match self.media {
            0 => true,
            1 => e.video,
            2 => !e.video,
            3 => e.storyboard,
            _ => false,
        };
        added && count && bpm && keys && media && self.matches_size(e.bytes)
    }
    pub fn limit(&self) -> Result<Option<f64>> {
        let text = self.threshold.trim();
        if text.is_empty() {
            ensure!(
                !self.query.is_empty() || self.standard_count() > 0 || self.advanced_count() > 0,
                "请至少设置一项筛选条件"
            );
            return Ok(None);
        }
        let star = text
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite() && *v > 0. && *v <= 100.)
            .context("请输入大于 0、最多 100 的星级")?;
        Ok(Some(star))
    }

    fn matches(&self, entry: &Entry, limit: Option<f64>, now: i64) -> bool {
        if !entry.stars.is_finite()
            || entry.stars <= 0.
            || entry.count == 0
            || entry.sid == 0
            || limit.is_some_and(|limit| {
                if self.above {
                    !entry.lowest.is_finite() || entry.lowest <= limit
                } else {
                    entry.stars >= limit
                }
            })
            || self
                .mode
                .is_some_and(|mode| mode >= 4 || entry.modes != 1 << mode)
            || (!self.query.is_empty() && !entry.search.contains(&self.query))
        {
            return false;
        }
        let status = match self.status {
            0 => true,
            1 => matches!(entry.status, 1 | 2),
            2 => entry.status == 4,
            3 => !matches!(entry.status, 1 | 2 | 4),
            _ => false,
        };
        let played = match self.history {
            0 => true,
            1 => entry.played.is_none() && !entry.scored,
            2 | 3 => {
                let days = if self.history == 2 { 30 } else { 90 };
                entry.played.is_some_and(|last| last < now - days * 86400)
            }
            _ => false,
        };
        let short = match self.length {
            0 => true,
            1..=3 => entry.length > 0. && entry.length < [0., 60000., 90000., 120000.][self.length],
            _ => false,
        };
        status && played && short && self.extra_matches(entry, now)
    }

    fn protection(&self, entry: &Entry, favorites: &HashSet<u32>) -> [bool; 3] {
        [
            self.keep_scores && entry.scored,
            self.keep_collections && entry.collected,
            self.keep_favorites && favorites.contains(&entry.sid),
        ]
    }

    pub fn candidates(
        &self,
        scan: &Snapshot,
        favorites: &HashSet<u32>,
        now: i64,
    ) -> Result<(Vec<usize>, Protection)> {
        let limit = self.limit()?;
        let mut skipped = Protection::default();
        let mut rows = Vec::new();
        for (index, entry) in scan.entries.iter().enumerate() {
            if self.matches(entry, limit, now) {
                let [scored, collected, favorite] = self.protection(entry, favorites);
                if scored || collected || favorite {
                    skipped.total += 1;
                    skipped.scored += usize::from(scored);
                    skipped.collected += usize::from(collected);
                    skipped.favorite += usize::from(favorite);
                } else {
                    rows.push(index);
                }
            }
        }
        Ok((rows, skipped))
    }
}

pub struct Undo {
    pub count: usize,
    #[cfg(lazer_library)]
    backup: storage::Backup,
}

pub struct Plan {
    pub scan: Arc<Snapshot>,
    pub filter: Filter,
    pub selected: HashSet<usize>,
    pub favorites: HashSet<u32>,
}

impl Plan {
    /// 执行前重新检查每个选中项。界面的筛选结果可能已经过期，
    /// 存储层还会继续核对实际曲库是否与扫描快照一致。
    pub fn validate(&self) -> Result<()> {
        ensure!(!self.selected.is_empty(), "请先勾选要删除的谱面集");
        let limit = self.filter.limit()?;
        let now = chrono::Utc::now().timestamp();
        for &i in &self.selected {
            let e = self.scan.entries.get(i).context("列表已更新，请重新选择")?;
            ensure!(
                self.filter.matches(e, limit, now)
                    && !self.filter.protection(e, &self.favorites).contains(&true),
                "筛选条件或保护状态已改变，请重新确认"
            );
        }
        Ok(())
    }
}

#[cfg(lazer_library)]
pub use storage::{apply, scan, undo};

#[cfg(not(lazer_library))]
mod unavailable {
    use super::*;
    const UNAVAILABLE: &str = "当前构建缺少曲库管理组件，请使用包含该组件的完整版本";
    pub fn scan(_: Location, _: bool, _: &std::sync::atomic::AtomicBool) -> Result<Snapshot> {
        anyhow::bail!(UNAVAILABLE)
    }
    pub fn apply(_: Location, plan: Plan) -> Result<Undo> {
        plan.validate()?;
        anyhow::bail!(UNAVAILABLE)
    }
    pub fn undo(_: Location, _: &Undo) -> Result<()> {
        anyhow::bail!(UNAVAILABLE)
    }
}
#[cfg(not(lazer_library))]
pub use unavailable::{apply, scan, undo};
#[cfg(test)]
pub(crate) fn fixture() -> Snapshot {
    let mut entries = Vec::new();
    for (i, stars) in [1.5, 2.999, 3., 4., -1., f64::NAN, 1.7, 1.6, 2.5, 1.8]
        .into_iter()
        .enumerate()
    {
        let sid = i as u32 + 1;
        entries.push(Entry {
            id: sid.to_string(),
            sid,
            title: format!("Example {sid}"),
            artist: "Artist".into(),
            mapper: "Mapper".into(),
            search: format!("example {sid} artist mapper"),
            status: if i == 1 { 4 } else { 1 },
            modes: if i == 1 { 3 } else { 1 },
            stars,
            length: if i == 1 { 60_000. } else { 51_000. },
            count: if i == 6 { 0 } else { 3 },
            scored: i == 7,
            collected: i == 8,
            played: (i == 1).then_some(1_000_000),
            lowest: stars / 2.,
            bpm: Some(135.),
            added: 10,
            video: i == 1,
            ..Default::default()
        });
    }
    Snapshot {
        total: entries.len(),
        entries,
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn strict_set_limit_and_protections() {
        let sets = fixture();
        let favorites = HashSet::from([10]);
        let mut f = Filter::default();
        assert_eq!(
            f.candidates(&sets, &favorites, 0).unwrap(),
            (
                vec![0, 1],
                Protection {
                    total: 3,
                    scored: 1,
                    collected: 1,
                    favorite: 1
                }
            )
        );
        let (_, overlap) = f.candidates(&sets, &HashSet::from([8, 9, 10]), 0).unwrap();
        assert_eq!(
            overlap,
            Protection {
                total: 3,
                scored: 1,
                collected: 1,
                favorite: 3
            }
        );
        for invalid in ["", "0", "-4", "NaN", "inf", "5.0a"] {
            f.threshold = invalid.into();
            assert!(f.limit().is_err());
        }
        f.threshold = "3".into();
        f.keep_collections = false;
        f.keep_scores = false;
        f.keep_favorites = false;
        assert_eq!(
            f.candidates(&sets, &favorites, 0).unwrap().0,
            vec![0, 1, 7, 8, 9]
        );
        f.mode = Some(0);
        assert!(!f.candidates(&sets, &favorites, 0).unwrap().0.contains(&1));
    }
    #[test]
    fn upper_and_lower_bounds_include_all_difficulties() {
        let mut e = Entry {
            sid: 13,
            stars: 8.6,
            lowest: 7.,
            count: 3,
            ..Default::default()
        };
        let f = Filter {
            above: true,
            threshold: "7".into(),
            ..Default::default()
        };
        assert!(!f.matches(&e, f.limit().unwrap(), 0));
        e.lowest = 2.;
        assert!(!f.matches(&e, f.limit().unwrap(), 0));
        e.lowest = 7.001;
        assert!(f.matches(&e, f.limit().unwrap(), 0));
        e.lowest = f64::NAN;
        assert!(!f.matches(&e, f.limit().unwrap(), 0));
    }

    #[test]
    fn age_keys_media_count_size_and_tempo_are_intersections() {
        let now = 2_000_000_000;
        let mut e = Entry {
            sid: 4,
            modes: 8,
            stars: 2.,
            keys: 4,
            count: 3,
            video: true,
            added: now - 86400 * 7,
            bytes: Some(10 * 1024 * 1024),
            bpm: Some(180.),
            ..Default::default()
        };
        let mut f = Filter {
            threshold: String::new(),
            size: 2,
            media: 1,
            bpm: 3,
            keys: 1,
            added: 1,
            count: 2,
            ..Default::default()
        };
        assert_eq!(f.limit().unwrap(), None);
        assert!(f.matches(&e, None, now));
        assert!(!f.matches(&e, None, now + 1));
        for bad in [
            Entry {
                modes: 9,
                ..e.clone()
            },
            Entry {
                keys: 7,
                ..e.clone()
            },
            Entry {
                count: 4,
                ..e.clone()
            },
            Entry {
                added: 0,
                ..e.clone()
            },
            Entry {
                video: false,
                ..e.clone()
            },
            Entry {
                bpm: Some(220.),
                ..e.clone()
            },
            Entry {
                bpm: None,
                ..e.clone()
            },
            Entry {
                bytes: Some(10 * 1024 * 1024 - 1),
                ..e.clone()
            },
            Entry {
                bytes: None,
                ..e.clone()
            },
        ] {
            assert!(!f.matches(&bad, None, now));
        }
        f.media = 3;
        assert!(!f.matches(&e, None, now));
        e.storyboard = true;
        assert!(f.matches(&e, None, now));
        f.added = 4;
        assert!(!f.matches(&e, None, now));
        assert!(f.matches(&e, None, now + 366 * 86400));
    }

    #[test]
    fn combined_filters_do_not_expand_selection() {
        let sets = fixture();
        let fav = HashSet::from([10]);
        let mut f = Filter {
            length: 1,
            ..Default::default()
        };
        assert_eq!(f.candidates(&sets, &fav, 0).unwrap().0, vec![0]);
        f.length = 0;
        f.history = 1;
        assert_eq!(f.candidates(&sets, &fav, 0).unwrap().0, vec![0]);
        f.history = 2;
        f.threshold.clear();
        f.query = "example 2".into();
        f.status = 2;
        let cutoff = 1_000_000 + 30 * 86400;
        assert!(f.candidates(&sets, &fav, cutoff).unwrap().0.is_empty());
        assert_eq!(f.candidates(&sets, &fav, cutoff + 1).unwrap().0, vec![1]);
        let plan = Plan {
            scan: Arc::new(sets),
            selected: HashSet::from([0, 1]),
            favorites: fav,
            filter: f,
        };
        assert!(plan.validate().is_err());
    }
}
