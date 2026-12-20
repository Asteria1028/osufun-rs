//! 窗口的应用状态和交互逻辑。
//!
//! Rust 允许在多个模块中为同一个类型编写 `impl`。这里的 `discovery`、`bulk`、
//! `music` 等子模块都在操作同一个 [`Studio`] 实例。对应的界面构造在 [`crate::ui`]。

mod bulk;
mod cleanup;
mod images;
mod music;
pub(crate) use images::{Images, SizeClass};
pub(crate) use music::Music;
pub use music::{MusicPanel, Order};
mod dashboard;
mod discovery;
mod persistence;
mod player;
mod settings;
mod work;
use crate::{
    api::{self, Api, Detail, Difficulty, Page, Query, Set},
    download::import::{ImportBatch, ImportRequest, ImportResults},
    download::{Downloader, Job, Library, Package, Receipt, Status, cache_dir},
    preview::{Media, Mods, Player, ratings},
};
use async_channel::Sender;
use bulk::{Bulk, BulkEvent};
use dashboard::Dashboard;
pub(crate) use discovery::Discovery;
use discovery::GridScroll;
use gpui_kit::{
    component::input::{InputEvent, InputState, TextareaState},
    *,
};
use settings::Hub;
pub use settings::{Binding, Confirm, Section};
use std::{
    collections::{BTreeMap, HashMap},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};
use work::Latest;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Discover,
    Favorites,
    Downloads,
    Profile,
    Speed,
    Settings,
    Welcome,
    Cleanup,
    Music,
}
impl Tab {
    pub const PAGES: [Self; 5] = [
        Self::Discover,
        Self::Favorites,
        Self::Downloads,
        Self::Profile,
        Self::Speed,
    ];
}

/// 工作线程发给窗口的消息。每个变体携带处理该结果所需的数据，
/// 例如列表带请求序号，下载带谱面集 ID 和本次任务的取消标记。
enum Event {
    Audio(u64, crate::music::Signal),
    AudioProgress(u64, async_channel::Receiver<(Duration, f32)>),
    Bulk(BulkEvent),
    IndexFailed(u32, Arc<AtomicBool>, String),
    SaveFailed(u64, String),
    List(u64, anyhow::Result<Page>),
    Detail(Tab, u64, anyhow::Result<Detail>),
    ImageReady(images::Loaded),
    Progress(u32, Arc<AtomicBool>, u64, u64),
    Complete(u32, Arc<AtomicBool>, anyhow::Result<Option<Receipt>>),
    Imported(ImportResults),
    Buffering(u64, u64, u64),
    Ready(u64, anyhow::Result<Media>),
}

/// 发现和收藏各有一个详情面板。即使选中了同一套谱面，也各自记住难度和滚动位置。
#[derive(Default)]
pub struct Inspector {
    pub selected: Option<Set>,
    pub detail: Option<Detail>,
    pub detail_error: Option<String>,
    pub difficulty: usize,
    pub passes: Option<api::player::Passed>,
    pub passes_pending: Option<u64>,
    pub scroll: ScrollHandle,
    pending: Option<u64>,
}

/// 一个窗口持有一份交互状态。页面切换会重建元素树，跨帧保留的状态放在这里或子实体中。
pub struct Studio {
    pub tab: Tab,
    pub hub: Hub,
    pub search: Entity<InputState>,
    pub batch: Entity<TextareaState>,
    pub bulk: Bulk,
    pub dashboard: Dashboard,
    pub cleanup: cleanup::Cleanup,
    pub music: music::Music,
    pub tap: crate::tapping::Tapping,
    pub speed_scroll: ScrollHandle,
    pub focus: FocusHandle,
    pub library: Library,
    pub query: Query,
    pub feed: Discovery,
    discover_panel: Inspector,
    favorites_panel: Inspector,
    detail_token: u64,
    list_work: Latest,
    detail_work: [Latest; 2],
    best_work: Latest<1>,
    popular_work: Latest<1>,
    preview_work: Latest,
    pub images: Images,
    pub selecting: bool,
    pub selection: BTreeMap<u32, Set>,
    pub paused: bool,
    pub toast: Option<String>,
    pub preview: bool,
    pub player: Option<Player>,
    pub buffer: String,
    pub preview_error: Option<String>,
    pub mods: Mods,
    pub preview_ratings: HashMap<Mods, Vec<Option<ratings::Stars>>>,
    rating_cancel: Arc<AtomicBool>,
    pub muted: bool,
    pub discover_grid: GridScroll,
    pub favorites_grid: GridScroll,
    pub jobs_scroll: UniformListScrollHandle,
    pub settings_scroll: ScrollHandle,
    pub show_options: bool,
    pub fav_page: usize,
    preview_token: u64,
    preview_cancel: Arc<AtomicBool>,
    pub toast_id: u64,
    dl: Downloader,
    tx: Sender<Event>,
    import_tx: Sender<ImportBatch>,
    persistence: persistence::Persistence,
}

