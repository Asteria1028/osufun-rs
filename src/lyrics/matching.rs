//! 先用谱面的原文和罗马音找候选，再对照歌手、曲名和时长。
//! 标题相同的不同编曲很常见，不能仅凭搜索结果的顺序自动套用时间轴。

use super::{Sheet, Song};

pub(super) fn aligned(a: u64, b: u64) -> bool {
    a != 0 && b != 0 && a.abs_diff(b) <= 4
}

fn normalized(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '！'..='～' => char::from_u32(c as u32 - 0xfee0).unwrap_or(c),
            _ => c,
        })
        .flat_map(char::to_lowercase)
        .filter(|c| c.is_alphanumeric())
        .collect()
}

// 只去掉谱面常见的剪辑标记。保留 Remix、Cover、Live 等会改变录音版本的描述。
fn base_title(mut title: &str) -> &str {
    title = title.trim();
    while let Some((base, suffix)) = title
        .trim_end_matches('-')
        .rsplit_once(['(', '[', '（', '【', '-'])
    {
        let tag = normalized(suffix);
        if base.trim().is_empty()
            || !matches!(
                tag.as_str(),
                "tv" | "tvsize"
                    | "tvサイズ"
                    | "tvver"
                    | "tvversion"
                    | "tvedit"
                    | "tvmix"
                    | "アニメサイズ"
                    | "アニメサイズver"
                    | "tvsizeedit"
                    | "short"
                    | "shortver"
                    | "shortversion"
                    | "shortedit"
                    | "shortsize"
                    | "edit"
                    | "cut"
                    | "cutver"
                    | "cutversion"
                    | "cutedit"
                    | "osu"
                    | "osuedit"
                    | "osuver"
                    | "osuversion"
                    | "gameedit"
                    | "gamever"
                    | "gamesize"
                    | "gameversion"
                    | "animesize"
                    | "animeedit"
                    | "fullver"
                    | "fullversion"
                    | "tv版"
                    | "游戏版"
                    | "剪辑版"
                    | "完整版"
            )
        {
            break;
        }
        title = base.trim();
    }
    for suffix in [" TV Size", " Short Ver.", " TV Ver."] {
        if let Some((base, end)) = title.split_at_checked(title.len().saturating_sub(suffix.len()))
            && !base.is_empty()
            && end.eq_ignore_ascii_case(suffix)
        {
            return base.trim();
        }
    }
    title
}

