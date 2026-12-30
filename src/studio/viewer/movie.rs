//! 导出编辑器仅在打开时持有一份只读镜头。排队的是输入路径、校验值与参数，
//! 每次只读一局完整素材。关闭编辑器不影响已确认的导出，退出应用会取消工作。
mod play;
mod skin;
mod trim;

use super::{Preview, Studio, comparison::Input, replay::Request};
use crate::{
    lazer::Location,
    preferences::ReplayOptions,
    preview::recording::ghost::Ghost,
    preview::{
        export::{
            self, Clip, Progress, Settings, Snapshot,
            highlights::{self, Highlight},
            layout::{Item, Layout},
        },
        recording::pp::PpTimeline,
    },
    replay::Replay,
};
use anyhow::{Context as _, Result, ensure};
use gpui_kit::{App, Context, PathPromptOptions, RenderImage, ScrollHandle};
use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Duration,
};

// 窗口退出时异步任务会立即销毁。另保留一个完成信号，给编码器和临时目录留出收尾时间。
struct Running {
    progress: Arc<Progress>,
    finished: mpsc::Receiver<()>,
}
static RUNNING: Mutex<Vec<Running>> = Mutex::new(Vec::new());

fn track_job(progress: Arc<Progress>) -> mpsc::Sender<()> {
    let (tx, finished) = mpsc::channel();
    let mut active = RUNNING.lock().unwrap_or_else(|e| e.into_inner());
    active.retain(|j| matches!(j.finished.try_recv(), Err(mpsc::TryRecvError::Empty)));
    active.push(Running { progress, finished });
    tx
}

fn retire(active: Vec<Running>) {
    for task in &active {
        task.progress.cancel.store(true, Ordering::Release);
    }
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    for task in active {
        if let Err(mpsc::RecvTimeoutError::Timeout) = task
            .finished
            .recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
        {
            eprintln!("导出工作线程尚未退出");
        }
    }
}

pub(crate) fn shutdown() {
    retire(std::mem::take(
        &mut *RUNNING.lock().unwrap_or_else(|e| e.into_inner()),
    ));
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Page {
    Output,
    Highlights,
    Visuals,
    Hud,
    Profile,
    Adjust(Section),
}

/// 细调只切换右侧工具，既不触发重新绘制预览，也不改变裁剪和播放位置。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Section {
    Field,
    Cursor,
    Objects,
    Sliders,
    Hits,
    Counters,
    Timing,
    Blur,
}

pub(crate) struct Editor {
    pub input: Arc<Snapshot>,
    pub config: Settings,
    pub page: Page,
    pub ab: Option<Clip>,
    pub clip: Clip,
    pub playhead: f32,
    pub selection: Item,
    pub moving: Option<(f32, f32)>,
    trim: Option<trim::Drag>,
    pub suggestions: Vec<Highlight>,
    pub thumbnail: Option<Arc<RenderImage>>,
    pub error: Option<String>,
    pub scroll: ScrollHandle,
    pub preparing: bool,
    pub rendering: bool,
    pub playing: bool,
    pub include_guest: bool,
    pub ffmpeg_available: bool,
    pub has_video: bool,
    pub has_story: bool,
    pub has_skin: bool,
    pp: Option<Arc<PpTimeline>>,
    rev: u64,
    cancel: Arc<AtomicBool>,
    frame_cancel: Arc<AtomicBool>,
    pub loading: bool,
}

impl Drop for Editor {
    fn drop(&mut self) {
        self.frame_cancel.store(true, Ordering::Release);
        self.cancel.store(true, Ordering::Release)
    }
}

impl Editor {
    fn framed(&self) -> bool {
        self.config.style.skin
            && self.config.style.overlay.slots[Item::Health as usize].enabled
            && self
                .input
                .track
                .skin
                .as_ref()
                .is_some_and(|s| s.has_hud_frame())
    }

    pub fn layout_preset(&self, i: usize) -> Layout {
        let mut layout = Layout::preset(i);
        layout.fit_frame(
            self.config.style.skin
                && self
                    .input
                    .track
                    .skin
                    .as_ref()
                    .is_some_and(|s| s.has_hud_frame()),
        );
        layout
    }

