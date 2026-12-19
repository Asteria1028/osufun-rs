use super::*;
use crate::lazer::cleanup::{self, Filter, Plan, Snapshot, Undo};
use std::collections::HashSet;

pub struct Cleanup {
    pub limit: Entity<InputState>,
    pub search: Entity<InputState>,
    pub filter: Filter,
    pub snapshot: Option<Arc<Snapshot>>,
    pub rows: Vec<usize>,
    pub favorites: HashSet<u32>,
    pub selected: HashSet<usize>,
    pub protected: usize,
    pub list: UniformListScrollHandle,
    pub form: ScrollHandle,
    pub advanced: bool,
    pub measuring: bool,
    pub scanning: bool,
    scan_cancel: Arc<AtomicBool>,
    pub writing: bool,
    pub error: Option<String>,
    pub undo: Option<Arc<Undo>>,
}

impl Cleanup {
    pub(super) fn new(w: &mut Window, cx: &mut Context<Studio>) -> Self {
        let filter = Filter::default();
        let search = cx.new(|cx| InputState::new(w, cx).placeholder("曲名、歌手、谱师或 SID"));
        let limit = cx.new(|cx| InputState::new(w, cx).placeholder("不限"));
        limit.update(cx, |v, cx| v.set_value(filter.threshold.clone(), w, cx));
        for (field, stars) in [(&limit, true), (&search, false)] {
            cx.subscribe_in(field, w, move |s, field, event, _, cx| {
                if matches!(event, InputEvent::Change) && !s.cleanup.writing {
                    let text = field.read(cx).value().trim().to_owned();
                    if stars {
                        s.cleanup.filter.threshold = text
                    } else {
                        s.cleanup.filter.query = text.to_lowercase()
                    }
                    s.cleanup.refilter();
                    cx.notify();
                }
            })
            .detach();
        }
        Self {
            limit,
            search,
            filter,
            snapshot: None,
            rows: vec![],
            favorites: HashSet::new(),
            selected: HashSet::new(),
            protected: 0,
            list: UniformListScrollHandle::new(),
            form: ScrollHandle::new(),
            advanced: false,
            measuring: false,
            scanning: false,
            scan_cancel: Default::default(),
            writing: false,
            error: None,
            undo: None,
        }
    }

    /// Leave filters and the independent undo backup intact. Resuming this
    /// page always takes a fresh snapshot of the current library.
    pub(super) fn leave(&mut self) {
        self.scan_cancel.store(true, Ordering::Relaxed);
        self.scanning = false;
        self.measuring = false;
        self.snapshot = None;
        self.selected = HashSet::new();
        self.favorites = HashSet::new();
        self.rows = Vec::new();
        self.protected = 0;
        self.list = UniformListScrollHandle::new();
        self.error = None;
    }

    pub fn refilter(&mut self) {
        self.selected.clear();
        self.list = UniformListScrollHandle::new();
        (self.rows, self.protected) = self
            .snapshot
            .as_ref()
            .and_then(|snapshot| {
                self.filter
                    .candidates(snapshot, &self.favorites, chrono::Utc::now().timestamp())
                    .ok()
            })
            .unwrap_or_default();
        if let Some(scan) = &self.snapshot {
            if self.filter.size != 0 {
                self.rows
                    .sort_by_key(|&i| std::cmp::Reverse(scan.entries[i].bytes));
            } else if self.filter.above {
                self.rows
                    .sort_by(|&a, &b| scan.entries[b].lowest.total_cmp(&scan.entries[a].lowest));
            }
        }
    }

    pub fn confirmation(&self) -> (String, String, &'static str) {
        let entries = self
            .snapshot
            .as_ref()
            .map(|s| s.entries.as_slice())
            .unwrap_or_default();
        let selected = self.selected.iter().filter_map(|&i| entries.get(i));
        let count: usize = selected.clone().map(|e| e.count).sum();
        let protected = selected
            .filter(|e| e.scored || e.collected || self.favorites.contains(&e.sid))
            .count();
        let note = if protected > 0 {
            format!("其中 {protected} 套有成绩、被收藏或在合集中，移除后可能影响回放。")
        } else {
            String::new()
        };
        let limit = self
            .filter
            .limit()
            .ok()
            .flatten()
            .map(|sr| {
                if self.filter.above {
                    format!("全部难度高于 {sr}★。")
                } else {
                    format!("全部难度低于 {sr}★。")
                }
            })
            .unwrap_or_default();
        let replaces = if self.undo.is_some() {
            "这会替换上次撤销记录。"
        } else {
            ""
        };
        (
            format!("删除 {} 套谱面？", self.selected.len()),
            format!(
                "将从本机移除选中谱面集的全部 {count} 个难度。{limit}{note}请先退出游戏。再次启动 lazer 后将清理待删除内容。{replaces}仅在本次工具运行期间、曲库未改变时可撤销。"
            ),
            "确认删除",
        )
    }

