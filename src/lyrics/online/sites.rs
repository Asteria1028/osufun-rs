//! 各站点只负责搜索元数据和按 ID 读取歌词。所有请求共用应用的代理和连接池。
//! 歌词与酷狗返回的临时下载参数只留在内存，不写配置或日志。
use super::{Candidate, Session, Source, TrackId};
use crate::lyrics::{LIMIT, LyricLine, MAX_LINES, Sheet};
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use kugou_sdk::lyric::{LyricContent, LyricFormat};
use reqwest::header::RETRY_AFTER;
use serde_json::Value;
use std::{
    io::Read,
    time::{Duration, Instant},
};

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default().trim()
}

fn number(v: &Value) -> Option<u64> {
    v.as_u64().or_else(|| v.as_str()?.parse().ok())
}

fn rows(source: Source, response: &Value) -> Result<Vec<Candidate>> {
    let list = match source {
        Source::Netease => {
            ensure!(response["code"] == 200, "网易云搜索暂不可用");
            if response["result"]["songCount"] == 0 {
                return Ok(vec![]);
            }
            &response["result"]["songs"]
        }
        Source::Kugou => {
            ensure!(response["status"] == 200, "酷狗搜索暂不可用");
            &response["candidates"]
        }
        Source::Lrclib => response,
        Source::Auto => unreachable!(),
    };
    let list = list
        .as_array()
        .with_context(|| format!("{} 返回的列表格式异常", source.label()))?;
    Ok(list
        .iter()
        .take(20)
        .filter_map(|v| {
            let (id, title, artist, seconds, synced) = match source {
                Source::Netease => (
                    TrackId::Netease(number(&v["id"])?),
                    text(&v["name"]),
                    v["artists"]
                        .as_array()?
                        .iter()
                        .map(|a| text(&a["name"]))
                        .collect::<Vec<_>>()
                        .join("、"),
                    number(&v["duration"])
                        .unwrap_or_default()
                        .saturating_add(500)
                        / 1000,
                    true,
                ),
                Source::Kugou => {
                    let id = number(&v["id"])?;
                    let key = text(&v["accesskey"]);
                    if key.is_empty() || key.len() > 256 {
                        return None;
                    }
                    // 酷狗多数记录给出毫秒值，部分旧记录直接返回整秒。
                    let value = number(&v["duration"]).unwrap_or_default();
                    let seconds = if value < 1000 {
                        value
                    } else {
                        value.saturating_add(500) / 1000
                    };
                    (
                        TrackId::Kugou {
                            id: id.to_string(),
                            key: key.into(),
                        },
                        text(&v["song"]),
                        text(&v["singer"]).into(),
                        seconds,
                        true,
                    )
                }
                Source::Lrclib => (
                    TrackId::Lrclib(number(&v["id"])?),
                    text(&v["trackName"]),
                    text(&v["artistName"]).into(),
                    v["duration"].as_f64().unwrap_or_default().round() as u64,
                    v["hasSyncedLyrics"]
                        .as_bool()
                        .unwrap_or_else(|| !text(&v["syncedLyrics"]).is_empty()),
                ),
                Source::Auto => unreachable!(),
            };
            if title.is_empty() || title.len() > 512 || artist.len() > 512 || seconds > 86400 {
                return None;
            }
            Some(Candidate {
                id,
                title: title.to_owned(),
                artist,
                source,
                seconds,
                synced,
            })
        })
        .collect())
}

fn instrumental(text: &str) -> bool {
    text.contains("纯音乐，请欣赏") || text.contains("纯音乐，请您欣赏")
}

// 酷狗将译文和音译放在 KRC 的不同轨道中。SDK 按原始行号配对后才能去空行、排序。
fn parse_krc(content: &str) -> Result<Sheet> {
    ensure!(content.len() <= LIMIT as usize, "酷狗歌词过大");
    let mut payload = LyricContent::default();
    payload.fmt = Some("krc".into());
    payload.content = Some(content.to_owned());
    let doc = payload.parse().context("酷狗逐字歌词格式异常")?;
    ensure!(doc.format == LyricFormat::Krc, "酷狗未返回逐字歌词");
    ensure!(doc.lines.len() <= MAX_LINES, "歌词内容过长");
    if doc.lines.len() <= 4 && doc.lines.iter().any(|line| instrumental(&line.text)) {
        return Ok(Sheet::Instrumental);
    }
    let mut timed = Vec::with_capacity(doc.lines.len());
    let mut bytes = 0;
    for row in doc.lines {
        let original = row.text.trim();
        if original.is_empty() {
            continue;
        }
        ensure!(row.start_ms < 1441 * 60_000, "酷狗歌词时间异常");
        let translation = row.translation.as_deref().unwrap_or_default().trim();
        bytes += original.len() + translation.len();
        ensure!(bytes <= LIMIT as usize, "歌词内容过长");
        let mut line = LyricLine::from(original);
        line.add_translation(translation.to_owned());
        timed.push((row.start_ms, line));
    }
    ensure!(!timed.is_empty(), "酷狗逐字歌词为空");
    Ok(Sheet::synced(timed, doc.offset_ms.clamp(-600_000, 600_000)))
}

