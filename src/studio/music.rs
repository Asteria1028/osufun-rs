//! 播放器的界面状态。队列和选中项使用当前曲库的下标，音频引擎只收到要打开的曲目。
//! 更换曲库时需要同步重置这些下标，避免把旧曲目的位置当成新曲目。

use super::*;
use crate::{
    lazer::music::{self, Collection, Track},
    music::{Control, Engine, Handle, Request, Signal, Tuning},
};
use gpui_kit::component::slider::{SliderEvent, SliderState};
use std::time::Instant;
mod ambience;
mod controls;
pub(crate) use ambience::Backdrop;
mod effects;
mod explore;
pub(crate) use controls::Sleep;
pub(crate) use explore::AfterScan;
mod organizer;
mod queue;
mod windows;
pub(crate) use windows::{Companion, MusicWindow};
#[cfg(all(test, feature = "ui-tests"))]
mod ui_tests;
mod words;
pub use crate::preferences::Order;
pub(crate) use organizer::{MusicDialog, Organizer};
#[cfg(test)]
use queue::MAX_AUTO_FAILURES;
use queue::Queue;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MusicPanel {
    #[default]
    Library,
    Playlists,
    Queue,
    Lyrics,
    Explore,
}

/// 用上一次音频进度和经过的时间推算动画位置，让唱片在两次上报之间也能连续旋转。
/// 进度条、跳转和歌词仍以播放进度为准，动画的平滑修正不会改变音乐本身。
#[derive(Clone, Copy, Default)]
pub(crate) struct VisualClock {
    position: Duration,
    since: Option<Instant>,
    tuning: Tuning,
}

impl VisualClock {
    fn at(self, now: Instant) -> Duration {
        self.position
            + self.since.map_or(Duration::ZERO, |at| {
                now.saturating_duration_since(at)
                    .mul_f32(self.tuning.rate())
            })
    }

    fn sync(&mut self, position: Duration, now: Instant) {
        let expected = self.at(now);
        // 小偏差每次修正八分之一，缓和解码器分块上报造成的抖动。大幅跳转直接对齐。
        self.position =
            if self.since.is_some() && expected.abs_diff(position) < Duration::from_millis(100) {
                expected.mul_f64(0.875) + position.mul_f64(0.125)
            } else {
                position
            };
        self.since = Some(now);
    }

    fn pause(&mut self, paused: bool, now: Instant) {
        // 先结算到当前时刻。暂停期间 since 为 None，恢复时从新的时间起点继续累加。
        self.position = self.at(now);
        self.since = (!paused).then_some(now);
    }

    pub(crate) fn phase(self, period: Duration) -> f32 {
        (self.at(Instant::now()).as_secs_f64() / period.as_secs_f64()).fract() as f32
    }
}

pub struct Music {
    pub backdrop: Entity<Backdrop>,
    pub palette: std::cell::Cell<Option<(ImageId, Hsla, Hsla)>>,
    pub game_tab: Tab,
    pub panel: MusicPanel,
    pub immersive: bool,
    pub tuning: Tuning,
    pub sleep: controls::SleepTimer,
    pub media: controls::Media,
    pub effects: effects::Effects,
    pub explore: explore::Explore,
    pub windows: windows::MusicWindows,
    pub organizer: Organizer,
    pub words: words::Words,
    pub queue_list: UniformListScrollHandle,
    pub search: Entity<InputState>,
    pub lyric_query: Entity<InputState>,
    pub sample_volume: Entity<SliderState>,
    pub music_volume: Entity<SliderState>,
    pub bands: [Entity<SliderState>; 5],
    pub timeline: Entity<SliderState>,
    pub scrubbing: bool,
    pub collection: Option<Collection>,
    pub rows: Vec<usize>,
    pub list: UniformListScrollHandle,
    pub favorites_only: bool,
    pub newest_first: bool,
    pub popular: Option<api::player::Popular>,
    pub popular_pending: bool,
    pub(super) popular_epoch: u64,
    pub scanning: bool,
    pub(super) rescan_pending: bool,
    listened: Duration,
    counted: bool,
    skip_after_scan: Option<bool>,
    pub center_row: std::cell::Cell<Option<usize>>,
    last_bookmark: Instant,
    scanner: Latest<1>,
    pub error: Option<String>,
    pub current: Option<usize>,
    pub clip: Option<u32>,
    pub paused: bool,
    pub ready: bool,
    pub position: Duration,
    pub duration: Option<Duration>,
    pub art: Option<PathBuf>,
    pub poster: Option<(usize, PathBuf)>,
    poster_token: u64,
    pub(crate) clock: VisualClock,
    pub(crate) animated: bool,
    levels: [f32; 33],
    queue: Queue,
    // 仅在自动切歌等待加载时有值，手动选歌失败时保留用户选中项。
    auto_skipped: Option<usize>,
    cancel: Arc<AtomicBool>,
    engine: Option<Engine>,
    token: u64,
    handle: Option<Handle>,
}

