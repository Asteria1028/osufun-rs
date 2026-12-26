//! 本地 LRC/TXT 与在线歌词共享解析器。匹配规则和各站点协议分开，避免把网络逻辑放进视图。
mod matching;
mod online;

use anyhow::{Context, Result, ensure};
pub use online::{Candidate, Lookup, Provider, Request, Source};
use std::{fs::File, io::Read, path::Path, sync::Arc};

const LIMIT: u64 = 512 * 1024;
const MAX_LINES: usize = 3000;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Song {
    pub sid: u32,
    pub title: String,
    pub artist: String,
    pub seconds: u64,
    pub native: Option<Arc<(String, String)>>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct LyricLine {
    pub original: String,
    pub translation: Option<String>,
}

impl From<&str> for LyricLine {
    fn from(text: &str) -> Self {
        Self {
            original: text.to_owned(),
            translation: None,
        }
    }
}

impl LyricLine {
    fn add_translation(&mut self, text: String) {
        if text.is_empty() || text == self.original || text == "//" {
            return;
        }
        match &mut self.translation {
            None => self.translation = Some(text),
            Some(previous) if *previous != text => {
                previous.push_str("  ·  ");
                previous.push_str(&text);
            }
            _ => {}
        }
    }

    fn merge(&mut self, other: Self) {
        self.add_translation(other.original);
        if let Some(extra) = other.translation {
            self.add_translation(extra);
        }
    }
}

#[derive(Debug)]
pub enum Sheet {
    Synced(Vec<(u64, LyricLine)>),
    Plain(Vec<LyricLine>),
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
                plain.push(line.into());
            } else {
                timed.extend(times.into_iter().map(|ms| (ms, LyricLine::from(line))));
            }
        }
        if timed.is_empty() {
            ensure!(!plain.is_empty(), "文件中没有可显示的歌词");
            return Ok(Self::Plain(plain));
        }
        // A positive LRC offset advances the words relative to the audio.
        Ok(Self::synced(timed, -offset))
    }

    fn synced(mut timed: Vec<(u64, LyricLine)>, shift_ms: i64) -> Self {
        for (ms, _) in &mut timed {
            *ms = ms.saturating_add_signed(shift_ms);
        }
        timed.sort_by_key(|l| l.0);
        let mut lines: Vec<(u64, LyricLine)> = Vec::new();
        for (ms, line) in timed {
            if let Some((_, prev)) = lines.last_mut().filter(|l| l.0 == ms) {
                prev.merge(line);
            } else {
                lines.push((ms, line));
            }
        }
        Self::Synced(lines)
    }

    // 译文可能缺行或带有独立的 offset。只补到原文已有的时间点，保持跳转和高亮不变。
    fn attach_translation(&mut self, data: &str) {
        let Self::Synced(lines) = self else { return };
        let Ok(Self::Synced(translations)) = Self::parse(data) else {
            return;
        };
        for (ms, translated) in translations {
            if let Ok(i) = lines.binary_search_by_key(&ms, |line| line.0) {
                lines[i].1.merge(translated);
            }
        }
    }

    pub fn has_translation(&self) -> bool {
        match self {
            Self::Synced(lines) => lines.iter().any(|(_, l)| l.translation.is_some()),
            Self::Plain(lines) => lines.iter().any(|l| l.translation.is_some()),
            Self::Instrumental | Self::Missing => false,
        }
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

    pub fn index(lines: &[(u64, LyricLine)], at_ms: u64) -> Option<usize> {
        lines.partition_point(|line| line.0 <= at_ms).checked_sub(1)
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
                (
                    1100,
                    LyricLine {
                        original: "two".into(),
                        translation: Some("同一行".into())
                    }
                ),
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
    fn large_repeated_lines_are_rejected() {
        assert!(Sheet::parse(&("[00:01.00]".repeat(128) + &"a".repeat(5000))).is_err());
    }
}
