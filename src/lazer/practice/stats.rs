//! 统计只读当前模式下可见的难度和当前账号的临时汇总表。
//! 文件体积单独按需计算，不占用数据库连接，也不打开任何媒体文件。

use super::{Store, check_cancel};
use anyhow::{Result, ensure};
use rusqlite::types::Value;
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

pub const BINS: usize = 9;

struct Scale {
    column: &'static str,
    unit: &'static str,
    cuts: [u16; BINS - 2],
}

const STARS: Scale = Scale {
    column: "m.stars",
    unit: "★",
    cuts: [2, 3, 4, 5, 6, 7, 8],
};
const BPM: Scale = Scale {
    column: "m.bpm",
    unit: " BPM",
    cuts: [120, 140, 160, 180, 200, 220, 250],
};

impl Scale {
    // 第 0 档留给未定星或缺少 BPM 的难度，其余按 [下界, 上界) 统计。
    fn index(&self, n: f64) -> usize {
        if n <= 0. {
            return 0;
        }
        1 + self
            .cuts
            .partition_point(|&threshold| n >= f64::from(threshold))
    }

    fn label(&self, i: usize) -> String {
        match i {
            1 => format!("< {}", self.cuts[0]),
            2..=7 => format!("{}–{}", self.cuts[i - 2], self.cuts[i - 1]),
            8 => format!("≥ {}", self.cuts[6]),
            _ => "未知".to_owned(),
        }
    }

    fn apply(&self, i: usize, sql: &mut String, args: &mut Vec<Value>) {
        let field = self.column;
        if i == 0 {
            sql.push_str(&format!(" AND {field}<=0"));
        } else if i >= BINS {
            sql.push_str(" AND 0");
        } else {
            if i == 1 {
                sql.push_str(&format!(" AND {field}>0"));
            } else {
                sql.push_str(&format!(" AND {field}>=?"));
                args.push(Value::Integer(i64::from(self.cuts[i - 2])));
            }
            if let Some(&cut) = self.cuts.get(i - 1) {
                sql.push_str(&format!(" AND {field}<?"));
                args.push(Value::Integer(i64::from(cut)));
            }
        }
    }
}

/// 列表跳转保留精确的分档语义，谱师按名称完整匹配，不拼接用户文本到 SQL。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Bucket {
    All,
    Played,
    Unplayed,
    Passed,
    Fc,
    Stars(usize),
    Bpm(usize),
    Creator(String),
}

impl Bucket {
    pub fn caption(&self) -> String {
        match self {
            Self::All => "全部难度".into(),
            Self::Played => "已玩".into(),
            Self::Unplayed => "未玩".into(),
            Self::Passed => "已通过".into(),
            Self::Fc => "已确认 FC".into(),
            Self::Stars(i) => STARS.label(*i),
            Self::Bpm(i) => BPM.label(*i),
            Self::Creator(name) if name.is_empty() => "未标注".into(),
            Self::Creator(name) => name.clone(),
        }
    }

    pub fn label(&self) -> String {
        let caption = self.caption();
        match self {
            Self::Stars(0) => "星级未知".into(),
            Self::Bpm(0) => "BPM 未知".into(),
            Self::Stars(_) => format!("{caption}{}", STARS.unit),
            Self::Bpm(_) => format!("{caption}{}", BPM.unit),
            Self::Creator(_) => format!("谱师 · {caption}"),
            _ => caption,
        }
    }

    pub fn apply(&self, sql: &mut String, args: &mut Vec<Value>) {
        match self {
            Self::All => {}
            Self::Played => sql.push_str(" AND a.attempts>0"),
            Self::Unplayed => sql.push_str(" AND COALESCE(a.attempts,0)=0"),
            Self::Passed => sql.push_str(" AND a.passed=1"),
            Self::Fc => sql.push_str(" AND a.passed=1 AND a.full=1"),
            Self::Stars(i) => STARS.apply(*i, sql, args),
            Self::Bpm(i) => BPM.apply(*i, sql, args),
            Self::Creator(name) => {
                sql.push_str(" AND m.creator=?");
                args.push(name.clone().into());
            }
        }
    }
}