impl Music {
    pub(super) fn new(
        w: &mut Window,
        settings: &crate::preferences::Preferences,
        sound: crate::music::sound::Sound,
        cx: &mut Context<Studio>,
    ) -> Self {
        let mut volume = |sample: bool, value: u8| {
            let slider = cx.new(|_| {
                SliderState::new()
                    .min(0.)
                    .max(100.)
                    .step(1.)
                    .default_value(f32::from(value))
            });
            cx.subscribe_in(&slider, w, move |s, _, event, window, cx| match event {
                SliderEvent::Change(value) => {
                    s.change_volume(sample, value.end().round() as u8, cx)
                }
                SliderEvent::Release(_) => {
                    window.focus(&s.focus, cx);
                    s.save(cx);
                }
            })
            .detach();
            slider
        };
        let sample_volume = volume(true, settings.sample_volume);
        let music_volume = volume(false, settings.music_volume);
        let bands = std::array::from_fn(|i| {
            let band = cx.new(|_| {
                SliderState::new()
                    .min(-12.)
                    .max(12.)
                    .step(1.)
                    .default_value(f32::from(sound.bands[i]))
            });
            cx.subscribe_in(&band, w, move |s, _, event, window, cx| {
                if let SliderEvent::Change(value) = event {
                    let mut sound = s.library.player.sound;
                    sound.equalizer = true;
                    sound.bands[i] = value.end().round() as i8;
                    s.preview_sound(sound, cx);
                } else {
                    window.focus(&s.focus, cx);
                    s.save(cx);
                }
            })
            .detach();
            band
        });
        let timeline = cx.new(|_| SliderState::new().min(0.).max(1.).step(0.0001));
        cx.subscribe_in(&timeline, w, |s, _, event, window, cx| {
            s.music.scrubbing = matches!(event, SliderEvent::Change(_));
            if let SliderEvent::Release(position) = event {
                window.focus(&s.focus, cx);
                s.music.seek(position.end());
                s.remember_music(cx);
            }
            cx.notify();
        })
        .detach();
        let search = cx.new(|cx| InputState::new(w, cx).placeholder("曲名、歌手或谱面集 ID"));
        cx.subscribe_in(&search, w, |s, _, event, win, cx| match event {
            InputEvent::Change => {
                s.music_panel(MusicPanel::Library, cx);
                s.filter_music(cx);
            }
            InputEvent::PressEnter { .. } => {
                win.focus(&s.focus, cx);
                if let Some(&i) = s.music.rows.first() {
                    s.play_track(i, cx);
                }
            }
            _ => {}
        })
        .detach();
        let lyric_query =
            cx.new(|cx| InputState::new(w, cx).placeholder("输入曲名或歌手，回车搜索"));
        cx.subscribe_in(&lyric_query, w, |s, input, event: &InputEvent, win, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) && s.music.words.searching {
                let query = input.read(cx).value().to_string();
                win.focus(&s.focus, cx);
                s.search_lyrics(query, cx);
            }
        })
        .detach();
        Self {
            game_tab: Tab::Discover,
            palette: Default::default(),
            panel: MusicPanel::Library,
            immersive: false,
            tuning: Tuning::default(),
            sleep: Default::default(),
            media: controls::Media::new(w),
            effects: Default::default(),
            backdrop: cx.new(Backdrop::new),
            explore: Default::default(),
            windows: Default::default(),
            organizer: Organizer::new(w, cx),
            words: Default::default(),
            lyric_query,
            queue_list: UniformListScrollHandle::new(),
            search,
            sample_volume,
            music_volume,
            bands,
            timeline,
            scrubbing: false,
            collection: None,
            rows: vec![],
            list: UniformListScrollHandle::new(),
            favorites_only: false,
            newest_first: true,
            popular: None,
            popular_pending: false,
            popular_epoch: 0,
            scanning: false,
            rescan_pending: false,
            listened: Duration::ZERO,
            counted: false,
            skip_after_scan: None,
            center_row: Default::default(),
            last_bookmark: Instant::now(),
            scanner: Default::default(),
            error: None,
            current: None,
            clip: None,
            paused: false,
            ready: false,
            position: Duration::ZERO,
            duration: None,
            art: None,
            poster: None,
            poster_token: 0,
            clock: VisualClock::default(),
            animated: false,
            levels: [0.; 33],
            queue: Queue {
                order: settings.music_order,
                ..Default::default()
            },
            auto_skipped: None,
            cancel: Default::default(),
            engine: None,
            token: 0,
            handle: None,
        }
    }
    pub fn tracks(&self) -> &[Track] {
        self.collection.as_ref().map_or(&[], |s| &s.tracks)
    }
    pub(crate) fn animate(&mut self, active: bool, spectrum: bool) {
        self.animated = active && self.ready && !self.paused;
        if let Some(handle) = &self.handle {
            handle.animate(self.animated && self.current.is_some(), spectrum);
        }
    }
    pub(crate) fn bands(&self) -> Option<[f32; 32]> {
        self.handle.as_ref().and_then(|h| h.bands())
    }
    pub(crate) fn levels(&self) -> [f32; 32] {
        // 33 个采样能组成两个相邻的 32 项窗口。按采样间隔插值，
        // 让音量柱的移动更平滑，同时保持音频线程的上报频率。
        let t = self.clock.since.map_or(1., |sample| {
            let elapsed = sample.elapsed().as_secs_f32();
            (0.5 + 0.5 * elapsed / crate::music::METER_INTERVAL.as_secs_f32()).min(1.)
        });
        std::array::from_fn(|i| self.levels[i] + (self.levels[i + 1] - self.levels[i]) * t)
    }
    pub fn track(&self) -> Option<&Track> {
        self.tracks().get(self.current?)
    }
    pub fn shown(&self) -> Option<usize> {
        self.current.or_else(|| self.browsing().first().copied())
    }
    pub fn order(&self) -> Order {
        self.queue.order
    }
    pub(crate) fn pending_millis(&self) -> u64 {
        self.listened.as_millis() as u64
    }
    pub(crate) fn failed(&self) -> bool {
        self.current.is_some() && !self.ready && self.handle.is_none()
    }
    pub fn queued(&self) -> &[usize] {
        if self.current.is_some() {
            &self.queue.rows
        } else {
            &[]
        }
    }
    fn set_order(&mut self, order: Order) {
        self.auto_skipped = None;
        self.queue.order = order;
        if let Some(index) = self.current {
            self.queue.reorder(index);
            self.queue_list
                .scroll_to_item(self.queue.cursor, ScrollStrategy::Center);
        }
    }
    pub fn locate(&self) -> bool {
        let Some(index) = self.current else {
            return false;
        };
        let row = match self.panel {
            MusicPanel::Queue => self
                .queue
                .rows
                .get(self.queue.cursor)
                .map(|_| self.queue.cursor),
            MusicPanel::Library | MusicPanel::Playlists => {
                self.browsing().iter().position(|&i| i == index)
            }
            MusicPanel::Lyrics | MusicPanel::Explore => None,
        };
        self.center_row.set(row);
        row.is_some()
    }

    fn restore(&mut self, saved: music::Resume) {
        let Some(library) = &self.collection else {
            return;
        };
        if saved.index >= library.tracks.len() {
            return;
        }
        if self.queue.rows.get(self.queue.cursor) != Some(&saved.index) {
            let rows = if self.rows.contains(&saved.index) {
                &self.rows
            } else {
                &library.recent
            };
            self.queue.begin(rows, saved.index);
        }
        self.current = Some(saved.index);
        self.paused = true;
        self.ready = true;
        self.position = saved.position;
        self.duration = saved.duration;
        self.art = saved.art;
        self.clock = VisualClock {
            position: saved.position,
            since: None,
            tuning: self.tuning,
        };
    }

    fn seek(&mut self, fraction: f32) {
        if let Some(duration) = self.duration {
            self.seek_to(duration.mul_f32(fraction.clamp(0., 1.)));
        }
    }

    // Kiai 与歌词都按左闭右开区间判断。用滑块的 f32 比例换算精确时间，
    // 可能退到起点前几微秒，导致暂停时连续点击反复落在同一段。
    fn seek_to(&mut self, position: Duration) {
        if let Some(duration) = self.duration {
            self.position = position.min(duration);
            self.clock = VisualClock {
                position: self.position,
                since: (!self.paused).then(Instant::now),
                tuning: self.clock.tuning,
            };
            self.levels.fill(0.);
            if let Some(handle) = &self.handle {
                handle.send(Control::Seek(self.position));
            }
        }
    }
    fn pause(&mut self, value: bool) {
        if let Some(handle) = &self.handle {
            self.clock.pause(value, Instant::now());
            self.paused = value;
            handle.send(Control::Pause(value));
        }
    }
    pub fn stop(&mut self) {
        self.media.close();
        self.sleep = Default::default();
        self.reset_track();
    }
    fn reset_track(&mut self) {
        self.words.reset();
        self.listened = Duration::ZERO;
        self.counted = false;
        self.center_row.set(None);
        self.token += 1;
        self.handle = None;
        self.auto_skipped = None;
        self.clip = None;
        self.current = None;
        self.art = None;
        self.ready = false;
        self.scrubbing = false;
        self.paused = false;
        self.position = Duration::ZERO;
        self.duration = None;
        self.clock = VisualClock::default();
        self.animated = false;
        self.levels.fill(0.);
    }
    pub(super) fn interrupt(&mut self) {
        self.media.close();
        if self.clip.is_some() || (!self.ready && !self.failed()) {
            self.stop()
        } else {
            self.pause(true)
        }
    }
    pub(super) fn clear_library(&mut self) {
        self.explore.invalidate();
        if self.current.is_some() {
            self.stop();
        }
        self.cancel.store(true, Ordering::Relaxed);
        self.collection = None;
        self.organizer.reset();
        self.organizer.rows = vec![];
        self.rescan_pending = false;
        self.popular = None;
        self.popular_pending = false;
        self.popular_epoch += 1;
        self.poster = None;
        self.poster_token += 1;
        self.scanning = false;
        self.skip_after_scan = None;
        self.error = None;
        self.rows = Vec::new();
        self.queue.rows = Vec::new();
        self.queue.original = Vec::new();
        self.list = UniformListScrollHandle::new();
    }
    pub(super) fn leave(&mut self) {
        self.explore.leave();
        self.immersive = false;
        self.effects.panel = false;
        if !self.windows.open(MusicWindow::Lyrics) {
            self.words.cancel();
        }
        self.organizer.reset();
        if self.clip.is_some() {
            self.stop()
        }
        if self.current.is_none() && !self.windows.open(MusicWindow::Mini) {
            self.clear_library()
        }
    }
}

