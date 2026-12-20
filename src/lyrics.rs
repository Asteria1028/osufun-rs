//! LRC / plain text reading and opt-in LRCLIB lookups for one playing track.
use anyhow::{Context, Result, bail, ensure};
use reqwest::header::{RETRY_AFTER, USER_AGENT};
use serde::Deserialize;
use std::{
    fs::File,
    io::Read,
    path::Path,
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

const LIMIT: u64 = 512 * 1024;
const MAX_LINES: usize = 3000;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Song {
    pub sid: u32,
    pub title: String,
    pub artist: String,
    pub seconds: u64,
}

#[derive(Debug)]
pub enum Sheet {
    Synced(Vec<(u64, String)>),
    Plain(Vec<String>),
    Instrumental,
    Missing,
}

fn timestamp(s: &str) -> Option<u64> {
    let (min, rest) = s.split_once(':')?;
    let (sec, fraction) = rest.split_once(['.', ':']).unwrap_or((rest, ""));
    let min = min.parse::<u64>().ok()?;
    let sec = sec.parse::<u64>().ok()?;
    if sec >= 60 || min > 1440 || !fraction.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mut ms = 0;
    for (b, multiplier) in fraction.bytes().zip([100u64, 10, 1]) {
        ms += u64::from(b - b'0') * multiplier;
    }
    Some((min * 60 + sec) * 1000 + ms)
}

impl Sheet {
    pub fn parse(data: &str) -> Result<Self> {
        let mut timed = Vec::new();
        let mut plain = Vec::new();
        let mut offset = 0i64;
        let mut bytes = 0;
        for raw in data.trim_start_matches('\u{feff}').lines() {
            let mut line = raw.trim();
            if line.is_empty() {
                continue;
            }
            if let Some(n) = line
                .strip_prefix("[offset:")
                .and_then(|s| s.strip_suffix(']'))
            {
                offset = n.trim().parse::<i64>().unwrap_or(0).clamp(-600000, 600000);
                continue;
            }
            let mut times = Vec::new();
            while let Some((tag, remaining)) =
                line.strip_prefix('[').and_then(|s| s.split_once(']'))
            {
                let Some(ms) = timestamp(tag) else { break };
                times.push(ms);
                ensure!(times.len() <= 128, "时间标签过多");
                line = remaining.trim_start();
            }
            if line.is_empty() {
                continue;
            }
            if times.is_empty()
                && line.starts_with('[')
                && line.ends_with(']')
                && line.contains(':')
            {
                continue;
            }
            bytes += line.len() * times.len().max(1);
            ensure!(
                bytes <= LIMIT as usize
                    && timed.len() + plain.len() + times.len().max(1) <= MAX_LINES,
                "歌词内容过长"
            );
            if times.is_empty() {
                plain.push(line.to_owned());
            } else {
                timed.extend(times.into_iter().map(|ms| (ms, line.to_owned())));
            }
        }
        if timed.is_empty() {
            ensure!(!plain.is_empty(), "文件中没有可显示的歌词");
            return Ok(Self::Plain(plain));
        }
        // A positive LRC offset advances the words relative to the audio.
        for (ms, _) in &mut timed {
            *ms = ms.saturating_add_signed(-offset);
        }
        timed.sort_by_key(|l| l.0);
        let mut lines: Vec<(u64, String)> = Vec::new();
        for (ms, text) in timed {
            if let Some((_, prev)) = lines.last_mut().filter(|l| l.0 == ms) {
                if *prev != text {
                    prev.push_str("  ·  ");
                    prev.push_str(&text);
                }
            } else {
                lines.push((ms, text));
            }
        }
        Ok(Self::Synced(lines))
    }

    pub fn local(path: &Path) -> Result<Self> {
        let file = File::open(path).context("无法打开歌词文件")?;
        ensure!(file.metadata()?.is_file(), "请选择歌词文件");
        let mut data = String::new();
        file.take(LIMIT + 1)
            .read_to_string(&mut data)
            .context("请使用 UTF-8 编码的 LRC 或 TXT 文件")?;
        ensure!(data.len() <= LIMIT as usize, "歌词文件不能超过 512 KiB");
        Self::parse(&data)
    }

    pub fn index(lines: &[(u64, String)], at_ms: u64) -> Option<usize> {
        lines.partition_point(|line| line.0 <= at_ms).checked_sub(1)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Record {
    duration: f64,
    #[serde(default)]
    instrumental: bool,
    synced_lyrics: Option<String>,
    plain_lyrics: Option<String>,
}

impl Record {
    fn sheet(self, seconds: u64) -> Result<Sheet> {
        if (self.duration - seconds as f64).abs() > 2. {
            return Ok(Sheet::Missing);
        }
        if self.instrumental {
            return Ok(Sheet::Instrumental);
        }
        if let Some(data) = self.synced_lyrics.filter(|s| !s.trim().is_empty())
            && let Ok(sheet) = Sheet::parse(&data)
        {
            return Ok(sheet);
        }
        match self.plain_lyrics.filter(|s| !s.trim().is_empty()) {
            Some(data) => Sheet::parse(&data),
            None => Ok(Sheet::Missing),
        }
    }
}

#[derive(Default)]
pub struct Provider {
    next: Mutex<Option<Instant>>,
}

impl Provider {
    pub fn fetch(&self, api: &crate::api::Api, song: &Song, cancel: &AtomicBool) -> Result<Sheet> {
        ensure!(
            !song.title.trim().is_empty()
                && !song.artist.trim().is_empty()
                && song.title.len() <= 512
                && song.artist.len() <= 512
                && (1..=3600).contains(&song.seconds),
            "缺少可匹配的曲名、歌手或时长"
        );
        let mut next = self
            .next
            .lock()
            .map_err(|_| anyhow::anyhow!("歌词请求未就绪"))?;
        if let Some(until) = *next {
            let delay = until.saturating_duration_since(Instant::now());
            ensure!(
                delay <= Duration::from_millis(500),
                "请求过于频繁，请在 {} 秒后重试",
                delay.as_secs() + 1
            );
            std::thread::sleep(delay);
        }
        ensure!(!cancel.load(Ordering::Acquire), "已取消歌词请求");
        let response = api
            .client()
            .get("https://lrclib.net/api/get")
            .header(
                USER_AGENT,
                concat!(
                    "osuFun/",
                    env!("CARGO_PKG_VERSION"),
                    " (",
                    env!("CARGO_PKG_REPOSITORY"),
                    ")"
                ),
            )
            .query(&[
                ("track_name", song.title.as_str()),
                ("artist_name", song.artist.as_str()),
                ("duration", &song.seconds.to_string()),
            ])
            .timeout(Duration::from_secs(10))
            .send();
        *next = Some(Instant::now() + Duration::from_millis(350));
        let response = response.map_err(|_| anyhow::anyhow!("暂时无法连接 LRCLIB"))?;
        match response.status().as_u16() {
            404 => return Ok(Sheet::Missing),
            429 => {
                let wait = response
                    .headers()
                    .get(RETRY_AFTER)
                    .and_then(|v| v.to_str().ok()?.parse::<u64>().ok())
                    .unwrap_or(60);
                *next = Instant::now().checked_add(Duration::from_secs(wait));
                bail!("LRCLIB 请求过于频繁，请在 {wait} 秒后重试")
            }
            200 => {}
            code => bail!("LRCLIB 暂不可用（HTTP {code}）"),
        }
        let record: Record =
            serde_json::from_reader(response.take(LIMIT)).context("无法读取 LRCLIB 返回的歌词")?;
        record.sheet(song.seconds)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn times_offsets_translations_and_seek() {
        let Sheet::Synced(lines) = Sheet::parse("\u{feff}[ar:example]\n[00:25.450][00:01.2]two\n[00:01.20]同一行\n[00:04]four\n[offset:100]").unwrap() else {panic!()};
        assert_eq!(
            lines,
            [
                (1100, "two  ·  同一行".into()),
                (3900, "four".into()),
                (25350, "two".into())
            ]
        );
        assert_eq!(Sheet::index(&lines, 0), None);
        assert_eq!(Sheet::index(&lines, 25350), Some(2));
        assert_eq!(Sheet::index(&lines, 3899), Some(0));
        assert_eq!(timestamp("00:65.10"), None);
        assert!(Sheet::parse("[00:03]\n[ar:x]").is_err());
    }
    #[test]
    fn cut_versions_are_not_synchronized_to_full_tracks() {
        let track = || Record {
            duration: 180.,
            instrumental: false,
            synced_lyrics: None,
            plain_lyrics: Some("a\nb".into()),
        };
        assert!(matches!(track().sheet(71).unwrap(), Sheet::Missing));
        assert!(matches!(track().sheet(181).unwrap(), Sheet::Plain(lines) if lines.len()==2));
        assert!(matches!(
            Record {
                instrumental: true,
                ..track()
            }
            .sheet(180)
            .unwrap(),
            Sheet::Instrumental
        ));
        assert!(Sheet::parse(&("[00:01.00]".repeat(128) + &"a".repeat(5000))).is_err());
    }
    #[test]
    #[ignore = "Uses public example metadata to verify LRCLIB; does not print lyrics"]
    fn live_lyrics() -> Result<()> {
        let song = Song {
            sid: 0,
            title: "Never Gonna Give You Up".into(),
            artist: "Rick Astley".into(),
            seconds: 213,
        };
        let result =
            Provider::default().fetch(&crate::api::Api::new()?, &song, &AtomicBool::new(false))?;
        ensure!(
            matches!(result,Sheet::Synced(lines) if lines.len()>5),
            "missing synced lines"
        );
        Ok(())
    }
}
