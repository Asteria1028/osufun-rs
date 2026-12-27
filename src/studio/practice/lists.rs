//! 主窗口只保存分组摘要、可见区附近的条目和已勾选的 ID。
//! 页面切换、文件选择器返回和后台查询有各自的有效期，避免旧回调修改当前清单。
use super::*;
use crate::lazer::practice::lists::{Entry as ListEntry, Summary};
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Edit {
    #[default]
    None,
    Create,
    Rename,
    Delete,
    Remove,
    Favorites,
    Move(Option<i64>),
}

pub(crate) struct Lists {
    pub name: Entity<InputState>,
    pub groups: Vec<Summary>,
    pub groups_scroll: UniformListScrollHandle,
    pub current: Option<i64>,
    pub entries_scroll: UniformListScrollHandle,
    pub picked: HashSet<i64>,
    pub pending: Vec<i64>,
    pub edit: Edit,
    pub busy: bool,
    pub error: Option<String>,
    entries: Vec<ListEntry>,
    start: usize,
    revision: u64,
    window: Option<usize>,
    seek: u64,
}

impl Lists {
    pub(super) fn new(w: &mut Window, cx: &mut Context<Studio>) -> Self {
        let name = cx.new(|cx| InputState::new(w, cx).placeholder("清单名称，最多 64 个字符"));
        cx.subscribe_in(&name, w, |s, _, ev, w, cx| {
            if matches!(ev, InputEvent::PressEnter { .. })
                && matches!(s.practice.lists.edit, Edit::Create | Edit::Rename)
            {
                s.confirm_practice_list(w, cx);
            }
        })
        .detach();
        Self::empty(name, 0)
    }

    fn empty(name: Entity<InputState>, revision: u64) -> Self {
        Self {
            name,
            groups: Vec::new(),
            groups_scroll: Default::default(),
            current: None,
            entries_scroll: Default::default(),
            picked: HashSet::new(),
            pending: Vec::new(),
            edit: Edit::None,
            busy: false,
            error: None,
            entries: Vec::new(),
            start: 0,
            revision,
            window: None,
            seek: 0,
        }
    }

    pub(super) fn leave(&mut self) {
        *self = Self::empty(self.name.clone(), self.revision.wrapping_add(1));
    }

    pub fn group(&self, id: i64) -> Option<&Summary> {
        self.groups.iter().find(|g| g.id == id)
    }

    pub fn active(&self) -> Option<&Summary> {
        self.group(self.current?)
    }

    pub fn entry(&self, index: usize) -> Option<&ListEntry> {
        self.entries.get(index.checked_sub(self.start)?)
    }

    pub fn browsing(&self) -> bool {
        self.edit == Edit::None && self.pending.is_empty() && !self.busy
    }

    fn reset_rows(&mut self) {
        self.entries_scroll = Default::default();
        self.entries = Vec::new();
        self.start = 0;
        self.window = None;
        self.seek = self.seek.wrapping_add(1);
        self.picked = HashSet::new();
    }

    fn begin(&mut self) -> u64 {
        self.revision = self.revision.wrapping_add(1);
        self.busy = true;
        self.window = None;
        self.error = None;
        self.revision
    }
}

enum Change {
    Create(String),
    Rename(i64, String),
    Delete(i64),
    Remove(i64, Vec<i64>),
    Move(i64, i64, Vec<i64>),
    Add(i64, Vec<i64>),
    Favorites(i64, Vec<u32>),
    Import(PathBuf),
}

impl Change {
    fn apply(self, db: &Store) -> Result<(Option<i64>, String)> {
        Ok(match self {
            Self::Create(name) => (Some(db.create_list(&name)?), "已创建练习清单".into()),
            Self::Rename(id, name) => {
                db.rename_list(id, &name)?;
                (Some(id), "已更新清单名称".into())
            }
            Self::Delete(id) => {
                db.delete_list(id)?;
                (None, "已删除清单，游戏文件未改动".into())
            }
            Self::Remove(id, ids) => (
                Some(id),
                format!("已移除 {} 项", db.remove_entries(id, &ids)?),
            ),
            Self::Move(from, to, ids) => (
                Some(to),
                format!(
                    "已移动 {} 项，同一难度自动合并",
                    db.move_entries(from, to, &ids)?
                ),
            ),
            Self::Add(id, keys) => (
                Some(id),
                format!("新增 {} 个难度，重复项已跳过", db.add_maps(id, &keys)?),
            ),
            Self::Favorites(id, sids) => (
                Some(id),
                format!("新增 {} 套收藏谱面，重复项已跳过", db.add_sets(id, &sids)?),
            ),
            Self::Import(path) => (Some(db.import_list(&path)?), "已导入为独立清单".into()),
        })
    }
}

