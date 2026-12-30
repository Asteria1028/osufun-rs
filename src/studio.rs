//! 窗口的应用状态和交互逻辑。
//!
//! Rust 允许在多个模块中为同一个类型编写 `impl`。这里的 `discovery`、`bulk`、
//! `music` 等子模块都在操作同一个 [`Studio`] 实例。对应的界面构造在 [`crate::ui`]。

mod bulk;
pub(crate) mod cards;
mod cleanup;
mod dashboard;
mod discovery;
mod downloads;
pub(crate) mod footage;
mod images;
mod map_search;
mod music;
mod persistence;
pub(crate) mod planner;
mod player;
pub(crate) mod practice;
mod settings;
mod shortcuts;
mod viewer;
mod work;

pub(crate) use downloads::QueueAction;
pub(crate) use downloads::QueueScope;
pub(crate) use images::{Images, SizeClass};
pub(crate) use music::{
    AfterScan, Backdrop, Companion, Music, MusicDialog, MusicPanel, MusicWindow, Order, Sleep,
};
pub(crate) use viewer::movie;
pub(crate) use viewer::{EventTarget, Playback, PlaybackCommand, PreviewState, ReplayStart};

use crate::{
    api::{self, Api, Detail, Difficulty, Page, Query, Set},
    download::{Downloader, Library, Package, cache_dir},
};
use async_channel::Sender;
use bulk::{Bulk, BulkEvent};
use dashboard::Dashboard;
pub(crate) use discovery::Discovery;
use discovery::{GridScroll, Selection};
use gpui_kit::{
    component::input::{InputEvent, InputState, TextareaState},
    *,
};
use settings::Hub;
pub use settings::{Binding, Confirm, Section};
use std::{
    collections::HashMap,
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
    Practice,
    Movies,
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

#[derive(Clone, Copy)]
pub(crate) enum NoticeLink {
    Account,
    Official,
}

pub(crate) struct Toast {
    pub text: SharedString,
    pub link: Option<NoticeLink>,
    // 新通知替换旧通知时，同时取消上一条的计时任务。
    _expiry: Task<()>,
}

/// 工作线程发给窗口的消息。每个变体携带处理该结果所需的数据，
/// 例如列表带请求序号，下载带谱面集 ID 和本次任务的取消标记。
enum Event {
    Audio(u64, crate::music::Signal),
    AudioProgress(u64, async_channel::Receiver<(Duration, f32)>),
    Bulk(BulkEvent),
    Download(downloads::DownloadEvent),
    SaveFailed(u64, String),
    List(u64, anyhow::Result<Page>),
    Detail(Tab, u64, anyhow::Result<Detail>),
    ImageReady(images::Loaded),
    Preview(viewer::PreviewEvent),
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
    favorite_search: Entity<InputState>,
    queue_search: Entity<InputState>,
    favorite_filter: discovery::FavoriteFilter,
    pub batch: Entity<TextareaState>,
    pub bulk: Bulk,
    pub dashboard: Dashboard,
    pub cards: Option<cards::Editor>,
    pub(crate) planner: Option<planner::Planner>,
    card_work: Latest<1>,
    pub cleanup: cleanup::Cleanup,
    pub practice: practice::Practice,
    pub(crate) footage: footage::Library,
    pub music: music::Music,
    pub tap: crate::tapping::Tapping,
    pub speed_scroll: ScrollHandle,
    tap_timer: Option<Task<()>>,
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
    pub images: Images,
    pub selecting: bool,
    pub selection: Selection,
    pub downloads: downloads::Downloads,
    pub toast: Option<Toast>,
    pub preview: viewer::Preview,
    pub(crate) movies: movie::Queue,
    pub discover_grid: GridScroll,
    pub favorites_grid: GridScroll,
    pub settings_scroll: ScrollHandle,
    pub show_options: bool,
    favorite_ids: std::collections::HashSet<u32>,
    pub toast_id: u64,
    dl: Downloader,
    tx: Sender<Event>,
    persistence: persistence::Persistence,
}

impl Drop for Studio {
    fn drop(&mut self) {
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
        crate::diagnostics::init();
        Self::prepare(Library::load(), true)
    }

    fn prepare(lib: anyhow::Result<Library>, persist: bool) -> Self {
        let readable = lib.is_ok();
        let mut library = lib.unwrap_or_default();
        library.player.sound.clamp();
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
        let favorite_search = map_search::search_box(
            window,
            cx,
            "搜索收藏中的歌曲、谱师或 ID",
            Studio::filter_favorites,
        );
        let queue_search = map_search::search_box(
            window,
            cx,
            "搜索下载记录中的歌曲或 ID",
            Studio::filter_downloads,
        );
        let batch = cx.new(|cx| {
            TextareaState::new(window, cx).rows(5).placeholder(
                "输入谱面集 ID 或链接，例如\n873811\nhttps://osu.ppy.sh/beatmapsets/1073074",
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
            if !w.is_window_active() {
                s.finish_movie_drag(cx);
            }
            if !w.is_window_active()
                && let Some(view) = s.preview.playback()
                && view.read(cx).scrub.is_some()
            {
                view.update(cx, |playback, cx| {
                    playback.scrub = None;
                    playback.review.dragging = false;
                    playback.review.hover = None;
                    cx.notify();
                });
            }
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
        // 下载进度在发送端合并。完成事件必须送达，否则任务会一直停在 Running。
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
        // GPUI 在移屏和刷新率变化后更新平台显示信息。平常渲染无需逐帧枚举显示器。
        cx.observe_window_display(window, |s, _, cx| {
            if let Some(view) = s.preview.playback() {
                view.update(cx, |v, cx| {
                    v.frames.display_changed();
                    cx.notify();
                });
            }
        })
        .detach();
        images.hidden = !window.is_visible();
        cx.observe_window_visibility(window, |s, visibility, _, cx| {
            s.images.hidden = !visibility.is_visible();
            if let Some(view) = s.preview.playback() {
                view.update(cx, |v, cx| {
                    v.frames.suspend();
                    if v.player.replay.is_some() {
                        v.player.replay_visibility(!s.images.hidden);
                        v.scrub = None;
                        v.review.dragging = false;
                        v.review.hover = None;
                    }
                    cx.notify();
                });
            }
            if s.images.hidden {
                s.music.backdrop.update(cx, |b, cx| b.clear(cx));
                if let Some(e) = s.preview.editor.as_mut() {
                    e.pause();
                }
                s.music.animate(false, false);
                s.music.effects.clear(cx);
            }
            if s.images.hidden && s.library.settings.trim_hidden {
                s.preview.release_replay_images(cx);
                s.images.clear(cx);
            }
            // 隐藏和恢复时都要通知视图，才能撤下旧动画或按当前播放进度重新绘制。
            cx.notify()
        })
        .detach();
        cx.on_release(|s, cx| {
            s.bulk.stop();
            s.music.effects.clear(cx);
            s.preview.release_replay_images(cx);
            s.images.clear(cx);
            // 此时不能再依赖定时器。交付尚未写入的修改，再等唯一的写入线程退出。
            let windows_changed = s.music.windows.close_all(&mut s.library.player, cx);
            if s.capture_music() || windows_changed {
                s.persistence.request(true);
            }
            if let Err(error) = s.persistence.finish(&s.library, &s.tx) {
                eprintln!("退出时保存失败：{error:#}");
            }
            s.downloads.finish(&mut s.library);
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
            practice: practice::Practice::new(window, cx),
            footage: footage::Library::new(window, cx),
            music: music::Music::new(window, &library.settings, library.player.sound, cx),
            search,
            favorite_search,
            queue_search,
            favorite_filter: Default::default(),
            batch,
            focus,
            favorite_ids: library.favorites.iter().map(|m| m.sid).collect(),
            library,
            bulk,
            dashboard,
            cards: None,
            planner: None,
            card_work: Default::default(),
            tap: Default::default(),
            speed_scroll: ScrollHandle::new(),
            tap_timer: None,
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
            images,
            selecting: false,
            selection: Selection::default(),
            downloads: downloads::Downloads::new(tx.clone()),
            toast: None,
            preview: viewer::Preview::default(),
            movies: Default::default(),
            discover_grid: GridScroll::default(),
            favorites_grid: GridScroll::default(),
            settings_scroll: ScrollHandle::new(),
            show_options: false,
            toast_id: 0,
            dl: Downloader::new(api),
            tx,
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
        self.show_notice(msg.into(), None, cx);
    }

    fn show_notice(&mut self, msg: String, link: Option<NoticeLink>, cx: &mut Context<Self>) {
        self.toast_id += 1;
        let id = self.toast_id;
        let seconds = if link.is_some() { 7 } else { 3 };
        let expiry = cx.spawn(async move |view, cx| {
            cx.background_executor()
                .timer(Duration::from_secs(seconds))
                .await;
            let _ = view.update(cx, |s, cx| {
                if s.toast_id == id {
                    s.toast = None;
                    cx.notify();
                }
            });
        });
        self.toast = Some(Toast {
            text: msg.into(),
            link,
            _expiry: expiry,
        });
        cx.notify();
    }
    pub fn navigate(&mut self, tab: Tab, cx: &mut Context<Self>) {
        self.movies.show = false;
        if self.cleanup.writing {
            return;
        }
        let changed = self.tab != tab;
        if changed {
            if self.toast.as_ref().is_some_and(|n| n.link.is_some()) {
                self.toast = None;
            }
            if !matches!(self.tab, Tab::Settings | Tab::Welcome | Tab::Music) {
                self.music.game_tab = self.tab;
            }
            self.music.leave();
            if self.tab == Tab::Cleanup {
                self.cleanup.leave()
            }
            if self.tab == Tab::Practice {
                self.practice.leave();
            }
            if self.tab == Tab::Movies {
                self.footage.leave();
            }
            if self.tab == Tab::Profile {
                self.planner = None;
                self.close_cards(cx);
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
                Tab::Practice => self.refresh_practice(false, cx),
                Tab::Movies => self.refresh_footage(cx),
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
    pub fn diff(&self) -> Option<&Difficulty> {
        let pane = self.inspector();
        pane.detail.as_ref()?.bid_data.get(pane.difficulty)
    }

    fn local_maps(&self) -> crate::lazer::music::Lookup {
        crate::lazer::music::Lookup {
            location: self.location(),
            index: self.bulk.index.clone(),
        }
    }

    /// 在 UI 线程分发消息。各处理函数核对结果是否仍有效，再决定是否通知视图。
    fn receive(&mut self, event: Event, cx: &mut Context<Self>) {
        match event {
            Event::Audio(token, event) => self.audio_event(token, event, cx),
            Event::AudioProgress(token, progress) => {
                if let Ok((time, level)) = progress.try_recv() {
                    self.audio_event(token, crate::music::Signal::Progress(time, level), cx);
                }
            }
            Event::Bulk(event) => self.bulk_event(event, cx),
            Event::Download(event) => self.download_event(event, cx),
            Event::SaveFailed(revision, error) => {
                if self.persistence.failed(revision) {
                    self.message(format!("保存记录失败：{error}"), cx)
                }
            }
            Event::List(token, result) => self.receive_list(token, result, cx),
            Event::Detail(tab, token, result) => self.receive_detail(tab, token, result, cx),
            Event::ImageReady(loaded) => {
                if self
                    .images
                    .accept(loaded, self.library.settings.image_mib, cx)
                {
                    cx.notify();
                }
            }
            Event::Preview(event) => self.preview_event(event, cx),
        }
    }
}
