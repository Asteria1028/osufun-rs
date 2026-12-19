//! Date-based discovery uses the official ranking timestamp, not last_update.
//! The mirror remains the source of .osz files.
use crate::{api::Set, download::Package};
use anyhow::{Context, Result, bail, ensure};
use chrono::{NaiveDate, NaiveDateTime, TimeDelta, Utc};
use reqwest::{blocking::Client, redirect::Policy};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::Duration,
};

const LIMIT: usize = 500;
pub const KEY_TARGET: &str = "osufun://api.osu.ppy.sh/v1";
const FORMAT: &str = "%Y-%m-%d %H:%M:%S";

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    pub date: String,
    pub mode: u8,
    pub ranked_only: bool,
    pub config: Option<PathBuf>,
    pub vault: bool,
    pub ignore_config: bool,
    /// Set only on the short-lived request copy, never on the library.
    #[serde(skip)]
    pub(crate) supplied: Option<String>,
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
    pub fn configured(&self) -> bool {
        self.vault || self.config_path().is_some_and(|p| p.is_file())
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

#[derive(Deserialize)]
struct Credentials {
    #[serde(alias = "apiKey")]
    api_key: String,
}
pub fn valid_key(key: &str) -> bool {
    key.len() == 40 && key.bytes().all(|b| b.is_ascii_hexdigit())
}
pub fn test_key(options: &Options) -> Result<()> {
    let catalog = Catalog::open(options)?;
    let response = catalog
        .client
        .get("https://osu.ppy.sh/api/get_beatmaps")
        .query(&[("k", catalog.credentials.api_key.as_str()), ("limit", "1")])
        .timeout(Duration::from_secs(12))
        .send()
        .map_err(|_| anyhow::anyhow!("无法连接官网，未能验证密钥"))?;
    ensure!(
        response.status().is_success(),
        "验证失败（HTTP {}），请检查密钥和网络",
        response.status().as_u16()
    );
    ensure!(
        response
            .json::<Vec<MapRow>>()
            .is_ok_and(|rows| !rows.is_empty()),
        "官网未返回谱面，无法确认密钥有效"
    );
    Ok(())
}
fn credentials(path: &Path) -> Result<Credentials> {
    let json = fs::read_to_string(path).context("无法读取 API 配置文件")?;
    let mut cfg: Credentials = serde_json::from_str(json.trim_start_matches('\u{feff}'))
        .map_err(|_| anyhow::anyhow!("配置应包含 api_key 或 apiKey 字段"))?;
    cfg.api_key = cfg.api_key.trim().to_owned();
    ensure!(valid_key(&cfg.api_key), "请检查配置内的 osu! API v1 密钥");
    Ok(cfg)
}

#[derive(Deserialize)]
struct MapRow {
    beatmapset_id: String,
    mode: String,
    approved: String,
    approved_date: Option<String>,
    #[serde(default)]
    title: String,
    #[serde(default)]
    artist: String,
    #[serde(default)]
    creator: String,
}

struct Catalog {
    client: Client,
    credentials: Credentials,
}
impl Catalog {
    fn open(options: &Options) -> Result<Self> {
        let credentials = if options.vault {
            let key = options
                .supplied
                .as_deref()
                .filter(|v| valid_key(v))
                .context("无法读取已保存密钥，请在设置中重新保存")?;
            Credentials {
                api_key: key.into(),
            }
        } else {
            let path = options
                .config_path()
                .context("请在设置的账号与数据中配置 API v1 密钥")?;
            credentials(&path)?
        };
        let client = Client::builder()
            .user_agent(concat!("osuFun/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(40))
            .redirect(Policy::none())
            .build()?;
        Ok(Self {
            client,
            credentials,
        })
    }

    fn page(&self, mode: u8, since: NaiveDateTime, stop: &AtomicBool) -> Result<Vec<MapRow>> {
        for attempt in 0..=3 {
            if attempt > 0 {
                sleep_checked(stop, Duration::from_secs(2u64.pow(attempt)))?
            }
            check(stop)?;
            // Never include the request URL (which contains k) in errors or logs.
            let response = self
                .client
                .get("https://osu.ppy.sh/api/get_beatmaps")
                .query(&[
                    ("k", self.credentials.api_key.as_str()),
                    ("m", &mode.to_string()),
                    ("since", &since.format(FORMAT).to_string()),
                    ("a", "0"),
                    ("limit", "500"),
                ])
                .send();
            let response = match response {
                Err(_) if attempt < 3 => continue,
                Err(_) => bail!("连接 osu! API 失败，请稍后重试"),
                Ok(r) => r,
            };
            let status = response.status();
            if (status.is_server_error() || status.as_u16() == 429) && attempt < 3 {
                continue;
            }
            ensure!(
                status.is_success(),
                "osu! API 返回 HTTP {}，请检查网络及 API 配置",
                status.as_u16()
            );
            return response
                .json::<Vec<MapRow>>()
                .map_err(|_| anyhow::anyhow!("osu! API 未返回有效谱面列表，请核对密钥及权限"));
        }
        unreachable!()
    }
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
}

pub struct Report {
    pub counts: Counts,
    pub missing: Vec<Set>,
}

pub struct Request {
    pub options: Options,
    pub kind: Package,
    pub dir: PathBuf,
    pub queued: HashSet<u32>,
}

impl Request {
    pub fn run(
        &self,
        installed: &HashSet<u32>,
        stop: &AtomicBool,
        progress: impl FnMut(Counts),
    ) -> Result<Report> {
        let end = Utc::now().naive_utc();
        let start = self.options.start(end)?;
        let api = Catalog::open(&self.options)?;
        let mut first = true;
        self.collect(start, end, installed, stop, progress, |since| {
            if !first {
                sleep_checked(stop, Duration::from_secs(1))?;
            }
            first = false;
            api.page(self.options.mode, since, stop)
        })
    }

    fn collect(
        &self,
        start: NaiveDateTime,
        end: NaiveDateTime,
        installed: &HashSet<u32>,
        stop: &AtomicBool,
        mut progress: impl FnMut(Counts),
        mut page: impl FnMut(NaiveDateTime) -> Result<Vec<MapRow>>,
    ) -> Result<Report> {
        // "since" is exclusive and only has second precision. Re-request the
        // final second on a full page to avoid losing sets that share its date.
        let mut since = start - TimeDelta::seconds(1);
        let mut seen = HashSet::new();
        let mut report = Report {
            counts: Counts::default(),
            missing: vec![],
        };
        loop {
            check(stop)?;
            let rows = page(since)?;
            check(stop)?;
            let full = rows.len() >= LIMIT;
            let mut latest = since;
            for row in rows {
                let approved = row.approved.parse::<i32>().context("无效的上架状态")?;
                if approved <= 0 {
                    continue;
                }
                let date = NaiveDateTime::parse_from_str(
                    row.approved_date.as_deref().context("缺少上架日期")?,
                    FORMAT,
                )
                .context("无法解析上架日期")?;
                latest = latest.max(date);
                if date < start
                    || date > end
                    || (self.options.ranked_only && !matches!(approved, 1 | 2))
                    || row.mode.parse::<u8>()? != self.options.mode
                {
                    continue;
                }
                let sid = row
                    .beatmapset_id
                    .parse::<u32>()
                    .context("无效的谱面集 ID")?;
                if sid == 0 || !seen.insert(sid) {
                    continue;
                }
                report.counts.found += 1;
                if installed.contains(&sid) {
                    report.counts.installed += 1;
                    continue;
                }
                if self.queued.contains(&sid) || self.kind.path(&self.dir, sid).is_file() {
                    report.counts.local += 1;
                    continue;
                }
                report.missing.push(Set {
                    sid,
                    title: row.title,
                    artist: row.artist,
                    creator: row.creator,
                    approved,
                    modes: 1 << self.options.mode,
                    ..Default::default()
                });
            }
            report.counts.pages += 1;
            report.counts.through = latest.max(start).min(end).date().to_string();
            progress(report.counts.clone());
            if !full || latest > end {
                break;
            }
            let next = latest - TimeDelta::seconds(1);
            ensure!(
                next > since,
                "上架时间 {} 的分页无法推进，已停止以免遗漏谱面",
                latest
            );
            since = next;
        }
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn vault_request_never_serializes_a_key_and_does_not_fall_back_to_disk() {
        let options = Options {
            vault: true,
            supplied: Some("a".repeat(40)),
            config: Some("legacy.json".into()),
            ..Default::default()
        };
        assert!(options.config_path().is_none());
        let json = serde_json::to_string(&options).unwrap();
        assert!(!json.contains("supplied") && !json.contains(&"a".repeat(40)));
        let stored: Options = serde_json::from_str(&json).unwrap();
        assert!(stored.vault && stored.supplied.is_none());
        assert!(Catalog::open(&stored).is_err());
        assert!(!valid_key("foo"));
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
            beatmapset_id: id.to_string(),
            mode: mode.to_string(),
            approved: state.to_string(),
            approved_date: Some(stamp.to_string()),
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
        for strict in [false, true] {
            r.options.ranked_only = strict;
            let report = r
                .collect(
                    start,
                    end,
                    &HashSet::from([2]),
                    &false.into(),
                    |_| {},
                    |from| {
                        assert_eq!(from, start - TimeDelta::seconds(1));
                        Ok(vec![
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
                        ])
                    },
                )
                .unwrap();
            assert_eq!(report.counts.installed, 1);
            assert_eq!(report.counts.local, 1);
            assert_eq!(report.missing.len(), if strict { 1 } else { 3 });
        }
    }
    #[test]
    fn paginates_same_time_without_duplicate_sets_or_infinite_loop() {
        let dir = tempfile::tempdir().unwrap();
        let r = request(dir.path());
        let end = Utc::now().naive_utc();
        let start = r.options.start(end).unwrap();
        let stamp = "2024-02-29 01:00:00";
        let full = || (0..LIMIT).map(|_| row(1, 1, 1, stamp)).collect::<Vec<_>>();
        let mut n = 0;
        let report = r
            .collect(
                start,
                end,
                &HashSet::new(),
                &false.into(),
                |_| {},
                |since| {
                    n += 1;
                    if n == 1 {
                        Ok(full())
                    } else {
                        assert_eq!(since, start + TimeDelta::seconds(3599));
                        Ok(vec![row(1, 1, 1, stamp), row(2, 1, 1, stamp)])
                    }
                },
            )
            .unwrap();
        assert_eq!(report.missing.len(), 2);
        assert!(
            r.collect(
                start,
                end,
                &HashSet::new(),
                &false.into(),
                |_| {},
                |_| Ok(full())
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
                |_| panic!("cancelled")
            )
            .is_err()
        );
    }

    #[test]
    #[ignore = "Reads legacy credentials and local lazer library for a read-only end-to-end scan"]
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
        let report = q.run(&ids, &false.into(), |_| {}).unwrap();
        println!("{:?}; missing {}", report.counts, report.missing.len());
        assert!(report.counts.found > 0);
        assert_eq!(
            report.counts.found,
            report.counts.installed + report.missing.len()
        );
        assert!(
            report
                .missing
                .iter()
                .all(|m| m.modes == 1 && !ids.contains(&m.sid))
        );
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }
}
