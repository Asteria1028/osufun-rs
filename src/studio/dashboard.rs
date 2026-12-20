//! 个人数据页。账号或模式变化会使整份资料过期，切换成绩只需要更新本次分析。
//! 两条路径各有自己的请求序号，避免旧计算把刚选中的成绩覆盖掉。

use super::*;
use crate::{
    lazer::scores,
    performance::{self, Analysis, FailTimes},
    profile::{self, Overview, Play, Source},
};
use std::time::Instant;

pub struct Dashboard {
    pub input: Entity<InputState>,
    pub mode: u8,
    pub account: String,
    pub overview: Option<Overview>,
    pub best: Option<Vec<Play>>,
    pub best_pending: bool,
    pub(super) best_epoch: u64,
    pub source: Source,
    pub local_issue: Option<String>,
    pub local_count: usize,
    local: Vec<Play>,
    remote: Option<Overview>,
    watch: Option<Task<()>>,
    web_token: u64,
    pub error: Option<String>,
    pub pending: bool,
    pub selected: Option<usize>,
    pub passed_only: bool,
    pub analysis: Option<Analysis>,
    pub chart_error: Option<String>,
    pub fail_times: Option<FailTimes>,
    pub list: UniformListScrollHandle,
    pub detail: ScrollHandle,
    pub avatar: Option<PathBuf>,
    pub background: Option<PathBuf>,
    profile_token: u64,
    play_token: u64,
    cancel: Arc<AtomicBool>,
    calculations: Latest,
    timings: Latest,
    refreshed: Option<Instant>,
}

impl Dashboard {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Studio>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("用户名或 ID"));
        cx.subscribe_in(&input, window, |s, _, e: &InputEvent, w, cx| {
            if matches!(e, InputEvent::PressEnter { .. }) {
                s.apply_profile(w, cx);
            }
        })
        .detach();
        Self {
            input,
            mode: 0,
            account: String::new(),
            overview: None,
            best: None,
            best_pending: false,
            best_epoch: 0,
            source: Source::Combined,
            local_issue: None,
            local_count: 0,
            local: Vec::new(),
            remote: None,
            watch: None,
            web_token: 0,
            error: None,
            pending: false,
            selected: None,
            passed_only: false,
            analysis: None,
            chart_error: None,
            fail_times: None,
            list: UniformListScrollHandle::new(),
            detail: ScrollHandle::new(),
            avatar: None,
            background: None,
            profile_token: 0,
            play_token: 0,
            cancel: Default::default(),
            calculations: Default::default(),
            timings: Default::default(),
            refreshed: None,
        }
    }
    pub fn plays(&self) -> &[Play] {
        self.best
            .as_deref()
            .or_else(|| self.overview.as_ref().map(|o| o.plays.as_slice()))
            .unwrap_or_default()
    }
    pub fn current(&self) -> Option<&Play> {
        self.plays().get(self.selected?)
    }
    pub(super) fn cancel_play(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.play_token += 1;
        self.selected = None;
        self.analysis = None;
        self.background = None;
        self.fail_times = None;
        self.chart_error = None;
    }
    pub(super) fn stale(&self) -> bool {
        !self.pending
            && self
                .refreshed
                .is_none_or(|t| t.elapsed() >= Duration::from_secs(60))
    }
}

impl Studio {
    pub fn apply_profile(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let name = self.dashboard.input.read(cx).value().trim().to_string();
        if !name.is_empty() && !profile::valid_user(&name) {
            self.message("请输入用户名或数字 ID", cx);
            return;
        }
        self.library.profile.name = name;
        self.save(cx);
        w.focus(&self.focus, cx);
        if self.tab == Tab::Settings {
            self.invalidate_profile();
            self.message("账号设置已保存", cx)
        } else {
            self.load_profile(cx)
        }
    }

    pub fn invalidate_profile(&mut self) {
        self.invalidate_player_lookups();
        let d = &mut self.dashboard;
        d.watch = None;
        d.cancel_play();
        d.profile_token += 1;
        d.web_token += 1;
        d.pending = false;
        d.refreshed = None;
        d.overview = None;
        d.remote = None;
        d.local.clear();
        d.passed_only = self.library.settings.passed_only;
        d.list = UniformListScrollHandle::new();
    }

