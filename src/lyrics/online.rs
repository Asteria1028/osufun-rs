//! 自动模式依次尝试国内歌词站和 LRCLIB。只有显示歌词并允许联网时才进入这里。
mod sites;
#[cfg(test)]
mod tests;

use super::{Sheet, Song, matching::Confidence};
use crate::api::Api;
use anyhow::{Result, bail, ensure};
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use std::{
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Source {
    Auto,
    Netease,
    Kugou,
    Lrclib,
}

impl Source {
    pub const MODES: [Self; 4] = [Self::Auto, Self::Netease, Self::Kugou, Self::Lrclib];

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "自动",
            Self::Netease => "网易云",
            Self::Kugou => "酷狗",
            Self::Lrclib => "LRCLIB",
        }
    }
    fn sites(&self) -> &[Self] {
        if *self == Self::Auto {
            &Self::MODES[1..]
        } else {
            std::slice::from_ref(self)
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
enum TrackId {
    Netease(u64),
    Kugou { id: String, key: String },
    Lrclib(u64),
}

#[derive(Clone)]
pub struct Candidate {
    id: TrackId,
    pub title: String,
    pub artist: String,
    pub seconds: u64,
    pub source: Source,
    synced: bool,
}

/// 只持久化候选的公开标识。酷狗的临时 accesskey 需重新查询，不能随配置保存。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Choice {
    pub source: Source,
    id: String,
    title: String,
    artist: String,
    seconds: u64,
    synced: bool,
}

impl Choice {
    pub fn allowed(&self, mode: Source) -> bool {
        mode.sites().contains(&self.source) && self.source != Source::Auto
    }

    fn candidate(&self, session: &Session<'_>, song: &Song) -> Result<Candidate> {
        let id = self.id.parse::<u64>()?;
        let key = match self.source {
            Source::Netease => TrackId::Netease(id),
            Source::Lrclib => TrackId::Lrclib(id),
            Source::Kugou => {
                let query = format!("{} {}", self.artist, self.title);
                ensure!(query.len() <= 512, "歌词版本名称过长");
                return session
                    .search(self.source, query.trim(), song.seconds)?
                    .into_iter()
                    .find(|row| matches!(&row.id, TrackId::Kugou{id,..} if *id==self.id))
                    .ok_or_else(|| anyhow::anyhow!("找不到上次选择的版本，请重新选择歌词"));
            }
            Source::Auto => bail!("请重新选择歌词来源"),
        };
        Ok(Candidate {
            id: key,
            title: self.title.clone(),
            artist: self.artist.clone(),
            seconds: self.seconds,
            source: self.source,
            synced: self.synced,
        })
    }
}

impl Candidate {
    pub(crate) fn choice(&self) -> Choice {
        let id = match &self.id {
            TrackId::Netease(n) | TrackId::Lrclib(n) => n.to_string(),
            TrackId::Kugou { id, .. } => id.clone(),
        };
        Choice {
            source: self.source,
            id,
            title: self.title.clone(),
            artist: self.artist.clone(),
            seconds: self.seconds,
            synced: self.synced,
        }
    }
    #[cfg(all(test, feature = "ui-tests"))]
    pub fn example() -> Self {
        Self {
            id: TrackId::Netease(0),
            title: "示例 (TV Size)".into(),
            artist: "Artist".into(),
            seconds: 90,
            source: Source::Netease,
            synced: true,
        }
    }

    pub fn can_sync(&self, seconds: u64) -> bool {
        self.synced && super::matching::aligned(self.seconds, seconds)
    }

    fn rank(&self, song: &Song) -> (Confidence, bool, std::cmp::Reverse<u64>) {
        (
            song.confidence(&self.title, &self.artist, self.seconds),
            self.synced,
            std::cmp::Reverse(song.seconds.abs_diff(self.seconds)),
        )
    }
}

pub enum Request {
    Match,
    Search(String),
    Select(Candidate),
    Restore(Choice),
}

pub enum Lookup {
    Found {
        sheet: Sheet,
        source: Source,
        different_length: bool,
    },
    Choices(Vec<Candidate>),
    Missing,
}

#[derive(Default)]
pub struct Provider {
    next: Mutex<[Option<Instant>; 4]>,
}

struct Session<'a> {
    client: Client,
    provider: &'a Provider,
    cancel: &'a AtomicBool,
    deadline: Instant,
}

