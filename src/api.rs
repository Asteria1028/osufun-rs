use std::{
    collections::HashSet,
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context, Result, ensure};
use reqwest::{
    blocking::Client,
    header::{HeaderMap, HeaderValue, REFERER},
};
use serde::{Deserialize, Serialize};
use tempfile::NamedTempFile;

pub const PAGE_SIZE: usize = 18;
pub const MODES: [&str; 4] = ["osu!", "taiko", "catch", "mania"];

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Set {
    pub sid: u32,
    pub title: String,
    pub artist: String,
    pub creator: String,
    pub approved: i32,
    pub modes: u8,
    pub favourite_count: u64,
    pub play_count: u64,
    pub lastupdate: u64,
}

impl Set {
    pub fn from_id(sid: u32) -> Self {
        Self {
            sid,
            title: format!("谱面集 #{sid}"),
            ..Default::default()
        }
    }
    pub fn link(&self) -> String {
        format!("https://osu.ppy.sh/beatmapsets/{}", self.sid)
    }
    pub fn status(&self) -> &'static str {
        match self.approved {
            1 => "Ranked",
            2 => "Approved",
            3 => "Qualified",
            4 => "Loved",
            -2 => "Graveyard",
            -1 => "WIP",
            _ => "Pending",
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Difficulty {
    pub bid: u32,
    pub mode: u8,
    pub version: String,
    pub star: f32,
    pub length: u32,
    pub maxcombo: u32,
    pub circles: u32,
    pub sliders: u32,
    pub spinners: u32,
    #[serde(rename = "CS")]
    pub cs: f32,
    #[serde(rename = "AR")]
    pub ar: f32,
    #[serde(rename = "OD")]
    pub od: f32,
    #[serde(rename = "HP")]
    pub hp: f32,
}

impl Difficulty {
    pub fn mode_name(&self) -> &'static str {
        MODES.get(self.mode as usize).copied().unwrap_or("?")
    }
}

#[derive(Debug, Deserialize)]
pub struct Detail {
    #[serde(flatten)]
    pub set: Set,
    pub bpm: f32,
    pub bid_data: Vec<Difficulty>,
    #[serde(default)]
    pub source: String,
}

#[derive(Clone, Default)]
pub struct Query {
    pub text: String,
    pub newest: bool,
    pub mode: Option<u8>,
    pub offset: u64,
}

#[derive(Default, Debug, Deserialize)]
#[serde(default)]
pub struct Page {
    pub data: Vec<Set>,
    pub endid: u64,
    pub status: i32,
}

pub fn parse_sid(input: &str) -> Option<u32> {
    let word = input.trim().trim_start_matches('#');
    let id = if let Some((_, path)) = word.split_once("://") {
        let (host, rest) = path.split_once('/')?;
        if !matches!(host, "osu.ppy.sh" | "old.ppy.sh" | "osu.sayobot.cn") {
            return None;
        }
        let rest = rest
            .strip_prefix("beatmapsets/")
            .or_else(|| rest.strip_prefix("s/"))
            .or_else(|| {
                rest.strip_prefix("beatmaps/")
                    .filter(|_| host == "osu.sayobot.cn")
            })?;
        rest.split(['#', '?', '/']).next()?
    } else {
        word
    };
    id.parse::<u32>().ok().filter(|v| *v > 0)
}

pub fn parse_batch(input: &str) -> (Vec<u32>, usize) {
    let mut unique = HashSet::new();
    let mut invalid = 0;
    let ids = input
        .split(|c: char| c.is_whitespace() || ",，;；、".contains(c))
        .filter(|s| !s.is_empty())
        .filter_map(|s| {
            let sid = parse_sid(s);
            if sid.is_none() {
                invalid += 1;
            }
            sid.filter(|s| unique.insert(*s))
        })
        .collect();
    (ids, invalid)
}

pub fn cover_path(cache: &Path, sid: u32) -> PathBuf {
    cache.join("covers").join(format!("{sid}.jpg"))
}

#[derive(Clone)]
pub struct Sayo(pub Client);

impl Sayo {
    /// User-initiated version check. Never fetch or run a release asset.
    pub fn latest_release(&self) -> Result<String> {
        #[derive(Deserialize)]
        struct Release {
            tag_name: String,
        }
        let response = self
            .0
            .get("https://api.github.com/repos/Asteria1028/osufun-rs/releases/latest")
            .timeout(Duration::from_secs(12))
            .send()
            .context("无法连接 GitHub")?;
        if response.status().as_u16() == 404 {
            return Ok("暂无可查询的公开发布版本".into());
        }
        ensure!(
            response.status().is_success(),
            "GitHub 暂时不可用（HTTP {}）",
            response.status().as_u16()
        );
        let data: Release =
            serde_json::from_reader(response.take(512 * 1024)).context("无法识别版本信息")?;
        let latest = semver::Version::parse(data.tag_name.trim_start_matches('v'))
            .context("发布标签无效")?;
        let current = semver::Version::parse(env!("CARGO_PKG_VERSION"))?;
        Ok(if latest > current {
            format!("发现新版本 v{latest}，可前往发布页下载")
        } else {
            "已是最新公开版本或更新版本".into()
        })
    }