    pub fn load_profile(&mut self, cx: &mut Context<Self>) {
        self.invalidate_player_lookups();
        let account = self.library.profile.clone();
        let monitor = self.library.settings.live;
        let loc = self.location();
        let d = &mut self.dashboard;
        let source = if account.name.is_empty() {
            account.source
        } else {
            Source::Web
        };
        d.profile_token += 1;
        let token = d.profile_token;
        d.web_token += 1;
        d.watch = None;
        d.pending = true;
        d.error = None;
        d.local_issue = None;
        cx.notify();
        cx.spawn(async move |view, cx| {
            let (name, mode, cache, local) = cx
                .background_executor()
                .spawn(async move {
                    let detected = if account.name.is_empty() || account.mode.is_none() {
                        profile::detect(&loc)
                    } else {
                        Default::default()
                    };
                    let mode = account.mode.or(detected.mode).unwrap_or_default();
                    let name = if account.name.is_empty() {
                        detected.name
                    } else {
                        account.name
                    };
                    let cache = profile::cached(&name, mode);
                    let local = if source == Source::Web {
                        Ok(None)
                    } else {
                        loc.resolve()
                            .and_then(|root| scores::recent(&root, &name, mode, None))
                    };
                    (name, mode, cache, local)
                })
                .await;
            let _ = view.update(cx, |s, cx| {
                let d = &mut s.dashboard;
                if token != d.profile_token {
                    return;
                }
                if d.account != name || d.mode != mode || d.source != source {
                    d.cancel_play();
                    d.overview = None;
                    d.avatar = None;
                    d.list = UniformListScrollHandle::new();
                }
                d.source = source;
                d.mode = mode;
                d.account = name;
                d.remote = cache;
                d.pending = false;
                d.refreshed = Some(Instant::now());
                let mut stamp = None;
                d.local = match local {
                    Ok(Some((version, plays))) => {
                        stamp = Some(version);
                        plays
                    }
                    Ok(None) => vec![],
                    Err(e) => {
                        d.local_issue = Some(format!("本机成绩读取失败，{e:#}"));
                        vec![]
                    }
                };
                let online = source != Source::Local && !d.account.is_empty();
                if !online && source == Source::Web {
                    d.error = Some("请先输入用户名或数字 ID".into())
                }
                if d.remote.is_some() || source != Source::Web {
                    s.show_profile(false, cx)
                }
                if monitor && source != Source::Web {
                    s.watch_scores(stamp, cx)
                }
                if online {
                    s.refresh_online(cx)
                }
                cx.notify()
            });
        })
        .detach();
    }

