//! 收藏搜索只缓存索引。卡片、详情与批量选择统一使用屏幕中显示的顺序。
use super::*;
use crate::studio::map_search::MapSearch;

#[derive(Default)]
pub(in crate::studio) struct FavoriteFilter {
    search: MapSearch,
    rows: Vec<usize>,
}

impl FavoriteFilter {
    pub(super) fn rebuild(&mut self, maps: &[Set]) {
        if !self.search.active() {
            self.rows = Vec::new();
            return;
        }
        let mut buffer = String::new();
        self.rows.clear();
        self.rows.extend(
            maps.iter()
                .enumerate()
                .filter_map(|(i, m)| self.search.matches(m, &mut buffer).then_some(i)),
        );
    }

    pub(super) fn view<'a>(&'a self, maps: &'a [Set]) -> MapRows<'a> {
        MapRows {
            maps,
            rows: self.search.active().then_some(&self.rows),
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct MapRows<'a> {
    maps: &'a [Set],
    rows: Option<&'a [usize]>,
}

impl<'a> MapRows<'a> {
    pub(super) fn all(maps: &'a [Set]) -> Self {
        Self { maps, rows: None }
    }
    pub(crate) fn len(self) -> usize {
        self.rows.map_or(self.maps.len(), <[usize]>::len)
    }
    pub(crate) fn is_empty(self) -> bool {
        self.len() == 0
    }
    pub(crate) fn get(self, i: usize) -> Option<&'a Set> {
        self.maps.get(match self.rows {
            Some(rows) => *rows.get(i)?,
            None => i,
        })
    }
    pub(crate) fn iter(self) -> impl ExactSizeIterator<Item = &'a Set> {
        (0..self.len()).map(move |i| &self.maps[self.rows.map_or(i, |rows| rows[i])])
    }
    pub(crate) fn filtered(self) -> bool {
        self.rows.is_some()
    }
}

impl Studio {
    pub(in crate::studio) fn filter_favorites(&mut self, text: &str, cx: &mut Context<Self>) {
        self.favorite_filter.search = MapSearch::new(text);
        self.favorite_filter.rebuild(&self.library.favorites);
        self.selection.invalidate();
        self.favorites_grid = GridScroll::default();
        // 输入过程中不逐字请求详情。只保留仍命中的选择，其他情况等用户点卡片。
        if self
            .favorites_panel
            .selected
            .as_ref()
            .is_some_and(|m| !self.favorite_filter.search.matches(m, &mut String::new()))
        {
            self.favorites_panel = Inspector::default();
            if self.tab == Tab::Favorites {
                self.show_options = false;
                if self.music.clip.is_some() {
                    self.music.stop();
                }
            }
        }
        if self.tab == Tab::Favorites && self.preview.is_open() {
            self.close_preview(cx);
        }
        cx.notify();
    }

    pub(crate) fn clear_favorite_search(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.filter_favorites("", cx);
        self.favorite_search
            .update(cx, |input, cx| input.set_value("", w, cx));
        w.focus(&self.focus, cx);
    }
}