impl Drop for Music {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl Studio {
    pub(crate) fn immersive_mode(
        &mut self,
        active: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.music.immersive = active;
        self.music.organizer.reset();
        self.music.words.cursor = None;
        self.music.words.searching = false;
        self.music.words.candidates.clear();
        if !active && window.is_fullscreen() {
            window.toggle_fullscreen();
        }
        window.focus(&self.focus, cx);
        self.sync_lyrics(cx);
        cx.notify();
    }

    pub(crate) fn music_fullscreen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.music.immersive {
            self.immersive_mode(true, window, cx);
        }
        window.toggle_fullscreen();
        cx.notify();
    }

    pub fn switch_mode(&mut self, music: bool, cx: &mut Context<Self>) {
        let mode = if self.tab == Tab::Settings {
            self.hub.back
        } else {
            self.tab
        };
        if music {
            if self.tab == Tab::Settings && !matches!(mode, Tab::Music | Tab::Welcome) {
                self.music.game_tab = mode;
            }
            self.navigate(Tab::Music, cx);
        } else if mode == Tab::Music {
            self.navigate(self.music.game_tab, cx);
        } else if self.tab == Tab::Settings {
            self.leave_settings(cx)
        }
    }

    pub fn cycle_music_order(&mut self, cx: &mut Context<Self>) {
        let next = self.music.order().next();
        self.music.set_order(next);
        self.library.settings.music_order = next;
        self.capture_music();
        self.save(cx);
        cx.notify();
    }

