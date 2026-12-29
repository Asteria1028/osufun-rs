//! 批量选择与当前浏览范围分开，切换筛选条件或翻阅收藏时保留已有选择。
use super::*;
use std::{cell::Cell, collections::BTreeMap};

/// 选择可跨搜索和收藏保留。滚动时只绘制可见卡片，底栏不能每帧扫描上万条记录。
#[derive(Default)]
pub(crate) struct Selection {
    maps: BTreeMap<u32, Set>,
    // 仅缓存当前页的交集数量，选择变化或列表增删时丢弃。
    count: Cell<Option<(Tab, usize)>>,
}

impl Selection {
    pub fn len(&self) -> usize {
        self.maps.len()
    }

    pub fn is_empty(&self) -> bool {
        self.maps.is_empty()
    }

    pub fn contains_key(&self, sid: &u32) -> bool {
        self.maps.contains_key(sid)
    }

    pub fn clear(&mut self) {
        self.edit().clear();
    }

    pub(super) fn invalidate(&mut self) {
        self.count.set(None);
    }

    pub(super) fn edit(&mut self) -> &mut BTreeMap<u32, Set> {
        self.invalidate();
        &mut self.maps
    }
}

impl Studio {
    /// 工具栏和 Esc 共用同一条退出路径，避免迟到的分页结果把刚取消的选择加回来。
    pub fn set_selection_mode(&mut self, enabled: bool) {
        self.selecting = enabled;
        if !enabled {
            self.feed.selecting_range = None;
            self.selection.clear();
        } else if self.music.clip.is_some() {
            self.music.stop();
        }
    }

    pub fn toggle_selection(&mut self, map: Set) {
        let selected = self.selection.edit();
        if selected.remove(&map.sid).is_none() {
            selected.insert(map.sid, map);
        }
    }

    pub fn selected_in_list(&self) -> usize {
        if self.maps().is_empty() || self.selection.is_empty() {
            return 0;
        }
        if let Some((tab, count)) = self.selection.count.get()
            && tab == self.tab
        {
            return count;
        }
        let ids = if self.tab == Tab::Favorites {
            &self.favorite_ids
        } else {
            &self.feed.ids
        };
        let count = if !self.maps().filtered() && self.selection.len() <= self.maps().len() {
            self.selection
                .maps
                .keys()
                .filter(|id| ids.contains(id))
                .count()
        } else {
            self.maps()
                .iter()
                .filter(|m| self.selection.contains_key(&m.sid))
                .count()
        };
        self.selection.count.set(Some((self.tab, count)));
        count
    }

    pub fn keep_list_selection(&mut self, cx: &mut Context<Self>) {
        let ids = if self.tab == Tab::Favorites {
            &self.favorite_ids
        } else {
            &self.feed.ids
        };
        if self.maps().filtered() {
            let visible: HashSet<_> = self.maps().iter().map(|m| m.sid).collect();
            self.selection.edit().retain(|id, _| visible.contains(id));
        } else {
            self.selection.edit().retain(|id, _| ids.contains(id));
        }
        if self.tab == Tab::Favorites && self.library.favorites.is_empty() {
            self.selecting = false;
        }
        cx.notify();
    }

    pub fn enqueue_selection(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.feed.selecting_range.is_some() {
            self.message("正在加载后续谱面", cx);
            return;
        }
        if self.selection.is_empty() {
            self.message("请先选择谱面", cx);
            return;
        }
        if self.library.settings.skip_installed && self.bulk.count().is_none() {
            self.settings_page(Section::Lazer, cx);
            self.message("请先核对 lazer 数据目录，已保留所选谱面", cx);
            return;
        }
        let selection = std::mem::take(&mut self.selection);
        self.selecting = false;
        self.reset_queue_filter(w, cx);
        self.enqueue_batch(selection.maps.into_values().collect(), cx);
        self.navigate(Tab::Downloads, cx);
    }

    pub fn toggle_loaded(&mut self, all: bool, cx: &mut Context<Self>) {
        let maps = if self.tab == Tab::Favorites {
            self.favorite_filter.view(&self.library.favorites)
        } else {
            favorites::MapRows::all(&self.feed.items)
        };
        let selected = self.selection.edit();
        for map in maps.iter() {
            if all {
                selected.remove(&map.sid);
            } else {
                selected.entry(map.sid).or_insert_with(|| map.clone());
            }
        }
        cx.notify();
    }

    pub fn select_group(&mut self, cx: &mut Context<Self>) {
        if self.tab == Tab::Favorites {
            // 本地列表连续滚动，保留原来一次选择一批收藏的粒度。
            let first = self.favorites_grid.first_item();
            let selected = self.selection.edit();
            for map in self
                .favorite_filter
                .view(&self.library.favorites)
                .iter()
                .skip(first)
                .take(api::PAGE_SIZE)
            {
                selected.entry(map.sid).or_insert_with(|| map.clone());
            }
        } else if self.feed.selecting_range.take().is_none() {
            let first = self.discover_grid.first_item();
            self.feed.selecting_range = Some(first..first + Discovery::GROUP_SIZE);
            self.finish_selection(cx);
        }
        cx.notify();
    }

    pub(super) fn finish_selection(&mut self, cx: &mut Context<Self>) {
        let Some(range) = self.feed.selecting_range.take() else {
            return;
        };
        if self.feed.items.len() < range.end && self.feed.has_more() && self.feed.error.is_none() {
            self.feed.selecting_range = Some(range);
            self.request_more(cx);
            return;
        }
        let selected = self.selection.edit();
        for m in self.feed.items.iter().skip(range.start).take(range.len()) {
            selected.entry(m.sid).or_insert_with(|| m.clone());
        }
        self.message(format!("已选择 {} 张谱面", self.selection.len()), cx);
    }
}
