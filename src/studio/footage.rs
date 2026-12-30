//! 录像制作只保留一个列表窗口和当前选中的素材。与练习室共用磁盘索引，
//! 各自的 SQLite 连接拥有独立筛选结果，切换页面不修改练习室的选择。
use super::*;
use crate::lazer::{
    practice::{
        Store,
        query::{Account, Entry, Query as Filter, WINDOW, WITH_REPLAY, Window as Rows},
    },
    scores::Local,
};
use anyhow::{Result, anyhow, ensure};
use std::{ops::Range, sync::Mutex};

type Session = Arc<Mutex<Store>>;

pub(crate) struct Selected {
    pub row: Entry,
    pub local: Option<Local>,
    pub background: Option<PathBuf>,
    pub error: Option<String>,
}

pub(crate) struct Library {
    pub search: Entity<InputState>,
    pub list: UniformListScrollHandle,
    pub accounts: Vec<Account>,
    pub choosing: bool,
    pub account_list: UniformListScrollHandle,
    pub rows: Rows,
    pub selected: Option<Selected>,
    pub ffmpeg: Option<bool>,
    pub loading: bool,
    pub error: Option<String>,
    pub filter: Filter,
    db: Option<Session>,
    request: Option<usize>,
    epoch: Arc<AtomicBool>,
    page_task: Option<Task<()>>,
    art_task: Option<Task<()>>,
}

impl Library {
    pub(super) fn new(w: &mut Window, cx: &mut Context<Studio>) -> Self {
        let search = map_search::search_box(w, cx, "搜索曲名、谱师或 ID", |s, text, cx| {
            if s.footage.filter.text != text {
                s.footage.filter.text = text.to_owned();
                s.footage.choosing = false;
                s.query_footage(true, cx);
            }
        });
        Self {
            search,
            list: Default::default(),
            accounts: Vec::new(),
            choosing: false,
            account_list: Default::default(),
            rows: Rows::default(),
            selected: None,
            ffmpeg: None,
            loading: false,
            error: None,
            filter: Filter {
                result: WITH_REPLAY,
                ..Default::default()
            },
            db: None,
            request: None,
            epoch: Default::default(),
            page_task: None,
            art_task: None,
        }
    }

    pub fn account(&self) -> Option<&Account> {
        self.accounts.iter().find(|a| a.actor == self.filter.actor)
    }

    pub(crate) fn bind(
        &mut self,
        store: Store,
        accounts: Vec<Account>,
        name: &str,
        id: Option<u32>,
    ) {
        self.accounts = accounts;
        if self.account().is_none() {
            self.filter.actor = Account::preferred(&self.accounts, name, id)
                .map_or_else(String::new, |a| a.actor.clone());
        }
        self.db = Some(Arc::new(Mutex::new(store)));
    }

    fn reset(&mut self) {
        self.epoch.store(true, Ordering::Release);
        self.epoch = Default::default();
        self.page_task = None;
        self.art_task = None;
        self.request = None;
        self.rows = Rows::default();
        self.list = Default::default();
        self.selected = None;
        self.error = None;
        self.loading = false;
        self.choosing = false;
    }

    pub(super) fn leave(&mut self) {
        self.reset();
        self.db = None;
        self.accounts = Vec::new();
        self.account_list = Default::default();
        self.ffmpeg = None;
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        self.epoch.store(true, Ordering::Release);
    }
}

fn with_store<T>(
    db: &Session,
    cancel: &AtomicBool,
    f: impl FnOnce(&mut Store) -> Result<T>,
) -> Result<T> {
    let mut store = db.lock().map_err(|_| anyhow!("请重新读取录像库"))?;
    ensure!(!cancel.load(Ordering::Acquire), "已取消");
    f(&mut store)
}

