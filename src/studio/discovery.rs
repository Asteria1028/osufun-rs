//! 发现页的查询状态。[`Discovery`] 只处理数据，[`Studio`] 把它接到 GPUI 和后台请求上。

use super::*;
mod favorites;
pub(super) use favorites::FavoriteFilter;
mod selection;
pub(super) use selection::Selection;
use std::{collections::HashSet, ops::Range};

/// 分页进度和已显示数量分开维护。按模式过滤或按 SID 去重后，一整页也可能没有新卡片。
#[derive(Default)]
pub struct Discovery {
    pub items: Vec<Set>,
    ids: HashSet<u32>,
    next: Option<u64>,
    pub cursor: api::Cursor,
    pub offline: bool,
    serial: u64,
    pending: Option<u64>,
    empty_batches: u8,
    pub error: Option<String>,
    pub selecting_range: Option<Range<usize>>,
}

impl Discovery {
    pub const GROUP_SIZE: usize = 90;

    pub(super) fn reset(&mut self) {
        // 重置内容时保留递增序号。否则旧搜索和新搜索的第一页都可能拿到序号 1。
        *self = Self {
            serial: self.serial,
            next: Some(0),
            ..Self::default()
        };
    }
    pub fn loading(&self) -> bool {
        self.pending.is_some()
    }
    pub fn has_more(&self) -> bool {
        self.next.is_some()
    }
    fn can_load(&self) -> bool {
        self.has_more() && !self.loading() && self.error.is_none()
    }

    fn begin(&mut self) -> Option<(u64, u64)> {
        if !self.can_load() {
            return None;
        }
        self.serial += 1;
        self.pending = Some(self.serial);
        Some((self.serial, self.next?))
    }

    fn complete(&mut self, token: u64, result: anyhow::Result<Page>) -> Option<Range<usize>> {
        // 必须先比较再清空 pending，否则晚到的旧响应会误清除当前请求的加载状态。
        if self.pending != Some(token) {
            return None;
        }
        self.pending = None;
        let before = self.items.len();
        match result {
            Ok(page) => {
                self.offline = page.status == -2;
                self.cursor = page.cursor;
                self.next = (page.endid > self.next.unwrap_or(0)).then_some(page.endid);
                self.items.extend(
                    page.data
                        .into_iter()
                        .filter(|m| m.sid > 0 && self.ids.insert(m.sid)),
                );
                if before != self.items.len() {
                    self.empty_batches = 0;
                } else if self.has_more() {
                    // 允许跨过少量空页。若镜像反复返回同一批内容，暂停自动续查，避免死循环。
                    self.empty_batches += 1;
                    if self.empty_batches >= 3 {
                        self.error = Some("暂时没有新的匹配谱面，点击重试继续查找".into());
                    }
                }
            }
            Err(e) => self.error = Some(format!("{e:#}")),
        }
        Some(before..self.items.len())
    }
}

