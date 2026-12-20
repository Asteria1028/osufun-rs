//! 按上架日期补图。官方上架时间决定谱面是否入选，编辑谱面的更新时间可能与它不同。
//! 本模块查目录、筛选、报告进度，实际的 `.osz` 文件由下载器从镜像获取。
use crate::{api::Set, download::Package};
mod catalog;
mod index;
use anyhow::{Context, Result, ensure};
pub(crate) use catalog::{Catalog, Credentials};
use catalog::{Filter, Page};
use chrono::{NaiveDate, NaiveDateTime, TimeDelta, Utc};
pub use index::status as scan_status;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::Duration,
};

#[derive(Debug)]
pub struct RateLimited(pub u64);
impl std::fmt::Display for RateLimited {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "官网限流，请在 {} 秒后重试", self.0)
    }
}
impl std::error::Error for RateLimited {}

pub const KEY_TARGET: &str = "osufun://osu.ppy.sh/oauth/v2";

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    pub date: String,
    pub mode: u8,
    pub ranked_only: bool,
    pub config: Option<PathBuf>,
    // A legacy vault flag refers to a different Windows credential.
    #[serde(rename = "v2_vault")]
    pub vault: bool,
    pub ignore_config: bool,
    #[serde(skip)]
    pub config_error: Option<String>,
    /// Set only on the short-lived request copy, never on the library.
    #[serde(skip)]
    pub(crate) supplied: Option<Credentials>,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            date: (Utc::now().date_naive() - TimeDelta::days(30)).to_string(),
            mode: 0,
            ranked_only: false,
            config: None,
            vault: false,
            ignore_config: false,
            config_error: None,
            supplied: None,
        }
    }
}

impl Options {
    pub fn config_path(&self) -> Option<PathBuf> {
        if self.ignore_config || self.vault {
            return None;
        }
        if let Some(p) = &self.config {
            return Some(p.clone());
        }
        let exe = std::env::current_exe().ok();
        let config = dirs::config_dir().map(|p| p.join("osuFun"));
        [
            config,
            exe.as_deref().and_then(Path::parent).map(Path::to_owned),
            std::env::current_dir().ok(),
        ]
        .into_iter()
        .flatten()
        .map(|p| p.join("download_config.json"))
        .find(|p| p.is_file())
    }
    /// Recheck on configuration changes, never parse secrets on every animation frame.
    pub fn inspect_config(&mut self) {
        self.config_error = self
            .config_path()
            .and_then(|p| Credentials::from_file(&p).err())
            .map(|e| e.to_string());
    }
    pub fn configured(&self) -> bool {
        self.vault
            || (self.config_error.is_none() && self.config_path().is_some_and(|p| p.is_file()))
    }
    fn start(&self, end: NaiveDateTime) -> Result<NaiveDateTime> {
        ensure!(self.mode < 4, "无效的游戏模式");
        let day = NaiveDate::parse_from_str(self.date.trim(), "%Y-%m-%d")
            .context("起始日期无效，请输入 YYYY-MM-DD")?;
        ensure!(
            day >= NaiveDate::from_ymd_opt(2007, 1, 1).unwrap(),
            "起始日期应为 2007 年或更晚"
        );
        ensure!(day <= end.date(), "起始日期晚于今天（UTC）");
        Ok(day.and_hms_opt(0, 0, 0).unwrap())
    }
}

pub fn test_key(options: &Options, settings: &crate::network::Settings) -> Result<()> {
    let mut api = Catalog::with_settings(options, settings)?;
    let page = api.page(
        0,
        NaiveDate::from_ymd_opt(2007, 1, 1).unwrap(),
        Filter::Ranked,
        None,
        &AtomicBool::new(false),
    )?;
    ensure!(!page.beatmapsets.is_empty(), "官网未返回谱面，无法验证配置");
    Ok(())
}

fn check(stop: &AtomicBool) -> Result<()> {
    ensure!(!stop.load(Ordering::Relaxed), "已停止检查");
    Ok(())
}