    pub fn new() -> Result<Self> {
        let mut headers = HeaderMap::new();
        headers.insert(
            REFERER,
            HeaderValue::from_static(env!("CARGO_PKG_REPOSITORY")),
        );
        Ok(Self(
            Client::builder()
                .default_headers(headers)
                .user_agent(concat!(
                    "osuFun/",
                    env!("CARGO_PKG_VERSION"),
                    " (beatmap browser for osu!lazer)"
                ))
                .connect_timeout(Duration::from_secs(12))
                .timeout(Duration::from_secs(25))
                .build()?,
        ))
    }

    pub fn list(&self, query: &Query) -> Result<Page> {
        if let Some(sid) = parse_sid(&query.text) {
            let set = self.detail(sid)?.set;
            return Ok(Page {
                data: vec![set],
                ..Default::default()
            });
        }
        if !query.text.is_empty() {
            let mut page = self.fetch_page(4, query, PAGE_SIZE)?;
            page.data
                .retain(|s| query.mode.is_none_or(|m| s.modes & (1 << m) != 0));
            return Ok(page);
        }
        let t = if query.newest { 2 } else { 1 };
        let Some(mode) = query.mode else {
            return self.fetch_page(t, query, PAGE_SIZE);
        };
        // Hot and new ignore M, but use a linear offset. Keep their order and
        // resume immediately after the last displayed item, even in a sparse mode.
        let mut cursor = query.clone();
        let mut matches = Page::default();
        for _ in 0..4 {
            let page = self.fetch_page(t, &cursor, if mode == 0 { 36 } else { 200 })?;
            let linear = page.endid == cursor.offset + page.data.len() as u64;
            for (i, set) in page.data.into_iter().enumerate() {
                if set.modes & (1 << mode) == 0 {
                    continue;
                }
                matches.data.push(set);
                if linear && matches.data.len() == PAGE_SIZE {
                    matches.endid = cursor.offset + i as u64 + 1;
                    return Ok(matches);
                }
            }
            matches.endid = page.endid;
            if !linear || page.endid == 0 || matches.data.len() >= PAGE_SIZE {
                break;
            }
            cursor.offset = page.endid;
        }
        Ok(matches)
    }

    fn fetch_page(&self, t: u64, query: &Query, limit: usize) -> Result<Page> {
        let mut request = self.0.get("https://api.sayobot.cn/beatmaplist").query(&[
            ("L", limit as u64),
            ("O", query.offset),
            ("T", t),
        ]);
        if t == 4 {
            request = request.query(&[("K", &query.text)]);
        }
        if t == 4
            && let Some(mode) = query.mode
        {
            request = request.query(&[("M", 1u8 << mode)]);
        }
        let mut page: Page = request
            .send()?
            .error_for_status()?
            .json()
            .context("无法解析谱面列表")?;
        if page.status == -1 && page.data.is_empty() {
            return Ok(Page::default());
        }
        ensure!(page.status == 0, "Sayobot 返回状态 {}", page.status);
        page.data.retain(|s| s.sid != 0);
        if page.endid <= query.offset || page.data.is_empty() {
            page.endid = 0;
        }
        Ok(page)
    }