    // 只在歌曲就绪后更新记录。谱面试听、加载失败和切歌途中的空白状态均不覆盖它。
    pub(super) fn capture_music(&mut self) -> bool {
        let m = &mut self.music;
        if !m.ready {
            return false;
        }
        let (Some(i), Some(library)) = (m.current, &m.collection) else {
            return false;
        };
        let mark = library.tracks[i].bookmark(m.position);
        m.last_bookmark = Instant::now();
        let ms = m.listened.as_millis() as u64;
        if ms > 0 {
            self.library.player.record(library.key(i), false, ms);
            m.listened -= Duration::from_millis(ms);
            m.explore.stats.take();
        }
        // 切歌时游标先移动，新音频成功打开前仍保存上一次有效的队列与进度。
        let changed = m.queue.dirty && m.queue.rows.get(m.queue.cursor) == Some(&i);
        if changed {
            self.library.player.replace_queue(m.queue.snapshot(library));
            m.queue.dirty = false;
        }
        if self.library.settings.music_resume.as_ref() != Some(&mark) {
            self.library.settings.music_resume = Some(mark);
            return true;
        }
        changed || ms > 0
    }

    pub(crate) fn remember_music(&mut self, cx: &mut Context<Self>) {
        if self.capture_music() {
            self.save(cx);
        }
    }

    pub fn stop_music(&mut self, cx: &mut Context<Self>) {
        self.capture_music();
        self.music.stop();
        self.music.queue = Queue {
            order: self.music.order(),
            ..Default::default()
        };
        self.library.player.replace_queue(Default::default());
        self.library.settings.music_resume = None;
        self.save(cx);
        self.prepare_poster(cx);
        cx.notify();
    }

    pub fn music_panel(&mut self, panel: MusicPanel, cx: &mut Context<Self>) {
        if self.music.panel != panel || self.music.organizer.dialog.is_some() {
            self.music.explore.leave();
            self.music.organizer.reset();
            self.music.panel = panel;
            self.music.center_row.set(None);
            if panel == MusicPanel::Explore {
                self.remember_music(cx);
            }
            if panel == MusicPanel::Playlists {
                self.refresh_shelf();
            }
            if panel == MusicPanel::Queue && self.music.current.is_some() {
                // 此时队列尚未布局，首次显示直接定位，之后点击定位按钮才需要滚动动画。
                self.music
                    .queue_list
                    .scroll_to_item(self.music.queue.cursor, ScrollStrategy::Center);
            }
            self.prepare_poster(cx);
            self.sync_lyrics(cx);
            cx.notify();
        }
    }

    pub(crate) fn locate_song(&mut self, cx: &mut Context<Self>) {
        if self.music.current.is_none() {
            return;
        }
        if self.music.locate() {
            cx.notify();
        } else if matches!(
            self.music.panel,
            MusicPanel::Library | MusicPanel::Playlists
        ) && !self.music.queued().is_empty()
        {
            // 搜索结果可能排除了正在播放的曲目。保留筛选，切到有该曲目的原始播放队列。
            self.music_panel(MusicPanel::Queue, cx);
        } else {
            self.message("当前歌曲不在列表中", cx);
        }
    }

