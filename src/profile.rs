//! 个人资料和最近成绩。只缓存面板所用的公开字段，这条查询路径无需游戏凭据或浏览器会话。
mod judgments;
pub(crate) mod records;
use crate::{api::Api, download::cache_dir, lazer::Location};
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Local, Utc};
pub(crate) use judgments::Hit;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tempfile::NamedTempFile;

pub const MODES: [&str; 4] = ["osu", "taiko", "fruits", "mania"];

#[derive(Default, Clone, Copy, Serialize, Deserialize, Debug, PartialEq, Eq)]
pub enum Source {
    #[default]
    Combined,
    Local,
    Web,
}

#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub name: String,
    pub mode: Option<u8>,
    pub source: Source,
}

pub fn detect(location: &Location) -> Preferences {
    let Ok(root) = location.resolve() else {
        return Preferences::default();
    };
    detect_at(&root)
}

pub(crate) fn detect_at(root: &Path) -> Preferences {
    let mut prefs = Preferences::default();
    let Ok(file) = fs::File::open(root.join("game.ini")) else {
        return prefs;
    };
    for line in BufReader::new(file.take(1024 * 1024))
        .lines()
        .map_while(Result::ok)
    {
        let Some((key, val)) = line.split_once('=') else {
            continue;
        };
        match key.trim().trim_start_matches('\u{feff}') {
            "Username" if valid_user(val.trim()) => prefs.name = val.trim().into(),
            "Ruleset" => prefs.mode = MODES.iter().position(|m| *m == val.trim()).map(|v| v as u8),
            _ => {}
        }
    }
    prefs
}

pub fn valid_user(name: &str) -> bool {
    (1..=32).contains(&name.len())
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b" _-[]".contains(&c))
}

#[derive(Clone, Default, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Level {
    pub current: u32,
    pub progress: u32,
}