#[derive(Clone, Copy, Default, Debug)]
pub struct Bin {
    pub total: usize,
    pub played: usize,
}

impl Bin {
    fn add(&mut self, played: bool) {
        self.total += 1;
        self.played += usize::from(played);
    }
}

#[derive(Default, Debug)]
pub struct Stats {
    pub total: usize,
    pub played: usize,
    pub passed: usize,
    pub fc: usize,
    pub stars: [Bin; BINS],
    pub bpm: [Bin; BINS],
    pub creators: Vec<(String, Bin)>,
    pub(crate) disk: Disk,
    root: PathBuf,
}

impl Store {
    pub fn statistics(&self, mode: u8, cancel: &AtomicBool) -> Result<Stats> {
        check_cancel(cancel)?;
        ensure!(mode <= 3, "未知的游戏模式");
        let mut stats = Stats {
            root: self.root.clone(),
            ..Default::default()
        };
        let mut names = HashMap::<String, Bin>::new();
        // 一次顺序读取同时生成所有图表。summary 每个哈希只占一行，
        // 因此同一个难度的多次游玩不会重复计算通过数。
        let mut stmt = self.db.prepare(
            "SELECT m.stars,m.bpm,m.creator,COALESCE(a.attempts,0)>0,
                COALESCE(a.passed,0)=1,COALESCE(a.full,0)=1
             FROM maps m LEFT JOIN summary a ON a.hash=m.hash WHERE m.mode=?",
        )?;
        let mut rows = stmt.query([mode])?;
        while let Some(row) = rows.next()? {
            check_cancel(cancel)?;
            let played: bool = row.get(3)?;
            let passed: bool = row.get(4)?;
            stats.total += 1;
            stats.played += usize::from(played);
            stats.passed += usize::from(passed);
            stats.fc += usize::from(passed && row.get::<_, bool>(5)?);
            stats.stars[STARS.index(row.get(0)?)].add(played);
            stats.bpm[BPM.index(row.get(1)?)].add(played);
            let creator = row.get_ref(2)?.as_str()?;
            if let Some(bin) = names.get_mut(creator) {
                bin.add(played)
            } else {
                names.insert(
                    creator.to_owned(),
                    Bin {
                        total: 1,
                        played: usize::from(played),
                    },
                );
            }
        }
        // 只把前九名交给界面；同数按名称排序，刷新或重启后顺序保持一致。
        for (name, bin) in names {
            check_cancel(cancel)?;
            let i = stats.creators.partition_point(|(other, count)| {
                count.total > bin.total || (count.total == bin.total && other < &name)
            });
            if i < BINS {
                stats.creators.insert(i, (name, bin));
                stats.creators.truncate(BINS);
            }
        }
        Ok(stats)
    }
}

#[derive(Debug, Default)]
pub(crate) enum Disk {
    #[default]
    Idle,
    Running(Arc<AtomicBool>),
    Ready(Usage),
    Failed,
}

impl Drop for Disk {
    fn drop(&mut self) {
        if let Self::Running(cancel) = self {
            cancel.store(true, Ordering::Release);
        }
    }
}

impl Stats {
    // 主动取消、离开页面或切换账号都会释放旧的 Disk，通知工作线程停止。
    pub(crate) fn toggle_scan(&mut self) -> Option<(PathBuf, Arc<AtomicBool>)> {
        if matches!(self.disk, Disk::Running(_)) {
            self.disk = Disk::Idle;
            return None;
        }
        let flag = Arc::new(AtomicBool::new(false));
        self.disk = Disk::Running(flag.clone());
        Some((self.root.clone(), flag))
    }

    pub(crate) fn finish_scan(&mut self, flag: &Arc<AtomicBool>, result: Result<Usage>) -> bool {
        if !matches!(&self.disk,Disk::Running(current) if Arc::ptr_eq(current,flag)) {
            return false;
        }
        self.disk = result.map_or(Disk::Failed, Disk::Ready);
        true
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Usage {
    pub bytes: u64,
    pub files: u64,
    pub skipped: u64,
}

fn linked(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return true;
        }
    }
    meta.is_symlink()
}

