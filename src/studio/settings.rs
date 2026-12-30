use super::*;
use crate::{
    batch,
    cache::{Clean, Inventory, Store},
    preferences::{DEFAULT_KEYS, NAV_KEYS, Preferences, environment::Environment},
};
use std::time::SystemTime;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Section {
    #[default]
    General,
    Lazer,
    Downloads,
    Network,
    Account,
    Shortcuts,
    Storage,
    About,
}
impl Section {
    pub const ALL: [Self; 8] = [
        Self::General,
        Self::Lazer,
        Self::Downloads,
        Self::Network,
        Self::Account,
        Self::Shortcuts,
        Self::Storage,
        Self::About,
    ];
    pub fn title(self) -> &'static str {
        [
            "通用设置",
            "osu!lazer",
            "下载设置",
            "网络与数据源",
            "账号与数据",
            "快捷键",
            "存储与缓存",
            "关于",
        ][self as usize]
    }
}
#[derive(Clone, Copy)]
pub enum Confirm {
    Clean(Clean, SystemTime),
    Reset(Section),
    Forget,
    RemoveMaps,
    UndoMaps,
}
#[derive(Clone, Copy)]
pub enum Binding {
    Shortcut(usize),
    Tap(usize),
}
pub struct Hub {
    pub proxy_input: Entity<InputState>,
    pub edit_proxy: bool,
    pub network_status: [Option<String>; crate::network::Service::ALL.len()],
    pub probes: usize,
    pub loading_vault: bool,
    account_epoch: u64,
    pub section: Section,
    pub back: Tab,
    pub scroll: ScrollHandle,
    pub guide_scroll: ScrollHandle,
    pub environment: Option<Environment>,
    pub testing: bool,
    pub calculation: Option<Result<String, String>>,
    pub inventory: Arc<Inventory>,
    pub cache_root: PathBuf,
    pub cache_busy: bool,
    pub cache_status: Option<String>,
    pub confirmed: Option<Confirm>,
    pub client_id: Entity<InputState>,
    pub key_input: Entity<InputState>,
    pub key_status: Option<String>,
    pub key_busy: bool,
    pub binding: Option<Binding>,
    pub login: bool,
    pub update_status: Option<String>,
    pub updating: bool,
    epoch: u64,
}
impl Hub {
    pub(super) fn new(
        network: &crate::network::Settings,
        window: &mut Window,
        cx: &mut Context<Studio>,
    ) -> Self {
        let key_input = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder("Client Secret")
        });
        Self {
            proxy_input: cx.new(|cx| {
                let mut input = InputState::new(window, cx)
                    .placeholder("http://127.0.0.1:7890 或 socks5h://127.0.0.1:1080");
                input.set_value(network.address.clone(), window, cx);
                input
            }),
            edit_proxy: network.proxy == crate::network::ProxyMode::Custom,
            network_status: Default::default(),
            probes: 0,
            loading_vault: false,
            account_epoch: 0,
            section: Section::General,
            back: Tab::Discover,
            scroll: ScrollHandle::new(),
            guide_scroll: ScrollHandle::new(),
            environment: None,
            calculation: None,
            testing: false,
            epoch: 0,
            inventory: Default::default(),
            cache_root: cache_dir(),
            cache_busy: false,
            cache_status: None,
            confirmed: None,
            client_id: cx.new(|cx| InputState::new(window, cx).placeholder("Client ID")),
            key_input,
            key_busy: false,
            key_status: None,
            update_status: None,
            updating: false,
            binding: None,
            login: crate::platform::login_enabled(),
        }
    }
}

