//! 只在打开回放时解压操作帧。加载和重试绑定当前会话，旧任务不能重新打开已关闭的回放。
use super::{
    Playback, PreviewState, ReplayStart, Studio,
    comparison::{Input, Session},
    review::Review,
};
use crate::{
    lazer::{Location, scores::Local},
    preferences::ReplaySkin,
    preview::recording::Recording,
    replay::MAX_REPLAY_BYTES,
    studio::Tab,
};
use anyhow::{Context as _, Result, ensure};
use gpui_kit::{
    Bounds, Context, DragMoveEvent, ExternalPaths, MouseUpEvent, PathPromptOptions, Window,
};
use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

#[derive(Clone)]
enum Origin {
    Local(Local),
    File(PathBuf),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Load {
    Start,
    Edit,
    Resume,
    Skin,
    Inputs,
}

/// 换皮肤仍需重建打击音和故事板，但复盘结果、对照局及面板选择都与皮肤无关。
/// 只在同一份回放的换肤期间转移所有权，关闭窗口或加载失败会立即丢弃。
pub(super) struct SkinView {
    options: bool,
    clip_at: Option<f32>,
    review: Review,
    comparison: Option<Box<Session>>,
    pp: std::sync::Arc<crate::preview::recording::pp::TimelineCache>,
}

impl SkinView {
    fn take(v: &mut Playback) -> Option<Box<Self>> {
        let pp = v.player.replay.as_ref()?.pp_cache.clone();
        Some(Box::new(Self {
            options: v.options_open,
            clip_at: v.clips.as_ref().and_then(|c| c.opened_at),
            review: v.review.take_for_skin(),
            comparison: v.comparison.take(),
            pp,
        }))
    }

    fn restore(self, v: &mut Playback, cx: &mut Context<Playback>) {
        if let Some(track) = &mut v.player.replay {
            track.pp_cache = self.pp;
        }
        v.review = self.review;
        if let Some(session) = self.comparison {
            v.restore_comparison(session, cx);
        } else if v.review.open && v.review.data.is_none() {
            v.review.open = false;
            v.toggle_review(cx);
        }
        if let Some(clips) = &mut v.clips {
            clips.opened_at = self.clip_at;
        }
        v.options_open = self.options;
        cx.notify();
    }
}

#[derive(Clone)]
pub(super) struct Request {
    origin: Origin,
    archive: Option<PathBuf>,
    other: Option<Input>,
}

fn extension(path: &Path, kind: &str) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case(kind))
}

fn beatmap_file(path: &Path) -> bool {
    extension(path, "osz") || extension(path, "osu")
}

pub(super) fn read_recording(path: &Path, cancel: &AtomicBool) -> Result<Vec<u8>> {
    ensure!(extension(path, "osr"), "请选择 .osr 回放文件");
    let mut file = File::open(path).context("无法打开回放文件")?;
    let info = file.metadata()?;
    ensure!(
        info.is_file() && info.len() <= MAX_REPLAY_BYTES as u64,
        "不是普通文件或回放过大"
    );
    let mut data = vec![0; info.len() as usize];
    for chunk in data.chunks_mut(64 * 1024) {
        ensure!(!cancel.load(Ordering::Relaxed), "已取消");
        file.read_exact(chunk).context("回放文件读取不完整")?;
    }
    ensure!(file.read(&mut [0])? == 0, "回放文件已变化，请重新打开");
    Ok(data)
}

impl Request {
    pub(super) fn local(&self) -> Option<Local> {
        match &self.origin {
            Origin::Local(local) => Some(local.clone()),
            Origin::File(_) => None,
        }
    }
    fn bytes(&self, cancel: &AtomicBool) -> Result<Vec<u8>> {
        ensure!(!cancel.load(Ordering::Relaxed), "已取消");
        match &self.origin {
            Origin::Local(local) => local.replay_bytes(cancel),
            Origin::File(path) => read_recording(path, cancel),
        }
    }

    pub(super) fn read(
        self,
        location: Location,
        options: crate::preferences::ReplayOptions,
        export: Option<&crate::preview::export::Settings>,
        cancel: &AtomicBool,
    ) -> Result<Recording> {
        let bytes = self.bytes(cancel)?;
        Recording::read(
            &bytes,
            location,
            self.archive.as_deref(),
            options,
            export,
            cancel,
        )
    }
}

