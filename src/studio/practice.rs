//! 练习室会话。退出时释放数据库和窗口缓存。搜索和快速滚动仅接收最后一次请求的结果。
use super::*;
pub(crate) mod clips;
mod forecast;
pub(crate) mod lists;
mod live;
use crate::lazer::practice::stats::{Bucket, Stats};
use crate::lazer::practice::{
    Inventory, Store,
    compare::Choices,
    query::{Account, Entry, Page as Section, Query as Filter, WINDOW, Window as Rows},
};
use crate::lazer::practice::{growth::Growth, skills::Skills};
use crate::{lazer::practice::forecast::Progress, performance::practice::Best};
use anyhow::{Context as _, Result, ensure};
use std::{ops::Range, sync::Mutex};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Menu {
    User,
    Mode,
    Period,
    Mods,
    Accuracy,
    Result,
    Sort,
    Range,
    Attributes,
}

pub(crate) struct Practice {
    pub search: Entity<InputState>,
    pub ranges: [Entity<InputState>; 12],
    pub lists: lists::Lists,
    pub clips: Option<Box<clips::Manager>>,
    pub missing: Vec<u32>,
    pub stats: Option<Box<Stats>>,
    pub growth: Option<Box<Growth>>,
    pub snapshots: Vec<crate::profile::records::Entry>,
    pub growth_scroll: ScrollHandle,
    pub growth_year: i32,
    pub growth_day: Option<chrono::NaiveDate>,
    pub skills: Option<Box<Skills>>,
    pub skills_scroll: ScrollHandle,
    pub analyzing: bool,
    skills_cancel: Arc<AtomicBool>,
    pub stats_scroll: ScrollHandle,
    pub recent: Vec<usize>,
    pub picking: bool,
    pub filter: Filter,
    pub menu: Option<Menu>,
    pub accounts: Vec<Account>,
    pub account_search: Entity<InputState>,
    pub account_scroll: UniformListScrollHandle,
    // None 表示直接显示完整列表。仅在搜索时保存命中的下标，不复制账号或成绩。
    pub account_matches: Option<Vec<usize>>,
    account_index: Option<usize>,
    pub inventory: Option<Inventory>,
    watch: Option<Task<()>>,
    pub has_updates: bool,
    opening: Option<u64>,
    pub rows: Rows,
    pub selected: Option<Entry>,
    pub list: UniformListScrollHandle,
    pub details: ScrollHandle,
    pub scanning: bool,
    pub searching: bool,
    pub error: Option<String>,
    pub canceled: bool,
    pub ranking: Option<Arc<Progress>>,
    pub completing: bool,
    pub projecting: bool,
    pub comparisons: Choices,
    pub projection_error: Option<String>,
    best: Option<(u32, u8, Arc<Best>)>,
    projection_cancel: Arc<AtomicBool>,
    pub db: Option<Arc<Mutex<Store>>>,
    // 只记住上次成功打开的曲库目录。离开页面仍释放连接，回来后再核对定位键。
    library_root: Option<PathBuf>,
    manual_account: bool,
    epoch: u64,
    seek: u64,
    request: Option<usize>,
    cancel: Arc<AtomicBool>,
}