fn sleep_checked(stop: &AtomicBool, interval: Duration) -> Result<()> {
    for _ in 0..interval.as_millis().div_ceil(100) {
        check(stop)?;
        thread::sleep(Duration::from_millis(100));
    }
    Ok(())
}

#[derive(Clone, Debug, Default)]
pub struct Counts {
    pub pages: usize,
    pub found: usize,
    pub installed: usize,
    pub local: usize,
    pub through: String,
    pub note: String,
    pub sync: String,
}

pub struct Report {
    pub counts: Counts,
    pub missing: usize,
    #[cfg(test)]
    pub maps: Vec<Set>,
}

pub struct Request {
    pub options: Options,
    pub kind: Package,
    pub dir: PathBuf,
    pub queued: HashSet<u32>,
}

pub struct Scan<'a> {
    pub installed: &'a HashSet<u32>,
    pub stop: &'a AtomicBool,
    pub full: bool,
    pub end: NaiveDateTime,
    pub stream: bool,
}

impl Request {
    pub fn run(
        &self,
        scan: Scan<'_>,
        settings: &crate::network::Settings,
        progress: impl FnMut(Counts, Vec<Set>),
    ) -> Result<Report> {
        self.run_at(&index::path(), scan, settings, progress)
    }
    fn run_at(
        &self,
        path: &Path,
        scan: Scan<'_>,
        settings: &crate::network::Settings,
        progress: impl FnMut(Counts, Vec<Set>),
    ) -> Result<Report> {
        let mut api = Catalog::with_settings(&self.options, settings)?;
        let mut db = index::Index::open(path, &self.options)?;
        let mut first = true;
        let stop = scan.stop;
        self.scan(&mut db, scan, progress, |filter, lower, cursor| {
            if !first {
                sleep_checked(stop, Duration::from_secs(1))?;
            }
            first = false;
            api.page(self.options.mode, lower, filter, cursor, stop)
        })
    }

