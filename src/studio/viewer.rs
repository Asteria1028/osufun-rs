//! 一次只允许一个预览会话。加载、播放和失败互斥，切换难度时只替换当前会话。
//! 播放画布和时间轴属于独立的 GPUI 实体，窗口只协调选曲、资源获取和星级计算。

mod clips;
mod command;
mod frames;
pub(crate) use command::{EventTarget, PlaybackCommand};
pub(crate) mod comparison;
pub(crate) mod movie;
mod replay;
pub(crate) mod review;
use super::{Event, Studio, work::Latest};
use crate::{
    download::{Job, Package, Status, cache_dir},
    preview::{Media, Mods, Parameter, Player, Resources, ratings},
};
use gpui_kit::{App, AppContext, Bounds, Context, Entity, FocusHandle, Pixels, WeakEntity};
use std::{
    cell::Cell,
    collections::HashMap,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

pub(super) enum PreviewEvent {
    Buffering(u64, async_channel::Receiver<(u64, u64)>),
    Ready(u64, anyhow::Result<Media>),
}

/// 倍速浮层只属于大画面。还原后再次放大时，不会意外恢复上一次的浮层。
#[derive(Clone, Copy, PartialEq, Eq)]
enum ViewerLayout {
    Normal,
    Expanded,
    ExpandedTools,
}

/// 只弱引用父窗口，以免形成 Studio → Playback → Studio 的所有权环。
pub(crate) struct Playback {
    pub player: Player,
    pub(crate) frames: frames::FrameClock,
    /// 只属于当前播放会话。切换布局时保留复盘筛选、对照录像与 A/B 区间。
    layout: ViewerLayout,
    pub(crate) review: review::Review,
    pub(crate) clips: Option<Box<clips::ClipPanel>>,
    pub(crate) comparison: Option<Box<comparison::Session>>,
    pub(crate) story_loading: Option<Arc<AtomicBool>>,
    pub(crate) options_open: bool,
    pub(crate) input_progress: bool,
    /// 布局完成后画布写入最新边界。鼠标处理函数共享同一份坐标，跨帧不重复分配。
    pub(crate) timeline_bounds: Rc<Cell<Bounds<Pixels>>>,
    /// 拖动中的预览时刻，松手或执行键盘命令时才提交到音频线程。
    pub(crate) scrub: Option<f32>,
    pub owner: WeakEntity<Studio>,
    pub focus: FocusHandle,
}

impl Playback {
    pub(crate) fn expanded(&self) -> bool {
        self.layout != ViewerLayout::Normal
    }

    pub(crate) fn tools_open(&self) -> bool {
        self.layout == ViewerLayout::ExpandedTools
    }

    pub(crate) fn toggle_tools(&mut self, cx: &mut Context<Self>) {
        self.layout = match self.layout {
            ViewerLayout::Expanded if self.player.replay.is_some() => ViewerLayout::ExpandedTools,
            ViewerLayout::ExpandedTools => ViewerLayout::Expanded,
            _ => return,
        };
        cx.notify();
    }
}

impl Drop for Playback {
    fn drop(&mut self) {
        if let Some(cancel) = self.story_loading.take() {
            cancel.store(true, Ordering::Release);
        }
    }
}

#[derive(Default)]
pub(crate) enum PreviewState {
    #[default]
    Closed,
    Loading(String),
    Ready(Entity<Playback>),
    Failed(String),
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum ReplayStart {
    #[default]
    Beginning,
    FirstMistake,
    SavedClips,
    Compare(crate::lazer::practice::compare::Attempt),
}

#[derive(Default)]
pub(crate) struct Preview {
    pub(crate) pending_files: Option<gpui_kit::ExternalPaths>,
    pub(crate) keys_open: bool,
    /// 从录像制作直接进入编辑器时，返回应回到素材列表，而非启动回放。
    pub(crate) direct_edit: bool,
    pub(crate) editor: Option<Box<movie::Editor>>,
    pub(crate) allow_input_only: bool,
    // 补谱失败时只保留书签和文件标识，重试不必持有上一局的帧或图片。
    pending_bookmark: Option<([u8; 32], crate::preview::recording::Resume)>,
    skin_view: Option<Box<replay::SkinView>>,
    pub(crate) replay_start: ReplayStart,
    state: PreviewState,
    recording: Option<replay::Request>,
    token: u64,
    cancel: Arc<AtomicBool>,
    rating_cancel: Arc<AtomicBool>,
    work: Latest,
    muted: bool,
    mods: Mods,
    pub(crate) da_edit: Option<Parameter>,
    ratings: HashMap<Mods, Vec<Option<ratings::Stars>>>,
}

impl Preview {
    /// 等待练习室的只读索引时不占用播放器。后续点击或拖入录像会使前一次结果失效。
    pub(super) fn lookup<T: Send + 'static>(
        &mut self,
        read: impl FnOnce() -> T + Send + 'static,
    ) -> Option<(u64, async_channel::Receiver<T>)> {
        if self.is_open() {
            return None;
        }
        self.token += 1;
        Some((self.token, self.work.start(read)))
    }

    pub(super) fn waiting_for(&self, token: u64) -> bool {
        self.token == token && !self.is_open()
    }

    pub(super) fn cancel_lookup(&mut self) {
        if !self.is_open() {
            self.token += 1;
        }
    }

    pub fn is_replay(&self) -> bool {
        self.recording.is_some()
    }
    pub fn is_open(&self) -> bool {
        !matches!(self.state, PreviewState::Closed)
    }
    pub fn state(&self) -> &PreviewState {
        &self.state
    }
    pub fn mods(&self) -> Mods {
        self.mods
    }
    pub fn ratings(&self, mods: Mods) -> Option<&[Option<ratings::Stars>]> {
        self.ratings.get(&mods).map(Vec::as_slice)
    }
    pub fn playback(&self) -> Option<&Entity<Playback>> {
        match &self.state {
            PreviewState::Ready(view) => Some(view),
            _ => None,
        }
    }
    fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.rating_cancel.store(true, Ordering::Relaxed);
    }
    pub(super) fn release_replay_images(&self, cx: &mut App) {
        if let Some(track) = self
            .playback()
            .and_then(|view| view.read(cx).player.replay.as_ref())
        {
            let (skin, story, video) = (
                track.skin.clone(),
                track.storyboard.clone(),
                track.video.clone(),
            );
            if let Some(video) = video {
                video.release(cx);
            }
            if let Some(skin) = skin {
                skin.release(cx);
            }
            if let Some(story) = story {
                story.release(cx);
            }
        }
    }
    fn stop(&mut self, cx: &mut App) {
        self.keys_open = false;
        self.direct_edit = false;
        self.close_editor(cx);
        self.release_replay_images(cx);
        self.cancel();
        // 已发出的消息不会因为设置取消标记而消失，递增序号让这些消息失效。
        self.token += 1;
        if let Some(view) = self.playback() {
            self.muted = view.read(cx).player.muted;
        }
        self.recording = None;
        self.allow_input_only = false;
        self.pending_bookmark = None;
        self.skin_view = None;
        self.replay_start = ReplayStart::Beginning;
        self.state = PreviewState::Closed;
    }

    fn begin(&mut self, cx: &mut App) {
        self.stop(cx);
        self.cancel = Default::default();
        self.state = PreviewState::Loading("正在读取谱面与音频…".into());
    }

    fn loading(&self, token: u64) -> bool {
        self.token == token && matches!(self.state, PreviewState::Loading(_))
    }
}