    pub fn detail(&self, sid: u32) -> Result<Detail> {
        #[derive(Deserialize)]
        struct Response {
            status: i32,
            data: Option<Detail>,
        }
        let res: Response = self
            .0
            .get("https://api.sayobot.cn/v2/beatmapinfo")
            .query(&[("K", sid)])
            .send()?
            .error_for_status()?
            .json()?;
        ensure!(res.status == 0, "未找到谱面集 #{sid}");
        let mut d = res.data.context("缺少谱面数据")?;
        // The endpoint falls back to a beatmap ID lookup when a set is missing.
        ensure!(
            d.set.sid == sid,
            "未找到谱面集 #{sid}，请使用 SID 或谱面集链接"
        );
        d.bid_data.retain(|b| b.mode < 4 && b.bid > 0);
        ensure!(!d.bid_data.is_empty(), "该谱面集暂无可用难度");
        d.bid_data
            .sort_by(|a, b| a.mode.cmp(&b.mode).then(b.star.total_cmp(&a.star)));
        d.set.modes = d.bid_data.iter().fold(0, |m, b| m | (1 << b.mode));
        Ok(d)
    }

    pub fn cover(&self, sid: u32, cache: &Path) -> Result<PathBuf> {
        let dir = cache.join("covers");
        let path = cover_path(cache, sid);
        if !path.is_file() {
            fs::create_dir_all(&dir)?;
            let mut buf = Vec::new();
            self.0
                .get(format!(
                    "https://a.sayobot.cn/beatmaps/{sid}/covers/cover.jpg"
                ))
                .send()?
                .error_for_status()?
                .take(4 * 1024 * 1024)
                .read_to_end(&mut buf)?;
            ensure!(
                buf.starts_with(&[0xff, 0xd8]) && buf.len() < 4 * 1024 * 1024,
                "封面格式错误"
            );
            let mut file = NamedTempFile::new_in(dir)?;
            file.write_all(&buf)?;
            file.persist(&path)?;
        }
        Ok(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parse_mixed_input() {
        assert_eq!(
            parse_batch(
                "1， 21\nhttps://osu.ppy.sh/beatmapsets/12#osu/998  12;\nhttps://osu.ppy.sh/s/1?x=3 #43 0 abc https://osu.ppy.sh/beatmaps/89"
            ),
            (vec![1, 21, 12, 43], 3)
        );
    }

    #[test]
    #[ignore = "Uses the live Sayobot API"]
    fn live_search() {
        let api = Sayo::new().unwrap();
        let empty = api
            .list(&Query {
                text: "zxkvxk23nvlkxqwwrty".into(),
                ..Default::default()
            })
            .unwrap();
        assert!(empty.data.is_empty() && empty.endid == 0);
        for query in [
            Query::default(),
            Query {
                mode: Some(3),
                ..Default::default()
            },
            Query {
                newest: true,
                ..Default::default()
            },
            Query {
                text: "yoasobi".into(),
                mode: Some(3),
                ..Default::default()
            },
        ] {
            let page = api.list(&query).unwrap();
            assert!(!page.data.is_empty() && page.endid > 0);
            if let Some(m) = query.mode {
                assert!(page.data.iter().all(|s| s.modes & (1 << m) != 0));
            }
            assert!(!api.detail(page.data[0].sid).unwrap().bid_data.is_empty());
            let next = api
                .list(&Query {
                    offset: page.endid,
                    ..query
                })
                .unwrap();
            assert!(!next.data.is_empty());
            assert!(
                page.data
                    .iter()
                    .all(|a| !next.data.iter().any(|b| b.sid == a.sid))
            );
        }
    }
}