    fn scan(
        &self,
        db: &mut index::Index,
        scan: Scan<'_>,
        mut progress: impl FnMut(Counts, Vec<Set>),
        mut page: impl FnMut(Filter, NaiveDate, Option<&str>) -> Result<Page>,
    ) -> Result<Report> {
        let Scan {
            installed,
            stop,
            full,
            end,
            stream,
        } = scan;
        check(stop)?;
        let start = self.options.start(end)?.date();
        let mut state = db.begin(start, end.date(), full)?;
        let filters: &[_] = if self.options.ranked_only {
            &[Filter::Ranked]
        } else {
            &[Filter::Leaderboard, Filter::Qualified]
        };
        let mut seen = HashSet::new();
        let mut report = Report {
            counts: Counts::default(),
            missing: 0,
            #[cfg(test)]
            maps: Vec::new(),
        };
        let mut accept = |set: Set, report: &mut Report, jobs: &mut Vec<Set>| {
            if !seen.insert(set.sid) {
                return;
            }
            report.counts.found += 1;
            if installed.contains(&set.sid) {
                report.counts.installed += 1;
            } else if self.queued.contains(&set.sid) || self.kind.path(&self.dir, set.sid).is_file()
            {
                report.counts.local += 1;
            } else {
                report.missing += 1;
                #[cfg(test)]
                report.maps.push(set.clone());
                if stream {
                    jobs.push(set);
                }
            }
        };
        report.counts.pages = state.pages;
        report.counts.through = state.through.clone();
        report.counts.sync = state.label();
        report.counts.note = if state.pages > 0 {
            "继续上次检查".into()
        } else if state.lower > start {
            format!("增量同步 · {} 起", state.lower)
        } else {
            "正在获取官方上架记录…".into()
        };
        let mut jobs = Vec::new();
        db.read_cached(&state, self.options.mode, stop, |set| {
            accept(set, &mut report, &mut jobs)
        })?;
        progress(report.counts.clone(), jobs);
        let mut restarted = false;
        let mut failures = 0u32;
        while !state.complete {
            check(stop)?;
            let filter = *filters
                .get(state.phase)
                .context("断点与筛选条件不匹配，请重新全量检查")?;
            let result = match page(filter, state.lower, state.cursor.as_deref()) {
                Ok(page) => page,
                Err(e)
                    if !restarted
                        && state.cursor.is_some()
                        && e.downcast_ref::<reqwest::Error>()
                            .and_then(|r| r.status())
                            .is_some_and(|s| matches!(s.as_u16(), 400 | 422)) =>
                {
                    // A cursor rejected after a long pause cannot be translated
                    // into an offset. Replay from the original date, deduplicating by SID.
                    state = db.begin(start, end.date(), true)?;
                    restarted = true;
                    report.counts.note = "游标失效，正在从起始日期重新核对".into();
                    progress(report.counts.clone(), vec![]);
                    continue;
                }
                Err(e) if crate::network::transient(&e) || e.is::<RateLimited>() => {
                    let delay = e
                        .downcast_ref::<RateLimited>()
                        .map(|r| r.0.max(1))
                        .unwrap_or_else(|| (10u64 << failures.min(3)).min(60));
                    ensure!(delay <= 86400, "官网限流，断点已保留，请稍后继续");
                    failures += 1;
                    let reason = if e.is::<RateLimited>() {
                        "官网限流"
                    } else {
                        "官网暂不可用"
                    };
                    report.counts.note = format!(
                        "{reason} · {delay} 秒后自动重试 · 已匹配 {}",
                        report.counts.found
                    );
                    progress(report.counts.clone(), vec![]);
                    sleep_checked(stop, Duration::from_secs(delay))?;
                    continue;
                }
                Err(e) => return Err(e),
            };
            check(stop)?;
            failures = 0;
            let mut next = state.clone();
            let mut hits = vec![];
            for row in result.beatmapsets {
                if row.id == 0
                    || !filter.includes(row.ranked)
                    || !row
                        .beatmaps
                        .iter()
                        .any(|b| !b.convert && b.mode_int == self.options.mode)
                {
                    continue;
                }
                let date = row
                    .ranked_date
                    .context("官网未提供上架日期，已停止以免遗漏谱面")?;
                if date.date_naive() < start || date.naive_utc() > end {
                    continue;
                }
                if filter == Filter::Qualified {
                    next.through = "Qualified".into();
                } else {
                    next.through = next.through.max(date.date_naive().to_string());
                }
                hits.push((
                    Set {
                        sid: row.id,
                        title: row.title,
                        artist: row.artist,
                        creator: row.creator,
                        approved: row.ranked,
                        modes: 1 << self.options.mode,
                        ..Default::default()
                    },
                    date.timestamp(),
                ));
            }
            next.pages += 1;
            next.cursor = result.cursor_string.filter(|c| !c.is_empty());
            next.updated = Utc::now();
            if next.cursor.is_none() {
                next.phase += 1;
                next.complete = next.phase == filters.len();
            }
            check(stop)?;
            // 先把整页数据和下一个游标一起提交，再把待下载项目发回界面。
            // 如果此时退出，下一次可以从本地目录重新核对哪些谱面仍然缺失。
            db.commit(&state, &next, &hits)?;
            state = next;
            let mut jobs = vec![];
            for (set, _) in hits {
                check(stop)?;
                accept(set, &mut report, &mut jobs);
            }
            report.counts.pages = state.pages;
            report.counts.through = state.through.clone();
            report.counts.sync = state.label();
            report.counts.note.clear();
            progress(report.counts.clone(), jobs);
        }
        Ok(report)
    }

