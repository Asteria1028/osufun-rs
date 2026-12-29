//! 收藏和下载记录各有独立的搜索框。输入只筛选本机数据，不更改发现页的在线查询。
use super::{Context, Entity, InputEvent, InputState, Set, Studio, Window, api};
use gpui_kit::AppContext;
use std::fmt::Write;

pub(super) fn search_box(
    window: &mut Window,
    cx: &mut Context<Studio>,
    placeholder: &'static str,
    update: fn(&mut Studio, &str, &mut Context<Studio>),
) -> Entity<InputState> {
    let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
    cx.subscribe_in(
        &input,
        window,
        move |s, entity, event: &InputEvent, w, cx| match event {
            InputEvent::Change => {
                let text = entity.read(cx).value();
                update(s, text.trim(), cx);
            }
            InputEvent::PressEnter { .. } => w.focus(&s.focus, cx),
            _ => {}
        },
    )
    .detach();
    input
}

/// 匹配时复用字符串缓冲区，避免给每张谱面长期保留一份小写副本。
#[derive(Default)]
pub(super) struct MapSearch {
    words: Vec<String>,
    id: Option<u32>,
}

impl MapSearch {
    pub(super) fn new(text: &str) -> Self {
        // 纯数字也可能是曲名的一部分。只有 #编号 或谱面集链接限定精确匹配。
        let id = (text.starts_with('#') || text.contains("://"))
            .then(|| api::parse_sid(text))
            .flatten();
        Self {
            words: text.split_whitespace().map(str::to_lowercase).collect(),
            id,
        }
    }

    pub(super) fn active(&self) -> bool {
        !self.words.is_empty()
    }

    pub(super) fn matches(&self, map: &Set, buffer: &mut String) -> bool {
        if let Some(sid) = self.id {
            return sid == map.sid;
        }
        if !self.active() {
            return true;
        }
        buffer.clear();
        let _ = write!(buffer, "{}", map.sid);
        for value in [&map.title, &map.artist, &map.creator] {
            buffer.push(' ');
            buffer.extend(value.chars().flat_map(char::to_lowercase));
        }
        self.words.iter().all(|word| buffer.contains(word))
    }
}

#[cfg(test)]
mod tests {
    use super::{MapSearch, Set};
    #[test]
    fn mixed_terms_and_set_links_have_distinct_scopes() {
        let mut map = Set::from_id(12560);
        map.title = "四季 2025".into();
        map.artist = "Ångström".into();
        map.creator = "Mapper".into();
        let mut buf = String::new();
        for term in [
            "四季 MAPP ÅNG",
            "2025",
            "125",
            "#12560",
            "https://osu.ppy.sh/beatmapsets/12560#osu/11",
        ] {
            assert!(MapSearch::new(term).matches(&map, &mut buf), "{term}");
        }
        for term in [
            "#125",
            "#2025",
            "https://osu.ppy.sh/beatmapsets/56",
            "四季 无关",
        ] {
            assert!(!MapSearch::new(term).matches(&map, &mut buf), "{term}");
        }
    }
}
