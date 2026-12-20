use super::*;
use std::{collections::HashSet, ops::Range};

/// The server cursor is independent of the number of visible sets. In particular,
/// filtering by mode may scan many more records than are appended to the grid.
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
                    // Sparse filters can return an empty batch with a valid cursor.
                    // Don't spin forever on a mirror that keeps repeating its data.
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
    pub(super) fn submit_search(&mut self, text: String, cx: &mut Context<Self>) {
        self.close_preview(cx);
        if self.tab == Tab::Cleanup {
            self.cleanup.leave();
        }
        self.tab = Tab::Discover;
        self.query.text = text;
        if api::parse_sid(&self.query.text).is_some() {
            self.query.mode = None;
        }
        self.refresh(cx);
    }

    pub fn clear_search(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        // Programmatic input changes need not emit InputEvent::Change. Commit
        // the empty query first so an emitted event cannot start a second page.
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

    /// Called by the virtual list during layout, including wheel, scrollbar drag
    /// and window resize. Defer mutations until GPUI has finished this frame.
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
            if s.tab == Tab::Discover && !s.preview && serial == s.feed.serial {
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

    pub fn select_group(&mut self, cx: &mut Context<Self>) {
        if self.tab == Tab::Favorites {
            self.selection
                .extend(self.library.favorites.iter().map(|m| (m.sid, m.clone())));
        } else if self.feed.selecting_range.take().is_none() {
            let first = self.discover_grid.first_item();
            self.feed.selecting_range = Some(first..first + Discovery::GROUP_SIZE);
            self.finish_selection(cx);
        }
        cx.notify();
    }

    fn finish_selection(&mut self, cx: &mut Context<Self>) {
        let Some(range) = self.feed.selecting_range.take() else {
            return;
        };
        if self.feed.items.len() < range.end && self.feed.has_more() && self.feed.error.is_none() {
            self.feed.selecting_range = Some(range);
            self.request_more(cx);
            return;
        }
        for m in self.feed.items.iter().skip(range.start).take(range.len()) {
            self.selection.insert(m.sid, m.clone());
        }
        self.message(format!("已选择 {} 张谱面", self.selection.len()), cx);
    }
}

/// Keep an independent scroll offset for each grid. Re-anchor the same first
/// visible card if resizing changes the number or height of the rows.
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
    pub fn top(&self) {
        self.handle.scroll_to_item_strict(0, ScrollStrategy::Top);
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
