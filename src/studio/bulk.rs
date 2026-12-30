//! 批量下载的界面状态。后台扫描分批交回谱面集，前台负责入队、补充下载槽位和核对导入。

use super::*;
use crate::{
    batch::{Counts, Report, Request, Scan},
    download::import::ImportState,
    lazer::{Index, Location},
};
use gpui_kit::component::{
    calendar::Date,
    date_picker::{DatePickerEvent, DatePickerState},
};
use std::collections::HashSet;

pub struct Bulk {
    pub date: Entity<DatePickerState>,
    pub directory_input: Entity<InputState>,
    pub editing_directory: bool,
    pub manual: bool,
    pub kind: Package,
    pub path: Option<PathBuf>,
    // 是否正在检查由索引与错误共同决定，不通过界面文字判断。
    pub(super) library_error: Option<SharedString>,
    // 索引和批量扫描共享只读快照，绘制卡片时不加锁，也不打开曲库。
    pub(super) installed: Option<Arc<HashSet<u32>>>,
    pub summary: Option<String>,
    pub checkpoint: Option<String>,
    added: usize,
    pub scan: Option<Arc<AtomicBool>>,
    pub index: Index,
    import_watch: Option<Task<()>>,
    epoch: u64,
    scan_id: u64,
}

impl Bulk {
    pub(super) fn new(library: &Library, window: &mut Window, cx: &mut Context<Studio>) -> Self {
        let date = cx.new(|cx| {
            let mut picker = DatePickerState::new(window, cx).date_format("%Y-%m-%d");
            picker.set_date(Date::Single(library.catalog.date.parse().ok()), window, cx);
            picker
        });
        let directory_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("粘贴 lazer 数据目录，回车保存"));
        cx.subscribe_in(
            &directory_input,
            window,
            |s, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    s.apply_directory(window, cx);
                }
            },
        )
        .detach();
        cx.subscribe(&date, |s, _, event: &DatePickerEvent, cx| {
            let DatePickerEvent::Change(date) = event;
            if let Date::Single(Some(day)) = date.date() {
                s.library.catalog.date = day.to_string();
                s.checkpoint_status(cx);
                s.bulk.summary = None;
                s.save(cx);
                cx.notify();
            }
        })
        .detach();
        Self {
            date,
            directory_input,
            editing_directory: false,
            manual: false,
            kind: library.kind,
            path: None,
            library_error: None,
            installed: None,
            summary: None,
            checkpoint: None,
            added: 0,
            scan: None,
            index: Index::default(),
            import_watch: None,
            epoch: 0,
            scan_id: 0,
        }
    }
    pub fn count(&self) -> Option<usize> {
        self.installed.as_ref().map(|ids| ids.len())
    }

    pub fn indexing(&self) -> bool {
        self.installed.is_none() && self.library_error.is_none()
    }

    pub fn library_status(&self) -> SharedString {
        if let Some(n) = self.count() {
            format!("已识别 {n} 个谱面集").into()
        } else {
            self.library_error
                .clone()
                .unwrap_or_else(|| "正在读取曲库…".into())
        }
    }

    pub fn is_installed(&self, sid: u32) -> bool {
        self.installed
            .as_ref()
            .is_some_and(|ids| ids.contains(&sid))
    }

    pub fn stop(&mut self) {
        self.scan_id += 1;
        if let Some(cancel) = self.scan.take() {
            cancel.store(true, Ordering::Relaxed);
            self.summary = Some(format!(
                "已停止 · 已保存的分页可继续 · 本次入队 {}",
                self.added
            ));
        }
    }
}

type LibraryIndex = (PathBuf, Arc<HashSet<u32>>);

pub(super) enum BulkEvent {
    Indexed(u64, anyhow::Result<LibraryIndex>),
    Scanning(u64, Counts, Vec<Set>),
    Finished(u64, bool, anyhow::Result<Report>),
}