impl Studio {
    pub(crate) fn edit_local_recording(&mut self, local: Local, cx: &mut Context<Self>) {
        self.start_recording(
            Request {
                origin: Origin::Local(local),
                archive: None,
                other: None,
            },
            Load::Edit,
            cx,
        );
    }

    pub fn watch_score(&mut self, cx: &mut Context<Self>) {
        let Some(local) = self
            .dashboard
            .current()
            .filter(|play| play.ruleset_id <= 3)
            .and_then(|play| play.local.as_ref())
            .filter(|local| local.has_replay())
            .cloned()
        else {
            return self.message("此成绩没有可用的本机回放", cx);
        };
        self.watch_local_recording(local, None, cx);
    }

    pub(crate) fn watch_local_recording(
        &mut self,
        local: Local,
        other: Option<Local>,
        cx: &mut Context<Self>,
    ) {
        self.load_recording(
            Request {
                origin: Origin::Local(local),
                archive: None,
                other: other.map(|local| Input::History(Box::new(local))),
            },
            cx,
        );
    }

    pub fn pick_replay(&mut self, archive: bool, cx: &mut Context<Self>) {
        let epoch = self.preview.token;
        let tab = self.tab;
        let dialog = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(
                if archive {
                    "选择原始谱面（.osz 或 .osu）"
                } else {
                    "打开 osu! 回放 (.osr)"
                }
                .into(),
            ),
        });
        cx.spawn(async move |view, cx| {
            let result = dialog.await;
            let _ = view.update(cx, |s, cx| {
                if s.preview.token != epoch || s.tab != tab {
                    return;
                }
                let paths = match result {
                    Ok(Ok(Some(paths))) => paths,
                    Ok(Ok(None)) => return,
                    _ => return s.message("文件选择器不可用，也可以直接拖入回放文件", cx),
                };
                let Some(path) = paths.into_iter().next() else {
                    return;
                };
                if archive {
                    if !beatmap_file(&path) {
                        return s.message("请选择 .osz 谱面包或 .osu 难度文件", cx);
                    }
                    if let Some(mut req) = s.preview.recording.clone() {
                        req.archive = Some(path);
                        s.start_recording(req, Load::Resume, cx);
                    }
                } else {
                    s.open_replay_files(&[path], cx);
                }
            });
        })
        .detach();
    }

    pub fn pick_skin(&mut self, folder: bool, cx: &mut Context<Self>) {
        self.pick_skin_asset(folder, false, cx);
    }

    pub(crate) fn pick_skin_asset(&mut self, folder: bool, backup: bool, cx: &mut Context<Self>) {
        if backup && self.preview.editor.is_none() {
            return;
        }
        let epoch = self.preview.token;
        let editor = self
            .preview
            .editor
            .as_ref()
            .map(|e| std::sync::Arc::downgrade(&e.input));
        let dialog = cx.prompt_for_paths(PathPromptOptions {
            files: !folder,
            directories: folder,
            multiple: false,
            prompt: Some(
                if backup && folder {
                    "选择备用 HUD 皮肤目录"
                } else if backup {
                    "选择备用 HUD 皮肤包"
                } else if folder {
                    "选择皮肤目录"
                } else {
                    "打开 .osk 皮肤包"
                }
                .into(),
            ),
        });
        cx.spawn(async move |view, cx| {
            let result = dialog.await;
            let _ = view.update(cx, |s, cx| {
                if epoch != s.preview.token || !s.preview.is_replay() {
                    return;
                }
                // 切回实时回放后，迟到的选择结果不能改写回放皮肤。
                match (&editor, &s.preview.editor) {
                    (None, None) => {}
                    (Some(before), Some(now))
                        if before.ptr_eq(&std::sync::Arc::downgrade(&now.input)) => {}
                    _ => return,
                }
                match result {
                    Ok(Ok(Some(paths))) => {
                        if let Some(path) = paths.into_iter().next() {
                            if !folder && !extension(&path, "osk") {
                                return s.message("请选择 .osk 皮肤包", cx);
                            }
                            if backup {
                                s.movie_hud_skin(path, cx);
                            } else {
                                s.apply_skin(ReplaySkin::File(path), cx);
                            }
                        }
                    }
                    Ok(Ok(None)) => {}
                    _ => s.message("文件选择器不可用，也可以拖入 .osk 皮肤包", cx),
                }
            });
        })
        .detach();
    }

    pub fn apply_skin(&mut self, skin: ReplaySkin, cx: &mut Context<Self>) {
        if self.preview.editor.is_some() {
            return self.movie_skin(skin, cx);
        }
        if self.preview.playback().is_some_and(|v| {
            v.read(cx)
                .player
                .replay
                .as_ref()
                .is_some_and(|r| r.lanes.is_some())
        }) {
            return self.message("操作时间图不使用皮肤", cx);
        }
        let Some(request) = self.preview.recording.clone() else {
            return;
        };
        self.library.settings.replay.skin = skin;
        self.save(cx);
        self.start_recording(request, Load::Skin, cx);
    }

    /// GPUI 0.3 在键盘操作后暂时不做悬停命中测试，系统文件拖入事件本身又不会切回鼠标模式。
    /// 仅在这种情况下记住拖入内容；正常鼠标路径仍交给 on_drop。
    pub(crate) fn track_file_drag(
        &mut self,
        event: &DragMoveEvent<ExternalPaths>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !window.last_input_was_keyboard() || !event.bounds.contains(&event.event.position) {
            self.preview.pending_files = None;
            return;
        }
        let paths = event.drag(cx);
        if self
            .preview
            .pending_files
            .as_ref()
            .is_none_or(|p| p.paths() != paths.paths())
        {
            self.preview.pending_files = Some(paths.clone());
        }
    }

    pub(crate) fn finish_file_drag(
        &mut self,
        event: &MouseUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(files) = self.preview.pending_files.take()
            && window.last_input_was_keyboard()
            && Bounds::new(Default::default(), window.viewport_size()).contains(&event.position)
            && cx.stop_active_drag(window)
        {
            cx.stop_propagation();
            self.drop_replay(&files, window, cx);
        }
    }

    pub fn drop_replay(
        &mut self,
        paths: &ExternalPaths,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.preview.pending_files = None;
        if (matches!(self.tab, Tab::Settings | Tab::Welcome) && !self.preview.is_replay())
            || self.cleanup.writing
            || self.hub.confirmed.is_some()
        {
            return;
        }
        let paths = paths.paths();
        if !paths
            .iter()
            .any(|p| extension(p, "osr") || beatmap_file(p) || extension(p, "osk"))
        {
            return;
        }
        window.focus(&self.focus, cx);
        if paths.len() > 1
            && paths.iter().all(|p| extension(p, "osr"))
            && let Some(view) = self.preview.playback()
            && view.read(cx).comparison.is_some()
        {
            if view
                .read(cx)
                .player
                .replay
                .as_ref()
                .is_some_and(|t| t.lanes.is_some())
            {
                self.message("当前玩法请一次只拖入一局对照录像", cx);
                return;
            }
            view.update(cx, |v, cx| {
                v.choose_group(paths.iter().take(6).cloned().collect(), cx)
            });
            return;
        }
        if let [path] = paths
            && extension(path, "osr")
            && let Some(view) = self.preview.playback()
            && view.read(cx).comparison.is_some()
        {
            view.update(cx, |v, cx| v.compare_file(path.clone(), cx));
            return;
        }
        self.open_replay_files(paths, cx);
    }

    pub(crate) fn open_replay_files(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) {
        let mut recording = None;
        let mut other = None;
        let mut archive = None;
        let mut skin = None;
        for path in paths {
            if extension(path, "osr") && recording.is_none() {
                recording = Some(path.clone());
            } else if extension(path, "osr") && other.is_none() {
                other = Some(Input::File(path.clone()));
            } else if beatmap_file(path) && archive.is_none() {
                archive = Some(path.clone());
            } else if extension(path, "osk") && skin.is_none() {
                skin = Some(ReplaySkin::File(path.clone()));
            } else {
                return self.message(
                    "最多打开两局同图回放，可附带一个 .osz 或 .osu 和一个 .osk 皮肤",
                    cx,
                );
            }
        }
        if recording.is_none()
            && archive.is_none()
            && let Some(skin) = skin.take()
        {
            if !self.preview.is_replay() {
                return self.message("请先打开回放或同时拖入 .osr", cx);
            }
            return self.apply_skin(skin, cx);
        }
        let attaching = recording.is_none() && archive.is_some();
        let origin = match recording {
            Some(path) => Origin::File(path),
            None if archive.is_some()
                && let Some(req) = &self.preview.recording =>
            {
                other.clone_from(&req.other);
                req.origin.clone()
            }
            None => return self.message("请选择或拖入 .osr 回放文件", cx),
        };
        let load = if attaching {
            Load::Resume
        } else if self.tab == Tab::Movies && other.is_none() {
            Load::Edit
        } else {
            Load::Start
        };
        if let Some(skin) = skin {
            if load == Load::Edit || (attaching && self.preview.direct_edit) {
                self.movies.skin = Some(skin);
            } else {
                self.library.settings.replay.skin = skin;
                self.save(cx);
            }
        }
        self.movies.show = false;
        self.start_recording(
            Request {
                origin,
                archive,
                other,
            },
            load,
            cx,
        );
    }

    fn load_recording(&mut self, request: Request, cx: &mut Context<Self>) {
        self.start_recording(request, Load::Start, cx);
    }

    pub(crate) fn watch_inputs_only(&mut self, cx: &mut Context<Self>) {
        if self.preview.allow_input_only
            && let Some(request) = self.preview.recording.clone()
        {
            self.start_recording(request, Load::Inputs, cx);
        }
    }

    fn start_recording(&mut self, request: Request, load: Load, cx: &mut Context<Self>) {
        if self.cleanup.writing || self.hub.confirmed.is_some() {
            return;
        }
        if self.practice.clips.is_some() {
            self.close_practice_clips(cx);
        }
        let skin_view = if load == Load::Skin {
            self.preview
                .playback()
                .and_then(|v| v.update(cx, |v, _| SkinView::take(v)))
        } else {
            None
        };
        let edit = load == Load::Edit || (load == Load::Resume && self.preview.direct_edit);
        let resume = if matches!(load, Load::Start | Load::Edit) {
            None
        } else {
            self.preview
                .playback()
                .and_then(|v| {
                    let player = &v.read(cx).player;
                    Some((player.replay.as_ref()?.data.file_hash, player.bookmark()))
                })
                .or_else(|| self.preview.pending_bookmark.take())
        };
        self.remember_music(cx);
        self.music.interrupt();
        self.tap.unfocus();
        self.images.end_preview(cx);
        self.preview.begin(cx);
        self.preview.direct_edit = edit;
        self.preview.ratings.clear();
        self.preview.skin_view = skin_view;
        self.preview.state = PreviewState::Loading(
            if load == Load::Skin {
                "正在应用皮肤…"
            } else if load == Load::Inputs {
                "正在读取操作轨迹…"
            } else {
                "正在解析回放并核对谱面版本…"
            }
            .into(),
        );
        self.preview.recording = Some(request.clone());
        let token = self.preview.token;
        let cancel = self.preview.cancel.clone();
        let location = self.location();
        let other = if load == Load::Inputs || self.preview.skin_view.is_some() {
            None
        } else {
            request.other.clone()
        };
        let mut options = self.library.settings.replay.clone();
        if edit
            && let Some(skin) = self.movies.skin.as_ref().or(self
                .library
                .settings
                .movie_skin
                .as_ref())
        {
            options.skin.clone_from(skin);
        }
        let task = self.preview.work.start(move || {
            if load == Load::Inputs {
                Recording::inputs_only(&request.bytes(&cancel)?, &cancel)
            } else {
                request.read(location, options, None, &cancel)
            }
        });
        cx.spawn(async move |view, cx| {
            // GPUI 的测试调度器不允许从工作线程唤醒任务。测试时由调度器主动取出
            // 同一个后台任务的结果，生产窗口始终异步等待，避免阻塞界面。
            #[cfg(all(test, feature = "ui-tests"))]
            let result = task.recv_blocking();
            #[cfg(not(all(test, feature = "ui-tests")))]
            let result = task.recv().await;
            let Ok(outcome) = result else {
                return;
            };
            let _ = view.update(cx, |s, cx| {
                if !s.preview.loading(token) || !s.preview.is_replay() {
                    return;
                }
                let skin_view = s.preview.skin_view.take();
                match outcome {
                    Ok(recording) => {
                        // 重新选择原谱时保留当前时刻，期间录像文件若被替换则从头播放。
                        let resume =
                            resume.filter(|(hash, _)| *hash == recording.track().data.file_hash);
                        let start = std::mem::take(&mut s.preview.replay_start);
                        let review = start == ReplayStart::FirstMistake;
                        let pause = review || other.is_some() || edit;
                        // 先暂停再装载。对比、定位和收藏跳转都不能漏出开头的一小段声音。
                        let hold = pause || start == ReplayStart::SavedClips || s.images.hidden;
                        let mut p =
                            recording.into_player(s.preview.muted, hold || resume.is_some());
                        let same_replay = resume.is_some();
                        if let Some((_, state)) = resume {
                            p.restore(state, hold);
                        }
                        if pause {
                            p.pause_replay();
                        }
                        let inputs = p.replay.as_ref().is_some_and(|t| t.lanes.is_some());
                        let can_compare =
                            !inputs || p.replay.as_ref().is_some_and(|t| t.clip_key.is_some());
                        s.install_player(p, cx);
                        if edit {
                            if inputs {
                                s.preview.direct_edit = false;
                                s.message("目前仅支持导出 osu! 标准模式，已打开回放", cx);
                            } else {
                                s.open_movie(cx);
                            }
                        }
                        if let Some(saved) = skin_view
                            && same_replay
                            && !inputs
                            && let Some(playback) = s.preview.playback()
                        {
                            playback.update(cx, |v, cx| saved.restore(v, cx));
                        }
                        if start == ReplayStart::SavedClips
                            && let Some(playback) = s.preview.playback()
                        {
                            playback.update(cx, |v, cx| {
                                v.start_saved_clips(cx);
                                v.player.replay_visibility(!s.images.hidden);
                            });
                        }
                        if !can_compare && other.is_some() {
                            s.message("此玩法需要配好原谱的 lazer 录像才能对比，已打开第一局", cx);
                        }
                        if can_compare
                            && let Some(other) = other
                            && let Some(playback) = s.preview.playback()
                        {
                            let loc = s.location();
                            playback.update(cx, |v, cx| v.start_comparison(loc, Some(other), cx));
                        }
                        if !inputs
                            && review
                            && let Some(playback) = s.preview.playback()
                        {
                            playback.update(cx, |v, cx| {
                                v.review.first_break = true;
                                v.toggle_review(cx);
                            });
                        }
                    }
                    Err(error) => {
                        s.preview.allow_input_only =
                            error.is::<crate::preview::recording::MapUnavailable>();
                        s.preview.pending_bookmark = resume;
                        let message = if s.preview.allow_input_only {
                            error
                                .chain()
                                .nth(1)
                                .map_or_else(|| error.to_string(), ToString::to_string)
                        } else {
                            format!("{error:#}")
                        };
                        s.preview.state = PreviewState::Failed(message);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

#[cfg(all(test, feature = "ui-tests"))]
#[test]
#[ignore = "Reads the local lazer library and plays one recording at zero volume in an in-memory window"]
fn local_replay_from_profile() -> Result<()> {
    exercise_profile_replay(1, false)
}

#[cfg(all(test, feature = "ui-tests"))]
#[test]
#[ignore = "Repeatedly opens and closes a muted local replay in the same in-memory window"]
fn local_replay_reopen() -> Result<()> {
    exercise_profile_replay(12, false)
}

#[cfg(all(test, feature = "ui-tests"))]
#[test]
#[ignore = "只读本机回放，静音反复打开同版的第二局，检查退出对比后输入和判定是否释放"]
fn local_dual_reopen() -> Result<()> {
    exercise_profile_replay(1, true)
}

#[cfg(all(test, feature = "ui-tests"))]
fn exercise_profile_replay(rounds: usize, compare: bool) -> Result<()> {
    use crate::{
        download::Library,
        lazer::scores,
        profile::{self, Source},
    };
    use gpui_kit::{AppContext, TestAppContext, base::Root, px, size, test::TestWindowExt};
    use std::{
        sync::Arc,
        time::{Duration, Instant},
    };
    let cx = &mut TestAppContext::single();
    cx.background_executor.allow_parking();
    cx.update(gpui_kit::init);
    let root = Location::default().resolve()?;
    let (_, plays) = scores::recent(&root, "", 0, None)?.context("no local plays")?;
    let index = plays
        .iter()
        .enumerate()
        .filter_map(|(i, p)| p.local.as_ref().filter(|p| p.has_replay()).map(|p| (i, p)))
        .min_by_key(|(_, p)| {
            if compare {
                std::cmp::Reverse(
                    plays
                        .iter()
                        .filter(|s| {
                            s.local
                                .as_ref()
                                .is_some_and(|q| q.hash == p.hash && q.has_replay())
                        })
                        .count(),
                )
            } else {
                std::cmp::Reverse(0)
            }
        })
        .map(|(i, _)| i)
        .context("no local replay")?;
    let mut view = None;
    let handle = cx.open_window(size(px(930.), px(600.)), |window, cx| {
        let content = cx.new(|cx| {
            let mut lib = Library {
                data_dir: Some(root),
                ..Default::default()
            };
            lib.catalog.ignore_config = true;
            lib.settings.animations = false;
            lib.settings.live = false;
            lib.settings.replay.skin = ReplaySkin::Lazer;
            let mut s = Studio::from_library(window, cx, Ok(lib), false);
            s.library.settings.onboarded = true;
            s.tab = Tab::Profile;
            s.preview.muted = true;
            s.dashboard.source = Source::Local;
            s.dashboard.overview = Some(profile::compose("test", Source::Local, None, &plays));
            s.dashboard.selected = Some(index);
            s
        });
        view = Some(content.clone());
        Root::new(content, window, cx)
    });
    let view = view.unwrap();
    for round in 1..=rounds {
        cx.update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            let button = w.find("watch-replay");
            assert!(button.visible() && button.bounds().right() < px(930.));
            w.click("watch-replay", cx);
        })
        .unwrap();
        let until = Instant::now() + Duration::from_secs(15);
        while Instant::now() < until {
            cx.run_until_parked();
            if !cx.update(|cx| matches!(view.read(cx).preview.state(), PreviewState::Loading(_))) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        if compare {
            cx.update_window(handle.into(), |_, w, cx| {
                w.render_frame(cx);
                w.click("replay-compare", cx);
            })
            .unwrap();
            cx.run_until_parked();
            let playback = cx.update(|cx| view.read(cx).preview.playback().unwrap().clone());
            let begin = Instant::now();
            let mut samples = 0;
            for i in 0..10 {
                cx.update_window(handle.into(), |_, w, cx| {
                    w.render_frame(cx);
                    assert!(w.find(("compare-candidate", 0usize)).visible());
                    w.click(("compare-candidate", 0usize), cx);
                })
                .unwrap();
                cx.run_until_parked();
                let (data, j, markers) = cx
                    .update_window(handle.into(), |_, w, cx| {
                        w.render_frame(cx);
                        let session = playback.read(cx).comparison.as_ref().unwrap();
                        let other = session.companion().expect("本机副局没有加载成功");
                        assert!(other.markers.len() <= 1200);
                        samples = other.data.frame_count();
                        let weak = (
                            Arc::downgrade(&other.data),
                            Arc::downgrade(&other.judgements),
                            Arc::downgrade(&other.markers),
                        );
                        for f in [0.1, 0.7, 0.25, 0.95] {
                            playback.update(cx, |v, cx| {
                                v.player.seek(v.player.media.chart.duration * f);
                                cx.notify()
                            });
                            w.render_frame(cx);
                        }
                        w.click("compare-change", cx);
                        w.render_frame(cx);
                        w.render_frame(cx);
                        weak
                    })
                    .unwrap();
                cx.run_until_parked();
                ensure!(
                    data.strong_count() == 0
                        && j.strong_count() == 0
                        && markers.strong_count() == 0,
                    "第 {i} 次切换后仍有副局数据"
                );
            }
            println!(
                "10 comparisons, {samples} secondary frames, elapsed {:?}, all released",
                begin.elapsed()
            );
            cx.update_window(handle.into(), |_, w, cx| w.click("replay-compare", cx))
                .unwrap();
        }
        let analysis_start = Instant::now();
        cx.update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            w.click("replay-analysis", cx);
        })
        .unwrap();
        cx.run_until_parked();
        let released = cx
            .update_window(handle.into(), |_, w, cx| {
                w.render_frame(cx);
                let page = &view.read(cx).preview;
                let playback = page.playback().expect("本机回放未能打开").clone();
                let review = &playback.read(cx).review;
                let data = review.data.as_ref().expect("复盘数据");
                assert!(review.open && !review.pending && !review.failed);
                assert!(w.find("review-plot").visible());
                println!(
                    "review {:?}: {} points, {} presses, peak {} KPS, PP available={}",
                    analysis_start.elapsed(),
                    review.indices().len(),
                    data.keys.left + data.keys.right,
                    data.keys.peak_kps,
                    data.pp.as_ref().and_then(|pp| pp.peak()).is_some()
                );
                let points = Arc::downgrade(&review.trace.as_ref().unwrap().samples);
                let p = &playback.read(cx).player;
                assert!(p.muted && p.replay.as_ref().unwrap().data.frame_count() > 0);
                let track = p.replay.as_ref().unwrap();
                println!(
                    "{} events / {} samples, skin={} storyboard={} matched={}",
                    track.judgements.events.len(),
                    track.sound_count(),
                    track.skin.is_some(),
                    track.storyboard.is_some(),
                    track.judgements.aligned
                );
                assert!(!track.judgements.events.is_empty());
                assert!(w.find("replay-field").visible());
                let chart = Arc::downgrade(&p.media.chart);
                let replay = Arc::downgrade(&track.data);
                let tempos = Arc::downgrade(&track.tempos);
                let judgements = Arc::downgrade(&track.judgements);
                let skin = track.skin.as_ref().map(Arc::downgrade);
                let story = track.storyboard.as_ref().map(Arc::downgrade);
                let video = track.video.as_ref().map(Arc::downgrade);
                let timeline = std::rc::Rc::downgrade(&playback.read(cx).timeline_bounds);
                // 实战手速会切到击打组，先回到目标曲线所在的分组，再操作可见按钮。
                use crate::preview::recording::analysis::Metric;
                let first = Metric::visible(track.data.is_variable())[0];
                w.click("review-keys", cx);
                assert_eq!(playback.read(cx).review.metric, Metric::Kps);
                w.click(("trend-category", first.group() as usize), cx);
                w.render_frame(cx);
                w.click(("trend-metric", 0usize), cx);
                assert_eq!(playback.read(cx).review.metric, first);
                w.click("trend-plus", cx);
                w.click("review-aim", cx);
                for fraction in [0.2, 0.9, 0.4, 0.1] {
                    playback.update(cx, |v, cx| {
                        v.player.seek(v.player.media.chart.duration * fraction);
                        cx.notify();
                    });
                    w.render_frame(cx);
                }
                // 让时间提示、浮层与快捷操作真正进一次绘制树，再检查关闭后能否释放。
                w.click("viewer-expand", cx);
                w.render_frame(cx);
                w.hover("replay-timeline", cx);
                w.render_frame(cx);
                assert!(w.find("timeline-time").visible());
                for id in [
                    "replay-tools",
                    "viewer-keys",
                    "viewer-keys-close",
                    "viewer-expand",
                ] {
                    w.click(id, cx);
                    w.render_frame(cx);
                }
                assert!(w.find("review-plot").visible());
                assert_eq!(view.read(cx).preview.playback(), Some(&playback));
                w.click("replay-settings", cx);
                w.render_frame(cx);
                assert!(w.find("skin-active").visible());
                w.click("replay-back", cx);
                w.render_frame(cx);
                assert!(w.find("watch-replay").visible());
                w.render_frame(cx);
                move || {
                    chart.strong_count() == 0
                        && timeline.strong_count() == 0
                        && points.strong_count() == 0
                        && replay.strong_count() == 0
                        && tempos.strong_count() == 0
                        && judgements.strong_count() == 0
                        && skin.as_ref().is_none_or(|s| s.strong_count() == 0)
                        && story.as_ref().is_none_or(|s| s.strong_count() == 0)
                        && video.as_ref().is_none_or(|s| s.strong_count() == 0)
                }
            })
            .unwrap();
        // 音频线程和已提交的绘制帧可暂时持有引用。保持主窗口打开，确保下一局不依赖关窗释放。
        let until = Instant::now() + Duration::from_secs(4);
        while !released() && Instant::now() < until {
            cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(10));
        }
        ensure!(released(), "第 {round} 轮关闭后仍持有回放资源");
        println!("released round {round}/{rounds}");
    }
    cx.update_window(handle.into(), |_, w, _| w.remove_window())
        .unwrap();
    Ok(())
}