impl Drop for Preview {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl Studio {
    /// 导出编辑器和队列会暂时接管窗口，底下的播放器仍保留，但不接受输入。
    pub(crate) fn visible_playback(&self) -> Option<&Entity<Playback>> {
        if self.movies.show || self.preview.editor.is_some() {
            return None;
        }
        self.preview.playback()
    }

    pub(crate) fn expanded_playback(&self, cx: &App) -> bool {
        self.visible_playback()
            .is_some_and(|view| view.read(cx).expanded())
    }

    pub fn close_preview(&mut self, cx: &mut App) {
        if self.preview.is_open() {
            self.preview.stop(cx);
            self.preview.da_edit = None;
            self.preview.ratings.clear();
            self.images.end_preview(cx);
        }
    }

    pub fn open_preview(&mut self, cx: &mut Context<Self>) {
        let (Some(map), Some(diff)) = (self.inspector().selected.clone(), self.diff().cloned())
        else {
            return;
        };
        self.remember_music(cx);
        self.music.interrupt();
        self.images.end_preview(cx);
        // 切换难度保留整套谱面各个 Mods 的星级，离开预览才清空。
        self.preview.begin(cx);
        if diff.mode != 0 {
            self.preview.mods.da = Default::default();
            self.preview.da_edit = None;
        }
        let token = self.preview.token;
        let local: Vec<_> = self
            .library
            .jobs_for(map.sid)
            .rev()
            .filter(|j| j.status == Status::Done)
            .cloned()
            .collect();
        let mut job = Job::new(map, Package::Mini, &cache_dir().join("preview"));
        job.cancel = self.preview.cancel.clone();
        job.fallback = self.library.fallback;
        job.transfer.direct = self.library.settings.direct_first;
        job.transfer.retries = self.library.settings.retries;
        job.transfer.speed_mib = self.library.settings.speed_mib;
        let (dl, tx, lookup) = (self.dl.clone(), self.tx.clone(), self.local_maps());
        self.preview.work.submit(move || {
            if job.cancel.load(Ordering::Relaxed) {
                return;
            }
            let media = Resources::local(&lookup, job.map.sid, &job.cancel)
                .and_then(|files| Media::from_source(files, &diff, &job.cancel))
                .or_else(|_| {
                    // 用户可能把下载目录放在外接盘，文件存在性检查也在后台完成。
                    if let Some(existing) = local.into_iter().find(|j| j.path.is_file()) {
                        job.path = existing.path;
                        job.kind = existing.kind;
                    }
                    let progress = super::work::Progress::new();
                    dl.fetch(&job, |n, total| {
                        if let Some(latest) = progress.update((n, total)) {
                            let _ =
                                tx.try_send(Event::Preview(PreviewEvent::Buffering(token, latest)));
                        }
                    })
                    .and_then(|_| Media::load_until(&job.path, &diff, &job.cancel))
                });
            if !job.cancel.load(Ordering::Relaxed) {
                let _ = tx.try_send(Event::Preview(PreviewEvent::Ready(token, media)));
            }
        });
        cx.notify();
    }

