//! 后台匹配任务使用曲库快照。窗口切换和重新扫描后，旧任务不能修改新队列或跳转页面。
use super::*;
use crate::{
    lazer::practice::query::Page,
    music::{
        explore::{self, Copies, Stats},
        library::Shelf,
    },
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum AfterScan {
    Inspect,
    Roam,
    Restore,
}

#[derive(Default)]
pub(crate) struct Explore {
    pub scroll: ScrollHandle,
    pub stats: Stats,
    pub show_stats: bool,
    pub copies: Option<Copies>,
    pub pending: Option<AfterScan>,
    pub chart_pending: bool,
    pub error: Option<String>,
    scan: Latest<1>,
    charts: Latest<1>,
    cancel: Arc<AtomicBool>,
    chart_cancel: Arc<AtomicBool>,
}

impl Explore {
    pub(super) fn leave(&mut self) {
        // 已开始的只读扫描可以完成，离开探索页后不能自动切歌或打开列表。
        if self.pending.is_some() {
            self.pending = Some(AfterScan::Restore);
        }
        self.chart_cancel.store(true, Ordering::Release);
        self.chart_pending = false;
    }
    pub(super) fn invalidate(&mut self) {
        self.leave();
        self.cancel.store(true, Ordering::Release);
        self.pending = None;
        self.copies = None;
        self.error = None;
        self.stats = Default::default();
    }
}
impl Drop for Explore {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        self.chart_cancel.store(true, Ordering::Release);
    }
}

impl Studio {
    pub(super) fn refresh_music_stats(&mut self) {
        if self.music.panel == MusicPanel::Explore
            && let Some(c) = &self.music.collection
        {
            self.music.explore.stats = self.library.player.stats(c);
        }
    }
    pub(crate) fn toggle_music_stats(&mut self, cx: &mut Context<Self>) {
        self.music.explore.leave();
        self.music.explore.scroll = ScrollHandle::new();
        self.music.explore.show_stats = !self.music.explore.show_stats;
        self.remember_music(cx);
        self.refresh_music_stats();
        cx.notify();
    }
    pub(crate) fn find_copies(&mut self, action: AfterScan, cx: &mut Context<Self>) {
        let Some(c) = &self.music.collection else {
            return;
        };
        let state = &mut self.music.explore;
        if state.copies.is_some() {
            self.after_copy_scan(action, cx);
            return;
        }
        if let Some(pending) = &mut state.pending {
            *pending = action;
            cx.notify();
            return;
        }
        state.pending = Some(action);
        state.error = None;
        state.cancel = Arc::default();
        let cancel = state.cancel.clone();
        let flag = cancel.clone();
        let root = c.root.clone();
        let tracks = c.tracks.clone();
        let job = state
            .scan
            .start(move || music::audio_files(&root, &tracks, &flag).map(Copies::build));
        cx.spawn(async move |view, cx| {
            let Ok(result) = job.recv().await else { return };
            let _ = view.update(cx, |s, cx| {
                if cancel.load(Ordering::Acquire) {
                    return;
                }
                let Some(c) = s.music.collection.as_ref() else {
                    return;
                };
                let state = &mut s.music.explore;
                let action = state.pending.take().unwrap_or(AfterScan::Restore);
                match result {
                    Ok(mut index) => {
                        index.refresh(c, &s.library.player);
                        state.copies = Some(index);
                        if s.library.player.collapse {
                            s.update_music_rows(false, cx);
                        }
                        s.refresh_shelf();
                        if s.tab == Tab::Music
                            && s.music.panel == MusicPanel::Explore
                            && !s.music.immersive
                        {
                            s.after_copy_scan(action, cx);
                        }
                    }
                    Err(err) => state.error = Some(format!("无法检查重复音轨 · {err:#}")),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn after_copy_scan(&mut self, action: AfterScan, cx: &mut Context<Self>) {
        match action {
            AfterScan::Restore => {}
            AfterScan::Inspect => self.music_shelf(Shelf::Copies, cx),
            AfterScan::Roam => {
                let m = &mut self.music;
                let Some(c) = &m.collection else { return };
                let songs = explore::roam(
                    c,
                    &self.library.player,
                    m.explore.copies.as_ref(),
                    m.current,
                );
                let Some(&first) = songs.first() else {
                    return self.message("找不到能播放的音轨，请刷新曲库", cx);
                };
                m.queue.begin(&songs, first);
                let single = m.order() == Order::One;
                self.open_track(first, None, cx);
                self.music_panel(MusicPanel::Queue, cx);
                if single {
                    self.message("已生成漫游队列，当前为单曲循环，可在底栏切换", cx);
                }
            }
        }
    }

    pub(crate) fn toggle_music_collapse(&mut self, cx: &mut Context<Self>) {
        self.library.player.collapse = !self.library.player.collapse;
        self.update_music_rows(true, cx);
        self.save(cx);
        cx.notify();
    }

    pub(crate) fn prefer_song(&mut self, i: usize, cx: &mut Context<Self>) {
        let m = &mut self.music;
        if let (Some(index), Some(c)) = (&mut m.explore.copies, &m.collection) {
            index.choose(i, c, &mut self.library.player);
            self.update_music_rows(false, cx);
            self.save(cx);
            cx.notify();
        }
    }

    pub(crate) fn explore_song(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.music.explore.scroll = ScrollHandle::new();
        if self.music.immersive {
            self.immersive_mode(false, w, cx);
        }
        self.music.explore.show_stats = false;
        self.music_panel(MusicPanel::Explore, cx);
        w.focus(&self.focus, cx);
        cx.notify();
    }

    pub(crate) fn music_map_details(&mut self, cx: &mut Context<Self>) {
        let Some(song) = self
            .music
            .shown()
            .and_then(|i| self.music.tracks().get(i))
            .filter(|t| t.sid > 0)
        else {
            return;
        };
        let map = api::Set {
            sid: song.sid,
            title: song.title.clone(),
            artist: song.artist.clone(),
            ..Default::default()
        };
        self.navigate(Tab::Discover, cx);
        if self.tab == Tab::Discover {
            self.select(map, cx);
        }
    }

    pub(crate) fn music_practice(&mut self, history: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(i) = self.music.shown() else { return };
        let Some(c) = &self.music.collection else {
            return;
        };
        let track = c.tracks[i].clone();
        let root = c.root.clone();
        let state = &mut self.music.explore;
        state.chart_cancel.store(true, Ordering::Release);
        state.chart_cancel = Arc::default();
        state.chart_pending = true;
        let cancel = state.chart_cancel.clone();
        let flag = cancel.clone();
        let pending = state.charts.start(move || track.charts(&root, &flag));
        let window = w.window_handle();
        cx.spawn(async move |view, cx| {
            let Ok(result) = pending.recv().await else {
                return;
            };
            let _ = window.update(cx, |_, w, cx| {
                view.update(cx, |s, cx| {
                    if cancel.load(Ordering::Acquire) {
                        return;
                    }
                    s.music.explore.chart_pending = false;
                    cx.notify();
                    if s.tab != Tab::Music
                        || s.music.panel != MusicPanel::Explore
                        || s.music.shown() != Some(i)
                    {
                        return;
                    }
                    match result {
                        Ok(charts) => s.practice_song(
                            charts,
                            if history {
                                Page::History
                            } else {
                                Page::Library
                            },
                            w,
                            cx,
                        ),
                        Err(err) => s.message(format!("{err:#}"), cx),
                    }
                })
            });
        })
        .detach();
        cx.notify();
    }
}