impl Studio {
    pub(crate) fn select_package(&mut self, kind: Package, cx: &mut Context<Self>) {
        let batch = self.tab == Tab::Downloads;
        let scanning = self.bulk.scan.is_some();
        if batch && scanning {
            self.message("检查结束后可修改本批次的下载规格", cx);
            return;
        }
        // 扫描请求和后续分批入队必须使用同一规格。单张另存不应改变正在
        // 进行的扫描，也不覆盖用户在队列中单独选择的规格。
        if !scanning && (batch || self.bulk.kind == self.library.kind) && self.bulk.kind != kind {
            self.bulk.summary = None;
            self.bulk.kind = kind;
        }
        if !batch && self.library.kind != kind {
            self.library.kind = kind;
            self.save(cx);
        }
        self.show_options = false;
        cx.notify();
    }

    pub fn apply_directory(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.bulk.editing_directory || self.bulk.scan.is_some() {
            return;
        }
        let value = self.bulk.directory_input.read(cx).value();
        let root = PathBuf::from(value.trim().trim_matches('"'));
        if !root.is_absolute() || !root.is_dir() {
            self.message("请输入已存在的绝对目录路径", cx);
            return;
        }
        self.library.data_dir = Some(root);
        self.bulk.editing_directory = false;
        self.bulk.summary = None;
        window.focus(&self.focus, cx);
        self.save(cx);
        self.refresh_index(cx);
    }
    pub(super) fn location(&self) -> Location {
        Location {
            manual: self.library.data_dir.clone(),
            exe: self.library.lazer.clone(),
        }
    }
    pub fn refresh_index(&mut self, cx: &mut Context<Self>) {
        self.remember_music(cx);
        self.music.clear_library();
        self.check_environment(cx);
        self.invalidate_profile();
        // 路径选择对话框可能在切回练习室之后才返回。立即撤销旧库的读取和待选清单，
        // 等新库实际打开后再决定是否保留当前难度定位。
        if self.tab == Tab::Practice {
            self.refresh_practice(false, cx);
        } else if self.tab == Tab::Movies {
            self.refresh_footage(cx);
        }
        self.bulk.import_watch = None;
        self.bulk.epoch += 1;
        self.bulk.installed = None;
        self.bulk.path = None;
        self.bulk.library_error = None;
        self.request_index(cx);
        cx.notify();
    }

    // On returning from lazer, check for changes without resetting the
    // current music, scores, selection, or scroll position.
    pub(super) fn request_index(&self, cx: &mut Context<Self>) {
        let (location, index, epoch, tx) = (
            self.location(),
            self.bulk.index.clone(),
            self.bulk.epoch,
            self.tx.clone(),
        );
        let previous = self.bulk.installed.clone();
        cx.background_executor()
            .spawn(async move {
                let result = location.resolve().and_then(|root| {
                    let ids = index.load(&root)?;
                    Ok((root, ids))
                });
                if let (Some(old), Ok((_, ids))) = (&previous, &result)
                    && Arc::ptr_eq(old, ids)
                {
                    return;
                }
                let _ = tx.try_send(Event::Bulk(BulkEvent::Indexed(epoch, result)));
            })
            .detach();
    }

    fn update_library_index(&mut self, (root, ids): LibraryIndex, cx: &mut Context<Self>) {
        // 切回窗口时 storage.ini 可能已由游戏改写。普通新增谱面不打断练习室。
        let moved = self.bulk.path.as_ref().is_some_and(|old| old != &root);
        // Realm 版本也会因打分而变化，只有实际的谱面集合变化才重扫音乐。
        let changed = moved
            || self
                .bulk
                .installed
                .as_ref()
                .is_some_and(|old| !Arc::ptr_eq(old, &ids) && old != &ids);
        self.bulk.path = Some(root);
        self.bulk.library_error = None;
        self.library.reconcile_imports(&ids);
        self.bulk.installed = Some(ids);
        if changed && (self.music.collection.is_some() || self.music.scanning) {
            self.scan_music(cx);
        }
        if moved && self.tab == Tab::Practice {
            self.refresh_practice(false, cx);
        } else if moved && self.tab == Tab::Movies {
            self.refresh_footage(cx);
        }
    }