fn main_artist(artist: &str) -> &str {
    let mut first = artist.trim();
    for marker in [
        " feat.",
        " ft.",
        " featuring ",
        " × ",
        "、",
        " (feat.",
        " [feat.",
    ] {
        if let Some(i) = first
            .as_bytes()
            .windows(marker.len())
            .position(|w| w.eq_ignore_ascii_case(marker.as_bytes()))
        {
            first = first[..i].trim();
        }
    }
    first
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Confidence {
    Other,
    SameSong,
    SameLength,
    Exact,
}

impl Song {
    fn names(&self) -> impl Iterator<Item = (&str, &str)> {
        self.native
            .iter()
            .map(|pair| {
                let (title, artist) = pair.as_ref();
                (
                    if title.is_empty() {
                        self.title.as_str()
                    } else {
                        title.as_str()
                    },
                    if artist.is_empty() {
                        self.artist.as_str()
                    } else {
                        artist.as_str()
                    },
                )
            })
            .chain(std::iter::once((self.title.as_str(), self.artist.as_str())))
    }

    pub fn keywords(&self) -> Vec<String> {
        let mut queries = Vec::new();
        let mut tv = false;
        for (title, artist) in self.names() {
            let title = title.trim();
            if title.is_empty() {
                continue;
            }
            let base = base_title(title);
            let version = normalized(&title[base.len()..]);
            tv |= version.contains("tv") || version.contains("アニメサイズ");
            let text = format!("{} {}", main_artist(artist), base);
            let q = text.split_whitespace().collect::<Vec<_>>().join(" ");
            if !q.is_empty()
                && q.len() <= 512
                && !queries.iter().any(|x: &String| x.eq_ignore_ascii_case(&q))
            {
                queries.push(q);
            }
        }
        if queries.len() == 1
            && let Some((title, _)) = self.names().next()
        {
            let title = base_title(title);
            if !title.is_empty() && title.len() <= 512 && title != queries[0] {
                queries.push(title.to_owned());
            }
        }
        // 有些站点会让整张专辑的多个长版占满首页，加上 TV 后才会返回动画版。
        if tv && let Some(q) = queries.first().filter(|q| q.len() <= 509) {
            queries.insert(1, format!("{q} TV"));
        }
        queries
    }

    pub(super) fn confidence(&self, title: &str, artist: &str, seconds: u64) -> Confidence {
        let key = normalized(base_title(title));
        let singer = normalized(main_artist(artist));
        if key.is_empty()
            || singer.is_empty()
            || !self
                .names()
                .any(|(name, _)| normalized(base_title(name)) == key)
            || !self
                .names()
                .any(|(_, name)| normalized(main_artist(name)) == singer)
        {
            return Confidence::Other;
        }
        if !self.aligned(seconds) {
            return Confidence::SameSong;
        }
        if self
            .names()
            .any(|(name, _)| normalized(name) == normalized(title))
        {
            Confidence::Exact
        } else {
            Confidence::SameLength
        }
    }

    pub fn aligned(&self, seconds: u64) -> bool {
        aligned(self.seconds, seconds)
    }

    pub(super) fn fit(&self, sheet: Sheet, seconds: u64) -> Sheet {
        // 完整版和剪辑版可能在中间删掉整段。统一平移时间戳无法修复这种错位。
        match sheet {
            Sheet::Synced(lines) if !self.aligned(seconds) => {
                Sheet::Plain(lines.into_iter().map(|(_, text)| text).collect())
            }
            other => other,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_names_and_edits_do_not_confuse_different_recordings() {
        let song = Song {
            sid: 7,
            title: "Connect (TV Size)".into(),
            artist: "ClariS".into(),
            native: Some(("コネクト（TVサイズ）".into(), String::new()).into()),
            seconds: 93,
        };
        assert_eq!(
            song.keywords(),
            ["ClariS コネクト", "ClariS コネクト TV", "ClariS Connect"]
        );
        assert_eq!(
            song.confidence("コネクト -TV MIX-(アニメサイズver.)", "ClariS", 93),
            Confidence::SameLength
        );
        assert_eq!(
            song.confidence("コネクト", "ＣｌａｒｉＳ", 90),
            Confidence::SameLength
        );
        assert_eq!(
            song.confidence("Connect (TV Size)", "ClariS", 93),
            Confidence::Exact
        );
        assert_eq!(
            song.confidence("Connect", "ClariS", 272),
            Confidence::SameSong
        );
        assert_eq!(
            song.confidence("Connect", "Cover Artist", 92),
            Confidence::Other
        );
        assert_eq!(
            song.confidence("Connect (Remix)", "ClariS", 92),
            Confidence::Other
        );
        assert_eq!(base_title("Name -Anime Edit-"), "Name");
        assert_eq!(base_title("Name [dj Remix] TV Size"), "Name [dj Remix]");
        assert_eq!(main_artist("Artist Feat. Guest"), "Artist");
        let timed = || Sheet::parse("[00:00.10]test\n[00:00.10]测试").unwrap();
        let Sheet::Plain(lines) = song.fit(timed(), 272) else {
            panic!()
        };
        assert_eq!(lines[0].original, "test");
        assert_eq!(lines[0].translation.as_deref(), Some("测试"));
        assert!(matches!(song.fit(timed(), 0), Sheet::Plain(_)));
        assert!(matches!(song.fit(timed(), 97), Sheet::Synced(_)));
    }
}