impl Studio {
    pub(crate) fn maps(&self) -> favorites::MapRows<'_> {
        if self.tab == Tab::Favorites {
            self.favorite_filter.view(&self.library.favorites)
        } else {
            favorites::MapRows::all(&self.feed.items)
        }
    }
    pub fn inspector(&self) -> &Inspector {
        if self.tab == Tab::Favorites {
            &self.favorites_panel
        } else {
            &self.discover_panel
        }
    }
    pub fn inspector_mut(&mut self, tab: Tab) -> &mut Inspector {
        if tab == Tab::Favorites {
            &mut self.favorites_panel
        } else {
            &mut self.discover_panel
        }
    }
    pub(super) fn update_favorite_selection(&mut self, cx: &mut Context<Self>) {
        if self
            .favorites_panel
            .selected
            .as_ref()
            .is_some_and(|selected| self.is_favorite(selected.sid))
        {
            return;
        }
        let first = self
            .favorites_grid
            .first_item()
            .min(self.maps().len().saturating_sub(1));
        if let Some(map) = self.maps().get(first).cloned() {
            self.select(map, cx);
        } else {
            if self.music.clip.is_some() {
                self.music.stop();
            }
            self.favorites_panel = Inspector::default();
            self.favorites_grid = GridScroll::default();
            self.selecting = !self.selection.is_empty();
            self.show_options = false;
        }
    }
    /// 卡片每次绘制都要判断收藏状态，避免每个可见项遍历完整收藏夹。
    pub fn is_favorite(&self, sid: u32) -> bool {
        self.favorite_ids.contains(&sid)
    }
    pub fn select(&mut self, map: Set, cx: &mut Context<Self>) {
        let tab = self.tab;
        let sid = map.sid;
        let pane = self.inspector();
        if pane.selected.as_ref().is_some_and(|old| old.sid == sid)
            && (pane.pending.is_some() || pane.detail.is_some())
        {
            return;
        }
        if self.music.clip.is_some_and(|active| active != sid) {
            self.music.stop();
        }
        self.detail_token += 1;
        let token = self.detail_token;
        *self.inspector_mut(tab) = Inspector {
            selected: Some(map),
            pending: Some(token),
            ..Default::default()
        };
        self.show_options = false;
        let (api, tx) = (self.dl.api.clone(), self.tx.clone());
        self.detail_work[usize::from(tab == Tab::Favorites)].submit(move || {
            let _ = tx.try_send(Event::Detail(tab, token, api.detail(sid)));
        });
        cx.notify();
    }
    pub fn favorite(&mut self, map: Set, cx: &mut Context<Self>) {
        self.selection.invalidate();
        let fav = &mut self.library.favorites;
        if let Some(i) = fav.iter().position(|m| m.sid == map.sid) {
            let slot = if self.tab == Tab::Favorites && self.favorite_filter.view(fav).filtered() {
                self.favorite_filter
                    .view(fav)
                    .iter()
                    .position(|m| m.sid == map.sid)
                    .unwrap_or(0)
            } else {
                i
            };
            fav.remove(i);
            self.favorite_filter.rebuild(fav);
            self.favorite_ids.remove(&map.sid);
            if self.tab == Tab::Favorites {
                self.selection.edit().remove(&map.sid);
                // 最后一张向前补位。移除中间项时，同一个位置显示后继谱面。
                if self
                    .favorites_panel
                    .selected
                    .as_ref()
                    .is_some_and(|m| m.sid == map.sid)
                    && let Some(next) = self
                        .maps()
                        .get(slot.min(self.maps().len().saturating_sub(1)))
                        .cloned()
                {
                    self.select(next, cx);
                } else {
                    self.update_favorite_selection(cx);
                }
            }
            self.message("已移出收藏", cx);
        } else {
            self.favorite_ids.insert(map.sid);
            fav.insert(0, map);
            self.favorite_filter.rebuild(fav);
            self.message("已加入本地收藏", cx);
        }
        self.save(cx);
    }
    pub(super) fn receive_detail(
        &mut self,
        tab: Tab,
        token: u64,
        result: anyhow::Result<Detail>,
        cx: &mut Context<Self>,
    ) {
        let mode = self.query.mode.filter(|_| tab == Tab::Discover);
        let pane = self.inspector_mut(tab);
        if pane.pending != Some(token) {
            return;
        }
        pane.pending = None;
        match result {
            Ok(d) => {
                pane.difficulty = mode
                    .and_then(|m| d.bid_data.iter().position(|b| b.mode == m))
                    .unwrap_or(0);
                pane.scroll.scroll_to_item(pane.difficulty);
                pane.detail = Some(d);
            }
            Err(e) => pane.detail_error = Some(format!("{e:#}")),
        }
        cx.notify();
    }
    pub(super) fn submit_search(&mut self, text: String, cx: &mut Context<Self>) {
        self.close_preview(cx);
        if self.tab == Tab::Cleanup {
            self.cleanup.leave();
        }
        if self.tab == Tab::Practice {
            self.practice.leave();
        }
        if self.tab == Tab::Profile {
            self.planner = None;
            self.close_cards(cx);
        }
        self.tab = Tab::Discover;
        self.query.text = text;
        if api::parse_sid(&self.query.text).is_some() {
            self.query.mode = None;
        }
        self.refresh(cx);
    }

    pub fn clear_search(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        // 输入框的显示值和已提交的查询是两份状态。先提交空查询，再改输入框，
        // 这样即使 set_value 触发 Change，订阅回调也不会重复请求第一页。
        self.submit_search(String::new(), cx);
        self.search
            .update(cx, |input, cx| input.set_value("", w, cx));
        w.focus(&self.focus, cx);
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.music.clip.is_some() {
            self.music.stop();
        }
        self.images.clear_covers(cx);
        self.selection.invalidate();
        self.feed.reset();
        self.discover_grid = GridScroll::default();
        self.discover_panel = Inspector::default();
        self.request_more(cx);
    }

    pub fn retry_list(&mut self, cx: &mut Context<Self>) {
        self.feed.error = None;
        self.feed.empty_batches = 0;
        self.request_more(cx);
    }

    fn request_more(&mut self, cx: &mut Context<Self>) {
        if self.hub.loading_vault
            && self.library.settings.network.preference == crate::network::Preference::Official
        {
            return;
        }
        let Some((token, offset)) = self.feed.begin() else {
            return;
        };
        // 后台拿到的是这一刻的查询快照。用户随后编辑搜索框不会改动已发出的请求。
        let query = Query {
            offset,
            cursor: self.feed.cursor.clone(),
            ..self.query.clone()
        };
        let api = self.dl.api.clone();
        let tx = self.tx.clone();
        self.list_work.submit(move || {
            let _ = tx.try_send(Event::List(token, api.list(&query)));
        });
        cx.notify();
    }

    /// 虚拟列表在布局时报告需要的行。把加载动作推迟到下一帧，
    /// 让本次布局始终使用同一份行数，并在执行前确认用户还在看同一批结果。
    pub fn prefetch(
        &self,
        visible_end: usize,
        rows: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if visible_end + 1 < rows || !self.feed.can_load() {
            return;
        }
        let serial = self.feed.serial;
        cx.on_next_frame(window, move |s, _, cx| {
            if s.tab == Tab::Discover && !s.preview.is_open() && serial == s.feed.serial {
                s.request_more(cx);
            }
        });
    }

    pub(super) fn receive_list(
        &mut self,
        token: u64,
        result: anyhow::Result<Page>,
        cx: &mut Context<Self>,
    ) {
        let Some(added) = self.feed.complete(token, result) else {
            return;
        };
        if !added.is_empty() {
            self.selection.invalidate();
        }
        if self.tab == Tab::Discover {
            if added.start == 0 && !added.is_empty() {
                self.restore_discovery(cx);
            }
            if self.feed.error.is_some() {
                self.feed.selecting_range = None;
            } else if self.feed.selecting_range.is_some() {
                self.finish_selection(cx);
            } else if self.feed.items.is_empty() && self.feed.has_more() {
                self.request_more(cx);
            }
        }
        cx.notify();
    }

    pub(super) fn restore_discovery(&mut self, cx: &mut Context<Self>) {
        if self.discover_panel.selected.is_some() {
            return;
        }
        if let Some(map) = self.feed.items.first().cloned() {
            self.select(map, cx);
        } else if self.feed.can_load() {
            self.request_more(cx);
        }
    }
}