#[derive(Clone, Default, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Stats {
    pub level: Level,
    pub pp: Option<f64>,
    pub global_rank: Option<u32>,
    pub country_rank: Option<u32>,
    pub hit_accuracy: f64,
    pub play_count: u64,
    pub play_time: Option<u64>,
    pub total_hits: u64,
    pub maximum_combo: u64,
    pub ranked_score: u64,
    pub grade_counts: std::collections::BTreeMap<String, u32>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct User {
    pub id: u32,
    pub username: String,
    pub avatar_url: Option<String>,
    pub country_code: String,
    pub statistics: Option<Stats>,
    pub join_date: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Judgments {
    pub perfect: u32,
    pub great: u32,
    pub good: u32,
    pub ok: u32,
    pub meh: u32,
    pub miss: u32,
    pub large_tick_hit: u32,
    pub large_tick_miss: u32,
    pub small_tick_hit: u32,
    pub small_tick_miss: u32,
    pub slider_tail_hit: u32,
    pub large_bonus: u32,
    pub small_bonus: u32,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Map {
    pub id: u32,
    pub beatmapset_id: u32,
    pub version: String,
    pub difficulty_rating: f64,
    pub bpm: f64,
    pub cs: f64,
    pub ar: f64,
    pub accuracy: f64,
    pub drain: f64,
    pub hit_length: u32,
    pub total_length: u32,
    pub count_circles: u32,
    pub count_sliders: u32,
    pub count_spinners: u32,
    pub status: String,
    pub playcount: u64,
    pub passcount: u64,
    pub checksum: Option<String>,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Song {
    pub artist: String,
    pub creator: String,
    pub title: String,
    pub title_unicode: Option<String>,
    pub favourite_count: u64,
    pub play_count: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Play {
    #[serde(skip)]
    pub local: Option<crate::lazer::scores::Local>,
    pub id: u64,
    pub user_id: u32,
    pub ruleset_id: u8,
    pub mods: Vec<Value>,
    pub passed: bool,
    pub rank: String,
    pub ended_at: String,
    pub accuracy: f64,
    pub total_score: u64,
    pub max_combo: u32,
    pub pp: Option<f64>,
    pub legacy_score_id: Option<u64>,
    pub legacy_total_score: Option<u32>,
    pub statistics: Judgments,
    pub maximum_statistics: Judgments,
    pub beatmap: Map,
    pub beatmapset: Song,
}

impl Play {
    /// 零分和缺少记录不同。成绩列表、单局详情和导出图片都优先展示同一份有效记录。
    pub(crate) fn recorded_pp(&self) -> Option<f64> {
        self.pp.filter(|pp| pp.is_finite() && *pp >= 0.)
    }

    pub fn time(&self) -> String {
        DateTime::parse_from_rfc3339(&self.ended_at)
            .map(|t| t.with_timezone(&Local).format("%m-%d %H:%M:%S").to_string())
            .unwrap_or_else(|_| "—".into())
    }
    pub fn mods_text(&self) -> String {
        let mods: Vec<_> = self
            .mods
            .iter()
            .filter_map(|m| m["acronym"].as_str().or_else(|| m.as_str()))
            .collect();
        if mods.is_empty() {
            "NM".into()
        } else {
            mods.join(" ")
        }
    }
    pub fn lazer(&self) -> bool {
        if let Some(local) = &self.local {
            return !local.legacy;
        }
        self.legacy_score_id.is_none() && self.legacy_total_score.unwrap_or_default() == 0
    }
    pub fn same_score(&self, other: &Self) -> bool {
        if self.ruleset_id != other.ruleset_id
            || (self.user_id > 1 && other.user_id > 1 && self.user_id != other.user_id)
        {
            return false;
        }
        if let (Some(a), Some(b)) = (&self.local, &other.local) {
            return a.time == b.time && a.hash == b.hash && self.total_score == other.total_score;
        }
        if self.id > 0 && other.id > 0 {
            return self.id == other.id;
        }
        self.beatmap.id > 0
            && self.beatmap.id == other.beatmap.id
            && self.total_score == other.total_score
            && self.max_combo == other.max_combo
            && self.timestamp() > 0
            && self.timestamp() == other.timestamp()
    }
    pub fn timestamp(&self) -> i64 {
        self.local
            .as_ref()
            .map(|local| local.time.timestamp())
            .or_else(|| {
                DateTime::parse_from_rfc3339(&self.ended_at)
                    .ok()
                    .map(|t| t.timestamp())
            })
            .unwrap_or(0)
    }
}

/// An upload or a server-side update to a saved play must not reset the
/// user's selection. Both slices are sorted newest first.
pub fn new_play(old: &[Play], new: &[Play]) -> bool {
    new.first().is_some_and(|p| {
        old.first()
            .is_none_or(|old| !p.same_score(old) && p.timestamp() >= old.timestamp())
    })
}

pub fn selected_index(
    plays: &[Play],
    passed_only: bool,
    follow_latest: bool,
    previous: Option<&Play>,
) -> Option<usize> {
    let visible = |p: &Play| !passed_only || p.passed;
    if !follow_latest
        && let Some(old) = previous
        && let Some(i) = plays.iter().position(|p| visible(p) && p.same_score(old))
    {
        return Some(i);
    }
    plays.iter().position(visible)
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Overview {
    pub user: User,
    pub plays: Vec<Play>,
    pub updated: DateTime<Utc>,
    #[serde(skip)]
    pub warning: Option<String>,
}

/// Local records stay in memory. Never mix their paths or play data into the
/// disk cache used for web profiles.
pub fn compose(name: &str, source: Source, remote: Option<&Overview>, local: &[Play]) -> Overview {
    let mut info = remote.cloned().unwrap_or_else(|| {
        let first = local.first();
        let username = if name.is_empty() {
            first
                .and_then(|p| p.local.as_ref())
                .map(|l| l.owner.as_str())
                .filter(|v| !v.is_empty())
                .unwrap_or("离线玩家")
        } else {
            name
        };
        Overview {
            user: User {
                id: first.map_or(0, |p| p.user_id),
                username: username.into(),
                avatar_url: None,
                country_code: "本机".into(),
                statistics: None,
                join_date: None,
            },
            plays: Vec::new(),
            updated: Utc::now(),
            warning: None,
        }
    });
    if source == Source::Web {
        return info;
    }
    let mut web = std::mem::take(&mut info.plays);
    let mut plays = Vec::with_capacity(local.len() + web.len());
    for mut record in local.iter().cloned() {
        if let Some(i) = web.iter().position(|p| p.same_score(&record)) {
            let online = web.remove(i);
            record.id = online.id;
            record.pp = online.pp;
            if record.beatmap.id == 0 {
                record.beatmap = online.beatmap;
                record.beatmapset = online.beatmapset;
            } else if record.beatmap.id == online.beatmap.id {
                record.beatmap.status = online.beatmap.status;
                record.beatmap.playcount = online.beatmap.playcount;
                record.beatmap.passcount = online.beatmap.passcount;
                record.beatmap.difficulty_rating = online.beatmap.difficulty_rating;
                record.beatmapset.favourite_count = online.beatmapset.favourite_count;
                record.beatmapset.play_count = online.beatmapset.play_count;
            }
        }
        plays.push(record);
    }
    if source == Source::Combined {
        plays.extend(web);
        plays.sort_by_cached_key(|p| std::cmp::Reverse(p.timestamp()));
    }
    info.plays = plays;
    info
}

pub fn cache(name: &str) -> PathBuf {
    cache_dir().join("player").join(name)
}
pub fn store(path: &Path, bytes: &[u8]) -> Result<()> {
    let dir = path.parent().context("无效缓存目录")?;
    fs::create_dir_all(dir)?;
    let mut tmp = NamedTempFile::new_in(dir)?;
    tmp.write_all(bytes)?;
    tmp.persist(path)?;
    Ok(())
}

pub fn get(api: &Api, url: impl reqwest::IntoUrl, limit: u64) -> Result<Vec<u8>> {
    let url = url.into_url()?;
    let service = if url.host_str() == Some("a.ppy.sh") {
        crate::network::Service::Avatar
    } else {
        crate::network::Service::Official
    };
    let routes = api.routes();
    routes.try_sources(&[service], |_| {
        let mut data = Vec::new();
        let response = routes
            .client
            .get(url.clone())
            .timeout(Duration::from_secs(15))
            .send()
            .and_then(|r| r.error_for_status())
            .map_err(|e| e.without_url())?;
        ensure!(
            response.status().is_success(),
            "osu! 官网返回 HTTP {}",
            response.status().as_u16()
        );
        response.take(limit + 1).read_to_end(&mut data)?;
        ensure!(
            !data.is_empty() && data.len() as u64 <= limit,
            "官网返回的数据大小异常"
        );
        Ok(data)
    })
}

pub fn avatar(id: u32) -> PathBuf {
    cache(&format!("avatar-{id}.img"))
}
/// Returns true only if the file on disk has been replaced.
pub fn fetch_avatar(api: &Api, id: u32, source: Option<&str>) -> Result<bool> {
    let path = avatar(id);
    if path
        .metadata()
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|age| age < Duration::from_secs(86400))
    {
        return Ok(false);
    }
    let base = format!("https://a.ppy.sh/{id}");
    let versioned = source.filter(|url| {
        url.strip_prefix(&base)
            .is_some_and(|tail| tail.starts_with('?'))
    });
    let data = get(api, versioned.unwrap_or(&base), 4 * 1024 * 1024)
        .or_else(|_| get(api, &base, 4 * 1024 * 1024))?;
    ensure!(
        data.starts_with(&[255, 216])
            || data.starts_with(b"\x89PNG")
            || data.starts_with(b"GIF")
            || data.starts_with(b"RIFF"),
        "头像格式不支持"
    );
    store(&path, &data)?;
    Ok(true)
}

fn parse_user(page: &str) -> Result<User> {
    #[derive(Deserialize)]
    struct Initial {
        user: User,
    }
    for raw in page.split("data-initial-data=\"").skip(1) {
        if let Some((raw, _)) = raw.split_once('"')
            && let Ok(data) =
                serde_json::from_str::<Initial>(&html_escape::decode_html_entities(raw))
        {
            return Ok(data.user);
        }
    }
    anyhow::bail!("无法解析官网玩家资料，请检查用户名或稍后重试")
}

fn recent(api: &Api, id: u32, mode: u8, limit: usize) -> Result<Vec<Play>> {
    let url = format!(
        "https://osu.ppy.sh/users/{id}/scores/recent?mode={}&limit={limit}&include_fails=1",
        MODES[mode as usize]
    );
    let rows: Vec<Value> = serde_json::from_slice(&get(api, url, 4 * 1024 * 1024)?)?;
    let empty = rows.is_empty();
    let scores: Vec<_> = rows
        .into_iter()
        .filter_map(|row| serde_json::from_value::<Play>(row).ok())
        .filter(|s| {
            s.id != 0
                && s.user_id == id
                && s.ruleset_id == mode
                && s.beatmap.id > 0
                && s.beatmap.beatmapset_id > 0
        })
        .collect();
    ensure!(empty || !scores.is_empty(), "无法解析最近成绩");
    Ok(scores)
}

pub fn web_changed(api: &Api, id: u32, mode: u8, previous: Option<u64>) -> bool {
    recent(api, id, mode, 1).is_ok_and(|rows| rows.first().is_some_and(|p| Some(p.id) != previous))
}

fn overview_file(name: &str, mode: u8) -> PathBuf {
    cache(&format!(
        "profile-{}-{mode}.json",
        name.to_ascii_lowercase()
    ))
}

pub fn cached(name: &str, mode: u8) -> Option<Overview> {
    if !valid_user(name) || mode >= 4 {
        return None;
    }
    let mut info: Overview = crate::network::cached_json(overview_file(name, mode))?;
    info.plays
        .retain(|p| p.ruleset_id == mode && p.user_id == info.user.id);
    info.plays.truncate(50);
    Some(info)
}

fn save_overview(path: &Path, info: &Overview, mode: u8, cancel: &AtomicBool) -> Result<()> {
    // 资料和成长记录共用提交顺序。网络及序列化都在锁外，UI 只需发出取消信号。
    // 即使旧请求正好在最后一次检查后过期，新请求也一定排在它之后写入。
    static WRITE: Mutex<()> = Mutex::new(());
    let bytes = serde_json::to_vec(info)?;
    let dir = path.parent().context("无效的玩家缓存路径")?;
    let _lock = WRITE.lock().unwrap_or_else(|e| e.into_inner());
    ensure!(!cancel.load(Ordering::Acquire), "已取消资料刷新");
    // 磁盘只读时仍可展示在线结果。
    let _ = store(path, &bytes);
    records::record(dir, info, mode);
    Ok(())
}

pub fn overview(api: &Api, name: &str, mode: u8, cancel: &AtomicBool) -> Result<Overview> {
    ensure!(!cancel.load(Ordering::Acquire), "已取消资料刷新");
    ensure!(
        valid_user(name) && mode < 4,
        "请输入有效的 osu! 用户名或数字 ID"
    );
    let path = overview_file(name, mode);
    let saved = cached(name, mode);
    let mut url = reqwest::Url::parse("https://osu.ppy.sh/")?;
    url.path_segments_mut()
        .unwrap()
        .extend(["users", name, MODES[mode as usize]]);
    let fetch = get(api, url, 6 * 1024 * 1024).and_then(|b| parse_user(std::str::from_utf8(&b)?));
    let user = match fetch {
        Ok(user) => user,
        Err(err) => {
            if let Some(mut old) = saved {
                old.warning = Some(format!(
                    "官网暂不可用，显示 {} 的缓存",
                    old.updated.with_timezone(&Local).format("%m-%d %H:%M")
                ));
                return Ok(old);
            }
            return Err(err.context("读取玩家资料失败"));
        }
    };
    // 最近成绩请求可能跨过本地午夜。每日 PP 样本归属拿到资料的日期。
    let updated = Utc::now();
    ensure!(!cancel.load(Ordering::Acquire), "已取消资料刷新");
    let mut warning = None;
    let mut plays = recent(api, user.id, mode, 50).unwrap_or_else(|err| {
        warning = Some(format!("读取最近成绩失败，{err}"));
        Vec::new()
    });
    ensure!(!cancel.load(Ordering::Acquire), "已取消资料刷新");
    if let Some(old) = saved.filter(|v| v.user.id == user.id) {
        if plays.is_empty() && !old.plays.is_empty() && warning.is_none() {
            warning = Some("官网暂无新成绩，显示上次记录".into());
        }
        for play in old.plays {
            if plays.len() >= 50 {
                break;
            }
            if !plays.iter().any(|new| new.id == play.id) {
                plays.push(play)
            }
        }
    }
    let info = Overview {
        user,
        plays,
        updated,
        warning,
    };
    save_overview(&path, &info, mode, cancel)?;
    Ok(info)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn account_modes_and_distinct_retries() {
        let prefs: Preferences = serde_json::from_str(r#"{"name":"","mode":0}"#).unwrap();
        assert_eq!(prefs.source, Source::Combined);
        let mut recent = Play {
            beatmap: Map {
                id: 17,
                ..Default::default()
            },
            ended_at: "2026-01-11T12:34:56.123Z".into(),
            user_id: 22,
            ..Default::default()
        };
        let mut old = recent.clone();
        old.ended_at = "2026-01-11T12:33:56.123Z".into();
        old.passed = true;
        assert!(!recent.same_score(&old));
        let mut web = compose("Me", Source::Web, None, &[]);
        let mut other = recent.clone();
        other.user_id = 23;
        other.id = 4;
        web.plays.push(other);
        let local = [recent.clone(), old];
        assert_eq!(
            compose("Me", Source::Combined, Some(&web), &local)
                .plays
                .len(),
            3
        );
        assert_eq!(
            compose("Me", Source::Local, Some(&web), &local).plays.len(),
            2
        );
        assert_eq!(
            compose("Me", Source::Web, Some(&web), &local).plays.len(),
            1
        );
        assert_eq!(selected_index(&local, true, true, Some(&recent)), Some(1));
        recent.ruleset_id = 2;
        assert!(!local[0].same_score(&recent));
    }
    #[test]
    fn escaped_profile_and_account_validation() {
        let user=parse_user(r#"<div data-initial-data="{&quot;user&quot;:{&quot;id&quot;:37,&quot;username&quot;:&quot;t-m&quot;,&quot;country_code&quot;:&quot;CN&quot;}}"></div>"#).unwrap();
        assert_eq!(user.id, 37);
        assert!(valid_user("name [12]"));
        assert!(!valid_user("../token"));
        assert!(!valid_user("name?query=1"));
    }
}