    pub(crate) fn show_music_library(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.music_panel(MusicPanel::Library, cx);
        self.music.favorites_only = false;
        self.music.popular = None;
        self.music.popular_pending = false;
        self.music.popular_epoch += 1;
        self.music
            .search
            .update(cx, |input, cx| input.set_value("", w, cx));
        w.focus(&self.focus, cx);
        self.filter_music(cx);
    }

    pub fn play_queued(&mut self, row: usize, cx: &mut Context<Self>) {
        if let Some(&index) = self.music.queued().get(row) {
            self.music.queue.cursor = row;
            self.open_track(index, None, cx);
        }
    }
    pub fn scan_music(&mut self, cx: &mut Context<Self>) {
        if self.music.scanning {
            self.music.rescan_pending = true;
            return;
        }
        self.music.scanning = true;
        self.music.cancel = Default::default();
        let cancel = self.music.cancel.clone();
        let location = self.location();
        let flag = cancel.clone();
        let cold = self.music.collection.is_none();
        let bookmark = self.library.settings.music_resume.clone();
        let saved_queue = self.library.player.queue.clone();
        let order = self.music.order();
        let pending = self.music.scanner.start(move || {
            music::scan(location, &flag).map(|library| {
                // 重新扫描期间旧的音频引擎照常工作。只有首次进入才读取续播文件。
                let mut queue = Queue {
                    order,
                    ..Default::default()
                };
                let mut resume = None;
                if cold {
                    resume = bookmark.as_ref().and_then(|b| library.resume(b));
                    queue.load(&saved_queue, &library, resume.as_ref().map(|r| r.index));
                    if resume.is_none()
                        && let Some(&first) = queue.rows.first()
                    {
                        resume = library.tracks[first].cue(&library.root, first);
                    }
                }
                (library, resume, queue)
            })
        });
        cx.spawn(async move |view, cx| {
            let Ok(result) = pending.recv().await else {
                return;
            };
            let _ = view.update(cx, |s, cx| {
                if cancel.load(Ordering::Relaxed) {
                    return;
                }
                s.music.scanning = false;
                let skip = s.music.skip_after_scan.take();
                match result {
                    Ok((library, resume, queue)) => {
                        s.replace_music(library, resume, queue, cx);
                        if let Some(next) = skip {
                            s.skip_track(next, cx);
                        } else {
                            s.sync_lyrics(cx);
                        }
                    }
                    Err(e) if s.music.collection.is_some() => {
                        s.message(format!("曲库更新失败，已保留原列表。{e}"), cx);
                    }
                    Err(e) => s.music.error = Some(format!("{e:#}")),
                }
                if std::mem::take(&mut s.music.rescan_pending) {
                    s.scan_music(cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn replace_music(
        &mut self,
        library: Collection,
        resume: Option<music::Resume>,
        mut queue: Queue,
        cx: &mut Context<Self>,
    ) {
        self.images.clear_jackets(cx);
        self.music.effects.clear(cx);
        self.music.explore.invalidate();
        self.remember_music(cx);
        let m = &mut self.music;
        let mut removed = false;
        let warm = m.collection.is_some();
        if let Some(old) = &m.collection {
            // 扫描期间可能发生切歌、编辑、暂停。按此刻的状态换算，不回放扫描开始时的快照。
            m.queue.reindex(old, &library);
            if let Some(i) = m.current {
                m.current = library.find(old.key(i));
                removed = m.current.is_none();
                if removed {
                    m.stop();
                }
            }
            m.organizer
                .selected
                .retain(|&id| library.find(id).is_some());
        } else {
            if queue.order != m.order() {
                queue.order = m.order();
                if let Some(r) = &resume {
                    queue.reorder(r.index);
                }
            }
            m.queue = queue;
        }
        m.poster_token += 1;
        m.poster = None;
        m.error = None;
        if let Some(old) = m.collection.replace(library) {
            // 大曲库有数万组标题和文件名，释放旧索引也放到后台。
            cx.background_executor()
                .spawn(async move { drop(old) })
                .detach();
        }
        m.center_row.set(None);
        let reload_copies = self.library.player.collapse
            || m.organizer.shelf == crate::music::library::Shelf::Copies;
        self.refresh_shelf();
        if reload_copies {
            self.find_copies(AfterScan::Restore, cx);
        }
        self.update_music_rows(!warm, cx);
        if let Some(saved) = resume {
            self.music.restore(saved);
        }
        if removed {
            if let Some(&next) = self.music.queue.rows.get(self.music.queue.cursor) {
                self.cue_track(next, cx);
            } else {
                self.stop_music(cx);
            }
            self.message("正在播放的歌曲已从曲库移除", cx);
        }
        self.remember_music(cx);
    }

    pub fn filter_music(&mut self, cx: &mut Context<Self>) {
        self.update_music_rows(true, cx);
    }

    fn update_music_rows(&mut self, reset: bool, cx: &mut Context<Self>) {
        if reset && self.music.panel == MusicPanel::Library && self.music.organizer.selecting {
            self.music.organizer.reset();
        }
        let filter = self.music.search.read(cx).value().to_lowercase();
        let words: Vec<_> = filter.split_whitespace().collect();
        // 与谱面卡片共用已维护的收藏索引，避免每次输入都重新构造集合。
        let favorites = self.music.favorites_only.then_some(&self.favorite_ids);
        // 两种排序都在扫描线程建好，逐字搜索只需筛选。
        let music = &mut self.music;
        music.rows.clear();
        // 按编号搜索或只看谱面收藏时，非首选的谱面也必须能找到。
        let hide = self.library.player.collapse
            && words.is_empty()
            && favorites.is_none()
            && music.popular.is_none();
        if let Some(library) = &music.collection {
            let indices = (0..library.tracks.len()).map(|i| {
                if music.newest_first {
                    library.recent[i]
                } else {
                    i
                }
            });
            music.rows.extend(indices.filter(|&i| {
                let track = &library.tracks[i];
                if hide
                    && music
                        .explore
                        .copies
                        .as_ref()
                        .is_some_and(|index| index.primary(i) != i)
                {
                    return false;
                }
                favorites
                    .as_ref()
                    .is_none_or(|set| set.contains(&track.sid))
                    && music
                        .popular
                        .as_ref()
                        .is_none_or(|p| p.contains_key(&track.sid))
                    && words.iter().all(|word| track.search.contains(word))
            }));
            if let Some(counts) = &music.popular {
                music
                    .rows
                    .sort_by_key(|&i| std::cmp::Reverse(counts[&library.tracks[i].sid]));
            }
        }
        self.music.center_row.set(None);
        if reset {
            self.music.list = UniformListScrollHandle::new();
        }
        self.prepare_poster(cx);
        cx.notify();
    }

    pub fn prepare_poster(&mut self, cx: &mut Context<Self>) {
        self.music.poster_token += 1;
        let token = self.music.poster_token;
        if self.music.current.is_some() || self.tab != Tab::Music {
            return;
        }
        let Some(index) = self.music.shown() else {
            return;
        };
        if self.music.poster.as_ref().is_some_and(|p| p.0 == index) {
            return;
        }
        cx.spawn(async move |view, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(180))
                .await;
            let Ok(Some((track, root))) = view.update(cx, |s, _| {
                if token != s.music.poster_token || s.music.current.is_some() {
                    return None;
                }
                let library = s.music.collection.as_ref()?;
                Some((library.tracks.get(index)?.clone(), library.root.clone()))
            }) else {
                return;
            };
            let art = cx
                .background_executor()
                .spawn(async move { track.files(&root).ok()?.background })
                .await;
            if let Some(path) = art {
                let _ = view.update(cx, |s, cx| {
                    if s.music.poster_token == token && s.music.current.is_none() {
                        s.music.poster = Some((index, path));
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }

    fn start_music(&mut self, request: Request, cx: &mut Context<Self>) {
        self.music.clock.tuning = if self.music.clip.is_some() {
            Tuning::default()
        } else {
            self.music.tuning
        };
        let volume = if self.music.clip.is_some() {
            self.library.settings.sample_volume
        } else {
            self.library.settings.music_volume
        };
        let engine = self.music.engine.get_or_insert_with(|| {
            let logs = self
                .persistence
                .enabled
                .then(|| crate::download::cache_dir().with_file_name("logs"));
            Engine::new(self.dl.api.clone(), logs)
        });
        let tx = self.tx.clone();
        let token = self.music.token;
        let progress = super::work::Progress::new();
        self.music.handle =
            Some(
                engine.start(request, volume, self.library.player.sound, move |event| {
                    let event = match event {
                        Signal::Progress(position, rms) => {
                            let Some(latest) = progress.update((position, rms)) else {
                                return true;
                            };
                            Event::AudioProgress(token, latest)
                        }
                        other => Event::Audio(token, other),
                    };
                    tx.try_send(event).is_ok()
                }),
            );
        cx.notify();
    }

    pub fn sample(&mut self, map: Set, cx: &mut Context<Self>) {
        if self.preview.is_open() || self.selecting {
            return;
        }
        let sid = map.sid;
        let stop = self.music.clip == Some(sid);
        self.remember_music(cx);
        self.music.stop();
        self.music.clear_library();
        if stop {
            cx.notify();
            return;
        }
        if self.inspector().selected.as_ref().map(|s| s.sid) != Some(sid) {
            self.select(map, cx);
        }
        self.music.clip = Some(sid);
        self.start_music(Request::Sample(sid, self.local_maps()), cx);
    }

    pub fn play_track(&mut self, index: usize, cx: &mut Context<Self>) {
        if !self.music.browsing().contains(&index) {
            return;
        }
        self.begin_music_queue(index);
        self.open_track(index, None, cx);
    }
    fn begin_music_queue(&mut self, index: usize) {
        let m = &mut self.music;
        let rows = if m.shelf() == crate::music::library::Shelf::Home {
            &m.rows
        } else {
            &m.organizer.rows
        };
        m.queue.begin(rows, index);
    }

    fn open_track(&mut self, index: usize, auto_skipped: Option<usize>, cx: &mut Context<Self>) {
        if self.preview.is_open() {
            return;
        }
        let Some(collection) = &self.music.collection else {
            return;
        };
        let Some(track) = collection.tracks.get(index) else {
            return;
        };
        let request = Request::Local(
            collection.root.clone(),
            track.clone(),
            Duration::ZERO,
            self.music.tuning,
        );
        self.remember_music(cx);
        if let Some(handle) = &self.music.handle {
            handle.switching();
        }
        self.music.reset_track();
        self.music.current = Some(index);
        self.music.auto_skipped = auto_skipped;
        self.start_music(request, cx);
    }

    pub fn toggle_music(&mut self, cx: &mut Context<Self>) {
        if self.preview.is_open() {
            return;
        }
        if self.music.handle.is_some() {
            self.music.pause(!self.music.paused);
            self.sync_media(cx);
            self.register_play(cx);
            if self.music.paused {
                self.remember_music(cx);
            }
            cx.notify();
        } else if let Some(track) = self.music.track()
            && let Some(library) = &self.music.collection
        {
            // 恢复的歌曲在用户按下播放之前只持有元数据。首次真正打开音轨时从保存的时间开始。
            let request = Request::Local(
                library.root.clone(),
                track.clone(),
                self.music.position,
                self.music.tuning,
            );
            self.music.paused = false;
            self.start_music(request, cx);
        } else if let Some(&index) = self.music.browsing().first() {
            self.play_track(index, cx);
        }
    }
    pub fn skip_track(&mut self, next: bool, cx: &mut Context<Self>) {
        if self.preview.is_open() {
            return;
        }
        if self.music.scanning && self.music.current.is_none() {
            self.music.skip_after_scan = Some(next);
            return;
        }
        if self.music.current.is_none() {
            // 未播放时封面已经显示第一首，先把它当作游标，再执行这次切歌。
            let Some(index) = self.music.shown() else {
                return;
            };
            self.begin_music_queue(index);
        }
        if let Some(index) = self.music.queue.step(next, false) {
            self.open_track(index, None, cx);
        }
    }
    pub(crate) fn tune_music(&mut self, tuning: Tuning, cx: &mut Context<Self>) {
        if self.music.tuning == tuning {
            return;
        }
        let m = &mut self.music;
        m.tuning = tuning;
        if m.clip.is_none() {
            m.clock = VisualClock {
                position: m.position,
                since: m.clock.since.map(|_| Instant::now()),
                tuning,
            };
            if let Some(handle) = &m.handle {
                handle.send(Control::Tune(tuning));
            }
        }
        cx.notify();
    }

    pub fn change_volume(&mut self, sample: bool, value: u8, cx: &mut Context<Self>) {
        let field = if sample {
            &mut self.library.settings.sample_volume
        } else {
            &mut self.library.settings.music_volume
        };
        if *field == value {
            return;
        }
        *field = value;
        if sample == self.music.clip.is_some()
            && let Some(handle) = &self.music.handle
        {
            handle.send(Control::Volume(value));
        }
        cx.notify();
    }
    fn register_play(&mut self, cx: &mut Context<Self>) {
        let m = &mut self.music;
        if !m.ready || m.paused || m.counted || m.handle.is_none() {
            return;
        }
        if let Some(id) = m.current.and_then(|i| m.song_id(i)) {
            m.counted = true;
            self.library.player.record(id, true, 0);
            self.music.explore.stats.take();
            if self.music.shelf() == crate::music::library::Shelf::History {
                self.refresh_shelf();
            }
            self.save(cx);
        }
    }

    pub(super) fn audio_event(&mut self, token: u64, event: Signal, cx: &mut Context<Self>) {
        // 旧歌的 Finished 可能在切歌后才到达。如果不先核对 token，新歌会被错误地跳过。
        if self.music.token != token || self.music.handle.is_none() {
            return;
        }
        match event {
            Signal::Ready(duration, art) => {
                if let Some(skipped @ 1..) = self.music.auto_skipped.take() {
                    self.message(format!("已跳过 {skipped} 首无法播放的歌曲"), cx);
                }
                self.music.ready = true;
                if !self.music.paused {
                    self.music.clock.sync(self.music.position, Instant::now());
                }
                self.music.duration = duration;
                self.music.art = art;
                if self.music.current.is_some() {
                    self.register_play(cx);
                    self.sync_media(cx);
                    self.remember_music(cx);
                    self.sync_lyrics(cx);
                }
            }
            Signal::Progress(position, level) => {
                // 只累计解码器实际推进的时间。拖动时 seek 已同步位置，迟到的旧进度和大跳跃不计入。
                let delta = position.saturating_sub(self.music.position);
                if self.music.counted && !self.music.paused && delta <= Duration::from_secs(2) {
                    self.music.listened += delta.div_f32(self.music.tuning.rate());
                }
                self.music.position = position;
                if !self.music.paused {
                    self.music.clock.sync(position, Instant::now());
                }
                self.music.levels.rotate_left(1);
                self.music.levels[32] = level;
                if self.music.current.is_some()
                    && self.music.last_bookmark.elapsed() >= Duration::from_secs(30)
                {
                    self.remember_music(cx);
                }
                if self.images.hidden || (self.tab != Tab::Music && self.music.clip.is_none()) {
                    self.music.windows.progress(self, cx);
                    return;
                }
            }
            Signal::SeekFailed => self.message("音频无法跳转到所选位置", cx),
            Signal::TuneFailed(previous) => {
                self.music.tuning = previous;
                self.music.clock.tuning = previous;
                self.message("暂时无法调整速度或音调，已保留原来的设置", cx);
            }
            Signal::Failed(stage, error) => {
                if self.music.current.is_none() {
                    self.music.stop();
                    self.message(error, cx);
                    return;
                }
                self.remember_music(cx);
                let failures = self.music.auto_skipped.take().map(|n| n + 1);
                if stage.track_error()
                    && !self.music.paused
                    && !self.preview.is_open()
                    && let Some(count) = failures
                    && let Some(index) = self.music.queue.after_failure(count)
                {
                    return self.open_track(index, Some(count), cx);
                }
                // 手选曲目、设备故障或连续失败都停在当前行。保留队列和最后成功的
                // 续播记录，按播放即可重试。旧任务的延迟事件不能影响重试。
                self.music.token += 1;
                self.music.media.close();
                self.music.handle = None;
                self.music.paused = true;
                self.music.ready = false;
                self.music.animated = false;
                self.music.clock.since = None;
                let message = match failures {
                    Some(n @ 2..) if stage.track_error() => {
                        format!("连续 {n} 首播放失败，已暂停。{error}")
                    }
                    _ => error,
                };
                self.message(message, cx);
            }
            Signal::Finished => {
                if self.music.current.is_some()
                    && (self.music.sleep.mode == Sleep::End || self.music.paused)
                {
                    return self.end_music_track(cx);
                }
                if self.music.current.is_some()
                    && !self.preview.is_open()
                    && !self.music.paused
                    && let Some(index) = self.music.queue.step(true, true)
                {
                    return self.open_track(index, Some(0), cx);
                }
                self.remember_music(cx);
                self.music.stop();
            }
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{Duration, Instant, Order, Queue, VisualClock};
    use std::collections::HashSet;

    #[test]
    fn visual_clock_interpolates_filters_jitter_and_relocks_after_seeks() {
        let now = Instant::now();
        let ms = Duration::from_millis;
        let mut clock = VisualClock::default();
        clock.sync(ms(1000), now);
        assert_eq!(clock.at(now + ms(16)), ms(1016));
        clock.sync(ms(1032), now + ms(40));
        assert_eq!(clock.at(now + ms(40)), ms(1039));
        clock.sync(ms(9500), now + ms(80));
        assert_eq!(clock.at(now + ms(90)), ms(9510));
        clock.sync(ms(300), now + ms(120));
        assert_eq!(clock.at(now + ms(130)), ms(310));
    }

    #[test]
    fn visual_clock_freezes_between_reports_and_resumes_without_catching_up() {
        let now = Instant::now();
        let ms = Duration::from_millis;
        let mut clock = VisualClock::default();
        clock.sync(ms(2900), now);
        clock.pause(true, now + ms(17));
        assert_eq!(clock.at(now + ms(12_000)), ms(2917));
        clock.pause(false, now + ms(12_000));
        assert_eq!(clock.at(now + ms(12_010)), ms(2927));
    }

    #[test]
    fn failed_tracks_follow_shuffle_once_and_respect_single_repeat_and_limit() {
        let mut queue = Queue {
            order: Order::Shuffle,
            ..Default::default()
        };
        queue.begin(&[2, 8, 5], 8);
        let order = queue.rows.clone();
        assert_eq!(queue.after_failure(1), Some(order[1]));
        assert_eq!(queue.after_failure(2), Some(order[2]));
        assert_eq!(queue.after_failure(3), None);
        assert_eq!(queue.rows, order);
        queue.order = Order::One;
        assert_eq!(queue.after_failure(1), None);
        queue.order = Order::Loop;
        queue.begin(&[1], 1);
        assert_eq!(queue.after_failure(1), None);
        queue.begin(&(0..20).collect::<Vec<_>>(), 0);
        for i in 1..super::MAX_AUTO_FAILURES {
            assert_eq!(queue.after_failure(i), Some(i));
        }
        assert_eq!(queue.after_failure(super::MAX_AUTO_FAILURES), None);
    }

    #[test]
    fn queue_preserves_search_order_and_shuffles_without_duplicates() {
        let mut queue = Queue::default();
        queue.begin(&[3, 7, 11], 11);
        assert_eq!(queue.step(true, true), Some(3));
        assert_eq!(queue.step(false, false), Some(11));
        queue.order = Order::One;
        assert_eq!(queue.step(true, true), Some(11));
        assert_eq!(queue.step(true, false), Some(3));
        queue.order = Order::Shuffle;
        queue.begin(&[1, 3, 5, 7], 5);
        assert_eq!(queue.rows[0], 5);
        assert_eq!(queue.rows.iter().collect::<HashSet<_>>().len(), 4);
        assert_eq!(queue.step(false, false), queue.rows.last().copied());
        assert_eq!(queue.step(true, true), Some(5));
        queue.begin(&[12, 7, 91, 2], 7);
        queue.order = Order::Loop;
        queue.reorder(7);
        assert_eq!(queue.step(true, false), Some(91));
    }
}