impl Practice {
    pub(super) fn new(w: &mut Window, cx: &mut Context<Studio>) -> Self {
        let search = cx.new(|cx| InputState::new(w, cx).placeholder("曲名、歌手、谱师或 ID"));
        let ranges =
            std::array::from_fn(|_| cx.new(|cx| InputState::new(w, cx).placeholder("不限")));
        let account_search = cx.new(|cx| InputState::new(w, cx).placeholder("搜索玩家名或 ID"));
        cx.subscribe_in(&account_search, w, |s, field, event, w, cx| {
            if s.practice.menu != Some(Menu::User) {
                return;
            }
            match event {
                InputEvent::Change => {
                    s.practice.filter_accounts(field.read(cx).value().trim());
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => {
                    if let Some(&[index]) = s.practice.account_matches.as_deref()
                        && s.practice.select_account(index)
                    {
                        w.focus(&s.focus, cx);
                        s.query_practice(false, cx);
                    }
                }
                _ => {}
            }
        })
        .detach();
        cx.subscribe_in(&search, w, |s, field, event, w, cx| match event {
            InputEvent::Change => {
                let value = field.read(cx).value().trim().to_owned();
                // 从统计图或推荐项定位时会主动清空输入框。这次回调不能覆盖刚选中的难度。
                if s.practice.filter.text == value {
                    return;
                }
                s.practice.filter.text = value;
                if matches!(
                    s.practice.filter.page,
                    Section::Lists | Section::Stats | Section::Growth
                ) {
                    return;
                }
                s.practice.filter.focus = None;
                s.practice.filter.song = None;
                s.query_practice(true, cx);
            }
            InputEvent::PressEnter { .. } => {
                w.focus(&s.focus, cx);
                if matches!(
                    s.practice.filter.page,
                    Section::Lists | Section::Stats | Section::Growth
                ) {
                    s.practice_section(Section::Library, w, cx);
                    return;
                }
                s.query_practice(false, cx);
            }
            _ => {}
        })
        .detach();
        Self {
            search,
            lists: lists::Lists::new(w, cx),
            clips: None,
            missing: Vec::new(),
            stats: None,
            growth: None,
            snapshots: vec![],
            growth_scroll: Default::default(),
            growth_year: 0,
            growth_day: None,
            skills: None,
            skills_scroll: Default::default(),
            analyzing: false,
            skills_cancel: Default::default(),
            stats_scroll: Default::default(),
            recent: Vec::new(),
            picking: false,
            ranges,
            filter: Default::default(),
            menu: None,
            accounts: vec![],
            account_search,
            account_scroll: Default::default(),
            account_matches: None,
            account_index: None,
            inventory: None,
            watch: None,
            has_updates: false,
            opening: None,
            rows: Default::default(),
            selected: None,
            list: Default::default(),
            details: Default::default(),
            scanning: false,
            searching: false,
            canceled: false,
            ranking: None,
            completing: false,
            projecting: false,
            comparisons: Choices::default(),
            projection_error: None,
            best: None,
            projection_cancel: Default::default(),
            error: None,
            db: None,
            library_root: None,
            manual_account: false,
            epoch: 0,
            seek: 0,
            request: None,
            cancel: Default::default(),
        }
    }

    pub fn account(&self) -> Option<&Account> {
        self.account_index
            .and_then(|i| self.accounts.get(i))
            .filter(|a| a.actor == self.filter.actor)
            .or_else(|| self.accounts.iter().find(|a| a.actor == self.filter.actor))
    }

    fn filter_accounts(&mut self, term: &str) {
        self.account_scroll = Default::default();
        self.account_matches = (!term.is_empty()).then(|| {
            let id = term
                .trim_start_matches('#')
                .parse::<u32>()
                .ok()
                .filter(|&n| n > 1);
            self.accounts
                .iter()
                .enumerate()
                .filter_map(|(i, a)| {
                    (id == Some(a.id)
                        || a.name
                            .as_bytes()
                            .windows(term.len())
                            .any(|part| part.eq_ignore_ascii_case(term.as_bytes())))
                    .then_some(i)
                })
                .collect()
        });
    }

    pub fn select_account(&mut self, index: usize) -> bool {
        let Some(account) = self.accounts.get(index) else {
            return false;
        };
        self.filter.actor.clone_from(&account.actor);
        self.account_index = Some(index);
        self.manual_account = true;
        true
    }

    pub fn set_menu(&mut self, menu: Option<Menu>) {
        if self.menu == Some(Menu::User) || menu == Some(Menu::User) {
            self.account_matches = None;
            self.account_scroll = Default::default();
        }
        self.menu = menu;
    }

    fn bind_accounts(&mut self, db: &Store, accounts: Vec<Account>, name: &str, id: Option<u32>) {
        if self.filter.bind_library(&mut self.library_root, db) {
            self.manual_account = false;
        }
        self.replace_accounts(accounts, name, id);
    }

    fn replace_accounts(&mut self, accounts: Vec<Account>, name: &str, id: Option<u32>) {
        self.accounts = accounts;
        self.account_matches = None;
        self.account_scroll = Default::default();
        self.account_index = None;
        // 同库刷新保留明确选中的玩家。自动选择则跟随资料设置，换库后重新匹配。
        if self.manual_account {
            self.account_index = self
                .accounts
                .iter()
                .position(|a| a.actor == self.filter.actor);
            if self.account_index.is_some() {
                return;
            }
        }
        self.manual_account = false;
        self.filter.actor = Account::preferred(&self.accounts, name, id)
            .map_or_else(String::new, |a| a.actor.clone());
        self.account_index = self
            .accounts
            .iter()
            .position(|a| a.actor == self.filter.actor);
    }

    fn invalidate(&mut self) {
        self.opening = None;
        self.clips = None;
        self.stop_skills();
        self.growth = None;
        self.snapshots = vec![];
        self.growth_scroll = Default::default();
        self.growth_day = None;
        self.stats = None;
        self.stats_scroll = ScrollHandle::new();
        self.picking = false;
        self.recent.clear();
        self.missing = Vec::new();
        self.stop_projection();
        self.ranking = None;
        self.completing = false;
        self.cancel.store(true, Ordering::Release);
        self.cancel = Default::default();
        self.epoch = self.epoch.wrapping_add(1);
        self.request = None;
        self.scanning = false;
        self.searching = false;
        self.canceled = false;
        self.error = None;
        self.set_menu(None);
    }

    pub fn leave(&mut self) {
        self.watch = None;
        self.has_updates = false;
        self.lists.leave();
        self.invalidate();
        self.best = None;
        self.db = None;
        self.accounts = vec![];
        self.account_index = None;
        self.account_matches = None;
        self.account_scroll = Default::default();
        self.rows = Default::default();
        self.selected = None;
        self.inventory = None;
        self.list = Default::default();
        self.details = Default::default();
    }

    pub fn cancel(&mut self) {
        self.invalidate();
        self.canceled = true;
    }

    pub fn choose(&mut self, row: Entry) {
        if self
            .selected
            .as_ref()
            .is_none_or(|s| s.score_key != row.score_key)
        {
            // 即使随后又切回原局，也不应重新激活之前的播放请求。
            self.opening = None;
        }
        self.stop_skills();
        self.stop_projection();
        self.selected = Some(row);
        self.details = ScrollHandle::new();
    }

    fn stop_skills(&mut self) {
        self.skills_cancel.store(true, Ordering::Release);
        self.skills = None;
        self.skills_scroll = Default::default();
        self.analyzing = false;
    }
}

impl Drop for Practice {
    fn drop(&mut self) {
        self.stop_skills();
        self.stop_projection();
        self.cancel.store(true, Ordering::Release);
    }
}

impl Studio {
    /// 不填写玩家名表示跟随客户端。不要因为同名的离线历史更多就优先切到离线记录。
    pub(super) fn practice_identity(&self, detected: String) -> (String, Option<u32>) {
        let user = &self.library.profile.name;
        let name = if user.is_empty() {
            detected
        } else {
            user.clone()
        };
        let id = self
            .dashboard
            .overview
            .as_ref()
            .filter(|_| !name.is_empty() && self.dashboard.account.eq_ignore_ascii_case(&name))
            .map(|o| o.user.id)
            .filter(|&id| id > 1);
        (name, id)
    }