impl Studio {
    pub fn open_directory(&self, path: PathBuf, cx: &mut Context<Self>) {
        // 下载或缓存目录可能在外接盘或网络共享上。等文件系统操作结束后再唤起文件管理器。
        cx.spawn(async move |view, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { std::fs::create_dir_all(&path).map(|_| path) })
                .await;
            let _ = view.update(cx, |s, cx| match result {
                Ok(path) => cx.open_with_system(&path),
                Err(e) => s.message(format!("无法打开目录：{e}"), cx),
            });
        })
        .detach();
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

    pub(super) fn configure_account(&mut self, cx: &mut Context<Self>) {
        let routes = self.dl.api.routes();
        let mut options = self.library.catalog.clone();
        self.feed.reset();
        self.hub.account_epoch += 1;
        let epoch = self.hub.account_epoch;
        self.hub.loading_vault = options.vault;
        if !options.vault {
            routes.set_account(&options);
            return;
        }
        let credential = cx.read_credentials(batch::KEY_TARGET);
        cx.spawn(async move |view, cx| {
            options.supplied = credential
                .await
                .ok()
                .flatten()
                .and_then(batch::Credentials::from_vault);
            let _ = view.update(cx, |s, cx| {
                if epoch != s.hub.account_epoch {
                    return;
                }
                routes.set_account(&options);
                s.hub.loading_vault = false;
                if routes.catalog().is_none() {
                    s.hub.key_status = Some("无法读取系统凭据，已使用国内源".into());
                }
                if s.tab == Tab::Discover && s.feed.items.is_empty() && !s.feed.loading() {
                    s.refresh(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn apply_network(&mut self, settings: crate::network::Settings, cx: &mut Context<Self>) {
        if let Err(e) = self.dl.api.configure(&settings) {
            self.message(format!("无法应用网络设置 · {e}"), cx);
            return;
        }
        self.library.settings.network = settings;
        self.hub.network_status = Default::default();
        self.hub.probes = 0;
        self.configure_account(cx);
        self.save(cx);
        cx.notify();
    }

    pub fn apply_proxy(&mut self, cx: &mut Context<Self>) {
        let mut settings = self.library.settings.network.clone();
        settings.proxy = crate::network::ProxyMode::Custom;
        settings.address = self.hub.proxy_input.read(cx).value().trim().to_string();
        if let Err(e) = crate::network::Settings::proxy_url(&settings.address) {
            self.message(e.to_string(), cx);
            return;
        }
        self.apply_network(settings, cx);
        if self.library.settings.network.proxy == crate::network::ProxyMode::Custom
            && self.library.settings.network.address == self.hub.proxy_input.read(cx).value().trim()
        {
            self.message("已应用自定义代理", cx);
        }
    }

    pub fn probe_network(&mut self, cx: &mut Context<Self>) {
        if self.hub.probes > 0 {
            return;
        }
        self.hub.probes = crate::network::Service::ALL.len();
        self.hub.network_status = Default::default();
        for service in crate::network::Service::ALL {
            let routes = self.dl.api.routes();
            cx.spawn(async move |view, cx| {
                let client = routes.clone();
                let status = cx
                    .background_executor()
                    .spawn(async move { client.probe(service) })
                    .await;
                let _ = view.update(cx, |s, cx| {
                    if !Arc::ptr_eq(&routes, &s.dl.api.routes()) {
                        return;
                    }
                    s.hub.probes -= 1;
                    s.hub.network_status[service as usize] = Some(status);
                    cx.notify();
                });
            })
            .detach();
        }
        cx.notify();
    }

    pub fn check_updates(&mut self, cx: &mut Context<Self>) {
        if self.hub.updating {
            return;
        }
        self.hub.updating = true;
        self.hub.update_status = None;
        let api = self.dl.api.clone();
        cx.spawn(async move |view, cx| {
            let status = cx
                .background_executor()
                .spawn(async move { api.latest_release().unwrap_or_else(|e| e.to_string()) })
                .await;
            let _ = view.update(cx, |s, cx| {
                s.hub.update_status = Some(status);
                s.hub.updating = false;
                cx.notify()
            });
        })
        .detach();
        cx.notify()
    }
    pub fn finish_guide(&mut self, cx: &mut Context<Self>) {
        let start = self.library.settings.start;
        self.library.settings.onboarded = true;
        self.save(cx);
        self.navigate(Tab::PAGES[start], cx)
    }
    /// 从需要官网权限的操作跳转时直接展示连接表单。正常打开账号页仍从玩家选择开始。
    pub(crate) fn official_settings_page(&mut self, cx: &mut Context<Self>) {
        self.settings_page(Section::Account, cx);
        self.hub.scroll.scroll_to_bottom();
    }

    pub fn settings_page(&mut self, section: Section, cx: &mut Context<Self>) {
        if section == Section::Account {
            self.library.catalog.inspect_config();
        }
        if self.tab != Tab::Settings {
            self.hub.back = self.tab
        }
        self.hub.section = section;
        self.hub.scroll = ScrollHandle::new();
        self.navigate(Tab::Settings, cx);
        if section == Section::Storage {
            self.refresh_cache(None, cx)
        }
    }
    pub fn leave_settings(&mut self, cx: &mut Context<Self>) {
        self.navigate(self.hub.back, cx)
    }
    pub fn check_environment(&mut self, cx: &mut Context<Self>) {
        self.hub.epoch += 1;
        let epoch = self.hub.epoch;
        self.hub.environment = None;
        self.hub.testing = false;
        self.hub.calculation = None;
        let loc = self.location();
        cx.spawn(async move |view, cx| {
            let env = cx
                .background_executor()
                .spawn(async move { Environment::detect(&loc) })
                .await;
            let _ = view.update(cx, |s, cx| {
                if s.hub.epoch == epoch {
                    s.hub.environment = Some(env);
                    cx.notify()
                }
            });
        })
        .detach()
    }
    pub fn test_calculator(&mut self, cx: &mut Context<Self>) {
        if self.hub.testing {
            return;
        }
        self.hub.testing = true;
        self.hub.calculation = None;
        let epoch = self.hub.epoch;
        let exe = self.library.lazer.clone();
        cx.spawn(async move |view, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    crate::performance::self_test(exe.as_deref()).map_err(|e| format!("{e:#}"))
                })
                .await;
            let _ = view.update(cx, |s, cx| {
                if s.hub.epoch == epoch {
                    s.hub.calculation = Some(result);
                    s.hub.testing = false;
                    cx.notify()
                }
            });
        })
        .detach();
        cx.notify()
    }

    pub fn refresh_cache(&mut self, action: Option<(Clean, SystemTime)>, cx: &mut Context<Self>) {
        if self.hub.cache_busy {
            return;
        }
        self.hub.cache_busy = true;
        self.hub.cache_status = None;
        let store = Store::for_library(
            &self.hub.cache_root,
            &self.library,
            self.bulk.path.as_deref(),
        );
        let old = self.hub.inventory.clone();
        let retention = self.library.settings.retention;
        cx.spawn(async move |view, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let summary = if let Some((action, now)) = action {
                        Some(store.clean(&old, action, now)?)
                    } else {
                        let state = store.scan()?;
                        let now = SystemTime::now();
                        let policy = Clean::Policy(retention);
                        if !retention.automatic || state.estimate(policy, now).files == 0 {
                            return Ok::<_, anyhow::Error>((state, None));
                        }
                        Some(store.clean(&state, policy, now)?)
                    };
                    Ok((store.scan()?, summary))
                })
                .await;
            let _ = view.update(cx, |s, cx| {
                s.hub.cache_busy = false;
                match result {
                    Ok((inventory, report)) => {
                        s.hub.inventory = Arc::new(inventory);
                        if let Some(report) = report {
                            s.hub.cache_status = Some(format!(
                                "清理 {} 个文件 · 释放 {} · 跳过 {} 个",
                                report.removed.files,
                                crate::cache::size(report.removed.bytes),
                                report.skipped
                            ));
                            if !report.art.is_empty() {
                                s.preview.release_replay_images(cx);
                                s.images.clear(cx);
                                if s.dashboard
                                    .avatar
                                    .as_ref()
                                    .is_some_and(|p| report.art.contains(p))
                                {
                                    s.dashboard.avatar = None
                                }
                            }
                        }
                    }
                    Err(e) => s.hub.cache_status = Some(format!("缓存操作失败，{e:#}")),
                }
                cx.notify()
            });
        })
        .detach();
        cx.notify()
    }
    pub fn confirm(&mut self, what: Confirm, cx: &mut Context<Self>) {
        self.hub.confirmed = Some(what);
        cx.notify()
    }
    pub fn submit_confirmation(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        w.focus(&self.focus, cx);
        match self.hub.confirmed.take() {
            Some(Confirm::Clean(action, now)) => self.refresh_cache(Some((action, now)), cx),
            Some(Confirm::Reset(section)) => self.restore_section(section, w, cx),
            Some(Confirm::Forget) => self.change_key(false, w, cx),
            Some(Confirm::RemoveMaps) => self.change_library(false, cx),
            Some(Confirm::UndoMaps) => self.change_library(true, cx),
            None => {}
        }
        cx.notify()
    }

    pub fn change_key(&mut self, save: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.hub.key_busy || self.bulk.scan.is_some() {
            self.message("请等待当前检查结束", cx);
            return;
        }
        let vault = self.library.catalog.vault;
        let operation = if save {
            let creds = match batch::Credentials::new(
                &self.hub.client_id.read(cx).value(),
                &self.hub.key_input.read(cx).value(),
            ) {
                Ok(c) => c,
                Err(err) => {
                    self.message(err.to_string(), cx);
                    return;
                }
            };
            Some(cx.write_credentials(
                batch::KEY_TARGET,
                &creds.id.to_string(),
                creds.secret.as_bytes(),
            ))
        } else if vault {
            Some(cx.delete_credentials(batch::KEY_TARGET))
        } else {
            None
        };
        self.hub.key_busy = true;
        self.hub.client_id = cx.new(|cx| InputState::new(w, cx).placeholder("Client ID"));
        self.hub.key_input = cx.new(|cx| {
            InputState::new(w, cx)
                .masked(true)
                .placeholder("Client Secret")
        });
        w.focus(&self.focus, cx);
        cx.spawn(async move |view, cx| {
            let success = match operation {
                Some(task) => task.await.is_ok(),
                None => true,
            };
            let _ = view.update(cx, |s, cx| {
                s.hub.key_busy = false;
                if success {
                    s.library.catalog.vault = save;
                    s.library.catalog.config = None;
                    s.library.catalog.ignore_config = !save;
                    s.library.catalog.inspect_config();
                    s.configure_account(cx);
                    s.bulk.summary = None;
                    s.hub.key_status = Some(
                        if save {
                            "已保存到系统凭据管理器"
                        } else if vault {
                            "已从凭据管理器移除"
                        } else {
                            "已解除关联，原文件保留"
                        }
                        .to_string(),
                    );
                    s.save(cx);
                } else {
                    s.hub.key_status = Some("凭据管理器操作失败，请检查系统权限".into())
                }
                cx.notify()
            });
        })
        .detach();
        cx.notify()
    }
    pub fn verify_key(&mut self, cx: &mut Context<Self>) {
        if self.hub.key_busy || self.bulk.scan.is_some() {
            return;
        }
        self.hub.key_busy = true;
        self.hub.key_status = None;
        let settings = self.library.settings.network.clone();
        let mut options = self.library.catalog.clone();
        let vault = options
            .vault
            .then(|| cx.read_credentials(batch::KEY_TARGET));
        cx.spawn(async move |view, cx| {
            if let Some(task) = vault {
                options.supplied = task
                    .await
                    .ok()
                    .flatten()
                    .and_then(batch::Credentials::from_vault)
            }
            let result = cx
                .background_executor()
                .spawn(async move { batch::test_key(&options, &settings) })
                .await;
            let _ = view.update(cx, |s, cx| {
                s.hub.key_status = Some(match result {
                    Ok(_) => "验证通过，官网已返回谱面".into(),
                    Err(e) => format!("{e:#}"),
                });
                s.hub.key_busy = false;
                cx.notify()
            });
        })
        .detach();
        cx.notify()
    }

    pub fn assign_shortcut(&mut self, which: Binding, key: &str, cx: &mut Context<Self>) {
        match which {
            Binding::Shortcut(i) if self.library.settings.can_assign(i, key) => {
                self.library.settings.shortcuts[i] = key.to_owned()
            }
            Binding::Tap(i) if self.library.tapping.assign(i, key) => self.tap.reset(),
            _ => {
                self.message("按键无效或已被占用，请换一个键", cx);
                return;
            }
        }
        self.hub.binding = None;
        self.save(cx);
        cx.notify()
    }
    pub fn set_login(&mut self, on: bool, cx: &mut Context<Self>) {
        match crate::platform::set_login(on) {
            Ok(()) => self.hub.login = on,
            Err(e) => self.message(format!("无法修改登录启动，{e}"), cx),
        }
        cx.notify()
    }
    pub fn account_changed(&mut self, cx: &mut Context<Self>) {
        self.invalidate_profile();
        self.save(cx);
        cx.notify()
    }
    fn restore_section(&mut self, section: Section, w: &mut Window, cx: &mut Context<Self>) {
        if self.bulk.scan.is_some() && matches!(section, Section::Downloads | Section::Lazer) {
            self.message("请先结束批量检查", cx);
            return;
        }
        let defaults = Preferences::default();
        let prefs = &mut self.library.settings;
        match section {
            Section::General => {
                prefs.animations = true;
                prefs.scroll = defaults.scroll;
                prefs.playback_display = defaults.playback_display;
                prefs.start = 0;
                prefs.palette = 0;
                prefs.accent = 0;
                prefs.tray = false;
                if self.hub.login {
                    self.set_login(false, cx)
                }
            }
            Section::Lazer => {
                self.library.lazer = crate::preferences::environment::default_client();
                self.library.data_dir = None;
                self.bulk.summary = None;
                self.bulk.editing_directory = false;
                self.refresh_index(cx)
            }
            Section::Downloads => {
                prefs.retries = defaults.retries;
                prefs.notify = true;
                prefs.direct_first = false;
                prefs.speed_mib = 0;
                prefs.skip_installed = true;
                self.library.concurrency = 4;
                self.library.fallback = true;
                self.library.kind = Package::Full;
                self.bulk.kind = Package::Full;
                self.library.dir = Library::default().dir;
                self.library.set_auto_import(false);
                self.bulk.summary = None;
                self.pump(cx)
            }
            Section::Network => {
                self.hub.edit_proxy = false;
                self.hub
                    .proxy_input
                    .update(cx, |input, cx| input.set_value("", w, cx));
                self.apply_network(Default::default(), cx);
            }
            Section::Account => {
                prefs.live = true;
                prefs.refresh_ms = defaults.refresh_ms;
                prefs.recent = 100;
                prefs.passed_only = false;
                prefs.engine = defaults.engine;
                prefs.fc = true;
                prefs.ss = true;
                self.library.profile = Default::default();
                self.dashboard
                    .input
                    .update(cx, |v, cx| v.set_value("", w, cx));
                self.invalidate_profile();
            }
            Section::Storage => {
                prefs.retention = defaults.retention;
                prefs.image_mib = defaults.image_mib;
                prefs.trim_hidden = defaults.trim_hidden;
                self.images.trim(prefs.image_mib, cx);
            }
            Section::Shortcuts => {
                prefs.shortcuts = DEFAULT_KEYS.map(String::from);
                self.library.tapping.keys = crate::tapping::Preferences::default().keys;
                self.tap.reset();
                self.hub.binding = None;
            }
            Section::About => return,
        }
        self.save(cx);
        self.message("已恢复本页默认设置", cx)
    }
    pub(crate) fn profile_search_visible(&self) -> bool {
        self.tab == Tab::Profile
            && !self.preview.is_open()
            && self.cards.is_none()
            && !self.planner_open()
    }

    /// 标题栏和搜索快捷键共用同一处路由，避免键盘焦点落到隐藏的输入框。
    pub(crate) fn search_field(&self) -> &Entity<InputState> {
        match self.tab {
            Tab::Favorites => &self.favorite_search,
            Tab::Downloads => &self.queue_search,
            Tab::Cleanup => &self.cleanup.search,
            Tab::Practice => &self.practice.search,
            Tab::Movies => &self.footage.search,
            Tab::Music
                if !self.music.immersive
                    && self.music.shelf() == crate::music::library::Shelf::Copies =>
            {
                &self.music.organizer.copy_search
            }
            Tab::Music => &self.music.search,
            Tab::Profile if self.profile_search_visible() => &self.dashboard.input,
            _ => &self.search,
        }
    }

    pub(super) fn nav_key(&mut self, key: &str, win: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(i) = self.library.settings.shortcuts[..NAV_KEYS]
            .iter()
            .position(|k| k == key)
        else {
            return false;
        };
        if self.tab == Tab::Music && self.music.immersive {
            self.immersive_mode(false, win, cx);
        }
        if i == 0 {
            if self.expanded_playback(cx) {
                self.player_command(super::PlaybackCommand::Layout, win, cx);
            }
            self.search_field().update(cx, |s, cx| s.focus(win, cx))
        } else {
            win.focus(&self.focus, cx);
            if i <= Tab::PAGES.len() {
                self.navigate(Tab::PAGES[i - 1], cx)
            } else if self.tab == Tab::Settings {
                self.leave_settings(cx)
            } else {
                self.settings_page(self.hub.section, cx)
            }
        }
        true
    }
}