    // 成功发起导入只能记为 Sent。等只读索引里出现对应的 SID，才可以标记为已入库。
    // 所有待确认批次共用一个轮询任务。这里保留 Task 句柄，替换它时旧轮询会被取消。
    pub(super) fn watch_imports(&mut self, cx: &mut Context<Self>) {
        if !self
            .library
            .jobs
            .iter()
            .any(|j| j.import == ImportState::Sent)
        {
            return;
        }
        let epoch = self.bulk.epoch;
        let index = self.bulk.index.clone();
        let location = self.location();
        self.bulk.import_watch = Some(cx.spawn(async move |view, cx| {
            for attempt in 1..=24 {
                cx.background_executor()
                    .timer(Duration::from_secs(attempt.min(5)))
                    .await;
                let (index, location) = (index.clone(), location.clone());
                let snapshot = cx
                    .background_executor()
                    .spawn(async move {
                        location.resolve().and_then(|root| {
                            let ids = index.load(&root)?;
                            Ok((root, ids))
                        })
                    })
                    .await;
                let keep_watching = view.update(cx, |s, cx| {
                    if epoch != s.bulk.epoch {
                        return false;
                    }
                    if let Ok(snapshot) = snapshot {
                        s.update_library_index(snapshot, cx);
                        cx.notify();
                    }
                    s.library.jobs.iter().any(|j| j.import == ImportState::Sent)
                });
                if !matches!(keep_watching, Ok(true)) {
                    break;
                }
            }
        }));
    }