    pub(crate) fn install_player(&mut self, player: Player, cx: &mut Context<Self>) {
        self.preview.keys_open = false;
        let owner = cx.weak_entity();
        let clips = clips::ClipPanel::new(&player, &self.library.clips);
        let focus = self.focus.clone();
        self.preview.state = PreviewState::Ready(cx.new(|_| Playback {
            player,
            frames: frames::FrameClock::new(self.library.settings.playback_display),
            layout: ViewerLayout::Normal,
            clips,
            review: review::Review::default(),
            comparison: None,
            story_loading: None,
            options_open: false,
            input_progress: false,
            timeline_bounds: Default::default(),
            scrub: None,
            owner,
            focus,
        }));
    }

    pub(super) fn preview_event(&mut self, event: PreviewEvent, cx: &mut Context<Self>) {
        match event {
            PreviewEvent::Buffering(token, latest) if self.preview.loading(token) => {
                let Ok((n, total)) = latest.try_recv() else {
                    return;
                };
                let label = if let Some(percent) = (100 * n).checked_div(total) {
                    format!("正在缓存谱面  {percent}%")
                } else {
                    format!("正在缓存谱面  {:.1} MB", n as f64 / 1048576.)
                };
                self.preview.state = PreviewState::Loading(label);
            }
            PreviewEvent::Ready(token, result) if self.preview.loading(token) => match result {
                Ok(media) => {
                    self.install_player(
                        Player::new(media, self.preview.mods, self.preview.muted),
                        cx,
                    );
                    self.refresh_ratings(cx);
                }
                Err(e) => self.preview.state = PreviewState::Failed(format!("{e:#}")),
            },
            _ => return,
        }
        cx.notify();
    }

