//! 只在打开回放时解压操作帧。加载和重试绑定当前会话，旧任务不能重新打开已关闭的回放。
use super::{PreviewState, Studio};
use crate::{
    lazer::{Location, scores::Local},
    preferences::ReplaySkin,
    preview::recording::Recording,
    replay::MAX_REPLAY_BYTES,
    studio::Tab,
};
use anyhow::{Context as _, Result, ensure};
use gpui_kit::{Context, ExternalPaths, PathPromptOptions, Window};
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

#[derive(Clone)]
pub(super) struct Request {
    origin: Origin,
    archive: Option<PathBuf>,
}

fn extension(path: &Path, kind: &str) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case(kind))
}

impl Request {
    fn read(
        self,
        location: Location,
        options: crate::preferences::ReplayOptions,
        cancel: &AtomicBool,
    ) -> Result<Recording> {
        ensure!(!cancel.load(Ordering::Relaxed), "已取消");
        let bytes = match self.origin {
            Origin::Local(local) => local.replay_bytes(cancel)?,
            Origin::File(path) => {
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
                data
            }
        };
        Recording::with_options(&bytes, location, self.archive.as_deref(), options, cancel)
    }
}

impl Studio {
    pub fn watch_score(&mut self, cx: &mut Context<Self>) {
        let Some(local) = self
            .dashboard
            .current()
            .filter(|play| play.ruleset_id == 0)
            .and_then(|play| play.local.as_ref())
            .filter(|local| local.has_replay())
            .cloned()
        else {
            return self.message("此成绩没有可用的本机标准模式回放", cx);
        };
        self.load_recording(
            Request {
                origin: Origin::Local(local),
                archive: None,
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
                    "选择原始 .osz 谱面包"
                } else {
                    "打开 osu! 标准模式回放 (.osr)"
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
                    if !extension(&path, "osz") {
                        return s.message("请选择 .osz 谱面包", cx);
                    }
                    if let Some(mut req) = s.preview.recording.clone() {
                        req.archive = Some(path);
                        s.load_recording(req, cx);
                    }
                } else {
                    s.open_replay_files(&[path], cx);
                }
            });
        })
        .detach();
    }

    pub fn pick_skin(&mut self, folder: bool, cx: &mut Context<Self>) {
        let epoch = self.preview.token;
        let dialog = cx.prompt_for_paths(PathPromptOptions {
            files: !folder,
            directories: folder,
            multiple: false,
            prompt: Some(
                if folder {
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
                match result {
                    Ok(Ok(Some(paths))) => {
                        if let Some(path) = paths.into_iter().next() {
                            if !folder && !extension(&path, "osk") {
                                return s.message("请选择 .osk 皮肤包", cx);
                            }
                            s.apply_skin(ReplaySkin::File(path), cx);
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
        let Some(request) = self.preview.recording.clone() else {
            return;
        };
        self.library.settings.replay.skin = skin;
        self.save(cx);
        self.start_recording(request, true, cx);
    }

    pub fn drop_replay(
        &mut self,
        paths: &ExternalPaths,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if (matches!(self.tab, Tab::Settings | Tab::Welcome) && !self.preview.is_replay())
            || self.cleanup.writing
            || self.hub.confirmed.is_some()
        {
            return;
        }
        let paths = paths.paths();
        if !paths
            .iter()
            .any(|p| extension(p, "osr") || extension(p, "osz") || extension(p, "osk"))
        {
            return;
        }
        window.focus(&self.focus, cx);
        self.open_replay_files(paths, cx);
    }

    pub(crate) fn open_replay_files(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) {
        let mut recording = None;
        let mut archive = None;
        let mut skin = None;
        for path in paths {
            if extension(path, "osr") && recording.is_none() {
                recording = Some(path.clone());
            } else if extension(path, "osz") && archive.is_none() {
                archive = Some(path.clone());
            } else if extension(path, "osk") && skin.is_none() {
                skin = Some(ReplaySkin::File(path.clone()));
            } else {
                return self.message("一次打开一个 .osr，可同时拖入 .osz 谱面和 .osk 皮肤", cx);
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
        let origin = match recording {
            Some(path) => Origin::File(path),
            None if archive.is_some()
                && let Some(req) = &self.preview.recording =>
            {
                req.origin.clone()
            }
            None => return self.message("请选择或拖入 .osr 回放文件", cx),
        };
        if let Some(skin) = skin {
            self.library.settings.replay.skin = skin;
            self.save(cx);
        }
        self.load_recording(Request { origin, archive }, cx);
    }

    fn load_recording(&mut self, request: Request, cx: &mut Context<Self>) {
        self.start_recording(request, false, cx);
    }
    fn start_recording(&mut self, request: Request, keep_position: bool, cx: &mut Context<Self>) {
        if self.cleanup.writing || self.hub.confirmed.is_some() {
            return;
        }
        let resume = self
            .preview
            .playback()
            .filter(|_| keep_position)
            .map(|v| v.read(cx).player.bookmark());
        self.remember_music(cx);
        self.music.interrupt();
        self.tap.unfocus();
        self.images.end_preview(cx);
        self.preview.begin(cx);
        self.preview.ratings.clear();
        self.preview.state = PreviewState::Loading("正在解析回放并核对谱面版本…".into());
        self.preview.recording = Some(request.clone());
        let token = self.preview.token;
        let cancel = self.preview.cancel.clone();
        let location = self.location();
        let options = self.library.settings.replay.clone();
        let task = self
            .preview
            .work
            .start(move || request.read(location, options, &cancel));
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
                match outcome {
                    Ok(recording) => {
                        let mut p = recording
                            .into_player(s.preview.muted, s.images.hidden || resume.is_some());
                        if let Some(state) = resume {
                            p.restore(state, s.images.hidden);
                        }
                        s.install_player(p, cx);
                    }
                    Err(error) => s.preview.state = PreviewState::Failed(format!("{error:#}")),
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
    exercise_profile_replay(1)
}

#[cfg(all(test, feature = "ui-tests"))]
#[test]
#[ignore = "Repeatedly opens and closes a muted local replay in the same in-memory window"]
fn local_replay_reopen() -> Result<()> {
    exercise_profile_replay(12)
}

#[cfg(all(test, feature = "ui-tests"))]
fn exercise_profile_replay(rounds: usize) -> Result<()> {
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
    cx.update(gpui_kit::init);
    let root = Location::default().resolve()?;
    let (_, plays) = scores::recent(&root, "", 0, None)?.context("no local plays")?;
    let index = plays
        .iter()
        .position(|p| p.local.as_ref().is_some_and(Local::has_replay))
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
        let released = cx
            .update_window(handle.into(), |_, w, cx| {
                w.render_frame(cx);
                let page = &view.read(cx).preview;
                let playback = page.playback().expect("本机回放未能打开").clone();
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
                let judgements = Arc::downgrade(&track.judgements);
                let skin = track.skin.as_ref().map(Arc::downgrade);
                let story = track.storyboard.as_ref().map(Arc::downgrade);
                let video = track.video.as_ref().map(Arc::downgrade);
                for fraction in [0.2, 0.9, 0.4, 0.1] {
                    playback.update(cx, |v, cx| {
                        v.player.seek(v.player.media.chart.duration * fraction);
                        cx.notify();
                    });
                    w.render_frame(cx);
                }
                w.click("replay-settings", cx);
                w.render_frame(cx);
                assert!(w.find("skin-active").visible());
                w.click("replay-back", cx);
                w.render_frame(cx);
                assert!(w.find("watch-replay").visible());
                w.render_frame(cx);
                move || {
                    chart.strong_count() == 0
                        && replay.strong_count() == 0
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