    fn apply_profile(&mut self, mut value: Settings) {
        // 头像来自本局玩家。方案文件不得指定磁盘路径，也不能覆盖当前玩家。
        value.style.avatar = self.config.style.avatar.clone();
        value.style.hud_skin.clone_from(&self.config.style.hud_skin);
        value.style.skin &= self.has_skin;
        value.style.story &= self.has_story;
        value.style.video &= self.has_video;
        self.config = value;
        if !self.slot().enabled {
            self.selection = Item::Score;
        }
    }
    pub fn full(&self) -> Clip {
        Clip::full(self.input.chart.duration)
    }
    pub fn length(&self) -> f64 {
        self.clip.seconds(&self.input.track.data)
    }
    fn clear(&mut self, cx: &mut App) {
        if let Some(frame) = self.thumbnail.take() {
            cx.drop_image(frame, None)
        }
    }
    pub fn slot(&self) -> export::layout::Slot {
        self.config.style.overlay.slots[self.selection as usize]
    }
    pub fn adjust_slot(&mut self, edit: impl FnOnce(&mut export::layout::Slot)) {
        edit(&mut self.config.style.overlay.slots[self.selection as usize])
    }
    pub fn choose(&mut self, clip: Clip, ms: f32) {
        self.clip = clip;
        self.playhead = ms.clamp(clip.start, clip.end);
    }
    pub fn dragging(&self) -> bool {
        self.moving.is_some() || self.trim.is_some()
    }
    pub fn ready(&self) -> bool {
        !self.preparing
            && !self.rendering
            && !self.loading
            && !self.dragging()
            && self.thumbnail.is_some()
    }
}

struct Second {
    origin: Input,
    hash: [u8; 32],
    flip: (bool, bool),
    primary: u32,
    color: u32,
    trail: bool,
}

struct Order {
    location: Location,
    origin: Request,
    hash: [u8; 32],
    playback: ReplayOptions,
    other: Option<Second>,
    settings: Settings,
    clip: Clip,
    path: PathBuf,
}

impl Order {
    fn run(self, p: &Progress) -> Result<()> {
        p.check()?;
        export::preflight_target(&self.path)?;
        p.check()?;
        let program = export::ffmpeg()?;
        p.check()?;
        let recording = self.origin.read(
            self.location,
            self.playback,
            Some(&self.settings),
            &p.cancel,
        )?;
        let track = recording.track();
        ensure!(
            track.data.file_hash == self.hash,
            "录像已经变化，请重新打开"
        );
        p.check()?;
        let ghost = if let Some(s) = self.other {
            let raw = s.origin.bytes(&p.cancel)?;
            let mut data = Replay::parse_with_cancel(&raw, &p.cancel)?;
            ensure!(
                data.file_hash == s.hash && data.beatmap_md5 == track.data.beatmap_md5,
                "对照录像已变化，请重新选择"
            );
            drop(raw);
            recording.restore_guest_clock(&mut data, &p.cancel)?;
            Some(Ghost {
                data: Arc::new(data),
                relative_flip: s.flip,
                color: s.color,
                primary: s.primary,
                visible: true,
                trail: s.trail,
            })
        } else {
            None
        };
        export::Export {
            options: &self.settings,
            clip: self.clip,
            target: &self.path,
            ffmpeg: &program,
            progress: p,
        }
        .render(recording, ghost.as_ref())
    }
}

pub(crate) enum Status {
    Waiting,
    Running,
    Done,
    Cancelled,
    Failed(String),
}
pub(crate) struct Job {
    pub id: usize,
    pub name: String,
    pub path: PathBuf,
    pub detail: String,
    pub progress: Arc<Progress>,
    pub status: Status,
    order: Option<Box<Order>>,
}
impl Job {
    pub fn active(&self) -> bool {
        matches!(self.status, Status::Waiting | Status::Running)
    }
}
#[derive(Default)]
pub(crate) struct Queue {
    pub jobs: Vec<Job>,
    pub show: bool,
    pub scroll: ScrollHandle,
    serial: usize,
    preview_work: super::Latest<1>,
    worker: super::Latest<1>,
    settings: Option<Settings>,
    pub(super) skin: Option<crate::preferences::ReplaySkin>,
}
impl Drop for Queue {
    fn drop(&mut self) {
        for job in &self.jobs {
            job.progress.cancel.store(true, Ordering::Release)
        }
    }
}
impl Queue {
    pub fn active(&self) -> usize {
        self.jobs.iter().filter(|j| j.active()).count()
    }