/// 窗口变宽可能让每行从三张卡片变成四张。用首张可见卡片重新定位，避免列表跳到别处。
#[derive(Default)]
pub struct GridScroll {
    pub handle: UniformListScrollHandle,
    pub return_to_top: bool,
    columns: usize,
    row_height: f32,
}

impl GridScroll {
    fn rows_from_top(&self) -> f32 {
        if self.row_height <= 0. {
            return 0.;
        }
        let y = self.handle.0.borrow().base_handle.offset().y;
        (-f32::from(y) / self.row_height).max(0.)
    }
    pub fn first_item(&self) -> usize {
        self.rows_from_top() as usize * self.columns
    }
    pub fn resize(&mut self, columns: usize, row_height: f32) {
        if self.columns == columns && self.row_height == row_height {
            return;
        }
        let old_top = self.rows_from_top();
        let new_top = (self.first_item() / columns) as f32 + old_top.fract();
        self.columns = columns;
        self.row_height = row_height;
        self.handle
            .0
            .borrow()
            .base_handle
            .set_offset(point(px(0.), px(-new_top * row_height)));
    }
}

#[cfg(test)]
mod tests {
    use super::{Discovery, GridScroll};
    use crate::api::{Page, Set};
    use gpui_kit::{point, px};

    fn page(ids: &[u32], next: u64) -> Page {
        Page {
            data: ids.iter().copied().map(Set::from_id).collect(),
            endid: next,
            status: 0,
            ..Default::default()
        }
    }