impl Session<'_> {
    fn check(&self) -> Result<()> {
        ensure!(!self.cancel.load(Ordering::Acquire), "已取消歌词请求");
        ensure!(Instant::now() < self.deadline, "歌词查询超时");
        Ok(())
    }

    // 每个来源独立限频。网络请求和休眠期间都不占用互斥锁。
    fn wait(&self, source: Source) -> Result<()> {
        loop {
            self.check()?;
            let delay = {
                let mut next = self.provider.next.lock().unwrap();
                let slot = &mut next[source as usize];
                let now = Instant::now();
                let delay = slot.map_or(Duration::ZERO, |t| t.saturating_duration_since(now));
                if delay.is_zero() {
                    *slot = Some(now + Duration::from_millis(350));
                    return Ok(());
                }
                delay
            };
            ensure!(
                delay <= Duration::from_millis(500),
                "{} 请求过于频繁，请稍后再试",
                source.label()
            );
            std::thread::sleep(delay.min(Duration::from_millis(50)));
        }
    }

    fn select(&self, song: &Song, row: &Candidate) -> Result<Lookup> {
        self.check()?;
        let sheet = self.lyric(row)?;
        ensure!(
            !matches!(sheet, Sheet::Missing),
            "该版本暂无歌词，请试试其他版本"
        );
        Ok(Lookup::Found {
            source: row.source,
            different_length: !song.aligned(row.seconds),
            sheet: song.fit(sheet, row.seconds),
        })
    }
}

impl Provider {
    pub fn lookup(
        &self,
        api: &Api,
        song: &Song,
        mode: Source,
        request: Request,
        cancel: &AtomicBool,
    ) -> Result<Lookup> {
        let session = Session {
            client: api.client(),
            provider: self,
            cancel,
            deadline: Instant::now() + Duration::from_secs(15),
        };
        let manual = matches!(request, Request::Search(_));
        let queries = match request {
            Request::Restore(choice) => {
                ensure!(choice.allowed(mode), "歌词来源已切换，请重新搜索");
                return session.select(song, &choice.candidate(&session, song)?);
            }
            Request::Select(row) => {
                ensure!(
                    mode.sites().contains(&row.source),
                    "歌词来源已切换，请重新搜索"
                );
                return session.select(song, &row);
            }
            Request::Search(text) => {
                let query = text.trim();
                ensure!(
                    !query.is_empty() && query.len() <= 512,
                    "请输入有效的曲名或歌手"
                );
                vec![query.to_owned()]
            }
            Request::Match => song.keywords(),
        };
        ensure!(!queries.is_empty(), "缺少歌曲名称，请手动搜索");
        let mut choices = Vec::new();
        let mut errors = Vec::new();
        let mut fallback = None;
        let mut searched = false;
        // 自动匹配只在曲名和歌手都吻合时下载歌词。手动搜索只返回候选，等用户选定再下载。
        for &site in mode.sites() {
            let mut attempts = 0;
            for query in &queries {
                if session.check().is_err() {
                    break;
                }
                let mut rows = match session.search(site, query, song.seconds) {
                    Ok(rows) => {
                        searched = true;
                        rows
                    }
                    Err(e) => {
                        errors.push(e.to_string());
                        break;
                    }
                };
                rows.sort_by_cached_key(|c| std::cmp::Reverse(c.rank(song)));
                for row in rows {
                    if choices.iter().any(|c: &Candidate| c.id == row.id) {
                        continue;
                    }
                    let confident = song.confidence(&row.title, &row.artist, row.seconds)
                        >= Confidence::SameLength;
                    if !manual && confident && attempts < 2 {
                        attempts += 1;
                        match session.select(song, &row) {
                            Ok(
                                hit @ Lookup::Found {
                                    sheet: Sheet::Synced(_),
                                    ..
                                },
                            ) => return Ok(hit),
                            Ok(
                                hit @ Lookup::Found {
                                    sheet: Sheet::Plain(_),
                                    ..
                                },
                            ) => fallback = Some(hit),
                            Ok(hit) => {
                                fallback.get_or_insert(hit);
                            }
                            Err(e) => errors.push(e.to_string()),
                        }
                    }
                    if !choices.iter().any(|c| {
                        c.source == row.source
                            && c.title == row.title
                            && c.artist == row.artist
                            && c.seconds == row.seconds
                    }) {
                        choices.push(row);
                    }
                }
                if attempts > 0 {
                    break;
                }
            }
        }
        ensure!(!cancel.load(Ordering::Acquire), "已取消歌词请求");
        if let Some(hit) = fallback {
            return Ok(hit);
        }
        choices.sort_by_cached_key(|c| std::cmp::Reverse(c.rank(song)));
        choices.truncate(24);
        if !choices.is_empty() {
            // 没有同长度的录音时，如果标题和歌手都匹配，仍可阅读完整歌词。
            if !manual {
                for row in choices
                    .iter()
                    .filter(|c| c.rank(song).0 == Confidence::SameSong)
                    .take(2)
                {
                    if let Ok(
                        hit @ Lookup::Found {
                            sheet: Sheet::Plain(_),
                            ..
                        },
                    ) = session.select(song, row)
                    {
                        return Ok(hit);
                    }
                }
            }
            return Ok(Lookup::Choices(choices));
        }
        if !searched || !errors.is_empty() {
            session.check()?;
            bail!("{}", errors.join(" · "));
        }
        Ok(Lookup::Missing)
    }
}