fn parse(source: Source, response: &Value) -> Result<Sheet> {
    let raw = match source {
        Source::Netease => {
            ensure!(response["code"] == 200, "网易云歌词暂不可用");
            if response["nolyric"] == true {
                return Ok(Sheet::Instrumental);
            }
            text(&response["lrc"]["lyric"]).to_owned()
        }
        Source::Kugou => {
            ensure!(response["status"] == 200, "酷狗歌词暂不可用");
            let content = text(&response["content"]);
            if text(&response["fmt"]).eq_ignore_ascii_case("krc") {
                return parse_krc(content);
            }
            let bytes = STANDARD.decode(content).context("酷狗歌词编码异常")?;
            String::from_utf8(bytes).context("酷狗歌词不是 UTF-8")?
        }
        Source::Lrclib => {
            if response["instrumental"] == true {
                return Ok(Sheet::Instrumental);
            }
            let synced = text(&response["syncedLyrics"]);
            if synced.is_empty() {
                text(&response["plainLyrics"]).to_owned()
            } else {
                synced.to_owned()
            }
        }
        Source::Auto => unreachable!(),
    };
    if raw.trim().is_empty() {
        return Ok(Sheet::Missing);
    }
    ensure!(raw.len() <= LIMIT as usize, "在线歌词超过 512 KiB");
    if raw.lines().count() <= 4 && instrumental(&raw) {
        return Ok(Sheet::Instrumental);
    }
    let mut sheet = Sheet::parse(&raw)?;
    if source == Source::Netease {
        let translation = text(&response["tlyric"]["lyric"]);
        if !translation.is_empty() && raw.len() + translation.len() <= LIMIT as usize {
            sheet.attach_translation(translation);
        }
    }
    Ok(sheet)
}

// 同一个 ID 通常只需请求一次。只有该版本的逐字歌词不可用时才尝试普通 LRC。
fn kugou_lyrics(mut fetch: impl FnMut(&str) -> Result<Value>) -> Result<Sheet> {
    let response = fetch("krc")?;
    match parse(Source::Kugou, &response) {
        Ok(Sheet::Missing) | Err(_) => parse(Source::Kugou, &fetch("lrc")?),
        Ok(sheet) => Ok(sheet),
    }
}