impl Studio {
    pub(crate) fn refresh_footage(&mut self, cx: &mut Context<Self>) {
        if self.tab != Tab::Movies {
            return;
        }
        self.footage.leave();
        self.footage.loading = true;
        let location = self.location();
        let cancel = self.footage.epoch.clone();
        cx.spawn(async move |view, cx| {
            let stop = cancel.clone();
            let (ffmpeg, result) = cx
                .background_executor()
                .spawn(async move {
                    let found = crate::preview::export::ffmpeg().is_ok();
                    let load = || -> Result<_> {
                        let mut store = Store::open(&location)?;
                        store.refresh(false, &stop)?;
                        let accounts = store.recording_accounts()?;
                        let detected = crate::profile::detect_at(store.root()).name;
                        Ok((store, accounts, detected))
                    };
                    (found, load())
                })
                .await;
            let _ = view.update(cx, |s, cx| {
                if cancel.load(Ordering::Acquire) {
                    return;
                }
                s.footage.ffmpeg = Some(ffmpeg);
                s.footage.loading = false;
                match result {
                    Ok((store, accounts, detected)) => {
                        let (name, id) = s.practice_identity(detected);
                        s.footage.bind(store, accounts, &name, id);
                        s.query_footage(false, cx);
                    }
                    Err(error) => s.footage.error = Some(error.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn query_footage(&mut self, debounce: bool, cx: &mut Context<Self>) {
        let f = &mut self.footage;
        let Some(db) = f.db.as_ref().map(Arc::downgrade) else {
            return;
        };
        f.reset();
        cx.notify();
        if f.accounts.is_empty() {
            return;
        }
        f.loading = true;
        let filter = f.filter.clone();
        let cancel = f.epoch.clone();
        cx.spawn(async move |view, cx| {
            if debounce {
                cx.background_executor()
                    .timer(Duration::from_millis(140))
                    .await;
            }
            let Some(db) = db.upgrade().filter(|_| !cancel.load(Ordering::Acquire)) else {
                return;
            };
            let stop = cancel.clone();
            let result = cx
                .background_executor()
                .spawn(async move { with_store(&db, &stop, |s| s.search(&filter, &stop)) })
                .await;
            let _ = view.update(cx, |s, cx| {
                if cancel.load(Ordering::Acquire) {
                    return;
                }
                s.footage.loading = false;
                match result {
                    Ok(rows) => {
                        s.footage.rows = rows;
                        s.select_footage(0, cx);
                    }
                    Err(err) => s.footage.error = Some(err.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    // 列表测量会请求单行。只有真正滚到未缓存区域才查询下一段，快速拖动时
    // 取消仍在防抖中的旧任务，后台线程永远不携带全库的录像文件。
    pub(crate) fn footage_range(&mut self, range: &Range<usize>, cx: &mut Context<Self>) {
        let f = &mut self.footage;
        let total = f.rows.total;
        if range.len() <= 1 || range.start >= total || f.loading || f.error.is_some() {
            return;
        }
        if range.start >= f.rows.start && range.end <= f.rows.start + f.rows.rows.len() {
            f.page_task = None;
            f.request = None;
            return;
        }
        let start = range
            .start
            .saturating_sub(WINDOW / 4)
            .min(total.saturating_sub(WINDOW));
        if start == f.rows.start || f.request == Some(start) {
            return;
        }
        let Some(db) = f.db.as_ref().map(Arc::downgrade) else {
            return;
        };
        let cancel = f.epoch.clone();
        f.request = Some(start);
        f.page_task = Some(cx.spawn(async move |view, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(14))
                .await;
            let Some(db) = db.upgrade() else { return };
            let stop = cancel.clone();
            let result = cx
                .background_executor()
                .spawn(async move { with_store(&db, &stop, |s| s.window(start, total)) })
                .await;
            let _ = view.update(cx, |s, cx| {
                let lib = &mut s.footage;
                if cancel.load(Ordering::Acquire) || lib.request != Some(start) {
                    return;
                }
                lib.request = None;
                match result {
                    Ok(rows) => lib.rows = rows,
                    Err(e) => lib.error = Some(e.to_string()),
                }
                cx.notify();
            });
        }));
    }

    pub(crate) fn select_footage(&mut self, index: usize, cx: &mut Context<Self>) {
        let f = &mut self.footage;
        let Some(row) = f.rows.get(index).cloned() else {
            return;
        };
        let key = row.score_key;
        let Some(db) = f.db.as_ref().map(Arc::downgrade) else {
            return;
        };
        f.selected = Some(Selected {
            row,
            local: None,
            background: None,
            error: None,
        });
        let cancel = f.epoch.clone();
        f.art_task = Some(cx.spawn(async move |view, cx| {
            // 快速连续选曲时只解析最后一次选择的本地背景。
            cx.background_executor()
                .timer(Duration::from_millis(60))
                .await;
            let Some(db) = db.upgrade() else { return };
            let stop = cancel.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    let local = with_store(&db, &stop, |s| s.local(key))?;
                    let bg = local.background().ok();
                    Ok::<_, anyhow::Error>((local, bg))
                })
                .await;
            let _ = view.update(cx, |s, cx| {
                let Some(info) = s
                    .footage
                    .selected
                    .as_mut()
                    .filter(|v| v.row.score_key == key)
                else {
                    return;
                };
                if cancel.load(Ordering::Acquire) {
                    return;
                }
                match result {
                    Ok((local, art)) => {
                        info.local = Some(local);
                        info.background = art;
                    }
                    Err(err) => info.error = Some(err.to_string()),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(crate) fn open_footage(&mut self, edit: bool, cx: &mut Context<Self>) {
        let Some(local) = self.footage.selected.as_ref().and_then(|s| s.local.clone()) else {
            return;
        };
        if edit {
            self.edit_local_recording(local, cx)
        } else {
            self.watch_local_recording(local, None, cx)
        }
    }
}