impl Drop for Studio {
    fn drop(&mut self) {
        self.preview_cancel.store(true, Ordering::Relaxed);
        self.rating_cancel.store(true, Ordering::Relaxed);
        self.cleanup.leave();
        // 工作线程可能还持有 Sender 的克隆。主动关闭通道，让等待消息的任务可以退出。
        self.tx.close();
    }
}

/// 只包含能够跨线程传递的数据。大型队列的校验和网络客户端初始化在创建实体之前完成。
pub(crate) struct Startup {
    library: Library,
    readable: bool,
    persist: bool,
    api: Api,
}

impl Startup {
    pub fn load() -> Self {
        Self::prepare(Library::load(), true)
    }

    fn prepare(lib: anyhow::Result<Library>, persist: bool) -> Self {
        let readable = lib.is_ok();
        let mut library = lib.unwrap_or_default();
        library.catalog.inspect_config();
        let api = Api::with(&library.settings.network).unwrap_or_else(|_| {
            library.settings.network = Default::default();
            Api::with(&library.settings.network).expect("initialize HTTPS client")
        });
        Self {
            library,
            readable,
            persist,
            api,
        }
    }
}

impl Studio {
    #[cfg(all(test, feature = "ui-tests"))]
    pub(crate) fn from_library(
        window: &mut Window,
        cx: &mut Context<Self>,
        lib: anyhow::Result<Library>,
        persist: bool,
    ) -> Self {
        Self::new(window, cx, Startup::prepare(lib, persist))
    }