fn directory(path: &Path, usage: &mut Usage) -> bool {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() && !linked(&meta) => true,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => false,
        _ => {
            usage.skipped += 1;
            false
        }
    }
}

/// 与曲库清理共用 files/a/ab/ab… 存储布局。这里只求总量，不保存哈希到大小
/// 的映射。每份共享资源只出现一次，结果包括所有模式、皮肤及回放的文件长度。
pub(crate) fn measure(root: &Path, cancel: &AtomicBool) -> Result<Usage> {
    check_cancel(cancel)?;
    let files = root.join("files");
    let mut usage = Usage::default();
    ensure!(directory(&files, &mut usage), "无法访问本机资源目录");
    for high in 0..16 {
        let top = files.join(format!("{high:x}"));
        if !directory(&top, &mut usage) {
            continue;
        }
        for low in 0..16 {
            check_cancel(cancel)?;
            let prefix = format!("{high:x}{low:x}");
            let path = top.join(&prefix);
            if !directory(&path, &mut usage) {
                continue;
            }
            let Ok(entries) = fs::read_dir(path) else {
                usage.skipped += 1;
                continue;
            };
            for entry in entries {
                check_cancel(cancel)?;
                let Ok(entry) = entry else {
                    usage.skipped += 1;
                    continue;
                };
                let name = entry.file_name();
                let bytes = name.as_encoded_bytes();
                if bytes.len() != 64
                    || !bytes.starts_with(prefix.as_bytes())
                    || !bytes.iter().all(u8::is_ascii_hexdigit)
                {
                    continue;
                }
                match entry.metadata() {
                    Ok(meta) if meta.is_file() && !linked(&meta) => {
                        usage.files += 1;
                        usage.bytes = usage.bytes.saturating_add(meta.len());
                    }
                    _ => usage.skipped += 1,
                }
            }
        }
    }
    check_cancel(cancel)?;
    Ok(usage)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lazer::practice::{
        fixture,
        query::{Page, Query},
    };
    use rusqlite::{params, params_from_iter};

    fn matched(store: &Store, bucket: &Bucket) -> Result<usize> {
        let mut sql = String::from(
            "SELECT count(*) FROM maps m LEFT JOIN summary a ON a.hash=m.hash WHERE m.mode=?",
        );
        let mut values = vec![Value::Integer(0)];
        bucket.apply(&mut sql, &mut values);
        Ok(store
            .db
            .query_row(&sql, params_from_iter(values), |row| row.get(0))?)
    }

    #[test]
    fn percentages_and_lists_match_for_each_player_and_difficulty() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut store = fixture(dir.path())?;
        let cancel = AtomicBool::new(false);
        let mut q = Query {
            actor: "id:42".into(),
            page: Page::Library,
            ..Default::default()
        };
        // 同一哈希上有两份记录，另有一份无法确认是否 FC 的记录。
        store
            .db
            .execute("UPDATE plays SET full=NULL WHERE key=5", [])?;
        store.search(&q, &cancel)?;
        let stats = store.statistics(0, &cancel)?;
        assert_eq!(
            (stats.total, stats.played, stats.passed, stats.fc),
            (400, 299, 279, 1)
        );
        for (bucket, expected) in [
            (Bucket::All, stats.total),
            (Bucket::Played, stats.played),
            (Bucket::Unplayed, stats.total - stats.played),
            (Bucket::Passed, stats.passed),
            (Bucket::Fc, stats.fc),
        ] {
            assert_eq!(matched(&store, &bucket)?, expected);
        }
        q.actor = "id:51".into();
        store.search(&q, &cancel)?;
        let other = store.statistics(0, &cancel)?;
        assert_eq!((other.total, other.played, other.fc), (400, 19, 0));
        q.mode = 1;
        store.search(&q, &cancel)?;
        let empty = store.statistics(1, &cancel)?;
        assert_eq!(empty.total, 0);
        assert!(empty.creators.is_empty() && matches!(empty.disk, Disk::Idle));
        assert!(store.statistics(1, &AtomicBool::new(true)).is_err());
        Ok(())
    }

    #[test]
    fn buckets_are_disjoint_and_creator_names_remain_parameters() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut store = fixture(dir.path())?;
        let cancel = AtomicBool::new(false);
        let name = "A%'_ OR 1=1 --";
        for (i, (stars, bpm)) in [0., 1.999, 2., 3., 4., 5., 6., 7., 8.]
            .into_iter()
            .zip([0., 119.999, 120., 140., 160., 180., 200., 220., 250.])
            .enumerate()
        {
            store.db.execute(
                "UPDATE maps SET stars=?,bpm=?,creator=? WHERE key=?",
                params![
                    stars,
                    bpm,
                    if i == 0 {
                        name.to_owned()
                    } else {
                        format!("Creator {i}")
                    },
                    i + 1
                ],
            )?;
        }
        store.search(
            &Query {
                actor: "id:42".into(),
                page: Page::Library,
                ..Default::default()
            },
            &cancel,
        )?;
        let stats = store.statistics(0, &cancel)?;
        for i in 0..BINS {
            assert_eq!(matched(&store, &Bucket::Stars(i))?, stats.stars[i].total);
            assert_eq!(matched(&store, &Bucket::Bpm(i))?, stats.bpm[i].total);
            assert!(stats.stars[i].total > 0 && stats.bpm[i].total > 0);
        }
        for bins in [&stats.stars, &stats.bpm] {
            assert_eq!(bins.iter().map(|bin| bin.total).sum::<usize>(), stats.total);
            assert_eq!(
                bins.iter().map(|bin| bin.played).sum::<usize>(),
                stats.played
            );
        }
        assert_eq!(stats.creators.len(), BINS);
        assert_eq!(stats.creators[0].0, "Mapper");
        assert_eq!(stats.creators[1].0, name);
        assert_eq!(matched(&store, &Bucket::Creator(name.into()))?, 1);
        assert_eq!(matched(&store, &Bucket::Stars(99))?, 0);
        Ok(())
    }

    #[test]
    fn disk_scan_counts_only_matching_files_and_stale_jobs_cannot_overwrite_results() -> Result<()>
    {
        let dir = tempfile::tempdir()?;
        let bucket = dir.path().join("files/a/ab");
        fs::create_dir_all(&bucket)?;
        fs::write(bucket.join("ab".repeat(32)), b"shared")?;
        fs::write(bucket.join("cc".repeat(32)), b"misplaced")?;
        fs::write(bucket.join("test"), b"unrelated")?;
        fs::write(dir.path().join("client.realm"), b"not a resource")?;
        let mut stats = Stats {
            root: dir.path().to_owned(),
            ..Default::default()
        };
        let (path, first) = stats.toggle_scan().unwrap();
        assert!(stats.toggle_scan().is_none());
        assert!(first.load(Ordering::Acquire));
        assert!(measure(&path, &first).is_err());
        let (_, second) = stats.toggle_scan().unwrap();
        assert!(!stats.finish_scan(&first, Ok(Usage::default())));
        let size = measure(&path, &second)?;
        assert_eq!(
            size,
            Usage {
                bytes: 6,
                files: 1,
                skipped: 0
            }
        );
        assert!(stats.finish_scan(&second, Ok(size)));
        assert!(matches!(&stats.disk,Disk::Ready(v) if v.bytes==6));
        let (_, closing) = stats.toggle_scan().unwrap();
        drop(stats);
        assert!(closing.load(Ordering::Acquire));
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn disk_scan_does_not_follow_links_in_a_hash_bucket() -> Result<()> {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir()?;
        let files = dir.path().join("files");
        let outside = dir.path().join("elsewhere");
        fs::create_dir_all(files.join("b/bb"))?;
        fs::create_dir_all(outside.join("aa"))?;
        let real = outside.join("aa").join("a".repeat(64));
        fs::write(&real, b"not a resource")?;
        symlink(&outside, files.join("a"))?;
        symlink(&real, files.join("b/bb").join("b".repeat(64)))?;
        let totals = measure(dir.path(), &AtomicBool::new(false))?;
        assert_eq!(
            totals,
            Usage {
                bytes: 0,
                files: 0,
                skipped: 2
            }
        );
        Ok(())
    }
}