    pub fn toggle_mod(&mut self, id: &str, cx: &mut Context<Self>) {
        let mut mods = self.preview.mods;
        mods.toggle(id);
        if mods.easy || mods.hard {
            self.preview.da_edit = None;
        }
        self.set_mods(mods, cx);
    }
    pub fn set_mods(&mut self, mods: Mods, cx: &mut Context<Self>) {
        if self.preview.is_replay() || self.preview.mods == mods {
            return;
        }
        self.preview.mods = mods;
        if let Some(view) = self.preview.playback() {
            view.update(cx, |v, cx| {
                v.player.set_mods(mods);
                cx.notify();
            });
        }
        self.refresh_ratings(cx);
        cx.notify();
    }

    fn refresh_ratings(&mut self, cx: &mut Context<Self>) {
        self.preview.rating_cancel.store(true, Ordering::Relaxed);
        let mods = self.preview.mods;
        if self.preview.ratings.contains_key(&mods) {
            return;
        }
        if self.preview.playback().is_none() || self.inspector().detail.is_none() {
            return;
        }
        self.preview.rating_cancel = Default::default();
        let cancel = self.preview.rating_cancel.clone();
        cx.spawn(async move |view, cx| {
            // 频繁微调 DA 时，等最后一次选择稳定后才复制难度列表和启动星级计算。
            let delay = if mods.da.active() { 180 } else { 90 };
            cx.background_executor()
                .timer(Duration::from_millis(delay))
                .await;
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            let Ok(Some((path, diffs, engine, exe))) = view.update(cx, |s, cx| {
                let player = s.preview.playback()?;
                let path = player.read(cx).player.media.archive.clone();
                let diffs = s.inspector().detail.as_ref()?.bid_data.clone();
                Some((
                    path,
                    diffs,
                    s.library.settings.engine,
                    s.library.lazer.clone(),
                ))
            }) else {
                return;
            };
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
                    s.preview.ratings.entry(Mods::default()).or_insert_with(|| {
                        values
                            .iter()
                            .map(|v| v.map(|r| ratings::Stars { value: r.base, ..r }))
                            .collect()
                    });
                }
                // 无 DA 的组合本来就有限。DA 只保留最近一组参数及其 HD、DT 等组合。
                s.preview
                    .ratings
                    .retain(|key, _| !key.da.active() || key.da == mods.da);
                s.preview.ratings.insert(mods, values);
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(all(test, feature = "ui-tests"))]
#[gpui_kit::test]
fn lookup_result_cannot_replace_a_newer_playback(cx: &mut gpui_kit::TestAppContext) {
    use std::sync::mpsc;
    let mut preview = Preview::default();
    let (entered, ready) = mpsc::channel();
    let (release, gate) = mpsc::channel();
    let (first, one) = preview
        .lookup(move || {
            entered.send(()).unwrap();
            gate.recv_timeout(Duration::from_secs(10)).unwrap();
            ReplayStart::Beginning
        })
        .unwrap();
    ready.recv_timeout(Duration::from_secs(10)).unwrap();
    let (second, two) = preview.lookup(|| ReplayStart::SavedClips).unwrap();
    assert!(matches!(two.recv_blocking(), Ok(ReplayStart::SavedClips)));
    assert!(preview.waiting_for(second));
    assert!(!preview.waiting_for(first));
    cx.update(|cx| preview.begin(cx));
    assert!(preview.lookup(|| ReplayStart::FirstMistake).is_none());
    release.send(()).unwrap();
    assert!(matches!(one.recv_blocking(), Ok(ReplayStart::Beginning)));
    assert!(!preview.waiting_for(first) && !preview.waiting_for(second));
    cx.update(|cx| preview.stop(cx));
    assert!(!preview.waiting_for(second));
    let (third, _) = preview.lookup(|| ReplayStart::Beginning).unwrap();
    preview.cancel_lookup();
    assert!(!preview.waiting_for(third));
}