    pub fn select_all(&mut self) {
        if self.rows.len() == self.selected.len() {
            self.selected.clear();
        } else {
            self.selected = self.rows.iter().copied().collect();
        }
    }

    pub fn reset(&mut self, w: &mut Window, cx: &mut Context<Studio>) {
        self.filter = Filter::default();
        self.advanced = false;
        self.form = ScrollHandle::new();
        self.limit.update(cx, |v, cx| {
            v.set_value(self.filter.threshold.clone(), w, cx)
        });
        self.search.update(cx, |v, cx| v.set_value("", w, cx));
        self.refilter();
    }
}

impl Studio {
    pub fn scan_library(&mut self, cx: &mut Context<Self>) {
        if self.cleanup.scanning || self.cleanup.writing {
            return;
        }
        let location = self.location();
        self.cleanup.scanning = true;
        self.cleanup.scan_cancel = Default::default();
        let cancel = self.cleanup.scan_cancel.clone();
        let measure = self.cleanup.filter.size != 0;
        self.cleanup.measuring = measure;
        self.cleanup.error = None;
        self.cleanup.snapshot = None;
        self.cleanup.refilter();
        cx.spawn(async move |view, cx| {
            let stop = cancel.clone();
            let result = cx
                .background_executor()
                .spawn(async move { cleanup::scan(location, measure, &stop) })
                .await;
            let _ = view.update(cx, |s, cx| {
                if cancel.load(Ordering::Relaxed) {
                    return;
                }
                s.cleanup.scanning = false;
                s.cleanup.measuring = false;
                if !measure && s.tab == Tab::Cleanup && s.cleanup.filter.size != 0 && result.is_ok()
                {
                    s.scan_library(cx);
                    return;
                }
                if s.tab == Tab::Cleanup {
                    match result {
                        Ok(scan) => s.cleanup.snapshot = Some(Arc::new(scan)),
                        Err(e) => s.cleanup.error = Some(format!("{e:#}")),
                    }
                    s.cleanup.favorites = s.library.favorites.iter().map(|m| m.sid).collect();
                    s.cleanup.refilter();
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn change_library(&mut self, restore: bool, cx: &mut Context<Self>) {
        if self.tab != Tab::Cleanup || self.cleanup.writing || self.cleanup.scanning {
            return;
        }
        if self.bulk.scan.is_some()
            || self
                .library
                .jobs
                .iter()
                .any(|job| job.active() || job.importing())
        {
            self.message("请先等待下载、查缺或导入完成", cx);
            return;
        }
        let location = self.location();
        let task = if restore {
            let Some(undo) = self.cleanup.undo.clone() else {
                return;
            };
            cx.background_executor()
                .spawn(async move { cleanup::undo(location, &undo).map(|()| None) })
        } else {
            let Some(scan) = self.cleanup.snapshot.clone() else {
                return;
            };
            let plan = Plan {
                scan,
                filter: self.cleanup.filter.clone(),
                selected: self.cleanup.selected.clone(),
                favorites: self.library.favorites.iter().map(|m| m.sid).collect(),
            };
            if let Err(e) = plan.validate() {
                self.message(e.to_string(), cx);
                return;
            }
            cx.background_executor()
                .spawn(async move { cleanup::apply(location, plan).map(|u| Some(Arc::new(u))) })
        };
        self.music.clear_library();
        self.cleanup.writing = true;
        self.cleanup.error = None;
        cx.spawn(async move |view, cx| {
            let result = task.await;
            let _ = view.update(cx, |s, cx| {
                s.cleanup.writing = false;
                match result {
                    Ok(undo) => {
                        let message =
                            undo.as_ref().map_or("已撤销上次删除".to_string(), |op| {
                                format!("已标记 {} 套，启动 lazer 前可撤销", op.count)
                            });
                        s.cleanup.undo = undo;
                        for job in &mut s.library.jobs {
                            if job.import == crate::download::import::ImportState::InLibrary {
                                job.check_download_on_load();
                            }
                        }
                        s.refresh_index(cx);
                        s.scan_library(cx);
                        s.message(message, cx);
                    }
                    Err(e) => {
                        s.cleanup.error = Some(format!("{e:#}"));
                        s.cleanup.selected.clear();
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}