    // 当前谱面缺少某个资源时，导出要关闭对应图层，但不能替玩家更改下一局的偏好。
    fn remember(&mut self, mut settings: Settings, skin: bool, story: bool, video: bool) {
        let previous = self.settings.take().unwrap_or_default().style;
        if !skin {
            settings.style.skin = previous.skin;
        }
        if !story {
            settings.style.story = previous.story;
        }
        if !video {
            settings.style.video = previous.video;
        }
        settings.style.avatar = None;
        self.settings = Some(settings);
    }
}

impl Preview {
    pub(crate) fn close_editor(&mut self, cx: &mut App) {
        if let Some(mut e) = self.editor.take() {
            e.clear(cx)
        }
    }
}

impl Studio {
    pub(crate) fn exit_movie(&mut self, cx: &mut Context<Self>) {
        if self.preview.direct_edit {
            self.close_preview(cx);
        } else {
            self.preview.close_editor(cx);
        }
        cx.notify();
    }

    pub(crate) fn open_movie(&mut self, cx: &mut Context<Self>) {
        if self.preview.editor.is_some() {
            return;
        }
        let Some(playback) = self.preview.playback().cloned() else {
            return;
        };
        playback.update(cx, |v, cx| {
            if v.player.playing {
                v.player.toggle_play()
            }
            v.scrub = None;
            cx.notify();
        });
        let v = playback.read(cx);
        let player = &v.player;
        let Some(track) = &player.replay else { return };
        if track.lanes.is_some() {
            return;
        }
        let ab = player
            .loop_start
            .zip(player.loop_end)
            .map(|(start, end)| Clip { start, end });
        let clip = ab.unwrap_or(Clip::full(player.media.chart.duration));
        let ghost = v
            .comparison
            .as_ref()
            .and_then(|c| c.ghost())
            .filter(|g| g.visible);
        let include_guest = ghost.is_some();
        let Some(snapshot) = Snapshot::from_player(player, ghost) else {
            return;
        };
        let input = Arc::new(snapshot);
        let previous = self
            .movies
            .settings
            .as_ref()
            .or(self.library.settings.movie.as_deref());
        let mut config = previous.cloned().unwrap_or_default();
        if self.movies.settings.is_none() {
            config
                .style
                .hud_skin
                .clone_from(&self.library.settings.movie_hud_skin);
        }
        if previous.is_none() {
            config.style.dim = track.options.dim.unwrap_or(68).min(100);
            config.music = self.preview.direct_edit || !player.muted;
            config.hits = track.options.hits && config.music;
            if let Some(layout) = &self.library.settings.movie_layout
                && layout.validate().is_ok()
            {
                config.style.overlay = layout.as_ref().clone();
            } else if self.preview.direct_edit {
                config.apply_live();
                config.style.dim = track.options.dim.unwrap_or(95).min(100);
            }
        }
        let portrait = self
            .dashboard
            .overview
            .as_ref()
            .filter(|d| d.user.username.eq_ignore_ascii_case(&track.data.player))
            .and(self.dashboard.avatar.clone());
        config.style.avatar = portrait;
        let origin = self.preview.recording.as_ref().and_then(Request::local);
        let has_video = track.video.as_ref().is_some_and(|v| !v.missing_local());
        let has_skin = track.skin.is_some();
        let has_story = track.storyboard.as_ref().is_some_and(|s| s.has_visuals());
        config.style.skin &= has_skin;
        if config.style.overlay.slots[Item::Health as usize].enabled {
            config.style.overlay.fit_frame(
                config.style.skin && track.skin.as_ref().is_some_and(|s| s.has_hud_frame()),
            );
        } else {
            config.style.overlay.fit_frame(false);
        }
        config.style.video &= has_video && track.options.video;
        config.style.story &= has_story && track.options.storyboard;
        let cancel = Arc::new(AtomicBool::new(false));
        let playhead = player.position().clamp(clip.start, clip.end);
        let selection = if config.style.overlay.game {
            Item::Score
        } else {
            Item::Song
        };
        self.preview.editor = Some(Box::new(Editor {
            input: input.clone(),
            config,
            ab,
            clip,
            playhead,
            page: Page::Output,
            selection,
            pp: None,
            suggestions: vec![],
            thumbnail: None,
            error: None,
            rev: 0,
            frame_cancel: Default::default(),
            moving: None,
            trim: None,
            scroll: Default::default(),
            preparing: true,
            ffmpeg_available: false,
            rendering: true,
            playing: false,
            loading: false,
            include_guest,
            has_skin,
            has_video,
            has_story,
            cancel: cancel.clone(),
        }));
        // 编辑器已接管画面，不再需要暂停中的视频进程及图集变体。
        // 快照仍持有离屏绘制需要的原图，返回回放时按原播放位置重建。
        self.preview.release_replay_images(cx);
        cx.spawn(async move |view, cx| {
            let flag = cancel.clone();
            let (pp, clips, ffmpeg_available) = cx
                .background_executor()
                .spawn(async move {
                    let pp = input.estimate(&flag);
                    let mut clips =
                        highlights::suggest(&input, pp.as_deref(), &flag).unwrap_or_default();
                    if let Some(local) = origin
                        && let Ok(Some((was, now))) = local.improvement(&flag)
                        && let Some(high) = highlights::personal_best(&input, was, now, &flag)
                    {
                        clips.insert(0, high);
                    }
                    (pp, clips, export::ffmpeg().is_ok())
                })
                .await;
            if cancel.load(Ordering::Acquire) {
                return;
            }
            let _ = view.update(cx, |s, cx| {
                let Some(e) = s
                    .preview
                    .editor
                    .as_mut()
                    .filter(|e| Arc::ptr_eq(&e.cancel, &cancel))
                else {
                    return;
                };
                e.preparing = false;
                e.ffmpeg_available = ffmpeg_available;
                e.pp = pp;
                e.suggestions = clips;
                s.refresh_movie(cx);
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn movie_page(&mut self, page: Page, cx: &mut Context<Self>) {
        self.finish_movie_drag(cx);
        if let Some(e) = self.preview.editor.as_mut() {
            e.page = page;
            e.scroll = Default::default();
            cx.notify();
        }
    }

    /// HUD 和时间轴共用释放逻辑。焦点切走时也要提交最后一次有效预览，
    /// 避免回到编辑器时仍然处于拖动状态。
    pub(crate) fn finish_movie_drag(&mut self, cx: &mut Context<Self>) {
        let Some(e) = self.preview.editor.as_mut().filter(|e| e.dragging()) else {
            return;
        };
        e.moving = None;
        e.trim = None;
        self.refresh_movie(cx);
    }

    pub(crate) fn edit_movie(&mut self, edit: impl FnOnce(&mut Editor), cx: &mut Context<Self>) {
        let Some(e) = self.preview.editor.as_mut().filter(|e| !e.loading) else {
            return;
        };
        let anonymous = e.config.style.anonymous;
        let framed = e.framed();
        edit(e);
        if framed != e.framed() {
            e.config.style.overlay.fit_frame(!framed);
        }
        if anonymous != e.config.style.anonymous {
            e.clear(cx);
        }
        self.refresh_movie(cx);
    }

    pub(crate) fn refresh_movie(&mut self, cx: &mut Context<Self>) {
        let Some(e) = self.preview.editor.as_mut() else {
            return;
        };
        cx.notify();
        if e.preparing || e.dragging() {
            return;
        }
        e.pause();
        e.rev += 1;
        // 等待队列会合并请求，已开始绘制的旧预览也应尽早退出。
        e.frame_cancel.store(true, Ordering::Release);
        e.frame_cancel = Default::default();
        e.rendering = true;
        e.error = None;
        let input = Arc::downgrade(&e.input);
        let style = e.config.style.clone();
        let time = crate::preview::export::FrameTime::new(e.playhead, e.config.fps);
        let (clip, pp, guest) = (e.clip, e.pp.clone(), e.include_guest);
        let cancel = e.frame_cancel.clone();
        let ticket = cancel.clone();
        let pending = self.movies.preview_work.start(move || -> Result<_> {
            let input = input.upgrade().context("编辑器已关闭")?;
            let pixels = input.preview(&style, clip, time, pp.as_deref(), guest, &cancel)?;
            drop(input);
            ensure!(!cancel.load(Ordering::Relaxed), "已关闭");
            Ok(play::image(pixels))
        });
        cx.spawn(async move |view, cx| {
            let Ok(result) = pending.recv().await else {
                return;
            };
            let _ = view.update(cx, |s, cx| {
                let Some(e) = s
                    .preview
                    .editor
                    .as_mut()
                    .filter(|e| Arc::ptr_eq(&e.frame_cancel, &ticket))
                else {
                    return;
                };
                e.rendering = false;
                e.clear(cx);
                match result {
                    Ok(img) => e.thumbnail = Some(img),
                    Err(error) => e.error = Some(error.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn save_movie_style(&mut self, cx: &mut Context<Self>) {
        let Some(e) = &self.preview.editor else {
            return;
        };
        let layout = e.config.style.overlay.clone();
        if let Some(settings) = &mut self.movies.settings {
            settings.style.overlay.clone_from(&layout);
        }
        if let Some(default) = self.library.settings.movie.as_deref_mut() {
            default.style.overlay.clone_from(&layout);
        }
        self.library.settings.movie_layout = Some(Box::new(layout));
        self.save(cx);
        self.message("已保存为默认 HUD 布局", cx);
    }

    pub(crate) fn pick_movie_layout(&mut self, save: bool, cx: &mut Context<Self>) {
        self.movie_file(save, false, cx)
    }
    pub(crate) fn pick_movie_profile(&mut self, save: bool, cx: &mut Context<Self>) {
        self.movie_file(save, true, cx)
    }

    pub(crate) fn save_movie_profile(&mut self, cx: &mut Context<Self>) {
        let Some(e) = &self.preview.editor else {
            return;
        };
        if let Err(err) = e.config.validate() {
            return self.message(err.to_string(), cx);
        }
        self.movies
            .remember(e.config.clone(), e.has_skin, e.has_story, e.has_video);
        self.library.settings.movie = self.movies.settings.clone().map(Box::new);
        self.library.settings.movie_skin = Some(e.input.track.options.skin.clone());
        self.library
            .settings
            .movie_hud_skin
            .clone_from(&e.config.style.hud_skin);
        self.movies
            .skin
            .clone_from(&self.library.settings.movie_skin);
        self.library.settings.movie_layout = Some(Box::new(e.config.style.overlay.clone()));
        self.save(cx);
        self.message("已设为默认录像方案", cx);
    }

    pub(crate) fn movie_preset(&mut self, n: usize, cx: &mut Context<Self>) {
        self.edit_movie(
            |e| {
                let mut settings = e.config.clone();
                settings.style = Default::default();
                settings.style.anonymous = e.config.style.anonymous;
                match n {
                    0 => settings.apply_live(),
                    1 => {}
                    2 => {
                        settings.apply_live();
                        settings.style.effects.samples = 4;
                        settings.style.effects.glow = export::Glow::Soft;
                        settings.style.look.particles = true;
                        settings.style.look.ripples = true;
                        settings.style.look.trail = export::Trail::Long;
                        settings.style.dim = 80;
                    }
                    _ => settings.style.overlay = Layout::preset(1),
                }
                e.apply_profile(settings);
                let framed = e.framed();
                e.config.style.overlay.fit_frame(framed);
            },
            cx,
        )
    }

    fn movie_file(&mut self, save: bool, profile: bool, cx: &mut Context<Self>) {
        let Some(e) = self.preview.editor.as_mut().filter(|e| !e.loading) else {
            return;
        };
        e.pause();
        e.loading = true;
        let settings = e.config.clone();
        let cancel = e.cancel.clone();
        let download = dirs::download_dir().unwrap_or_default();
        let dst = save.then(|| {
            cx.prompt_for_new_path(
                &download,
                Some(if profile {
                    "osufun-movie.json"
                } else {
                    "osufun-hud.json"
                }),
            )
        });
        let src = (!save).then(|| {
            cx.prompt_for_paths(PathPromptOptions {
                files: true,
                directories: false,
                multiple: false,
                prompt: Some(
                    if profile {
                        "选择录像方案或 danser 配置"
                    } else {
                        "选择 HUD 布局"
                    }
                    .into(),
                ),
            })
        });
        cx.spawn(async move |view, cx| {
            let result = if let Some(dialog) = dst {
                dialog.await
            } else if let Some(dialog) = src {
                dialog
                    .await
                    .map(|a| a.map(|v| v.and_then(|mut list| list.pop())))
            } else {
                return;
            };
            if cancel.load(Ordering::Acquire) {
                return;
            }
            let result = match result {
                Ok(Ok(Some(path))) => Some(
                    cx.background_executor()
                        .spawn(async move {
                            if profile {
                                if save {
                                    settings.save_profile(&path).map(|_| None)
                                } else {
                                    Settings::read_profile(&path).map(Some)
                                }
                            } else if save {
                                settings.style.overlay.save(&path).map(|_| None)
                            } else {
                                Layout::read(&path).map(|v| {
                                    let mut s = settings;
                                    s.style.overlay = v;
                                    Some((s, false))
                                })
                            }
                        })
                        .await,
                ),
                Ok(Ok(None)) => None,
                _ => Some(Err(anyhow::anyhow!("无法打开文件选择器"))),
            };
            let _ = view.update(cx, |s, cx| {
                let Some(e) = s
                    .preview
                    .editor
                    .as_mut()
                    .filter(|e| Arc::ptr_eq(&e.cancel, &cancel))
                else {
                    return;
                };
                e.loading = false;
                match result {
                    Some(Ok(Some((mut v, converted)))) => {
                        if profile {
                            // 外部方案只调整画面与输出，不擅自恢复已静音的音轨或显示玩家名。
                            if converted {
                                v.music = e.config.music;
                                v.hits = e.config.hits;
                            }
                            v.style.anonymous |= e.config.style.anonymous;
                            if v.style.anonymous != e.config.style.anonymous {
                                e.clear(cx);
                            }
                            e.apply_profile(v);
                            if converted {
                                let framed = e.framed();
                                e.config.style.overlay.fit_frame(framed);
                            }
                        } else {
                            e.config.style.overlay = v.style.overlay;
                        }
                        s.refresh_movie(cx);
                        if converted {
                            s.message("已读取支持的 danser 画面和编码选项，沿用当前回放皮肤", cx);
                        }
                    }
                    Some(Ok(None)) => s.message(
                        if profile {
                            "已导出录像方案"
                        } else {
                            "已导出 HUD 布局"
                        },
                        cx,
                    ),
                    Some(Err(err)) => s.message(format!("无法读写配置 · {err}"), cx),
                    None => cx.notify(),
                }
            });
        })
        .detach();
    }

    // 桌面版可能在运行期间补装 FFmpeg。按需检查，避免每次渲染都遍历 PATH。
    pub(crate) fn retry_ffmpeg(&mut self, cx: &mut Context<Self>) {
        let Some(e) = self
            .preview
            .editor
            .as_mut()
            .filter(|e| !e.loading && !e.preparing)
        else {
            return;
        };
        e.pause();
        e.loading = true;
        let cancel = e.cancel.clone();
        cx.notify();
        cx.spawn(async move |view, cx| {
            let found = cx
                .background_executor()
                .spawn(async { export::ffmpeg().is_ok() })
                .await;
            let _ = view.update(cx, |s, cx| {
                let Some(e) = s
                    .preview
                    .editor
                    .as_mut()
                    .filter(|e| Arc::ptr_eq(&e.cancel, &cancel))
                else {
                    return;
                };
                e.loading = false;
                e.ffmpeg_available = found;
                if found {
                    cx.notify();
                } else {
                    s.movie_page(Page::Output, cx);
                    s.message("未找到 FFmpeg，请将它放入程序所在目录", cx);
                }
            });
        })
        .detach();
    }

    pub(crate) fn save_movie(&mut self, cx: &mut Context<Self>) {
        if self.movies.active() >= 8 {
            return self.message("队列已有 8 项，请等待导出完成", cx);
        }
        let Some(e) = self
            .preview
            .editor
            .as_mut()
            .filter(|e| e.ready() && e.ffmpeg_available)
        else {
            return;
        };
        if let Err(err) = e
            .clip
            .clock(&e.input.track.data, e.input.chart.duration, e.config.fps)
        {
            return self.message(err.to_string(), cx);
        }
        e.pause();
        e.loading = true;
        let cancel = e.cancel.clone();
        let rev = e.rev;
        let file = format!(
            "osufun-{}-{}p{}.mp4",
            chrono::Local::now().format("%Y%m%d-%H%M%S"),
            e.config.height,
            e.config.fps
        );
        let base = dirs::video_dir()
            .or_else(dirs::download_dir)
            .unwrap_or_default();
        let choose = cx.prompt_for_new_path(&base, Some(&file));
        cx.spawn(async move |view, cx| {
            let result = choose.await;
            let _ = view.update(cx, |s, cx| {
                let Some(e) = s
                    .preview
                    .editor
                    .as_mut()
                    .filter(|e| Arc::ptr_eq(&e.cancel, &cancel))
                else {
                    return;
                };
                e.loading = false;
                cx.notify();
                if rev != e.rev {
                    return s.message("画面设置已变化，请重新确认保存", cx);
                }
                match result {
                    Ok(Ok(Some(path))) => {
                        if let Err(err) = s.enqueue_movie(path, cx) {
                            s.message(err.to_string(), cx)
                        }
                    }
                    Ok(Ok(None)) => {}
                    _ => s.message("无法打开文件选择器", cx),
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn enqueue_movie(&mut self, mut path: PathBuf, cx: &mut Context<Self>) -> Result<()> {
        if path.extension().is_none() {
            path.set_extension("mp4");
        }
        ensure!(
            path.extension()
                .is_some_and(|v| v.eq_ignore_ascii_case("mp4")),
            "文件名请使用 .mp4 后缀"
        );
        ensure!(
            !self
                .movies
                .jobs
                .iter()
                .any(|j| j.active() && j.path == path),
            "该文件已经在导出队列中"
        );
        let e = self.preview.editor.as_ref().context("编辑器已关闭")?;
        let player = self.preview.playback().context("播放已结束")?.read(cx);
        let track = &e.input.track;
        let other = if e.include_guest
            && let Some(g) = e.input.ghost.as_ref()
        {
            let origin = player
                .comparison
                .as_ref()
                .and_then(|c| c.input.clone())
                .context("对照局已变化")?;
            Some(Second {
                origin,
                hash: g.data.file_hash,
                flip: g.relative_flip,
                primary: g.primary,
                color: g.color,
                trail: g.trail,
            })
        } else {
            None
        };
        let mut settings = e.config.clone();
        if settings.style.anonymous {
            settings.style.avatar = None;
        }
        let order = Order {
            location: self.location(),
            origin: self.preview.recording.clone().context("未选择回放")?,
            hash: track.data.file_hash,
            playback: track.options.clone(),
            other,
            settings: settings.clone(),
            clip: e.clip,
            path: path.clone(),
        };
        self.movies
            .remember(settings, e.has_skin, e.has_story, e.has_video);
        self.movies.serial += 1;
        if self.movies.jobs.len() >= 16
            && let Some(i) = self.movies.jobs.iter().position(|j| !j.active())
        {
            self.movies.jobs.remove(i);
        }
        self.movies.jobs.push(Job {
            id: self.movies.serial,
            name: track.title.clone(),
            path,
            order: Some(Box::new(order)),
            detail: format!(
                "{}p{}  ·  {}  ·  {:.1} 秒",
                e.config.height,
                e.config.fps,
                e.config.codec.label(),
                e.length()
            ),
            progress: Default::default(),
            status: Status::Waiting,
        });
        self.movies.show = true;
        self.movies.scroll = Default::default();
        self.run_next_movie(cx);
        Ok(())
    }

    pub(crate) fn cancel_movie(&mut self, id: usize, cx: &mut Context<Self>) {
        if let Some(job) = self
            .movies
            .jobs
            .iter_mut()
            .find(|j| j.id == id && j.active())
        {
            job.progress.cancel.store(true, Ordering::Release);
            if matches!(job.status, Status::Waiting) {
                job.order = None;
                job.status = Status::Cancelled;
            }
            cx.notify();
        }
    }

    fn run_next_movie(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        if self
            .movies
            .jobs
            .iter()
            .any(|j| matches!(j.status, Status::Running))
        {
            return;
        }
        let Some(job) = self
            .movies
            .jobs
            .iter_mut()
            .find(|j| matches!(j.status, Status::Waiting))
        else {
            return;
        };
        let Some(order) = job.order.take() else {
            return;
        };
        let progress = job.progress.clone();
        job.status = Status::Running;
        let id = job.id;
        let finished = track_job(progress.clone());
        let pending = self.movies.worker.start(move || {
            let result = order.run(&progress);
            let _ = finished.send(());
            result
        });
        cx.spawn(async move |view, cx| {
            let result = pending
                .recv()
                .await
                .unwrap_or_else(|_| Err(anyhow::anyhow!("导出任务中断")));
            let _ = view.update(cx, |s, cx| {
                if let Some(job) = s.movies.jobs.iter_mut().find(|j| j.id == id) {
                    job.status = match result {
                        Ok(()) => Status::Done,
                        Err(_) if job.progress.cancel.load(Ordering::Acquire) => Status::Cancelled,
                        Err(err) => Status::Failed(format!("{err:#}")),
                    };
                }
                s.run_next_movie(cx);
            });
        })
        .detach();
        cx.spawn(async move |view, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(300))
                    .await;
                if !view
                    .update(cx, |s, cx| {
                        if (s.movies.show
                            || (s.tab == crate::studio::Tab::Movies && !s.preview.is_open()))
                            && !s.images.hidden
                        {
                            cx.notify()
                        }
                        s.movies.jobs.iter().any(|j| j.id == id && j.active())
                    })
                    .unwrap_or(false)
                {
                    break;
                }
            }
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn missing_layers_do_not_reset_the_next_export_or_keep_user_data() {
        let mut queue = Queue::default();
        let mut settings = Settings::default();
        settings.style.avatar = Some("portrait.png".into());
        settings.style.skin = false;
        settings.style.story = false;
        settings.style.video = false;
        queue.remember(settings.clone(), false, true, false);
        let style = &queue.settings.as_ref().unwrap().style;
        assert!(style.skin && !style.story && style.video);
        assert!(style.avatar.is_none());
        queue.remember(settings, false, false, true);
        let style = &queue.settings.as_ref().unwrap().style;
        assert!(style.skin && !style.story && !style.video);
    }

    #[test]
    fn closing_process_waits_for_the_encoder_cleanup_signal() {
        let progress = Arc::new(Progress::default());
        let (tx, rx) = mpsc::channel();
        let other = progress.clone();
        let cleaned = Arc::new(AtomicBool::new(false));
        let result = cleaned.clone();
        let thread = std::thread::spawn(move || {
            while !other.cancel.load(Ordering::Acquire) {
                std::thread::yield_now()
            }
            result.store(true, Ordering::Release);
            tx.send(()).unwrap();
        });
        retire(vec![Running {
            progress,
            finished: rx,
        }]);
        assert!(cleaned.load(Ordering::Acquire));
        thread.join().unwrap();
    }
}