    pub fn choose_bulk_path(&mut self, config: bool, cx: &mut Context<Self>) {
        if self.bulk.scan.is_some() {
            return;
        }
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: config,
            directories: !config,
            multiple: false,
            prompt: Some(
                if config {
                    "选择含 osu! API v2 凭据的 JSON 配置"
                } else {
                    "选择包含 client.realm 和 files 的 lazer 数据目录"
                }
                .into(),
            ),
        });
        cx.spawn(async move |view, cx| {
            if let Ok(Ok(Some(paths))) = receiver.await
                && let Some(path) = paths.into_iter().next()
            {
                let _ = view.update(cx, |s, cx| {
                    if s.bulk.scan.is_some() {
                        return;
                    }
                    if config {
                        if !path
                            .extension()
                            .is_some_and(|e| e.eq_ignore_ascii_case("json"))
                        {
                            s.message("请选择 download_config.json", cx);
                            return;
                        }
                        s.library.catalog.config = Some(path);
                        s.library.catalog.vault = false;
                        s.library.catalog.ignore_config = false;
                        s.library.catalog.inspect_config();
                        s.configure_account(cx);
                        s.hub.key_status = None;
                    } else {
                        s.library.data_dir = Some(path);
                        s.bulk.editing_directory = false;
                        s.refresh_index(cx);
                    }
                    s.bulk.summary = None;
                    s.save(cx);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn checkpoint_status(&mut self, cx: &mut Context<Self>) {
        self.bulk.checkpoint = None;
        let o = self.library.catalog.clone();
        let id = self.bulk.scan_id;
        cx.spawn(async move |view, cx| {
            let (o, note) = cx
                .background_executor()
                .spawn(async move {
                    let note = crate::batch::scan_status(&o);
                    (o, note)
                })
                .await;
            let _ = view.update(cx, |s, cx| {
                let current = &s.library.catalog;
                if id == s.bulk.scan_id
                    && s.bulk.scan.is_none()
                    && current.date == o.date
                    && current.mode == o.mode
                    && current.ranked_only == o.ranked_only
                {
                    s.bulk.checkpoint = note;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn start_scan(&mut self, download: bool, full: bool, cx: &mut Context<Self>) {
        if self.hub.key_busy {
            self.message("请等待密钥操作结束", cx);
            return;
        }
        self.library.catalog.inspect_config();
        if !self.library.catalog.configured() {
            self.official_settings_page(cx);
            return;
        }
        if self.bulk.editing_directory {
            self.message("请先保存或取消正在编辑的曲库路径", cx);
            return;
        }
        if self.bulk.scan.is_some() {
            return;
        }
        self.bulk.added = 0;
        let settings = self.library.settings.network.clone();
        self.bulk.scan_id += 1;
        if self.library.settings.skip_installed {
            self.bulk.epoch += 1;
        }
        let scan_id = self.bulk.scan_id;
        let epoch = self.bulk.epoch;
        let stop = Arc::new(AtomicBool::new(false));
        self.bulk.scan = Some(stop.clone());
        self.bulk.summary = Some("正在核对本地曲库…".into());
        let mut request = Request {
            options: self.library.catalog.clone(),
            dir: self.library.dir.clone(),
            kind: self.bulk.kind,
            queued: self
                .library
                .jobs
                .iter()
                .filter(|j| j.active())
                .map(|j| j.map.sid)
                .collect(),
        };
        let (location, index, tx) = (self.location(), self.bulk.index.clone(), self.tx.clone());
        let skip = self.library.settings.skip_installed;
        let credential = request
            .options
            .vault
            .then(|| cx.read_credentials(crate::batch::KEY_TARGET));
        cx.spawn(async move |_, _| {
            if let Some(task) = credential {
                request.options.supplied = task
                    .await
                    .ok()
                    .flatten()
                    .and_then(crate::batch::Credentials::from_vault);
            }
            thread::spawn(move || {
                let result = (|| {
                    let run = |ids: &HashSet<u32>| {
                        request.run(
                            Scan {
                                installed: ids,
                                stop: &stop,
                                full,
                                stream: download,
                                end: chrono::Utc::now().naive_utc(),
                            },
                            &settings,
                            |counts, maps| {
                                let _ = tx.try_send(Event::Bulk(BulkEvent::Scanning(
                                    scan_id, counts, maps,
                                )));
                            },
                        )
                    };
                    if !skip {
                        return run(&HashSet::new());
                    }
                    let loaded = location
                        .resolve()
                        .and_then(|root| Ok((index.load(&root)?, root)));
                    let (ids, root) = match loaded {
                        Ok(data) => data,
                        Err(e) => {
                            let _ = tx.try_send(Event::Bulk(BulkEvent::Indexed(
                                epoch,
                                Err(anyhow::anyhow!("{e:#}")),
                            )));
                            return Err(e);
                        }
                    };
                    let _ = tx.try_send(Event::Bulk(BulkEvent::Indexed(
                        epoch,
                        Ok((root, ids.clone())),
                    )));
                    run(&ids)
                })();
                let _ = tx.try_send(Event::Bulk(BulkEvent::Finished(scan_id, download, result)));
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn bulk_event(&mut self, event: BulkEvent, cx: &mut Context<Self>) {
        match event {
            BulkEvent::Indexed(epoch, result) if epoch == self.bulk.epoch => match result {
                Ok(snapshot) => {
                    self.update_library_index(snapshot, cx);
                    self.watch_imports(cx);
                    if self.bulk.scan.is_some() {
                        self.bulk.summary = Some("正在获取官方上架记录…".into());
                    }
                }
                Err(e) => {
                    self.bulk.path = None;
                    self.bulk.installed = None;
                    self.bulk.library_error = Some(format!("{e:#}").into());
                }
            },
            // scan_id 识别本轮扫描，epoch 识别当前曲库。更换曲库和重新扫描是两种独立的变化。
            BulkEvent::Scanning(id, counts, maps) if self.bulk.scan_id == id => {
                if !maps.is_empty() {
                    let added = self.library.enqueue_as(maps, true, self.bulk.kind);
                    if added > 0 {
                        self.bulk.added += added;
                        self.save_queue(self.bulk.added == added, cx);
                        self.pump(cx);
                    }
                }
                self.bulk.checkpoint = Some(counts.sync);
                self.bulk.summary = Some(if counts.note.is_empty() {
                    format!(
                        "第 {} 页 · {} · 匹配 {} 张 · 入队 {}",
                        counts.pages, counts.through, counts.found, self.bulk.added
                    )
                } else {
                    counts.note
                });
            }
            BulkEvent::Finished(id, download, result) if self.bulk.scan_id == id => {
                self.bulk.scan = None;
                if self.bulk.added > 0 {
                    self.save(cx);
                }
                self.bulk.summary = Some(match result {
                    Ok(report) => {
                        let c = report.counts;
                        let result = if download {
                            format!("已入队 {}", self.bulk.added)
                        } else {
                            format!("待下载 {}", report.missing)
                        };
                        format!(
                            "匹配 {} · lazer 已有 {} · 本地或队列 {} · {result}",
                            c.found, c.installed, c.local
                        )
                    }
                    Err(e) => format!("检查失败：{e:#}"),
                });
            }
            _ => return,
        }
        cx.notify();
    }

    pub fn enqueue_batch(&mut self, maps: Vec<Set>, cx: &mut Context<Self>) {
        if self.library.settings.skip_installed && self.bulk.count().is_none() {
            self.message("请先在设置 → osu!lazer 中核对数据目录", cx);
            return;
        }
        self.add_jobs(maps, true, cx);
    }
}

#[cfg(all(test, feature = "ui-tests"))]
mod tests {
    use super::{Arc, BulkEvent, Discovery, HashSet, Library, Set, Studio, Tab};
    use gpui_kit::{AppContext, TestAppContext, base::Root, px, size, test::TestWindowExt};

    #[gpui_kit::test]
    fn installed_badges_follow_the_active_library(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let temp = tempfile::tempdir().unwrap();
        for (width, height) in [(930., 600.), (1420., 908.)] {
            let mut view = None;
            let handle = cx.open_window(size(px(width), px(height)), |window, cx| {
                let mut lib = Library {
                    data_dir: Some(temp.path().join("unavailable")),
                    dir: temp.path().join("downloads"),
                    ..Default::default()
                };
                lib.catalog.ignore_config = true;
                lib.settings.skip_installed = false;
                lib.settings.animations = false;
                let mut first = Set::from_id(1234567);
                first.approved = -2; // Longest status label, next to the new badge.
                let second = Set::from_id(7654321);
                lib.enqueue([second.clone()], false);
                lib.jobs[0].status = crate::download::Status::Done;
                let content = cx.new(|cx| {
                    let mut s = Studio::from_library(window, cx, Ok(lib), false);
                    s.library.settings.onboarded = true;
                    s.images.hidden = true; // Do not fetch covers in this test.
                    s.tab = Tab::Discover;
                    s.feed = Discovery::default();
                    s.feed.items = vec![first.clone(), second];
                    s.inspector_mut(Tab::Discover).selected = Some(first);
                    s.bulk.epoch += 1;
                    s
                });
                view = Some(content.clone());
                Root::new(content, window, cx)
            });
            let view = view.unwrap();
            cx.update_window(handle.into(), |_, window, cx| {
                let first = ("card-installed", 1234567usize);
                let second = ("card-installed", 7654321usize);
                let detail = ("detail-installed", 1234567usize);
                window.render_frame(cx);
                assert!(window.try_find(first).is_none() && window.try_find(second).is_none());
                let snapshot = |sid| (temp.path().to_owned(), Arc::new(HashSet::from([sid])));
                view.update(cx, |s, cx| {
                    s.bulk_event(BulkEvent::Indexed(s.bulk.epoch, Ok(snapshot(1234567))), cx);
                });
                window.render_frame(cx);
                let badge = window.find(first);
                assert!(badge.visible() && window.find(detail).visible());
                assert!(
                    badge.bounds().right()
                        <= window.find(("card-sample", 1234567usize)).bounds().left()
                );
                assert!(window.try_find(second).is_none());
                view.update(cx, |s, cx| {
                    s.selecting = true;
                    s.bulk.epoch += 1;
                    s.bulk_event(BulkEvent::Indexed(s.bulk.epoch, Ok(snapshot(7654321))), cx);
                    s.bulk_event(
                        BulkEvent::Indexed(s.bulk.epoch - 1, Ok(snapshot(1234567))),
                        cx,
                    );
                });
                window.render_frame(cx);
                assert!(window.try_find(first).is_none() && window.try_find(detail).is_none());
                assert!(window.find(second).visible());
                view.update(cx, |s, cx| {
                    s.bulk_event(
                        BulkEvent::Indexed(s.bulk.epoch, Err(anyhow::anyhow!("offline"))),
                        cx,
                    );
                });
                window.render_frame(cx);
                assert!(window.try_find(second).is_none());
                window.remove_window();
            })
            .unwrap();
        }
    }
}