impl Session<'_> {
    fn json(&self, source: Source, url: &str, query: &[(&str, &str)]) -> Result<Value> {
        self.wait(source)?;
        let timeout = self
            .deadline
            .saturating_duration_since(Instant::now())
            .min(Duration::from_secs(4));
        self.check()?;
        let response = self
            .client
            .get(url)
            .query(query)
            .timeout(timeout)
            .send()
            .map_err(|e| {
                anyhow::anyhow!(
                    "{}{}",
                    source.label(),
                    if e.is_timeout() {
                        "请求超时"
                    } else {
                        "连接失败"
                    }
                )
            })?;
        self.check()?;
        let status = response.status();
        if status.as_u16() == 429 {
            let seconds = response
                .headers()
                .get(RETRY_AFTER)
                .and_then(|s| s.to_str().ok()?.parse::<u64>().ok())
                .unwrap_or(60)
                .clamp(1, 3600);
            self.provider.next.lock().unwrap()[source as usize] =
                Some(Instant::now() + Duration::from_secs(seconds));
            bail!("{} 请求过于频繁，请在 {seconds} 秒后重试", source.label());
        }
        ensure!(
            status.is_success(),
            "{} 暂不可用（HTTP {}）",
            source.label(),
            status.as_u16()
        );
        const MAX_JSON: u64 = 2 * 1024 * 1024;
        let mut bytes = Vec::new();
        response
            .take(MAX_JSON + 1)
            .read_to_end(&mut bytes)
            .context("读取在线歌词失败")?;
        self.check()?;
        ensure!(bytes.len() as u64 <= MAX_JSON, "歌词响应过大");
        serde_json::from_slice(&bytes).with_context(|| format!("{} 返回格式异常", source.label()))
    }

    pub(super) fn search(
        &self,
        source: Source,
        query: &str,
        duration: u64,
    ) -> Result<Vec<Candidate>> {
        let result = match source {
            Source::Netease => self.json(
                source,
                "https://music.163.com/api/search/get",
                &[
                    ("s", query),
                    ("type", "1"),
                    ("limit", "10"),
                    ("offset", "0"),
                ],
            )?,
            Source::Kugou => self.json(
                source,
                "https://lyrics.kugou.com/search",
                &[
                    ("ver", "1"),
                    ("man", "yes"),
                    ("client", "pc"),
                    ("keyword", query),
                    ("duration", &duration.saturating_mul(1000).to_string()),
                ],
            )?,
            Source::Lrclib => {
                self.json(source, "https://lrclib.net/api/v2/search", &[("q", query)])?
            }
            Source::Auto => unreachable!(),
        };
        rows(source, &result)
    }

    pub(super) fn lyric(&self, row: &Candidate) -> Result<Sheet> {
        let result = match &row.id {
            TrackId::Netease(id) => self.json(
                row.source,
                "https://music.163.com/api/song/lyric",
                &[
                    ("id", &id.to_string()),
                    ("lv", "-1"),
                    ("kv", "-1"),
                    ("tv", "-1"),
                ],
            )?,
            TrackId::Kugou { id, key } => {
                return kugou_lyrics(|fmt| {
                    self.json(
                        row.source,
                        "https://lyrics.kugou.com/download",
                        &[
                            ("ver", "1"),
                            ("client", "pc"),
                            ("id", id),
                            ("accesskey", key),
                            ("fmt", fmt),
                            ("charset", "utf8"),
                        ],
                    )
                });
            }
            TrackId::Lrclib(id) => {
                self.json(row.source, &format!("https://lrclib.net/api/get/{id}"), &[])?
            }
        };
        parse(row.source, &result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn chinese_search_results_use_milliseconds_and_valid_song_ids() -> Result<()> {
        let hits = rows(
            Source::Netease,
            &json!({"code":200,"result":{"songs":[
                {"id":12,"name":"标题","artists":[{"name":"甲"},{"name":"乙"}],"duration":90212}
            ]}}),
        )?;
        assert_eq!((&*hits[0].artist, hits[0].seconds), ("甲、乙", 90));
        assert!(
            rows(
                Source::Netease,
                &json!({"code":200,"result":{"songCount":0}})
            )?
            .is_empty()
        );
        let hits = rows(
            Source::Kugou,
            &json!({"status":200,"candidates":[
                {"id":"7","song":"标题","singer":"甲","duration":"89965","accesskey":"test"},
                {"id":"9","song":"标题","singer":"乙","duration":271,"accesskey":"test"},
                {"id":"8","song":"缺少参数"}
            ]}),
        )?;
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[1].seconds, 271);
        assert_eq!(hits[0].seconds, 90);
        assert!(matches!(&hits[0].id,TrackId::Kugou{id,key} if id=="7" && key=="test"));
        assert!(rows(Source::Kugou, &json!({"status":503})).is_err());
        Ok(())
    }
    #[test]
    fn netease_translations_follow_the_original_timeline() -> Result<()> {
        let response = json!({
            "code": 200,
            "lrc": {"lyric": "[00:01]One\n[00:02]Two\n[00:03]Three\n[00:04]Four\n[00:05]Five"},
            "tlyric": {"lyric": "[offset:100]\n[00:03.1]三\n[00:01.100]一\n[00:02.6]多余行\n[00:04.1]Four\n[00:05.1]//\n[00:03.1]叁"}
        });
        let sheet = parse(Source::Netease, &response)?;
        assert!(sheet.has_translation());
        let Sheet::Synced(lines) = sheet else {
            panic!()
        };
        assert_eq!(lines.len(), 5);
        assert_eq!(lines[0].0, 1000);
        assert_eq!(lines[0].1.original, "One");
        assert_eq!(lines[0].1.translation.as_deref(), Some("一"));
        assert!(lines[1].1.translation.is_none());
        assert_eq!(Sheet::index(&lines, 2999), Some(1));
        assert_eq!(lines[2].1.translation.as_deref(), Some("三  ·  叁"));
        assert!(lines[3].1.translation.is_none());
        assert!(lines[4].1.translation.is_none());
        Ok(())
    }

    #[test]
    fn invalid_translations_never_replace_or_break_the_original() -> Result<()> {
        for translation in [
            Value::Null,
            json!(""),
            json!("无时间轴"),
            json!("[00:01]".repeat(129) + "超出时间标签上限"),
            json!("[00:01]".to_owned() + &"x".repeat(LIMIT as usize)),
        ] {
            let response =
                json!({"code":200,"lrc":{"lyric":"[00:01]One"},"tlyric":{"lyric":translation}});
            let sheet = parse(Source::Netease, &response)?;
            assert!(!sheet.has_translation());
            assert!(matches!(sheet, Sheet::Synced(lines) if lines == [(1000, "One".into())]));
        }
        Ok(())
    }

    #[test]
    fn kugou_uses_translations_before_sorting_and_skipping_empty_lines() -> Result<()> {
        let language = json!({"content":[
            {"type":0, "lyricContent":[["san"], [], ["yi"], ["er"]]},
            {"type":1, "lyricContent":[["第","三"], [], ["第一"], ["//"]]}
        ]});
        let layer = STANDARD.encode(language.to_string());
        let krc = format!(
            "[offset:50]\n[language:{layer}]\n\
            [3000,800]<0,800,0>Three\n[1500,100]\n\
            [1000,450]<0,150,0>O<150,300,0>ne\n[2000,800]<0,800,0>Two"
        );
        let sheet = kugou_lyrics(|fmt| {
            assert_eq!(fmt, "krc");
            Ok(json!({"status":200, "fmt":fmt, "content":STANDARD.encode(&krc)}))
        })?;
        let Sheet::Synced(lines) = sheet else {
            panic!()
        };
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0].0, 1050);
        assert_eq!(lines[0].1.original, "One");
        assert_eq!(lines[0].1.translation.as_deref(), Some("第一"));
        assert_eq!(lines[1], (2050, "Two".into()));
        assert_eq!(lines[2].1.translation.as_deref(), Some("第三"));
        Ok(())
    }

    #[test]
    fn kugou_retries_lrc_only_when_the_richer_format_is_unusable() -> Result<()> {
        for invalid in [
            json!({"status":404}),
            json!({"status":200, "fmt":"krc", "content":"?"}),
            json!({"status":200, "fmt":"krc", "content":STANDARD.encode("[ar:Example]")}),
            json!({"status":200, "fmt":"krc", "content":"A".repeat(LIMIT as usize + 1)}),
        ] {
            let mut requests = Vec::new();
            let result = kugou_lyrics(|fmt| {
                requests.push(fmt.to_owned());
                Ok(if fmt == "krc" {
                    invalid.clone()
                } else {
                    json!({"status":200, "fmt":fmt, "content":STANDARD.encode("[00:01]One")})
                })
            })?;
            assert_eq!(requests, ["krc", "lrc"]);
            assert!(matches!(result, Sheet::Synced(lines) if lines == [(1000, "One".into())]));
        }
        let one = kugou_lyrics(|fmt| {
            assert_eq!(fmt, "krc");
            Ok(json!({"status":200, "fmt":fmt, "content":STANDARD.encode("[1000,200]One")}))
        })?;
        assert!(!one.has_translation());
        assert!(matches!(one, Sheet::Synced(_)));
        Ok(())
    }

    #[test]
    fn all_sites_use_the_same_lrc_parser() -> Result<()> {
        let lrc = "[00:00.40]One\n[00:00.40]一\n[00:02.000]Two";
        for (source, record) in [
            (Source::Netease, json!({"code":200,"lrc":{"lyric":lrc}})),
            (
                Source::Kugou,
                json!({"status":200,"content":STANDARD.encode(lrc)}),
            ),
            (
                Source::Lrclib,
                json!({"syncedLyrics":lrc,"plainLyrics":"test"}),
            ),
        ] {
            let Sheet::Synced(lines) = parse(source, &record)? else {
                panic!()
            };
            assert_eq!(lines.len(), 2);
            assert_eq!(lines[0].0, 400);
            assert_eq!(lines[0].1.translation.as_deref(), Some("一"));
            assert!(lines[1].1.translation.is_none());
        }
        assert!(matches!(
            parse(Source::Netease, &json!({"code":200,"nolyric":true}))?,
            Sheet::Instrumental
        ));
        assert!(parse(Source::Kugou, &json!({"status":200,"content":"?"})).is_err());
        let hits = rows(
            Source::Lrclib,
            &json!([{"id":3,"trackName":"Example","artistName":"Artist","duration":209.8,"hasSyncedLyrics":true}]),
        )?;
        assert!(hits[0].synced && hits[0].seconds == 210);
        assert!(matches!(
            parse(Source::Lrclib, &json!({"plainLyrics":"test"}))?,
            Sheet::Plain(_)
        ));
        Ok(())
    }
}