    #[cfg(test)]
    fn collect(
        &self,
        start: NaiveDateTime,
        end: NaiveDateTime,
        installed: &HashSet<u32>,
        stop: &AtomicBool,
        mut progress: impl FnMut(Counts),
        mut page: impl FnMut(Filter, Option<&str>) -> Result<Page>,
    ) -> Result<Report> {
        assert_eq!(self.options.start(end)?, start);
        let mut db = index::Index::new(rusqlite::Connection::open_in_memory()?, &self.options)?;
        self.scan(
            &mut db,
            Scan {
                installed,
                stop,
                full: false,
                end,
                stream: false,
            },
            |c, _| progress(c),
            |f, _, c| page(f, c),
        )
    }
}

#[cfg(test)]
pub(crate) fn live_resume(api: &mut Catalog) -> Result<()> {
    let root = tempfile::tempdir()?;
    let end = Utc::now().naive_utc();
    let req = Request {
        options: Options {
            date: (end.date() - TimeDelta::days(60)).to_string(),
            ranked_only: true,
            ..Default::default()
        },
        dir: root.path().to_path_buf(),
        kind: Package::Mini,
        queued: HashSet::new(),
    };
    let path = root.path().join("smoke.sqlite");
    let mut total = 0;
    for step in 1..=2 {
        let mut db = index::Index::open(&path, &req.options)?;
        let stop = AtomicBool::new(false);
        let result = req.scan(
            &mut db,
            Scan {
                installed: &HashSet::new(),
                stop: &stop,
                full: false,
                end,
                stream: false,
            },
            |c, jobs| {
                assert!(jobs.is_empty());
                if c.pages == step {
                    assert!(c.found > total);
                    total = c.found;
                    stop.store(true, Ordering::Relaxed);
                }
            },
            |filter, lower, cursor| {
                assert_eq!(cursor.is_some(), step == 2);
                api.page(0, lower, filter, cursor, &stop)
                    .map_err(|e| anyhow::anyhow!("{e:#}"))
            },
        );
        assert!(
            result.is_err() && stop.load(Ordering::Relaxed),
            "expected a paused check after the page"
        );
        let position = db.saved()?.context("no saved checkpoint")?;
        ensure!(
            position.pages == step && position.cursor.is_some(),
            "wrong checkpoint"
        );
    }
    println!("Official index restored after page 1, {total} unique sets after page 2");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use catalog::{Difficulty, MapRow};
    use std::fs;
    #[test]
    fn vault_request_never_serializes_a_key_and_does_not_fall_back_to_disk() {
        let options = Options {
            vault: true,
            supplied: Some(Credentials::new("123", "test-secret").unwrap()),
            config: Some("legacy.json".into()),
            ..Default::default()
        };
        assert!(options.config_path().is_none());
        let json = serde_json::to_string(&options).unwrap();
        assert!(!json.contains("supplied") && !json.contains("test-secret"));
        let stored: Options = serde_json::from_str(&json).unwrap();
        assert!(stored.vault && stored.supplied.is_none());
        assert!(Catalog::open(&stored).is_err());
        assert!(Credentials::new("foo", "secret").is_err());
        let old: Options = serde_json::from_str(r#"{"vault":true}"#).unwrap();
        assert!(!old.vault);
    }
    fn request(dir: &Path) -> Request {
        Request {
            options: Options {
                date: "2024-02-29".into(),
                mode: 1,
                ..Default::default()
            },
            kind: Package::Mini,
            dir: dir.to_owned(),
            queued: HashSet::from([4]),
        }
    }
    fn row(id: u32, mode: u8, state: i32, stamp: &str) -> MapRow {
        MapRow {
            id,
            beatmaps: vec![Difficulty {
                mode_int: mode,
                convert: false,
            }],
            ranked: state,
            ranked_date: Some(
                NaiveDateTime::parse_from_str(stamp, "%Y-%m-%d %H:%M:%S")
                    .unwrap()
                    .and_utc(),
            ),
            title: "x".into(),
            artist: "artist".into(),
            creator: "user".into(),
        }
    }
    #[test]
    fn date_validation_and_scope() {
        let tmp = tempfile::tempdir().unwrap();
        let mut r = request(tmp.path());
        let end = NaiveDate::from_ymd_opt(2024, 3, 1)
            .unwrap()
            .and_hms_opt(0, 0, 0)
            .unwrap();
        let start = r.options.start(end).unwrap();
        let t = "2024-02-29 00:00:00";
        for invalid in ["2024-02-30", "2024-03-02", "2023-02-29"] {
            r.options.date = invalid.into();
            assert!(r.options.start(end).is_err());
        }
        r.options.date = start.date().to_string();
        for strict in [false, true] {
            r.options.ranked_only = strict;
            let report = r
                .collect(
                    start,
                    end,
                    &HashSet::from([2]),
                    &false.into(),
                    |_| {},
                    |filter, cursor| {
                        assert!(cursor.is_none());
                        assert_eq!(filter == Filter::Ranked, strict);
                        Ok(Page {
                            beatmapsets: vec![
                                row(1, 1, 1, t),
                                row(1, 1, 1, t),
                                row(2, 1, 2, t),
                                row(3, 2, 1, t),
                                row(4, 1, 1, t),
                                row(5, 1, 3, t),
                                row(6, 1, 4, t),
                                row(7, 1, 0, t),
                                row(8, 1, 1, "2024-02-28 23:59:59"),
                                row(9, 1, 1, "2024-03-01 00:00:01"),
                            ],
                            cursor_string: None,
                            error: None,
                        })
                    },
                )
                .unwrap();
            assert_eq!(report.counts.installed, 1);
            assert_eq!(report.counts.local, 1);
            assert_eq!(report.missing, if strict { 1 } else { 3 });
        }
    }
    #[test]
    fn paginates_same_time_without_duplicate_sets_or_infinite_loop() {
        let dir = tempfile::tempdir().unwrap();
        let r = request(dir.path());
        let end = Utc::now().naive_utc();
        let start = r.options.start(end).unwrap();
        let stamp = "2024-02-29 01:00:00";
        let mut n = 0;
        let report = r
            .collect(
                start,
                end,
                &HashSet::new(),
                &false.into(),
                |_| {},
                |f, cursor| {
                    n += 1;
                    let (sid, status, next) = match (f, cursor) {
                        (Filter::Leaderboard, None) => (1, 1, Some("cursor".into())),
                        (Filter::Leaderboard, Some("cursor")) => (2, 1, None),
                        (Filter::Qualified, None) => (3, 3, None),
                        _ => panic!("unexpected request"),
                    };
                    Ok(Page {
                        beatmapsets: vec![row(1, 1, 1, stamp), row(sid, 1, status, stamp)],
                        cursor_string: next,
                        error: None,
                    })
                },
            )
            .unwrap();
        assert_eq!(n, 3);
        assert_eq!(report.missing, 3);
        assert!(
            r.collect(
                start,
                end,
                &HashSet::new(),
                &false.into(),
                |_| {},
                |_, _| Ok(Page {
                    beatmapsets: vec![],
                    cursor_string: Some("loop".into()),
                    error: None
                })
            )
            .is_err()
        );
        assert!(
            r.collect(
                start,
                end,
                &HashSet::new(),
                &true.into(),
                |_| {},
                |_, _| panic!("cancelled")
            )
            .is_err()
        );
    }

    #[test]
    fn durable_resume_rechecks_installs_and_streams_only_when_requested() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("scan.sqlite3");
        let mut q = request(tmp.path());
        let end = NaiveDate::from_ymd_opt(2024, 3, 20)
            .unwrap()
            .and_hms_opt(12, 0, 0)
            .unwrap();
        let t = "2024-03-01 04:00:00";
        let page = |ids: &[u32], state, next: Option<&str>| Page {
            beatmapsets: ids.iter().map(|i| row(*i, 1, state, t)).collect(),
            cursor_string: next.map(Into::into),
            error: None,
        };
        let stop = AtomicBool::new(false);
        let empty = HashSet::new();
        let opts = |stream| Scan {
            installed: &empty,
            stop: &stop,
            full: false,
            end,
            stream,
        };
        let mut jobs = vec![];
        {
            let mut db = index::Index::open(&path, &q.options)?;
            let err = q.scan(
                &mut db,
                opts(true),
                |counts, maps| {
                    jobs.extend(maps.into_iter().map(|s| s.sid));
                    if counts.pages == 1 {
                        stop.store(true, Ordering::Relaxed);
                    }
                },
                |f, _, c| {
                    assert_eq!((f, c), (Filter::Leaderboard, None));
                    Ok(page(&[1, 2, 2, 4], 1, Some("a+/=")))
                },
            );
            assert!(err.is_err());
            assert_eq!(jobs, [1, 2]);
            assert_eq!(db.saved()?.unwrap().cursor.as_deref(), Some("a+/="));
        }
        stop.store(false, Ordering::Relaxed);
        q.queued.insert(2);
        let installed = HashSet::from([1]);
        let mut db = index::Index::open(&path, &q.options)?;
        let result = q.scan(
            &mut db,
            Scan {
                installed: &installed,
                ..opts(false)
            },
            |_, maps| assert!(maps.is_empty()),
            |f, _, c| match (f, c) {
                (Filter::Leaderboard, Some("a+/=")) => Ok(page(&[1, 3], 1, None)),
                (Filter::Qualified, None) => Ok(page(&[6], 3, None)),
                _ => panic!("resumed from wrong cursor"),
            },
        )?;
        assert_eq!(result.counts.installed, 1);
        assert_eq!(result.counts.local, 2);
        assert_eq!(result.missing, 2);
        assert!(db.saved()?.unwrap().complete);
        let mut queued = vec![];
        let report = q.scan(
            &mut db,
            Scan {
                installed: &installed,
                ..opts(true)
            },
            |_, maps| queued.extend(maps.into_iter().map(|m| m.sid)),
            |f, lower, c| {
                assert_eq!(lower.to_string(), "2024-03-19");
                assert!(c.is_none());
                assert!(matches!(f, Filter::Qualified | Filter::Leaderboard));
                Ok(page(&[], 1, None))
            },
        )?;
        assert_eq!(queued, [3]);
        assert_eq!(report.counts.found, 4); // stale Qualified is not replayed
        for (mode, strict, date) in [
            (0, false, "2024-02-29"),
            (1, true, "2024-02-29"),
            (1, false, "2024-03-01"),
        ] {
            let mut o = q.options.clone();
            o.mode = mode;
            o.ranked_only = strict;
            o.date = date.to_string();
            assert!(index::Index::open(&path, &o)?.saved()?.is_none());
        }
        Ok(())
    }

    #[test]
    fn qualified_resume_rechecks_rankings_after_midnight() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let q = request(tmp.path());
        let mut db = index::Index::new(rusqlite::Connection::open_in_memory()?, &q.options)?;
        let start = NaiveDate::from_ymd_opt(2024, 2, 29).unwrap();
        let today = NaiveDate::from_ymd_opt(2024, 3, 12).unwrap();
        let old = db.begin(start, today, false)?;
        let mut qualified = old.clone();
        qualified.phase = 1;
        qualified.pages = 3;
        qualified.cursor = Some("qualified".into());
        db.commit(&old, &qualified, &[])?;
        let same_day = db.begin(start, today, false)?;
        assert_eq!(same_day.cursor.as_deref(), Some("qualified"));
        let next = db.begin(start, today + TimeDelta::days(3), false)?;
        assert!(next.cursor.is_none());
        assert_eq!((next.phase, next.lower), (0, today - TimeDelta::days(1)));
        Ok(())
    }

    #[test]
    fn automatic_recovery_reuses_cursor_and_respects_rate_limit() -> Result<()> {
        let root = tempfile::tempdir()?;
        let mut q = request(root.path());
        q.options.ranked_only = true;
        let mut db = index::Index::new(rusqlite::Connection::open_in_memory()?, &q.options)?;
        let mut calls = 0;
        let mut waiting = false;
        let mut received = vec![];
        let report = q.scan(
            &mut db,
            Scan {
                installed: &HashSet::new(),
                stop: &false.into(),
                full: false,
                end: Utc::now().naive_utc(),
                stream: true,
            },
            |c, jobs| {
                waiting |= c.note.contains("自动重试");
                received.extend(jobs.into_iter().map(|m| m.sid));
            },
            |_, _, cursor| {
                calls += 1;
                if calls == 1 {
                    assert!(cursor.is_none());
                } else {
                    assert_eq!(cursor, Some("saved"));
                }
                if calls == 2 {
                    return Err(RateLimited(1).into());
                }
                Ok(Page {
                    beatmapsets: vec![row(calls, 1, 1, "2024-03-01 00:00:00")],
                    cursor_string: (calls == 1).then(|| "saved".into()),
                    error: None,
                })
            },
        )?;
        assert_eq!(report.counts.pages, 2);
        assert!(waiting);
        assert_eq!(received, [1, 3]);
        Ok(())
    }

    #[test]
    fn incomplete_page_does_not_advance_or_partially_enqueue() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let q = request(tmp.path());
        let mut db = index::Index::open(&tmp.path().join("checkpoint.sqlite"), &q.options)?;
        let end = Utc::now().naive_utc();
        let bad = || {
            let mut r = row(2, 1, 1, "2024-03-01 00:00:00");
            r.ranked_date = None;
            r
        };
        let err = q.scan(
            &mut db,
            Scan {
                installed: &HashSet::new(),
                stop: &false.into(),
                full: false,
                end,
                stream: true,
            },
            |_, jobs| assert!(jobs.is_empty()),
            |_, _, _| {
                Ok(Page {
                    beatmapsets: vec![row(1, 1, 1, "2024-03-01 00:00:00"), bad()],
                    cursor_string: Some("uncommitted".into()),
                    error: None,
                })
            },
        );
        assert!(err.is_err());
        let saved = db.saved()?.unwrap();
        assert_eq!(saved.pages, 0);
        db.read_cached(&saved, 1, &false.into(), |_| panic!("partial page saved"))?;
        Ok(())
    }

    #[test]
    #[ignore = "Reads API v2 credentials and local lazer library for a read-only end-to-end scan"]
    fn live_check() {
        let dir = tempfile::tempdir().unwrap();
        let config = std::env::var_os("OSUFUN_TEST_CONFIG")
            .map(PathBuf::from)
            .expect("OSUFUN_TEST_CONFIG");
        let path = crate::lazer::Location::default().resolve().unwrap();
        let ids = crate::lazer::Index::default().load(&path).unwrap();
        let mut q = request(dir.path());
        q.options.config = Some(config);
        q.options.date = std::env::var("OSUFUN_TEST_SINCE")
            .unwrap_or_else(|_| (Utc::now().date_naive() - TimeDelta::days(30)).to_string());
        q.options.mode = 0;
        q.queued.clear();
        let temp_index = tempfile::tempdir().unwrap();
        let report = q
            .run_at(
                &temp_index.path().join("index.sqlite"),
                Scan {
                    installed: &ids,
                    stop: &false.into(),
                    end: Utc::now().naive_utc(),
                    full: true,
                    stream: false,
                },
                &Default::default(),
                |_, _| {},
            )
            .unwrap();
        println!("{:?}; missing {}", report.counts, report.missing);
        assert!(report.counts.found > 0);
        assert_eq!(
            report.counts.found,
            report.counts.installed + report.missing
        );
        assert!(
            report
                .maps
                .iter()
                .all(|m| m.modes == 1 && !ids.contains(&m.sid))
        );
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }
}