    #[cfg(feature = "ui-tests")]
    #[gpui_kit::test]
    fn outside_selection_tracks_new_results_and_favorite_changes(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use crate::{studio::Tab, ui_tests::offline_page};
        use gpui_kit::{AppContext, base::Root, size};
        cx.update(gpui_kit::init);
        let handle = cx.open_window(size(px(930.), px(600.)), |w, cx| {
            let view = cx.new(|cx| {
                let mut s = offline_page(Tab::Favorites, false, w, cx);
                s.selecting = true;
                s.toggle_selection(Set::from_id(45));
                s.toggle_selection(Set::from_id(73));
                let (token, _) = s.feed.begin().unwrap();
                s.receive_list(token, Ok(page(&[45, 93], 2)), cx);
                s.tab = Tab::Discover;
                assert_eq!(s.selected_in_list(), 1);
                let (token, _) = s.feed.begin().unwrap();
                s.receive_list(token, Ok(page(&[73, 93], 0)), cx);
                assert_eq!(s.selected_in_list(), 2);
                s.favorite(Set::from_id(73), cx);
                s.tab = Tab::Favorites;
                assert_eq!(s.selected_in_list(), 1);
                s.favorite(Set::from_id(73), cx);
                assert!(s.selecting && s.selection.contains_key(&45));
                assert_eq!(s.selected_in_list(), 0);
                s.keep_list_selection(cx);
                assert!(!s.selecting && s.selection.is_empty());
                s
            });
            Root::new(view, w, cx)
        });
        cx.update_window(handle.into(), |_, w, _| w.remove_window())
            .unwrap();
    }

    #[cfg(feature = "ui-tests")]
    #[gpui_kit::test]
    fn discovery_batch_actions_fit_while_loading_more(cx: &mut gpui_kit::TestAppContext) {
        use crate::{studio::Tab, ui_tests::offline_page};
        use gpui_kit::{
            AppContext, base::Root, component::scroll::ScrollbarHandle, size, test::TestWindowExt,
        };
        cx.update(gpui_kit::init);
        let mut view = None;
        let handle = cx.open_window(size(px(930.), px(600.)), |w, cx| {
            let content = cx.new(|cx| {
                let mut s = offline_page(Tab::Discover, false, w, cx);
                let (token, _) = s.feed.begin().unwrap();
                s.feed
                    .complete(token, Ok(page(&(1..=100).collect::<Vec<_>>(), 100)));
                // 后续请求保持等待状态，确保刷新指示器和回顶按钮同时存在。
                s.feed.begin().unwrap();
                s.selecting = true;
                s.toggle_selection(Set::from_id(1));
                for sid in 101..=10100 {
                    s.toggle_selection(Set::from_id(sid));
                }
                s
            });
            view = Some(content.clone());
            Root::new(content, w, cx)
        });
        let view = view.unwrap();
        for width in [
            930., 1033., 1034., 1120., 1218., 1219., 1263., 1264., 1280., 1370., 1420., 1710., 888.,
        ] {
            cx.simulate_window_resize(handle.into(), size(px(width), px(600.)));
            cx.update_window(handle.into(), |_, w, cx| {
                w.render_frame(cx);
                let grid = view.read(cx).discover_grid.handle.viewport_bounds();
                let multi = w.find("multi").bounds();
                let scroll = w.find("scroll-top").bounds();
                let selected = w.find("download-chosen").bounds();
                let outside = w.find("clear-elsewhere").bounds();
                assert!(
                    scroll.right() < multi.left() && multi.right() <= grid.right() - px(8.),
                    "窗口 {width}，多选 {multi:?}，列表 {grid:?}"
                );
                assert!(
                    w.find("select-range").bounds().right() < outside.left()
                        && outside.right() < selected.left()
                        && selected.right() <= grid.right() - px(8.),
                    "窗口 {width}，下载 {selected:?}，列表 {grid:?}"
                );
            })
            .unwrap();
        }
        cx.update_window(handle.into(), |_, w, cx| {
            for by_key in [false, true] {
                view.update(cx, |s, cx| {
                    s.set_selection_mode(true);
                    s.feed.selecting_range = Some(36..126);
                    s.toggle_selection(Set::from_id(40));
                    w.focus(&s.focus, cx);
                    cx.notify();
                });
                w.render_frame(cx);
                if by_key {
                    w.press("escape", cx);
                } else {
                    w.click("multi", cx);
                }
                let s = view.read(cx);
                assert!(!s.selecting && s.selection.is_empty() && s.feed.selecting_range.is_none());
            }
            w.remove_window();
        })
        .unwrap();
    }