    fn refresh_online(&mut self, cx: &mut Context<Self>) {
        let d = &mut self.dashboard;
        if d.account.is_empty() || d.source == Source::Local {
            return;
        }
        d.web_token += 1;
        let token = d.web_token;
        d.pending = true;
        let api = self.dl.api.clone();
        let name = d.account.clone();
        let mode = d.mode;
        cx.spawn(async move |view, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { profile::overview(&api, &name, mode) })
                .await;
            let _ = view.update(cx, |s, cx| {
                let d = &mut s.dashboard;
                if token != d.web_token {
                    return;
                }
                d.pending = false;
                d.refreshed = Some(Instant::now());
                match result {
                    Ok(info) => {
                        let id = info.user.id;
                        let url = info.user.avatar_url.clone();
                        let fresh = d.source == Source::Combined
                            && d.overview
                                .as_ref()
                                .is_some_and(|old| profile::new_play(&old.plays, &info.plays));
                        d.remote = Some(info);
                        s.show_profile(fresh, cx);
                        let api = s.dl.api.clone();
                        cx.spawn(async move |view, cx| {
                            let (path, replaced) = cx
                                .background_executor()
                                .spawn(async move {
                                    let replaced = profile::fetch_avatar(&api, id, url.as_deref())
                                        .unwrap_or(false);
                                    let path = profile::avatar(id);
                                    (path.is_file().then_some(path), replaced)
                                })
                                .await;
                            let _ = view.update(cx, |s, cx| {
                                if replaced && let Some(p) = &path {
                                    s.images.invalidate_avatar(p, cx);
                                }
                                if token == s.dashboard.web_token {
                                    s.dashboard.avatar = path;
                                    cx.notify();
                                }
                            });
                        })
                        .detach();
                    }
                    Err(e) if d.overview.is_none() => d.error = Some(format!("{e:#}")),
                    Err(_) => {
                        if let Some(info) = &mut d.overview {
                            info.warning = Some("官网暂不可用，仍可查看本机成绩".into())
                        }
                    }
                }
                cx.notify()
            });
        })
        .detach();
    }

    // Some attempts only appear in the public history. When the combined
    // view is visible, check just the newest ID once a minute. This runs
    // separately so a slow web request cannot delay the local monitor.
    fn check_web_score(&mut self, cx: &mut Context<Self>) {
        let d = &mut self.dashboard;
        if d.source != Source::Combined || d.account.is_empty() || !d.stale() {
            return;
        }
        d.refreshed = Some(Instant::now());
        let Some(remote) = d.remote.as_ref().filter(|p| p.warning.is_none()) else {
            self.refresh_online(cx);
            return;
        };
        let (id, previous) = (remote.user.id, remote.plays.first().map(|p| p.id));
        let token = d.web_token;
        let mode = d.mode;
        let api = self.dl.api.clone();
        cx.spawn(async move |view, cx| {
            let changed = cx
                .background_executor()
                .spawn(async move { profile::web_changed(&api, id, mode, previous) })
                .await;
            if changed {
                let _ = view.update(cx, |s, cx| {
                    if s.dashboard.web_token == token && s.tab == Tab::Profile {
                        s.refresh_online(cx)
                    }
                });
            }
        })
        .detach();
    }

    // 通过成绩表的版本标记判断是否需要重新加载。轮询间隔来自设置，与显示器刷新率无关。
    fn watch_scores(&mut self, mut stamp: Option<scores::Stamp>, cx: &mut Context<Self>) {
        let interval = Duration::from_millis(self.library.settings.refresh_ms);
        let token = self.dashboard.profile_token;
        let mode = self.dashboard.mode;
        let name = self.dashboard.account.clone();
        // 保留 Task 是为了控制生命周期。切换账号时把 watch 置为 None，
        // 丢弃句柄会取消轮询，已开始的后台读取仍需用 profile_token 核对结果。
        self.dashboard.watch = Some(cx.spawn(async move |view, cx| {
            loop {
                cx.background_executor().timer(interval).await;
                let Ok(Some((loc, prefs))) = view.update(cx, |s, _| {
                    (token == s.dashboard.profile_token)
                        .then(|| (s.location(), s.library.profile.clone()))
                }) else {
                    break;
                };
                let previous = stamp.clone();
                let expected = name.clone();
                let (identity, result) = cx
                    .background_executor()
                    .spawn(async move {
                        let detected = profile::detect(&loc);
                        let mode_now = prefs.mode.or(detected.mode).unwrap_or_default();
                        let changed = (!detected.name.is_empty() && detected.name != expected)
                            || (detected.mode.is_some() && mode_now != mode);
                        let snapshot = loc.resolve().and_then(|root| {
                            scores::recent(&root, &expected, mode, previous.as_ref())
                        });
                        (changed, snapshot)
                    })
                    .await;
                if identity {
                    let _ = view.update(cx, |s, cx| {
                        if token == s.dashboard.profile_token {
                            s.load_profile(cx)
                        }
                    });
                    break;
                }
                let keep = view.update(cx, |s, cx| {
                    let d = &mut s.dashboard;
                    if token != d.profile_token {
                        return false;
                    }
                    match result {
                        Ok(Some((version, plays))) => {
                            stamp = Some(version);
                            let fresh = profile::new_play(&d.local, &plays);
                            d.local_issue = None;
                            d.local = plays;
                            s.show_profile(fresh, cx);
                            if fresh && s.tab == Tab::Profile {
                                s.refresh_online(cx)
                            }
                            cx.notify()
                        }
                        Ok(None) => {
                            if d.local_issue.take().is_some() {
                                cx.notify()
                            }
                        }
                        Err(e) => {
                            let issue = format!("本机成绩暂不可用，{e:#}");
                            if d.local_issue.as_ref() != Some(&issue) {
                                d.local_issue = Some(issue);
                                cx.notify();
                            }
                        }
                    }
                    if s.tab == Tab::Profile {
                        s.check_web_score(cx);
                    }
                    true
                });
                if !matches!(keep, Ok(true)) {
                    break;
                }
            }
        }));
    }

    fn show_profile(&mut self, fresh: bool, cx: &mut Context<Self>) {
        let d = &mut self.dashboard;
        d.local_count = d.local.len();
        let mut info = profile::compose(&d.account, d.source, d.remote.as_ref(), &d.local);
        info.plays.truncate(self.library.settings.recent);
        if d.best.is_some() {
            d.overview = Some(info);
            return;
        }
        let was_first = d
            .overview
            .as_ref()
            .and_then(|v| v.plays.iter().position(|p| !d.passed_only || p.passed))
            == d.selected;
        let previous = d.current();
        let index =
            profile::selected_index(&info.plays, d.passed_only, was_first || fresh, previous);
        let same = index.is_some_and(|i| {
            previous.is_some_and(|old| {
                info.plays[i].same_score(old)
                    && info.plays[i].local.is_some() == old.local.is_some()
            })
        });
        if fresh {
            d.list = UniformListScrollHandle::new()
        }
        let avatar = profile::avatar(info.user.id);
        d.avatar = avatar.is_file().then_some(avatar);
        d.overview = Some(info);
        if same && d.chart_error.is_none() {
            d.selected = index;
            return;
        }
        if let Some(i) = index {
            self.select_play(i, cx);
        } else {
            d.cancel_play();
        }
    }

    pub fn toggle_passed(&mut self, cx: &mut Context<Self>) {
        let d = &mut self.dashboard;
        d.passed_only = !d.passed_only;
        self.library.settings.passed_only = d.passed_only;
        d.list = UniformListScrollHandle::new();
        if let Some(i) = d
            .overview
            .as_ref()
            .and_then(|ov| ov.plays.iter().position(|p| !d.passed_only || p.passed))
        {
            self.select_play(i, cx);
        } else {
            d.cancel_play();
        }
        self.save(cx);
        cx.notify()
    }

    pub fn select_play(&mut self, i: usize, cx: &mut Context<Self>) {
        let d = &mut self.dashboard;
        let Some(play) = d.plays().get(i).cloned() else {
            return;
        };
        d.cancel_play();
        d.cancel = Default::default();
        d.selected = Some(i);
        d.detail = ScrollHandle::new();
        let token = d.play_token;
        let bid = play.beatmap.id;
        let online = d.source != Source::Local && bid > 0 && (play.local.is_none() || play.id > 0);
        let api = self.dl.api.clone();
        let exe = self.library.lazer.clone();
        let engine = self.library.settings.engine;
        let cancel = d.cancel.clone();
        let analysis = d.calculations.start(move || {
            let result = performance::analyse(&api, &play, exe.as_deref(), engine, &cancel);
            let background = play
                .local
                .as_ref()
                .filter(|_| {
                    !cancel.load(Ordering::Relaxed)
                        && !api::cover_path(&cache_dir(), play.beatmap.beatmapset_id).is_file()
                })
                .and_then(|local| local.background().ok());
            (result, background)
        });
        cx.spawn(async move |view, cx| {
            let Ok((result, background)) = analysis.recv().await else {
                return;
            };
            let _ = view.update(cx, |s, cx| {
                if token != s.dashboard.play_token {
                    return;
                }
                s.dashboard.background = background;
                match result {
                    Ok(analysis) => s.dashboard.analysis = Some(analysis),
                    Err(e) => s.dashboard.chart_error = Some(format!("{e:#}")),
                }
                cx.notify()
            });
        })
        .detach();
        let api = self.dl.api.clone();
        let cancel = d.cancel.clone();
        let times = d.timings.start(move || {
            if cancel.load(Ordering::Relaxed) {
                None
            } else if online {
                performance::fail_times(&api, bid).ok()
            } else {
                performance::cached_fail_times(bid)
            }
        });
        cx.spawn(async move |view, cx| {
            let Ok(timings) = times.recv().await else {
                return;
            };
            let _ = view.update(cx, |s, cx| {
                if token == s.dashboard.play_token {
                    s.dashboard.fail_times = timings;
                    cx.notify()
                }
            });
        })
        .detach();
        cx.notify()
    }
}

impl Drop for Dashboard {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}