impl Studio {
    fn lists_active(&self) -> bool {
        self.tab == Tab::Practice
            && self.practice.filter.page == Section::Lists
            && self.practice.db.is_some()
    }

    fn list_request_current(&self, epoch: u64, revision: u64) -> bool {
        self.lists_active()
            && self.practice.epoch == epoch
            && self.practice.lists.revision == revision
    }

    /// 读写走同一个后台入口。等待 SQLite 锁之后再次检查取消，尚未开始的旧任务不再写入。
    fn with_lists<T: Send + 'static>(
        &mut self,
        cx: &mut Context<Self>,
        work: impl FnOnce(&Store, &AtomicBool) -> Result<T> + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) {
        if !self.lists_active() || self.practice.lists.busy {
            return;
        }
        let p = &mut self.practice;
        let Some(db) = p.db.as_ref().map(Arc::downgrade) else {
            return;
        };
        // 换清单或执行编辑后，之前统计的待补 SID 已不再对应用户看到的条目。
        p.missing.clear();
        let epoch = p.epoch;
        let cancel = p.cancel.clone();
        let rev = p.lists.begin();
        cx.spawn(async move |view, cx| {
            let result: Result<T> = cx
                .background_executor()
                .spawn(async move {
                    let db = db.upgrade().context("练习室已关闭")?;
                    let store = db.lock().map_err(|_| anyhow::anyhow!("请重新打开练习室"))?;
                    ensure!(!cancel.load(Ordering::Acquire), "已取消");
                    work(&store, &cancel)
                })
                .await;
            let _ = view.update(cx, |s, cx| {
                if !s.list_request_current(epoch, rev) {
                    return;
                }
                s.practice.lists.busy = false;
                match result {
                    Ok(value) => done(s, value, cx),
                    Err(e) => s.practice.lists.error = Some(e.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn show_practice_lists(&mut self, cx: &mut Context<Self>) {
        if !self.lists_active() {
            return;
        }
        let p = &mut self.practice;
        p.invalidate();
        p.rows = Default::default();
        p.selected = None;
        p.lists.busy = false;
        p.lists.edit = Edit::None;
        let wanted = p.lists.current;
        self.load_practice_lists(wanted, cx);
    }

    fn load_practice_lists(&mut self, want: Option<i64>, cx: &mut Context<Self>) {
        let auto = self.practice.lists.pending.is_empty();
        self.with_lists(
            cx,
            move |db, _| {
                let groups = db.lists()?;
                // 从成绩页带入难度时必须让用户主动指定目标，不替用户选第一组。
                let current = want
                    .filter(|&id| groups.iter().any(|g| g.id == id))
                    .or_else(|| groups.first().filter(|_| auto).map(|g| g.id));
                let rows = if let Some(id) = current {
                    db.list_entries(id, 0, WINDOW)?
                } else {
                    vec![]
                };
                Ok((groups, current, rows))
            },
            |s, (groups, current, rows), _| {
                let lists = &mut s.practice.lists;
                lists.reset_rows();
                lists.current = current;
                lists.groups = groups;
                lists.entries = rows;
                if let Some(i) = lists.groups.iter().position(|g| Some(g.id) == current) {
                    lists.groups_scroll.scroll_to_item(i, ScrollStrategy::Top);
                }
            },
        );
    }

    pub(crate) fn add_to_practice_list(
        &mut self,
        mut keys: Vec<i64>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.tab != Tab::Practice || self.practice.db.is_none() {
            return;
        }
        let mut seen = HashSet::new();
        keys.retain(|key| *key > 0 && seen.insert(*key));
        if keys.is_empty() {
            return self.message("请先选择已安装的难度", cx);
        }
        if keys.len() > 20_000 {
            return self.message("一次最多加入 20,000 个难度", cx);
        }
        w.focus(&self.focus, cx);
        self.practice.lists.leave();
        self.practice.lists.pending = keys;
        if self.practice.filter.page == Section::Lists {
            self.show_practice_lists(cx);
        } else {
            self.practice_section(Section::Lists, w, cx);
        }
    }

    pub(crate) fn choose_practice_list(&mut self, id: i64, w: &mut Window, cx: &mut Context<Self>) {
        let lists = &mut self.practice.lists;
        if lists.busy || lists.group(id).is_none() || lists.current == Some(id) {
            return;
        }
        w.focus(&self.focus, cx);
        match lists.edit {
            Edit::Move(_) => {
                lists.edit = Edit::Move(Some(id));
                cx.notify();
            }
            Edit::None => {
                lists.current = Some(id);
                lists.reset_rows();
                self.with_lists(
                    cx,
                    move |db, _| db.list_entries(id, 0, WINDOW),
                    |s, rows, _| s.practice.lists.entries = rows,
                );
            }
            _ => {}
        }
    }

    pub(crate) fn edit_practice_list(
        &mut self,
        edit: Edit,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.practice.missing.clear();
        let lists = &mut self.practice.lists;
        if lists.busy {
            return;
        }
        if edit == Edit::None && lists.edit == Edit::None {
            lists.pending = vec![];
            if lists.current.is_none() {
                self.load_practice_lists(None, cx);
                return;
            }
        }
        lists.error = None;
        lists.edit = edit;
        if matches!(edit, Edit::Create | Edit::Rename) {
            let name = lists
                .active()
                .filter(|_| edit == Edit::Rename)
                .map_or_else(String::new, |g| g.name.clone());
            lists.name.update(cx, |field, cx| {
                field.set_value(name, w, cx);
                field.focus(w, cx);
            });
        } else {
            w.focus(&self.focus, cx);
        }
        cx.notify();
    }

    fn change_list(&mut self, change: Change, cx: &mut Context<Self>) {
        let adding = matches!(change, Change::Add(..));
        self.with_lists(
            cx,
            move |db, _| change.apply(db),
            move |s, (wanted, message), cx| {
                let lists = &mut s.practice.lists;
                lists.edit = Edit::None;
                if adding {
                    lists.pending = Vec::new();
                }
                lists.reset_rows();
                lists.current = wanted;
                s.message(message, cx);
                s.load_practice_lists(wanted, cx);
            },
        );
    }

    pub(crate) fn confirm_practice_list(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.lists_active() {
            return;
        }
        let lists = &self.practice.lists;
        if lists.busy {
            return;
        }
        let name = || lists.name.read(cx).value().trim().to_owned();
        let picked = || {
            let mut ids = lists.picked.iter().copied().collect::<Vec<_>>();
            ids.sort_unstable();
            ids
        };
        let change = match (lists.edit, lists.current) {
            (Edit::Create, _) => Change::Create(name()),
            (Edit::Rename, Some(id)) => Change::Rename(id, name()),
            (Edit::Delete, Some(id)) => Change::Delete(id),
            (Edit::Remove, Some(id)) if !lists.picked.is_empty() => Change::Remove(id, picked()),
            (Edit::Move(Some(to)), Some(id)) if id != to && !lists.picked.is_empty() => {
                Change::Move(id, to, picked())
            }
            (Edit::Favorites, Some(id)) => Change::Favorites(
                id,
                self.library
                    .favorites
                    .iter()
                    .map(|s| s.sid)
                    .filter(|&sid| sid > 0)
                    .collect(),
            ),
            (Edit::None, Some(id)) if !lists.pending.is_empty() => {
                Change::Add(id, lists.pending.clone())
            }
            _ => return,
        };
        w.focus(&self.focus, cx);
        self.change_list(change, cx);
    }

    pub(crate) fn toggle_practice_list_entry(&mut self, id: i64, cx: &mut Context<Self>) {
        let lists = &mut self.practice.lists;
        if lists.browsing() {
            if !lists.picked.remove(&id) {
                lists.picked.insert(id);
            }
            cx.notify();
        }
    }

    pub(crate) fn select_practice_list_entries(&mut self, cx: &mut Context<Self>) {
        let lists = &mut self.practice.lists;
        if !lists.browsing() {
            return;
        }
        let Some(g) = lists.active() else {
            return;
        };
        let (id, total) = (g.id, g.total);
        if lists.picked.len() == total {
            lists.picked.clear();
            cx.notify();
            return;
        }
        self.with_lists(
            cx,
            move |db, cancel| {
                // 全选时只跨页保留 ID，曲名等文本随每批结果释放。
                let mut ids = HashSet::with_capacity(total.min(20_000));
                for offset in (0..total).step_by(512) {
                    ensure!(!cancel.load(Ordering::Acquire), "已取消");
                    ids.extend(db.list_entries(id, offset, 512)?.into_iter().map(|e| e.id));
                }
                Ok(ids)
            },
            |s, ids, _| s.practice.lists.picked = ids,
        );
    }

    pub(crate) fn queue_practice_list_missing(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.practice.lists.current else {
            return;
        };
        self.with_lists(
            cx,
            move |db, _| db.missing_sids(id),
            |s, sids, cx| {
                if sids.is_empty() {
                    s.message("没有可补图的谱面集 ID，本地自制谱面需要手动导入", cx);
                } else {
                    s.practice_queue_missing(sids, cx);
                }
            },
        );
    }

    /// 虚拟列表测量第 0 行时只有一条记录，不应因此把可见窗口重新拉到开头。
    pub(crate) fn practice_entries_range(&mut self, range: &Range<usize>, cx: &mut Context<Self>) {
        if !self.lists_active() || range.len() <= 1 {
            return;
        }
        let p = &mut self.practice;
        let l = &mut p.lists;
        let Some(group) = l.active() else {
            return;
        };
        let (id, total) = (group.id, group.total);
        if l.busy || l.error.is_some() || range.start >= total {
            return;
        }
        if range.start >= l.start && range.end <= l.start + l.entries.len() {
            if l.window.take().is_some() {
                l.seek = l.seek.wrapping_add(1);
            }
            return;
        }
        let start = range
            .start
            .saturating_sub(WINDOW / 4)
            .min(total.saturating_sub(WINDOW));
        if l.window == Some(start) || (l.start == start && !l.entries.is_empty()) {
            return;
        }
        let Some(db) = p.db.as_ref().map(Arc::downgrade) else {
            return;
        };
        let cancel = p.cancel.clone();
        l.window = Some(start);
        l.seek = l.seek.wrapping_add(1);
        let (epoch, rev, seek) = (p.epoch, l.revision, l.seek);
        cx.spawn(async move |view, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(14))
                .await;
            let valid =
                |s: &Studio| s.list_request_current(epoch, rev) && s.practice.lists.seek == seek;
            if !view.read_with(cx, |s, _| valid(s)).unwrap_or(false) {
                return;
            }
            let result: Result<_> = cx
                .background_executor()
                .spawn(async move {
                    let db = db.upgrade().context("练习室已关闭")?;
                    let store = db.lock().map_err(|_| anyhow::anyhow!("无法读取清单"))?;
                    ensure!(!cancel.load(Ordering::Acquire), "已取消");
                    store.list_entries(id, start, WINDOW)
                })
                .await;
            let _ = view.update(cx, |s, cx| {
                if !valid(s) {
                    return;
                }
                let lists = &mut s.practice.lists;
                lists.window = None;
                match result {
                    Ok(entries) => {
                        lists.start = start;
                        lists.entries = entries;
                    }
                    Err(e) => lists.error = Some(e.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn pick_practice_list_file(&mut self, export: bool, cx: &mut Context<Self>) {
        if !self.lists_active() || !self.practice.lists.browsing() {
            return;
        }
        let id = self.practice.lists.current;
        if export && id.is_none() {
            return;
        }
        let epoch = self.practice.epoch;
        let rev = self.practice.lists.begin();
        let save = export.then(|| {
            cx.prompt_for_new_path(
                &dirs::download_dir().unwrap_or_default(),
                Some("practice-list.json"),
            )
        });
        let open = (!export).then(|| {
            cx.prompt_for_paths(PathPromptOptions {
                files: true,
                directories: false,
                multiple: false,
                prompt: Some("导入练习清单 (.json)".into()),
            })
        });
        cx.spawn(async move |view, cx| {
            let result = if let Some(dialog) = save {
                dialog.await
            } else if let Some(dialog) = open {
                dialog
                    .await
                    .map(|r| r.map(|v| v.and_then(|mut paths| paths.pop())))
            } else {
                return;
            };
            let _ = view.update(cx, |s, cx| {
                if !s.list_request_current(epoch, rev) {
                    return;
                }
                s.practice.lists.busy = false;
                cx.notify();
                let path = match result {
                    Ok(Ok(Some(path))) => path,
                    Ok(Ok(None)) => return,
                    _ => return s.message("文件选择器不可用", cx),
                };
                if let Some(id) = id.filter(|_| export) {
                    s.with_lists(
                        cx,
                        move |db, _| db.export_list(id, &path),
                        |s, count, cx| s.message(format!("已导出 {count} 项，仅含谱面标识"), cx),
                    );
                } else {
                    s.change_list(Change::Import(path), cx);
                }
            });
        })
        .detach();
        cx.notify();
    }
}