    pub fn refresh_practice(&mut self, rebuild: bool, cx: &mut Context<Self>) {
        if self.tab != Tab::Practice {
            return;
        }
        let location = self.location();
        let s = &mut self.practice;
        s.leave();
        s.scanning = true;
        let epoch = s.epoch;
        let cancel = s.cancel.clone();
        cx.spawn(async move |view, cx| {
            let result: Result<_> = cx
                .background_executor()
                .spawn(async move {
                    ensure!(!cancel.load(Ordering::Acquire), "已取消");
                    let mut db = Store::open(&location)?;
                    let info = db.refresh(rebuild, &cancel)?;
                    ensure!(!cancel.load(Ordering::Acquire), "已取消");
                    let accounts = db.accounts()?;
                    let detected = crate::profile::detect_at(db.root()).name;
                    Ok((db, info, accounts, detected))
                })
                .await;
            let _ = view.update(cx, |owner, cx| {
                if owner.practice.epoch != epoch || owner.tab != Tab::Practice {
                    return;
                }
                owner.practice.scanning = false;
                match result {
                    Ok((db, info, accounts, detected)) => {
                        let (name, id) = owner.practice_identity(detected);
                        let p = &mut owner.practice;
                        p.bind_accounts(&db, accounts, &name, id);
                        p.inventory = Some(info);
                        p.db = Some(Arc::new(Mutex::new(db)));
                        owner.query_practice(false, cx);
                    }
                    Err(e) => owner.practice.error = Some(format!("{e:#}")),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn complete_practice_combos(&mut self, cx: &mut Context<Self>) {
        let p = &mut self.practice;
        if self.tab != Tab::Practice
            || p.filter.mode != 0
            || p.filter.actor.is_empty()
            || p.searching
        {
            return;
        }
        let Some(db) = p.db.as_ref().map(Arc::downgrade) else {
            return;
        };
        p.invalidate();
        p.completing = true;
        p.searching = true;
        p.selected = None;
        let actor = p.filter.actor.clone();
        let epoch = p.epoch;
        let cancel = p.cancel.clone();
        let progress = Arc::new(Progress::default());
        p.ranking = Some(progress.clone());
        self.practice_progress(epoch, cx);
        cx.spawn(async move |view, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let db = db.upgrade().context("练习室已关闭")?;
                    let mut store = db.lock().map_err(|_| anyhow::anyhow!("请重新打开练习室"))?;
                    store.complete_combos(&actor, &cancel, &progress)
                })
                .await;
            let _ = view.update(cx, |s, cx| {
                if s.practice.epoch != epoch {
                    return;
                }
                let note = match result {
                    Ok(r) if r.charts == 0 => "当前账号暂无可补全的旧成绩".to_string(),
                    Ok(r) => format!(
                        "核对 {} 张图，复用 {} 张 · 补全 {} 局，确认 {} 局 FC，{} 局待定",
                        r.charts, r.cached, r.updated, r.confirmed, r.unresolved
                    ),
                    Err(e) => format!("核对旧成绩失败 · {e}"),
                };
                s.query_practice(false, cx);
                s.message(note, cx);
            });
        })
        .detach();
        cx.notify();
    }

    pub fn query_practice(&mut self, debounce: bool, cx: &mut Context<Self>) {
        self.watch_practice(cx);
        if self.practice.filter.page == Section::Lists {
            self.show_practice_lists(cx);
            return;
        }
        self.practice.lists.leave();
        let ranking = self.practice.filter.page == Section::Near && self.practice.filter.sort >= 3;
        let best = self.practice_best();
        let p = &mut self.practice;
        let Some(db) =
            p.db.as_ref()
                .filter(|_| self.tab == Tab::Practice)
                .map(Arc::downgrade)
        else {
            return;
        };
        p.invalidate();
        p.searching = true;
        p.list = Default::default();
        p.details = Default::default();
        p.selected = None;
        p.rows = Default::default();
        let epoch = p.epoch;
        let cancel = p.cancel.clone();
        let mut filter = p.filter.clone();
        if filter.with_clips() {
            filter.clips = Some(self.library.clips.clone());
        }
        let year = p.growth_year;
        let account = p.account().map_or(0, |a| a.id);
        let weighted = ranking && filter.sort == 4;
        let progress = Arc::new(Progress::default());
        if ranking {
            p.ranking = Some(progress.clone());
            self.practice_progress(epoch, cx);
        }
        cx.spawn(async move |view, cx| {
            if debounce {
                cx.background_executor()
                    .timer(Duration::from_millis(160))
                    .await;
            }
            if cancel.load(Ordering::Acquire) {
                return;
            }
            let result: Result<_> = cx
                .background_executor()
                .spawn(async move {
                    let (board, notice) = if weighted {
                        best.resolve()?
                    } else {
                        (None, None)
                    };
                    if cancel.load(Ordering::Acquire) {
                        anyhow::bail!("已取消");
                    }
                    let db = db.upgrade().context("练习室已关闭")?;
                    let mut store = db.lock().map_err(|_| anyhow::anyhow!("请重新打开练习室"))?;
                    ensure!(!cancel.load(Ordering::Acquire), "已取消");
                    store.resolve_focus(&mut filter)?;
                    let mut rows = store.search(&filter, &cancel)?;
                    let stats = if filter.page == Section::Stats {
                        Some(Box::new(store.statistics(filter.mode, &cancel)?))
                    } else {
                        None
                    };
                    let growth = if filter.page == Section::Growth {
                        Some(Box::new(store.growth(filter.mode, year, &cancel)?))
                    } else {
                        None
                    };
                    if ranking && rows.total > 0 {
                        rows = store.rank_selection(
                            rows.total,
                            board.as_deref(),
                            &cancel,
                            &progress,
                        )?;
                    }
                    drop(store);
                    let snapshots = growth.as_ref().map_or_else(Vec::new, |g| {
                        crate::profile::records::for_year(account, filter.mode, g.year)
                    });
                    Ok((
                        rows,
                        board,
                        notice,
                        stats,
                        growth,
                        snapshots,
                        filter.mode,
                        filter.focus,
                    ))
                })
                .await;
            let _ = view.update(cx, |owner, cx| {
                let p = &mut owner.practice;
                if p.epoch != epoch {
                    return;
                }
                p.searching = false;
                p.ranking = None;
                match result {
                    Ok((rows, board, notice, stats, growth, snapshots, mode, focus)) => {
                        p.stats = stats;
                        p.growth = growth;
                        p.snapshots = snapshots;
                        p.filter.mode = mode;
                        p.filter.focus = focus;
                        if let Some(board) = board
                            && let Some(a) = p.account()
                        {
                            p.best = Some((a.id, p.filter.mode, board));
                        }
                        p.selected = rows.rows.first().cloned();
                        p.rows = rows;
                        if let Some(notice) = notice {
                            owner.message(notice, cx);
                        }
                        owner.project_practice(cx);
                    }
                    Err(e) if weighted => {
                        p.filter.sort = 0;
                        owner.query_practice(false, cx);
                        owner.message(format!("加权预估不可用 · {e}"), cx);
                    }
                    Err(e) => p.error = Some(format!("{e:#}")),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// 虚拟列表会单独测量第 0 行。只按真正的可见区请求窗口，不让测量触发往返加载。
    pub fn practice_range(&mut self, range: &Range<usize>, cx: &mut Context<Self>) {
        let p = &mut self.practice;
        if range.len() <= 1 || p.rows.total == 0 || range.start >= p.rows.total || p.searching {
            return;
        }
        let fully_loaded =
            range.start >= p.rows.start && range.end <= p.rows.start + p.rows.rows.len();
        if fully_loaded {
            if p.request.take().is_some() {
                p.seek += 1;
            }
            return;
        }
        let start = range
            .start
            .saturating_sub(WINDOW / 4)
            .min(p.rows.total.saturating_sub(WINDOW));
        if p.request == Some(start) || start == p.rows.start {
            return;
        }
        let Some(db) = p.db.as_ref().map(Arc::downgrade) else {
            return;
        };
        p.request = Some(start);
        p.seek += 1;
        let (seek, epoch, total) = (p.seek, p.epoch, p.rows.total);
        let cancel = p.cancel.clone();
        cx.spawn(async move |view, cx| {
            // 拖动滚动条可能一帧跨过几千行。只把最新的窗口交给数据库。
            cx.background_executor()
                .timer(Duration::from_millis(14))
                .await;
            if !view
                .read_with(cx, |s, _| {
                    s.practice.epoch == epoch && s.practice.seek == seek
                })
                .unwrap_or(false)
            {
                return;
            }
            let result: Result<_> = cx
                .background_executor()
                .spawn(async move {
                    ensure!(!cancel.load(Ordering::Acquire), "已取消");
                    let db = db.upgrade().context("练习室已关闭")?;
                    let store = db.lock().map_err(|_| anyhow::anyhow!("请重新打开练习室"))?;
                    ensure!(!cancel.load(Ordering::Acquire), "已取消");
                    store.window(start, total)
                })
                .await;
            let _ = view.update(cx, |owner, cx| {
                let p = &mut owner.practice;
                if p.epoch != epoch || p.seek != seek {
                    return;
                }
                p.request = None;
                match result {
                    Ok(rows) => p.rows = rows,
                    Err(e) => p.error = Some(format!("{e:#}")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn practice_replay(&mut self, start: ReplayStart, cx: &mut Context<Self>) {
        let p = &self.practice;
        if p.clips.is_some() {
            return;
        }
        let (Some(db), Some(row)) = (p.db.as_ref().map(Arc::downgrade), p.selected.as_ref()) else {
            return;
        };
        if !row.replay || (start == ReplayStart::FirstMistake && row.mode != 0) {
            return;
        }
        let (key, epoch) = (row.score_key, p.epoch);
        let cancel = p.cancel.clone();
        let Some((token, response)) = self.preview.lookup(move || {
            let db = db.upgrade().context("练习室已关闭")?;
            let db = db.lock().ok().context("无法读取索引")?;
            ensure!(!cancel.load(Ordering::Acquire), "已取消");
            let primary = db.local(key)?;
            let other = if let ReplayStart::Compare(target) = start {
                Some(db.opponent(key, target, &cancel)?)
            } else {
                None
            };
            Ok::<_, anyhow::Error>((primary, other))
        }) else {
            return;
        };
        self.practice.opening = Some(token);
        cx.spawn(async move |view, cx| {
            let result = response.recv().await;
            let _ = view.update(cx, |owner, cx| {
                if owner.practice.opening != Some(token) {
                    return;
                }
                owner.practice.opening = None;
                let Ok(result) = result else {
                    // 读取任务被更新的预览替换，解除自动刷新的等待状态。
                    return;
                };
                if !owner.preview.waiting_for(token)
                    || owner.practice.epoch != epoch
                    || !owner
                        .practice
                        .selected
                        .as_ref()
                        .is_some_and(|r| r.score_key == key)
                {
                    return;
                }
                match result {
                    Ok((local, other)) => {
                        owner.watch_local_recording(local, other, cx);
                        owner.preview.replay_start = start;
                    }
                    Err(e) => owner.message(format!("{e:#}"), cx),
                }
            });
        })
        .detach();
    }

    pub(crate) fn practice_song(
        &mut self,
        song: crate::lazer::music::Charts,
        page: Section,
        win: &mut Window,
        cx: &mut Context<Self>,
    ) {
        win.focus(&self.focus, cx);
        self.clear_practice_fields(true, win, cx);
        let filter = &mut self.practice.filter;
        filter.page = page;
        if song.modes & (1 << filter.mode) == 0 {
            filter.mode = song.modes.trailing_zeros().min(3) as u8;
        }
        filter.song = Some(Arc::new(song));
        self.navigate(Tab::Practice, cx);
    }

    pub fn practice_section(&mut self, section: Section, win: &mut Window, cx: &mut Context<Self>) {
        if self.practice.filter.page == section {
            return;
        }
        self.practice.filter.page = section;
        let song = self.practice.filter.song.take();
        self.clear_practice_fields(false, win, cx);
        if matches!(section, Section::Library | Section::History | Section::Near) {
            self.practice.filter.song = song;
        }
        self.query_practice(false, cx);
    }

    pub fn reset_practice(&mut self, clear_search: bool, win: &mut Window, cx: &mut Context<Self>) {
        self.clear_practice_fields(clear_search, win, cx);
        self.query_practice(false, cx);
    }

    fn clear_practice_fields(
        &mut self,
        clear_search: bool,
        win: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.practice.filter.reset();
        if clear_search {
            self.practice.filter.text.clear();
            self.practice
                .search
                .update(cx, |f, cx| f.set_value("", win, cx));
        }
        for input in &self.practice.ranges {
            input.update(cx, |f, cx| f.set_value("", win, cx));
        }
    }

    pub fn apply_practice_range(&mut self, win: &mut Window, cx: &mut Context<Self>) {
        let mut values = [None; 12];
        for (i, field) in self.practice.ranges.iter().enumerate() {
            let text = field.read(cx).value();
            if text.trim().is_empty() {
                continue;
            }
            let Some(v) = text
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite() && *v >= 0.)
            else {
                return self.message("请输入非负数，留空表示不限", cx);
            };
            values[i] = Some(v);
        }
        if values
            .as_chunks::<2>()
            .0
            .iter()
            .any(|v| matches!(v, [Some(lo),Some(hi)] if lo>hi))
        {
            return self.message("下限不能高于上限", cx);
        }
        let q = &mut self.practice.filter;
        [q.min_star, q.max_star, q.min_bpm, q.max_bpm] =
            [values[0], values[1], values[2], values[3]];
        q.bounds.copy_from_slice(&values[4..]);
        win.focus(&self.focus, cx);
        self.query_practice(false, cx)
    }
}

impl Studio {
    pub(crate) fn practice_bucket(
        &mut self,
        bucket: Bucket,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        w.focus(&self.focus, cx);
        self.practice.filter.page = Section::Library;
        self.clear_practice_fields(true, w, cx);
        self.practice.filter.bucket = Some(bucket);
        self.query_practice(false, cx);
    }

    pub(crate) fn practice_locate_map(&mut self, key: i64, w: &mut Window, cx: &mut Context<Self>) {
        w.focus(&self.focus, cx);
        self.practice.filter.page = Section::Library;
        self.clear_practice_fields(true, w, cx);
        self.practice.filter.focus = Some(key);
        self.query_practice(false, cx);
    }

    pub fn practice_similar(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(e) = &self.practice.selected else {
            return;
        };
        let m = &e.map;
        let similar = (m.key, m.stars, m.bpm, m.cs, m.ar, m.od);
        self.practice.filter.page = Section::Library;
        self.clear_practice_fields(true, w, cx);
        self.practice.filter.similar = Some(similar);
        self.query_practice(false, cx);
    }

    pub(crate) fn practice_queue_missing(&mut self, sids: Vec<u32>, cx: &mut Context<Self>) {
        self.practice.missing = sids;
        cx.notify();
    }

    pub fn fill_missing_batch(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.bulk.scan.is_some() {
            self.message("正在按日期扫描，结束后可将缺图填入 ID 列表", cx);
            return;
        }
        let sids = std::mem::take(&mut self.practice.missing);
        if sids.is_empty() {
            return;
        }
        let mut text = self.batch.read(cx).value().to_string();
        if !text.ends_with('\n') && !text.is_empty() {
            text.push('\n');
        }
        text.push_str(
            &sids
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("\n"),
        );
        self.batch.update(cx, |b, cx| b.set_value(text, w, cx));
        self.bulk.manual = true;
        self.settings_scroll = ScrollHandle::new();
        self.reset_queue_filter(w, cx);
        self.navigate(Tab::Downloads, cx);
        self.message(
            format!("已填入 {} 套缺图，请核对后加入队列", sids.len()),
            cx,
        );
    }

    pub fn practice_random(&mut self, cx: &mut Context<Self>) {
        let p = &mut self.practice;
        if p.filter.page != Section::Library || p.rows.total == 0 || p.picking {
            return;
        }
        let Some(db) = p.db.as_ref().map(Arc::downgrade) else {
            return;
        };
        let total = p.rows.total;
        let epoch = p.epoch;
        p.picking = true;
        p.set_menu(None);
        let recent = p.recent.clone();
        let cancel = p.cancel.clone();
        cx.spawn(async move |view, cx| {
            let result: Result<_> = cx
                .background_executor()
                .spawn(async move {
                    let db = db.upgrade().context("练习室已关闭")?;
                    let store = db.lock().ok().context("无法读取索引")?;
                    ensure!(!cancel.load(Ordering::Acquire), "已取消");
                    store.random(total, &recent)
                })
                .await;
            let _ = view.update(cx, |s, cx| {
                let p = &mut s.practice;
                if p.epoch != epoch {
                    return;
                }
                p.picking = false;
                match result {
                    Ok((rows, index)) => {
                        p.request = None;
                        p.seek += 1;
                        if let Some(entry) = rows.get(index).cloned() {
                            if p.recent.len() >= 16 || p.recent.len() >= total {
                                p.recent.remove(0);
                            }
                            p.recent.push(index);
                            p.choose(entry);
                        }
                        p.rows = rows;
                        p.list.scroll_to_item(index, ScrollStrategy::Center);
                    }
                    Err(e) => s.message(format!("{e:#}"), cx),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

impl Studio {
    pub(crate) fn practice_growth_history(
        &mut self,
        day: chrono::NaiveDate,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.practice.filter.page = Section::History;
        self.clear_practice_fields(true, w, cx);
        self.practice.filter.day = Some(day);
        self.query_practice(false, cx);
    }

    pub(crate) fn close_practice_skills(&mut self, cx: &mut Context<Self>) {
        self.practice.stop_skills();
        cx.notify();
    }

    pub(crate) fn analyze_practice(&mut self, key: i64, cx: &mut Context<Self>) {
        let peak = self
            .library
            .tapping
            .history
            .first()
            .map(|test| test.peak as f32);
        self.load_practice_skills(key, peak, cx);
    }

    pub(crate) fn retry_at_chart_speed(&mut self, cx: &mut Context<Self>) {
        if let Some(skills) = self.practice.skills.as_ref() {
            // 只改变本次推荐的速度上限，保留测试历史和下一张谱面的默认行为。
            self.load_practice_skills(skills.map.key, None, cx);
        }
    }

    fn load_practice_skills(&mut self, key: i64, peak: Option<f32>, cx: &mut Context<Self>) {
        let p = &mut self.practice;
        if p.analyzing
            || p.searching
            || self.tab != Tab::Practice
            || p.filter.mode != 0
            || !p
                .selected
                .as_ref()
                .is_some_and(|e| e.map.key == key && key > 0)
        {
            return;
        }
        let Some(db) = p.db.as_ref().map(Arc::downgrade) else {
            return;
        };
        // 分析页仍然属于选中的同一条成绩。保留对照录像并允许已发起的 PP 查询完成，
        // 选中其他成绩、重建列表或离开练习室时再由 choose / invalidate 统一取消。
        p.stop_skills();
        p.skills_cancel = Default::default();
        let flag = p.skills_cancel.clone();
        p.analyzing = true;
        p.set_menu(None);
        let epoch = p.epoch;
        let cancel = flag.clone();
        cx.spawn(async move |view, cx| {
            let result: Result<_> = cx
                .background_executor()
                .spawn(async move {
                    let db = db.upgrade().context("练习室已关闭")?;
                    let store = db.lock().map_err(|_| anyhow::anyhow!("请重新打开练习室"))?;
                    ensure!(!cancel.load(Ordering::Acquire), "已取消");
                    store.skills(key, peak, &cancel).map(Box::new)
                })
                .await;
            let _ = view.update(cx, |s, cx| {
                let p = &mut s.practice;
                if p.epoch != epoch || flag.load(Ordering::Acquire) {
                    return;
                }
                p.analyzing = false;
                match result {
                    Ok(skills) => p.skills = Some(skills),
                    Err(err) => s.message(format!("无法分析配置 · {err}"), cx),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

#[cfg(all(test, feature = "ui-tests"))]
mod tests {
    use super::{Arc, Library, Mutex, Ordering, Studio, Tab};
    use crate::lazer::practice::fixture;
    use gpui_kit::{AppContext, TestAppContext, base::Root, px, size};

    #[gpui_kit::test]
    fn practice_defaults_to_current_lazer_user_and_respects_manual_override(
        cx: &mut TestAppContext,
    ) {
        use super::Account;
        cx.update(gpui_kit::init);
        let temp = tempfile::tempdir().unwrap();
        let db = fixture(temp.path()).unwrap();
        std::fs::write(
            temp.path().join("game.ini"),
            "Username = Tester\nRuleset = osu\n",
        )
        .unwrap();
        let accounts = vec![
            Account {
                actor: "local:tester".into(),
                name: "Tester".into(),
                id: 0,
                plays: 8221,
            },
            Account {
                actor: "id:42".into(),
                name: "Tester".into(),
                id: 42,
                plays: 328,
            },
            Account {
                actor: "id:51".into(),
                name: "Other".into(),
                id: 51,
                plays: 22,
            },
        ];
        let handle = cx.open_window(size(px(930.), px(600.)), |w, cx| {
            let content = cx.new(|cx| {
                let mut lib = Library {
                    data_dir: Some(temp.path().join("no-client")),
                    ..Default::default()
                };
                lib.catalog.ignore_config = true;
                let mut s = Studio::from_library(w, cx, Ok(lib), false);
                let (name, id) = s.practice_identity(crate::profile::detect_at(db.root()).name);
                s.practice.bind_accounts(&db, accounts.clone(), &name, id);
                assert_eq!(s.practice.account().unwrap().id, 42);
                s.library.profile.name = "51".into();
                let (name, id) = s.practice_identity("Tester".into());
                s.practice.replace_accounts(accounts.clone(), &name, id);
                assert_eq!(s.practice.account().unwrap().id, 51);
                assert!(s.practice.select_account(0));
                s.practice.bind_accounts(&db, accounts, &name, id);
                assert_eq!(s.practice.account().unwrap().id, 0);
                s
            });
            Root::new(content, w, cx)
        });
        cx.update_window(handle.into(), |_, w, _| w.remove_window())
            .unwrap();
    }

    #[gpui_kit::test]
    fn a_library_switch_cancels_work_and_scopes_the_manual_account(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let temp = tempfile::tempdir().unwrap();
        let a = fixture(&temp.path().join("a")).unwrap();
        let b = fixture(&temp.path().join("b")).unwrap();
        let handle = cx.open_window(size(px(930.), px(600.)), |w, cx| {
            let content = cx.new(|cx| {
                let mut lib = Library {
                    data_dir: Some(temp.path().join("no-client-a")),
                    dir: temp.path().join("output"),
                    ..Default::default()
                };
                lib.catalog.ignore_config = true;
                lib.settings.animations = false;
                lib.settings.retention.automatic = false;
                let mut s = Studio::from_library(w, cx, Ok(lib), false);
                s.images.hidden = true;
                s.tab = Tab::Practice;
                let p = &mut s.practice;
                p.bind_accounts(&a, a.accounts().unwrap(), "42", None);
                assert_eq!(p.account().unwrap().id, 42);
                p.bind_accounts(&a, a.accounts().unwrap(), "51", None);
                assert_eq!(p.account().unwrap().id, 51);
                let index = p.accounts.iter().position(|a| a.id == 42).unwrap();
                assert!(p.select_account(index));
                p.leave();
                p.bind_accounts(&a, a.accounts().unwrap(), "51", None);
                assert_eq!(p.account().unwrap().id, 42);

                p.filter.focus = Some(42);
                p.lists.pending = vec![42];
                let canceled = p.cancel.clone();
                let db = Arc::new(Mutex::new(a));
                let previous = Arc::downgrade(&db);
                p.db = Some(db);
                // 模拟目录对话框在重新进入练习室后才完成。两个路径都不存在，
                // 保证后台检测无法读到真实客户端或创建实际练习索引。
                s.library.data_dir = Some(temp.path().join("no-client-b"));
                s.refresh_index(cx);
                assert!(canceled.load(Ordering::Acquire));
                assert!(previous.upgrade().is_none());
                assert!(s.practice.lists.pending.is_empty());
                s.practice.leave();
                s.practice
                    .bind_accounts(&b, b.accounts().unwrap(), "51", None);
                assert_eq!(s.practice.account().unwrap().id, 51);
                assert_eq!(s.practice.filter.focus, None);
                s
            });
            Root::new(content, w, cx)
        });
        cx.update_window(handle.into(), |_, w, _| w.remove_window())
            .unwrap();
    }
}