    pub fn new(window: &mut Window, cx: &mut Context<Self>, startup: Startup) -> Self {
        let Startup {
            library,
            readable,
            persist,
            api,
        } = startup;
        // GPUI's native title-bar close glyph inherits the danger foreground.
        let theme = gpui_kit::component::Theme::global_mut(cx);
        theme.danger = rgb(0xc52a41).into();
        theme.danger_active = rgb(0x9f1830).into();
        theme.danger_foreground = rgb(0xffffff).into();
        let search =
            cx.new(|cx| InputState::new(window, cx).placeholder("搜索歌曲、谱师或谱面集 ID"));
        let batch = cx.new(|cx| {
            TextareaState::new(window, cx).rows(5).placeholder(
                "输入 SID 或谱面集链接，每行一个\n873811\nhttps://osu.ppy.sh/beatmapsets/1073074",
            )
        });
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        cx.on_blur(&focus, window, |s, _, cx| {
            if s.tab == Tab::Speed {
                s.tap.unfocus();
                cx.notify();
            }
        })
        .detach();
        cx.observe_window_activation(window, |s, w, cx| {
            if w.is_window_active()
                && s.bulk.path.is_some()
                && s.bulk.scan.is_none()
                && !s.cleanup.writing
            {
                s.request_index(cx);
            }
            if s.tab == Tab::Speed && !w.is_window_active() {
                s.tap.unfocus();
                cx.notify()
            }
        })
        .detach();
        cx.subscribe_in(
            &search,
            window,
            |s, entity, event: &InputEvent, window, cx| {
                if s.cleanup.writing || s.hub.confirmed.is_some() {
                    return;
                }
                let text = entity.read(cx).value().trim().to_owned();
                if matches!(event, InputEvent::PressEnter { .. })
                    || (matches!(event, InputEvent::Change)
                        && text.is_empty()
                        && !s.query.text.is_empty())
                {
                    s.submit_search(text, cx);
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        window.focus(&s.focus, cx);
                    }
                }
            },
        )
        .detach();
        // 工作线程只拿发送端。cx.spawn 在前台异步等待，recv().await 等待期间会让出 UI 线程。
        // view 是弱句柄，跨越 await 时不借用 Studio，也不会为了等一条消息而延长窗口寿命。
        // 进度和完成事件共用这条无界通道。若改成有界通道，必须处理 try_send 遇到队满的情况，
        // 否则丢掉一次 Complete 就可能让下载任务一直停在 Running。
        let (tx, rx) = async_channel::unbounded();
        cx.spawn(async move |view, cx| {
            while let Ok(event) = rx.recv().await {
                if view.update(cx, |s, cx| s.receive(event, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();

        let mut images = Images::new(&api, &tx);
        images.hidden = !window.is_visible();
        cx.observe_window_visibility(window, |s, visibility, _, cx| {
            s.images.hidden = !visibility.is_visible();
            if s.images.hidden {
                s.music.animate(false);
            }
            if s.images.hidden && s.library.settings.trim_hidden {
                s.images.clear(cx);
            }
            // 隐藏和恢复时都要通知视图，才能撤下旧动画或按当前播放进度重新绘制。
            cx.notify()
        })
        .detach();
        // 手动和自动导入共用一个线程，避免同时启动多个客户端。
        // 关闭窗口时先交付最后一批，再关闭通道，最后等待接收循环退出。
        let (import_tx, import_rx) = async_channel::unbounded::<ImportBatch>();
        let events = tx.clone();
        let importer = thread::spawn(move || {
            while let Ok(batch) = import_rx.recv_blocking() {
                let _ = events.try_send(Event::Imported(batch.send()));
            }
        });
        cx.on_release(move |s, cx| {
            s.bulk.stop();
            s.images.clear(cx);
            // 此时不能再依赖定时器。交付尚未写入的修改，再等唯一的写入线程退出。
            if let Err(error) = s.persistence.finish(&s.library, &s.tx) {
                eprintln!("退出时保存失败：{error:#}");
            }
            if let Some(batch) = s.library.take_import(ImportRequest::Pending) {
                let _ = s.import_tx.try_send(batch);
            }
            s.import_tx.close();
            let _ = importer.join();
        })
        .detach();

        let bulk = Bulk::new(&library, window, cx);
        let dashboard = Dashboard::new(window, cx);
        if !library.profile.name.is_empty() {
            dashboard.input.update(cx, |field, cx| {
                field.set_value(library.profile.name.clone(), window, cx)
            });
        }
        let mut studio = Self {
            tab: Tab::Welcome,
            hub: Hub::new(&library.settings.network, window, cx),
            cleanup: cleanup::Cleanup::new(window, cx),
            music: music::Music::new(window, &library.settings, cx),
            search,
            batch,
            focus,
            library,
            bulk,
            dashboard,
            tap: Default::default(),
            speed_scroll: ScrollHandle::new(),
            // 读取失败时允许使用临时默认值，但不能覆盖原配置。内存测试同样禁用持久化。
            persistence: persistence::Persistence::new(readable && persist),
            query: Query::default(),
            feed: Discovery::default(),
            discover_panel: Inspector::default(),
            favorites_panel: Inspector::default(),
            detail_token: 0,
            list_work: Default::default(),
            detail_work: Default::default(),
            best_work: Default::default(),
            popular_work: Default::default(),
            preview_work: Default::default(),
            images,
            selecting: false,
            selection: BTreeMap::new(),
            paused: false,
            toast: None,
            preview: false,
            player: None,
            buffer: String::new(),
            preview_error: None,
            mods: Mods::default(),
            preview_ratings: HashMap::new(),
            rating_cancel: Default::default(),
            muted: false,
            discover_grid: GridScroll::default(),
            favorites_grid: GridScroll::default(),
            jobs_scroll: UniformListScrollHandle::new(),
            settings_scroll: ScrollHandle::new(),
            show_options: false,
            fav_page: 0,
            preview_token: 0,
            preview_cancel: Default::default(),
            toast_id: 0,
            dl: Downloader::new(api),
            tx,
            import_tx,
        };
        if !readable {
            studio.library.settings.onboarded = true;
            studio.message("本地记录无法读取，本次更改不会覆盖原文件", cx);
        }
        studio.configure_account(cx);
        studio.refresh_index(cx);
        #[cfg(any(windows, target_os = "linux"))]
        {
            let weak = cx.weak_entity();
            window.on_window_should_close(cx, move |window, cx| {
                let tray = weak
                    .upgrade()
                    .is_some_and(|s| s.read(cx).library.settings.tray);
                !(tray && crate::platform::to_tray(window, cx))
            });
        }
        if studio.library.settings.onboarded || !readable {
            if studio.library.settings.retention.automatic {
                studio.refresh_cache(None, cx)
            }
            studio.navigate(Tab::PAGES[studio.library.settings.start], cx);
        }
        studio
    }

    pub fn message(&mut self, msg: impl Into<String>, cx: &mut Context<Self>) {
        self.toast = Some(msg.into());
        self.toast_id += 1;
        let id = self.toast_id;
        cx.spawn(async move |view, cx| {
            cx.background_executor().timer(Duration::from_secs(3)).await;
            let _ = view.update(cx, |s, cx| {
                if s.toast_id == id {
                    s.toast = None;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }
    pub fn navigate(&mut self, tab: Tab, cx: &mut Context<Self>) {
        if self.cleanup.writing {
            return;
        }
        let changed = self.tab != tab;
        if changed {
            if !matches!(self.tab, Tab::Settings | Tab::Welcome | Tab::Music) {
                self.music.game_tab = self.tab;
            }
            self.music.leave();
            if self.tab == Tab::Cleanup {
                self.cleanup.leave()
            }
            if self.tab == Tab::Music {
                self.images.clear_jackets(cx);
            } else {
                self.images.cancel_pending();
            }
            self.feed.selecting_range = None;
            self.tap.unfocus();
        }
        self.hub.binding = None;
        self.hub.confirmed = None;
        self.bulk.editing_directory = false;
        self.close_preview(cx);
        self.tab = tab;
        if tab == Tab::Welcome {
            self.hub.guide_scroll = ScrollHandle::new();
            self.refresh_index(cx)
        }
        self.show_options = false;
        if changed {
            match tab {
                Tab::Discover if self.feed.items.is_empty() && !self.feed.loading() => {
                    self.refresh(cx)
                }
                Tab::Discover => self.restore_discovery(cx),
                Tab::Favorites => self.update_favorite_selection(cx),
                Tab::Cleanup => self.scan_library(cx),
                Tab::Music if self.music.collection.is_none() => self.scan_music(cx),
                Tab::Music => self.filter_music(cx),
                Tab::Profile if self.dashboard.stale() => self.load_profile(cx),
                Tab::Downloads => self.checkpoint_status(cx),
                Tab::Profile | Tab::Speed | Tab::Welcome | Tab::Settings => {}
            }
            if tab == Tab::Music {
                self.sync_lyrics(cx);
            }
        }
        cx.notify();
    }
    pub fn maps(&self) -> &[Set] {
        if self.tab == Tab::Favorites {
            let maps = &self.library.favorites;
            let i = (self.fav_page * api::PAGE_SIZE).min(maps.len());
            &maps[i..(i + api::PAGE_SIZE).min(maps.len())]
        } else {
            &self.feed.items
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
    fn update_favorite_selection(&mut self, cx: &mut Context<Self>) {
        self.fav_page = self
            .fav_page
            .min(self.library.favorites.len().saturating_sub(1) / api::PAGE_SIZE);
        if self
            .favorites_panel
            .selected
            .as_ref()
            .is_some_and(|selected| self.maps().iter().any(|m| m.sid == selected.sid))
        {
            return;
        }
        if let Some(map) = self.maps().first().cloned() {
            self.select(map, cx);
        } else {
            if self.music.clip.is_some() {
                self.music.stop();
            }
            self.favorites_panel = Inspector::default();
        }
    }
    pub fn turn_favorites(&mut self, next: bool, cx: &mut Context<Self>) {
        if self.tab != Tab::Favorites {
            return;
        }
        self.fav_page = if next {
            self.fav_page + 1
        } else {
            self.fav_page.saturating_sub(1)
        };
        self.favorites_grid.top();
        self.update_favorite_selection(cx);
        cx.notify();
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
        let fav = &mut self.library.favorites;
        if let Some(i) = fav.iter().position(|m| m.sid == map.sid) {
            fav.remove(i);
            if self.tab == Tab::Favorites {
                self.update_favorite_selection(cx);
            }
            self.message("已移出收藏", cx);
        } else {
            fav.insert(0, map);
            self.message("已加入本地收藏", cx);
        }
        self.save(cx);
    }
    pub fn toggle_selection(&mut self, map: Set) {
        if self.selection.remove(&map.sid).is_none() {
            self.selection.insert(map.sid, map);
        }
    }
    pub fn enqueue(&mut self, maps: Vec<Set>, cx: &mut Context<Self>) {
        self.add_jobs(maps, false, cx)
    }
    fn add_jobs(&mut self, maps: Vec<Set>, check_lazer: bool, cx: &mut Context<Self>) {
        let count = if check_lazer && self.tab == Tab::Downloads {
            self.library.enqueue_as(maps, true, self.bulk.kind)
        } else {
            self.library.enqueue(maps, check_lazer)
        };
        if count == 0 {
            self.message("已在队列中或已下载", cx);
            return;
        }
        self.message(format!("已将 {count} 张谱面加入下载队列"), cx);
        self.save(cx);
        self.pump(cx);
    }
    /// 只填满当前空余的下载槽位。任务结束后，`receive` 会再次调用这里补位。
    pub fn pump(&mut self, cx: &mut Context<Self>) {
        if !self.paused {
            let location = self.location();
            let running = self
                .library
                .jobs
                .iter()
                .filter(|j| j.status == Status::Running)
                .count();
            let slots = self.library.concurrency.saturating_sub(running);
            for job in self
                .library
                .jobs
                .iter_mut()
                .filter(|j| j.status == Status::Queued)
                .take(slots)
            {
                job.status = Status::Running;
                let (location, index) = (location.clone(), self.bulk.index.clone());
                // move 闭包不能借用队列中的 &mut Job。线程拿走任务快照，队列仍由 UI 修改。
                // Job 内的取消标记是 Arc，克隆后两边仍指向同一个原子变量。
                let (mut job, dl, tx) = (job.clone(), self.dl.clone(), self.tx.clone());
                job.fallback = self.library.fallback;
                let prefs = &self.library.settings;
                job.transfer = crate::download::Transfer {
                    direct: prefs.direct_first,
                    retries: prefs.retries,
                    speed_mib: prefs.speed_mib,
                };
                let check_installed = job.check_lazer && prefs.skip_installed;
                thread::spawn(move || {
                    if check_installed {
                        match location.resolve().and_then(|path| index.load(&path)) {
                            Ok(ids) if ids.contains(&job.map.sid) => {
                                let _ =
                                    tx.try_send(Event::Complete(job.map.sid, job.cancel, Ok(None)));
                                return;
                            }
                            Ok(_) => {}
                            Err(e) => {
                                let _ = tx.try_send(Event::IndexFailed(
                                    job.map.sid,
                                    job.cancel,
                                    format!("{e:#}"),
                                ));
                                return;
                            }
                        }
                    }
                    let r = dl.fetch(&job, |n, total| {
                        let _ =
                            tx.try_send(Event::Progress(job.map.sid, job.cancel.clone(), n, total));
                    });
                    let _ = tx.try_send(Event::Complete(job.map.sid, job.cancel, r.map(Some)));
                });
            }
        }
        self.auto_import(cx);
        cx.notify();
    }

    pub fn choose_path(&mut self, exe: bool, cx: &mut Context<Self>) {
        if self.bulk.scan.is_some() {
            return;
        }
        let result = cx.prompt_for_paths(PathPromptOptions {
            files: exe,
            directories: !exe,
            multiple: false,
            prompt: Some(
                if exe {
                    crate::platform::CLIENT_PICKER
                } else {
                    "选择下载目录"
                }
                .into(),
            ),
        });
        cx.spawn(async move |view, cx| {
            if let Ok(Ok(Some(paths))) = result.await
                && let Some(path) = paths.into_iter().next()
            {
                let _ = view.update(cx, |s, cx| {
                    if s.bulk.scan.is_some() {
                        return;
                    }
                    if exe {
                        if !crate::platform::valid_client(&path) {
                            s.message(crate::platform::CLIENT_HINT, cx);
                            return;
                        }
                        s.library.lazer = Some(path);
                        s.refresh_index(cx);
                    } else {
                        s.library.dir = path;
                    }
                    s.save(cx);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn auto_import(&mut self, cx: &mut Context<Self>) {
        if self.library.auto_import_due(self.paused) {
            self.send_to_lazer(ImportRequest::Pending, cx);
        }
    }

    pub fn send_to_lazer(&mut self, request: ImportRequest, cx: &mut Context<Self>) {
        let Some(batch) = self.library.take_import(request) else {
            self.message("暂无可导入的谱面", cx);
            return;
        };
        let _ = self.import_tx.try_send(batch);
        cx.notify();
    }

    pub fn diff(&self) -> Option<&Difficulty> {
        let pane = self.inspector();
        pane.detail.as_ref()?.bid_data.get(pane.difficulty)
    }

    pub fn close_preview(&mut self, cx: &mut App) {
        if !self.preview && self.player.is_none() {
            return;
        }
        self.preview = false;
        self.preview_ratings.clear();
        self.stop_player(cx);
    }
    fn stop_player(&mut self, cx: &mut App) {
        self.images.end_preview(cx);
        // 取消标记让后台尽早停止。序号还能挡住已经发出、尚未被 receive 处理的旧消息。
        self.preview_token += 1;
        self.preview_cancel.store(true, Ordering::Relaxed);
        self.rating_cancel.store(true, Ordering::Relaxed);
        self.player = None;
    }
    fn local_maps(&self) -> crate::lazer::music::Lookup {
        crate::lazer::music::Lookup {
            location: self.location(),
            index: self.bulk.index.clone(),
        }
    }

    pub fn open_preview(&mut self, cx: &mut Context<Self>) {
        let (Some(map), Some(diff)) = (self.inspector().selected.clone(), self.diff().cloned())
        else {
            return;
        };
        // 切换难度只换播放器。同一套谱面的各难度星级按 Mods 缓存，退出预览时才清空。
        self.music.interrupt();
        self.stop_player(cx);
        self.preview = true;
        self.preview_error = None;
        self.buffer = "正在读取谱面与音频…".into();
        self.preview_cancel = Default::default();
        let local = self
            .library
            .jobs_for(map.sid)
            .rev()
            .find(|j| j.status == Status::Done && j.path.is_file());
        let mut job = local
            .cloned()
            .unwrap_or_else(|| Job::new(map, Package::Mini, &cache_dir().join("preview")));
        job.cancel = self.preview_cancel.clone();
        job.fallback = self.library.fallback;
        job.transfer.direct = self.library.settings.direct_first;
        job.transfer.retries = self.library.settings.retries;
        job.transfer.speed_mib = self.library.settings.speed_mib;
        let (token, dl, tx) = (self.preview_token, self.dl.clone(), self.tx.clone());
        let lookup = self.local_maps();
        self.preview_work.submit(move || {
            if job.cancel.load(Ordering::Relaxed) {
                return;
            }
            let media = crate::preview::Resources::local(&lookup, job.map.sid, &job.cancel)
                .and_then(|files| Media::from_source(files, &diff, &job.cancel))
                .or_else(|_| {
                    dl.fetch(&job, |n, total| {
                        let _ = tx.try_send(Event::Buffering(token, n, total));
                    })
                    .and_then(|_| Media::load_until(&job.path, &diff, &job.cancel))
                });
            if !job.cancel.load(Ordering::Relaxed) {
                let _ = tx.try_send(Event::Ready(token, media));
            }
        });
        cx.notify();
    }
    pub fn toggle_mod(&mut self, id: &str, cx: &mut Context<Self>) {
        let mut mods = self.mods;
        mods.toggle(id);
        self.set_mods(mods, cx);
    }
    pub fn set_mods(&mut self, mods: Mods, cx: &mut Context<Self>) {
        if self.mods == mods {
            return;
        }
        self.mods = mods;
        if let Some(p) = &mut self.player {
            p.set_mods(mods);
        }
        self.refresh_ratings(cx);
        cx.notify();
    }

    fn refresh_ratings(&mut self, cx: &mut Context<Self>) {
        self.rating_cancel.store(true, Ordering::Relaxed);
        let mods = self.mods;
        if self.preview_ratings.contains_key(&mods) {
            return;
        }
        let (Some(player), Some(detail)) = (&self.player, &self.inspector().detail) else {
            return;
        };
        let path = player.media.archive.clone();
        let diffs = detail.bid_data.clone();
        let engine = self.library.settings.engine;
        let exe = self.library.lazer.clone();
        self.rating_cancel = Default::default();
        let cancel = self.rating_cancel.clone();
        cx.spawn(async move |view, cx| {
            // 连点 HD、HR、DT 时，给后一组选择留出取消前一组计算的时间。
            cx.background_executor()
                .timer(Duration::from_millis(90))
                .await;
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            let flag = cancel.clone();
            // cx.spawn 负责异步编排，真正耗时的星级计算显式提交给后台执行器。
            // 等待期间用户可能又切了 Mods，因此回到 view.update 后还要复查取消标记。
            let result = cx
                .background_executor()
                .spawn(async move {
                    ratings::calculate(&path, &diffs, mods, engine, exe.as_deref(), &flag)
                })
                .await;
            let _ = view.update(cx, |s, cx| {
                if cancel.load(Ordering::Relaxed) {
                    return;
                }
                let values = result.unwrap_or_default();
                if mods != Mods::default() && values.iter().any(Option::is_some) {
                    s.preview_ratings.entry(Mods::default()).or_insert_with(|| {
                        values
                            .iter()
                            .map(|v| v.map(|r| ratings::Stars { value: r.base, ..r }))
                            .collect()
                    });
                }
                s.preview_ratings.insert(mods, values);
                cx.notify();
            });
        })
        .detach();
    }
    pub fn on_key_up(&mut self, ev: &KeyUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.tab == Tab::Speed
            && let Some(i) = self
                .library
                .tapping
                .keys
                .iter()
                .position(|k| k == &ev.keystroke.key)
        {
            self.tap.held[i] = false;
            cx.notify();
        }
    }
    pub fn on_key(&mut self, ev: &KeyDownEvent, win: &mut Window, cx: &mut Context<Self>) {
        if self.cleanup.writing {
            cx.stop_propagation();
            return;
        }
        let key = ev.keystroke.key.as_str();
        let mods = ev.keystroke.modifiers;
        if self.hub.confirmed.is_some() {
            if key == "escape" {
                self.hub.confirmed = None;
                cx.notify()
            }
            cx.stop_propagation();
            return;
        }
        if self.tab == Tab::Welcome {
            if !ev.is_held && matches!(key, "escape" | "enter") {
                self.finish_guide(cx)
            }
            return;
        }
        if self.tab == Tab::Settings {
            if let Some(binding) = self.hub.binding {
                if key == "escape" {
                    self.hub.binding = None;
                    cx.notify()
                } else if !ev.is_held && !mods.alt && !mods.platform {
                    self.assign_shortcut(binding, key, cx)
                }
                cx.stop_propagation();
                return;
            }
            if key == "escape" {
                if self.bulk.editing_directory || !self.focus.is_focused(win) {
                    self.bulk.editing_directory = false;
                    win.focus(&self.focus, cx);
                    cx.notify()
                } else {
                    self.leave_settings(cx)
                }
                cx.stop_propagation();
                return;
            }
        }
        if mods.control
            && !mods.alt
            && !mods.shift
            && !ev.is_held
            && self.library.settings.onboarded
            && self.nav_key(key, win, cx)
        {
            cx.stop_propagation();
            return;
        }
        if self.tab == Tab::Speed && self.focus.is_focused(win) {
            let mods = ev.keystroke.modifiers;
            if mods.control || mods.alt || mods.platform || ev.is_held {
                return;
            }
            if key == "escape" {
                self.tap.reset();
            } else if let Some(i) = self.tap.binding {
                if self.library.tapping.assign(i, key) {
                    self.tap.reset();
                    self.save(cx);
                } else {
                    self.message("请选不同的字母、数字、符号、方向键或空格", cx);
                }
            } else if key == "enter" && self.tap.finished {
                self.tap.reset();
            } else if let Some(i) = self.library.tapping.keys.iter().position(|k| k == key) {
                self.tap.press(
                    i,
                    ev.is_held,
                    std::time::Instant::now(),
                    &self.library.tapping,
                );
            } else {
                return;
            }
            cx.stop_propagation();
        } else if self.preview {
            if key == "escape" {
                self.close_preview(cx);
            } else if let Some(p) = &mut self.player {
                match self.library.settings.shortcuts[crate::preferences::NAV_KEYS..]
                    .iter()
                    .position(|k| k == key)
                {
                    Some(0) => p.toggle_play(),
                    Some(1) => p.seek(p.position - 5000.),
                    Some(2) => p.seek(p.position + 5000.),
                    Some(3) => {
                        p.toggle_mute();
                        self.muted = p.muted
                    }
                    _ => return,
                }
            }
        } else if self.tab == Tab::Music
            && self.focus.is_focused(win)
            && !ev.is_held
            && !mods.control
            && !mods.alt
            && !mods.platform
            && !mods.shift
            && matches!(key, "space" | "left" | "right")
        {
            if key == "space" {
                self.toggle_music(cx)
            } else {
                self.skip_track(key == "right", cx);
            }
            cx.stop_propagation();
        } else if key == "escape" {
            if self.music.clip.is_some() {
                self.music.stop();
            }
            self.bulk.editing_directory = false;
            self.selecting = false;
            self.feed.selecting_range = None;
            self.selection.clear();
            self.show_options = false;
            win.focus(&self.focus, cx);
        }
        cx.notify();
    }

    /// 在 UI 线程分发消息。提前 return 的分支由各自的处理函数决定是否调用 cx.notify()。
    fn receive(&mut self, event: Event, cx: &mut Context<Self>) {
        match event {
            Event::Audio(token, event) => return self.audio_event(token, event, cx),
            Event::AudioProgress(token, progress) => {
                if let Ok((time, level)) = progress.try_recv() {
                    self.audio_event(token, crate::music::Signal::Progress(time, level), cx);
                }
                return;
            }
            Event::Bulk(event) => return self.bulk_event(event, cx),
            Event::IndexFailed(sid, token, error) => {
                self.paused = true;
                if let Some(j) = self.library.transfer_job_mut(sid, &token) {
                    j.status = Status::Queued;
                }
                self.bulk.installed = None;
                self.bulk.library_status = error;
                self.message("无法核对 lazer 曲库，已暂停队列，请检查数据目录", cx);
                self.pump(cx);
            }
            Event::SaveFailed(revision, error) => {
                if self.persistence.failed(revision) {
                    self.message(format!("保存记录失败：{error}"), cx)
                }
                return;
            }
            Event::List(token, result) => return self.receive_list(token, result, cx),
            Event::Detail(tab, token, result) => {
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
            }
            Event::ImageReady(loaded) => {
                if !self
                    .images
                    .accept(loaded, self.library.settings.image_mib, cx)
                {
                    return;
                }
            }
            Event::Progress(sid, token, n, total) => {
                if let Some(j) = self.library.transfer_job_mut(sid, &token) {
                    j.bytes = n;
                    j.total = total;
                }
                if self.tab != Tab::Downloads {
                    return;
                }
            }
            Event::Complete(sid, token, result) => {
                let auto_import = self.library.auto_import;
                if let Some(j) = self.library.transfer_job_mut(sid, &token) {
                    j.finish(result, auto_import);
                }
                let finished = !self.library.jobs.iter().any(Job::active);
                self.save_queue(finished, cx);
                self.pump(cx);
                if finished {
                    let failures = self
                        .library
                        .jobs
                        .iter()
                        .filter(|j| matches!(j.status, Status::Failed(_)))
                        .count();
                    if failures > 0 {
                        self.message(format!("队列中有 {failures} 项失败，可在下载页重试"), cx);
                    } else if self.library.settings.notify
                        && !self.library.jobs.iter().any(Job::importing)
                    {
                        self.message("下载队列已处理完毕", cx);
                    }
                }
            }
            Event::Imported(results) => {
                let message = self.library.finish_import(results);
                self.message(message, cx);
                self.watch_imports(cx);
                self.auto_import(cx);
            }
            Event::Buffering(token, n, total) if self.preview_token == token => {
                self.buffer = if let Some(percent) = (100 * n).checked_div(total) {
                    format!("正在缓存谱面  {percent}%")
                } else {
                    format!("正在缓存谱面  {:.1} MB", n as f64 / 1048576.)
                }
            }
            Event::Ready(token, result) if self.preview_token == token => match result {
                Ok(media) => {
                    self.player = Some(Player::new(media, self.mods, self.muted));
                    self.refresh_ratings(cx);
                }
                Err(e) => self.preview_error = Some(format!("{e:#}")),
            },
            _ => return,
        }
        cx.notify();
    }
}