    #[test]
    fn scroll_appends_unique_sets_and_stops_at_end() {
        let mut f = Discovery::default();
        f.reset();
        let (id, offset) = f.begin().unwrap();
        assert_eq!(offset, 0);
        assert!(f.begin().is_none());
        assert_eq!(f.complete(id, Ok(page(&[1, 2, 2], 47))), Some(0..2));
        let (id, offset) = f.begin().unwrap();
        assert_eq!(offset, 47);
        assert_eq!(f.complete(id, Ok(page(&[2, 3, 4], 0))), Some(2..4));
        assert_eq!(
            f.items.iter().map(|s| s.sid).collect::<Vec<_>>(),
            [1, 2, 3, 4]
        );
        assert!(f.begin().is_none());
    }

    #[test]
    fn stale_response_and_retry_do_not_clear_loaded_results() {
        let mut f = Discovery::default();
        f.reset();
        let old = f.begin().unwrap().0;
        f.reset();
        let fresh = f.begin().unwrap().0;
        assert!(f.complete(old, Ok(page(&[99], 2))).is_none());
        assert!(f.loading());
        f.complete(fresh, Ok(page(&[7], 10)));
        let next = f.begin().unwrap().0;
        f.complete(next, Err(anyhow::anyhow!("timeout")));
        assert_eq!(f.items[0].sid, 7);
        assert!(f.begin().is_none());
        f.error = None;
        let (retry, offset) = f.begin().unwrap();
        assert_eq!(offset, 10);
        f.complete(retry, Ok(page(&[12], 10)));
        assert_eq!(f.items.len(), 2);
        assert!(!f.has_more());
    }

    #[test]
    fn sparse_and_duplicate_batches_have_bounded_prefetch() {
        let mut f = Discovery::default();
        f.reset();
        for next in 1..=4 {
            let id = f.begin().unwrap().0;
            let rows = if next == 2 { &[][..] } else { &[41][..] };
            f.complete(id, Ok(page(rows, next)));
        }
        assert_eq!(f.items.len(), 1);
        assert!(f.error.is_some() && f.begin().is_none());
    }

    #[test]
    fn resizing_keeps_the_first_visible_card_and_partial_row_in_its_own_grid() {
        let mut discover = GridScroll::default();
        let mut favorites = GridScroll::default();
        discover.resize(3, 200.);
        favorites.resize(3, 200.);
        discover
            .handle
            .0
            .borrow()
            .base_handle
            .set_offset(point(px(0.), px(-550.)));
        assert_eq!(discover.first_item(), 6);
        discover.resize(2, 180.);
        assert_eq!(discover.first_item(), 6);
        assert_eq!(discover.handle.0.borrow().base_handle.offset().y, px(-675.));
        assert_eq!(favorites.first_item(), 0);
    }
}
