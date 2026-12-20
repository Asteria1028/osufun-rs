//! 一次只允许一个预览会话。加载、播放和失败互斥，切换难度时只替换当前会话。
//! 播放画布和时间轴属于独立的 GPUI 实体，窗口只协调选曲、资源获取和星级计算。

use super::{Event, Studio, work::Latest};
use crate::{
    download::{Job, Package, Status, cache_dir},
    preview::{Media, Mods, Player, Resources, ratings},
};
use gpui_kit::{App, AppContext, Context, Entity, FocusHandle, WeakEntity};
use std::{
    collections::HashMap,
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

/// 只弱引用父窗口，以免形成 Studio → Playback → Studio 的所有权环。
pub(crate) struct Playback {
    pub player: Player,
    pub owner: WeakEntity<Studio>,
    pub focus: FocusHandle,
}

#[derive(Default)]
pub(crate) enum PreviewState {
    #[default]
    Closed,
    Loading(String),
    Ready(Entity<Playback>),
    Failed(String),
}

#[derive(Default)]
pub(crate) struct Preview {
    state: PreviewState,
    token: u64,
    cancel: Arc<AtomicBool>,
    rating_cancel: Arc<AtomicBool>,
    work: Latest,
    muted: bool,
    mods: Mods,
    ratings: HashMap<Mods, Vec<Option<ratings::Stars>>>,
}

impl Preview {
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
    fn stop(&mut self, cx: &App) {
        self.cancel();
        // 已发出的消息不会因为设置取消标记而消失，递增序号让这些消息失效。
        self.token += 1;
        if let Some(view) = self.playback() {
            self.muted = view.read(cx).player.muted;
        }
        self.state = PreviewState::Closed;
    }

    fn begin(&mut self, cx: &App) {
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
    pub fn close_preview(&mut self, cx: &mut App) {
        if self.preview.is_open() {
            self.preview.stop(cx);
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
        let owner = cx.weak_entity();
        let focus = self.focus.clone();
        self.preview.state = PreviewState::Ready(cx.new(|_| Playback {
            player,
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
        self.set_mods(mods, cx);
    }
    pub fn set_mods(&mut self, mods: Mods, cx: &mut Context<Self>) {
        if self.preview.mods == mods {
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
        let (Some(player), Some(detail)) = (self.preview.playback(), &self.inspector().detail)
        else {
            return;
        };
        let path = player.read(cx).player.media.archive.clone();
        let diffs = detail.bid_data.clone();
        let engine = self.library.settings.engine;
        let exe = self.library.lazer.clone();
        self.preview.rating_cancel = Default::default();
        let cancel = self.preview.rating_cancel.clone();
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
                    s.preview.ratings.entry(Mods::default()).or_insert_with(|| {
                        values
                            .iter()
                            .map(|v| v.map(|r| ratings::Stars { value: r.base, ..r }))
                            .collect()
                    });
                }
                s.preview.ratings.insert(mods, values);
                cx.notify();
            });
        })
        .detach();
    }
}
