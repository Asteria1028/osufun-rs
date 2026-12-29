//! 任务的行号始终指向原队列。搜索只缓存下标，字节进度更新时不重新匹配文字。
use super::{Status, Studio};
use crate::{download::Jobs, studio::map_search::MapSearch};
use gpui_kit::{Context, Window};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) enum QueueScope {
    #[default]
    All,
    Active,
    Done,
    Skipped,
    Failed,
    Canceled,
}

impl QueueScope {
    fn of(status: &Status) -> Self {
        match status {
            Status::Queued | Status::Running => Self::Active,
            Status::Done => Self::Done,
            Status::Installed => Self::Skipped,
            Status::Failed(_) => Self::Failed,
            Status::Canceled => Self::Canceled,
        }
    }
}

#[derive(Default)]
pub(crate) struct QueueFilter {
    search: MapSearch,
    scope: QueueScope,
    catalog: Option<u64>,
    revision: Option<u64>,
    matches: Vec<usize>,
    rows: Vec<usize>,
    counts: [usize; 6],
}

impl QueueFilter {
    pub(crate) fn scope(&self) -> QueueScope {
        self.scope
    }

    pub(crate) fn active(&self) -> bool {
        self.scope != QueueScope::All || self.search.active()
    }

    pub(crate) fn count(&self, scope: QueueScope) -> usize {
        self.counts[scope as usize]
    }

    pub(crate) fn len(&self) -> usize {
        self.count(self.scope)
    }

    /// 虚拟列表按新到旧显示，重试、取消、导入仍使用原始任务号。
    pub(crate) fn index(&self, row: usize) -> Option<usize> {
        if self.scope != QueueScope::All {
            self.rows.get(row).copied()
        } else if self.search.active() {
            self.matches.get(row).copied()
        } else {
            self.len().checked_sub(row + 1)
        }
    }

    pub(super) fn search(&mut self, text: &str) {
        self.search = MapSearch::new(text);
        self.catalog = None;
        self.revision = None;
    }

    pub(super) fn select(&mut self, scope: QueueScope) {
        self.scope = scope;
        self.revision = None;
    }

    pub(crate) fn update(&mut self, jobs: &Jobs) {
        use QueueScope::*;
        let (catalog, revision) = jobs.revisions();
        if self.revision == Some(revision) {
            return;
        }
        self.revision = Some(revision);
        if self.catalog != Some(catalog) {
            self.catalog = Some(catalog);
            self.rows = Vec::new();
            self.matches = Vec::new();
            if self.search.active() {
                let mut text = String::new();
                self.matches.extend(
                    (0..jobs.len())
                        .rev()
                        .filter(|&i| self.search.matches(&jobs[i].map, &mut text)),
                );
            }
        }
        if self.scope == All {
            self.rows = Vec::new();
        } else {
            self.rows.clear();
        }
        if self.search.active() {
            self.counts = [0; 6];
            self.counts[All as usize] = self.matches.len();
            for &i in &self.matches {
                let scope = QueueScope::of(&jobs[i].status);
                self.counts[scope as usize] += 1;
                if scope == self.scope {
                    self.rows.push(i);
                }
            }
        } else {
            let stats = jobs.stats();
            let canceled = jobs.len() - stats.active - stats.done - stats.skipped - stats.failed;
            self.counts = [
                jobs.len(),
                stats.active,
                stats.done,
                stats.skipped,
                stats.failed,
                canceled,
            ];
            if self.scope != All && self.len() > 0 {
                self.rows.extend(
                    (0..jobs.len())
                        .rev()
                        .filter(|&i| QueueScope::of(&jobs[i].status) == self.scope),
                );
            }
        }
    }

    pub(crate) fn retry_count(&self) -> usize {
        use QueueScope::*;
        match self.scope {
            All => self.count(Failed) + self.count(Canceled),
            Failed | Canceled => self.len(),
            _ => 0,
        }
    }

    pub(super) fn retry_listed(&mut self, jobs: &mut Jobs) -> bool {
        self.update(jobs);
        if self.retry_count() == 0 {
            return false;
        }
        for row in 0..self.len() {
            if let Some(i) = self.index(row)
                && matches!(jobs[i].status, Status::Failed(_) | Status::Canceled)
            {
                jobs[i].reset();
            }
        }
        true
    }
}

impl Studio {
    /// 从谱面进入历史时按精确 ID 定位，避免被上次保留的搜索或失败筛选挡住。
    pub(crate) fn show_map_jobs(&mut self, sid: u32, w: &mut Window, cx: &mut Context<Self>) {
        let query = format!("#{sid}");
        self.downloads.filter.select(QueueScope::All);
        self.filter_downloads(&query, cx);
        self.queue_search
            .update(cx, |input, cx| input.set_value(query, w, cx));
        w.focus(&self.focus, cx);
        self.navigate(super::Tab::Downloads, cx);
    }

    pub(in crate::studio) fn filter_downloads(&mut self, text: &str, cx: &mut Context<Self>) {
        self.downloads.filter.search(text);
        self.downloads.scroll = Default::default();
        cx.notify();
    }

    pub(crate) fn queue_scope(&mut self, scope: QueueScope, cx: &mut Context<Self>) {
        self.downloads.filter.select(scope);
        self.downloads.scroll = Default::default();
        cx.notify();
    }

    pub(crate) fn reset_queue_filter(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.downloads.filter = QueueFilter::default();
        self.downloads.scroll = Default::default();
        self.queue_search
            .update(cx, |input, cx| input.set_value("", w, cx));
        w.focus(&self.focus, cx);
        cx.notify();
    }
}
