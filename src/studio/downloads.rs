//! 下载队列的调度和结果处理。UI 只发送操作，下载线程只发送结果。
//! 可持久化的任务仍保存在 Library 中，暂停、滚动和导入线程只属于本次运行。

use super::{Event, Studio, Tab};
mod filter;
use crate::{
    api::Set,
    download::{
        Downloader, Job, Library, Receipt, Status,
        import::{ImportBatch, ImportRequest, ImportResults},
    },
    lazer::{Index, Location},
};
use async_channel::{Receiver, Sender};
pub(crate) use filter::QueueScope;
use gpui_kit::{Context, UniformListScrollHandle};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
};

pub(super) enum DownloadEvent {
    IndexFailed(u32, Arc<AtomicBool>, String),
    Progress(u32, Arc<AtomicBool>, Receiver<(u64, u64)>),
    Complete(u32, Arc<AtomicBool>, anyhow::Result<Option<Receipt>>),
    Imported(ImportResults),
}

pub(crate) enum QueueAction {
    Cancel(usize),
    Retry(usize),
    RetryAll,
    ClearFinished,
    TogglePause,
}

pub(crate) struct Downloads {
    pub scroll: UniformListScrollHandle,
    pub(crate) filter: filter::QueueFilter,
    paused: bool,
    tx: Sender<Event>,
    imports: Sender<ImportBatch>,
    importer: Option<thread::JoinHandle<()>>,
}

impl Downloads {
    pub(super) fn new(tx: Sender<Event>) -> Self {
        // 手动和自动导入共用一个线程，避免同时唤起多个客户端。
        let (imports, rx) = async_channel::unbounded::<ImportBatch>();
        let events = tx.clone();
        let importer = thread::spawn(move || {
            while let Ok(batch) = rx.recv_blocking() {
                let _ = events.try_send(Event::Download(DownloadEvent::Imported(batch.send())));
            }
        });
        Self {
            scroll: UniformListScrollHandle::new(),
            filter: Default::default(),
            paused: false,
            tx,
            imports,
            importer: Some(importer),
        }
    }

    pub fn paused(&self) -> bool {
        self.paused
    }

    pub(super) fn finish(&mut self, library: &mut Library) {
        if let Some(batch) = library.take_import(ImportRequest::Pending) {
            let _ = self.imports.try_send(batch);
        }
        self.imports.close();
        if let Some(importer) = self.importer.take() {
            let _ = importer.join();
        }
    }

    /// 返回值表示是否修改了持久化任务。暂停只影响调度，不中断进行中的传输。
    fn apply(&mut self, library: &mut Library, action: QueueAction) -> bool {
        match action {
            QueueAction::Cancel(i) => {
                let Some(job) = library.jobs.get_mut(i).filter(|j| j.active()) else {
                    return false;
                };
                job.cancel();
            }
            QueueAction::Retry(i) => {
                let Some(job) = library
                    .jobs
                    .get_mut(i)
                    .filter(|j| matches!(j.status, Status::Failed(_) | Status::Canceled))
                else {
                    return false;
                };
                job.reset();
            }
            QueueAction::RetryAll => {
                if !self.filter.retry_listed(&mut library.jobs) {
                    return false;
                }
                // 重试筛选结果时，保留手动暂停，避免同时启动列表外的等待任务。
                if !self.filter.active() {
                    self.paused = false;
                }
            }
            QueueAction::ClearFinished => library.clear_inactive(),
            QueueAction::TogglePause => {
                self.paused = !self.paused;
                return false;
            }
        }
        true
    }

    /// 只填满当前空余的槽位，收到完成事件后再次补位。
    fn pump(&self, library: &mut Library, dl: &Downloader, location: Location, index: &Index) {
        let stats = library.jobs.stats();
        let slots = library.concurrency.saturating_sub(stats.running);
        if !self.paused
            && slots > 0
            && let Some(first) = stats.first_queued
        {
            for job in library.jobs[first..]
                .iter_mut()
                .filter(|j| j.status == Status::Queued)
                .take(slots)
            {
                job.status = Status::Running;
                let (location, index) = (location.clone(), index.clone());
                // move 闭包不能借用队列中的 &mut Job。线程拿走任务快照，队列仍由 UI 修改。
                // Job 内的取消标记是 Arc，克隆后两边仍指向同一个原子变量。
                let (mut job, dl, tx) = (job.clone(), dl.clone(), self.tx.clone());
                job.fallback = library.fallback;
                let prefs = &library.settings;
                job.transfer = crate::download::Transfer {
                    direct: prefs.direct_first,
                    retries: prefs.retries,
                    speed_mib: prefs.speed_mib,
                };
                let check_installed = job.check_lazer && prefs.skip_installed;
                thread::spawn(move || transfer(job, dl, tx, check_installed, location, index));
            }
        }
        self.auto_import(library);
    }

    fn auto_import(&self, library: &mut Library) {
        if library.auto_import_due(self.paused)
            && let Some(batch) = library.take_import(ImportRequest::Pending)
        {
            let _ = self.imports.try_send(batch);
        }
    }
}

fn transfer(
    job: Job,
    dl: Downloader,
    tx: Sender<Event>,
    check_installed: bool,
    location: Location,
    index: Index,
) {
    let sid = job.map.sid;
    let emit = |event| {
        let _ = tx.try_send(Event::Download(event));
    };
    if check_installed {
        match location.resolve().and_then(|path| index.load(&path)) {
            Ok(ids) if ids.contains(&sid) => {
                emit(DownloadEvent::Complete(sid, job.cancel, Ok(None)));
                return;
            }
            Ok(_) => {}
            Err(e) => {
                emit(DownloadEvent::IndexFailed(
                    sid,
                    job.cancel,
                    format!("{e:#}"),
                ));
                return;
            }
        }
    }
    // 每个传输最多有一条待处理的进度通知。已有通知时只覆盖数值，
    // 完成和失败走独立的可靠消息路径，永远不会被下一次进度覆盖。
    let progress = super::work::Progress::new();
    let result = dl.fetch(&job, |bytes, total| {
        if let Some(latest) = progress.update((bytes, total)) {
            emit(DownloadEvent::Progress(sid, job.cancel.clone(), latest));
        }
    });
    emit(DownloadEvent::Complete(sid, job.cancel, result.map(Some)));
}

impl Studio {
    pub fn enqueue(&mut self, maps: Vec<Set>, cx: &mut Context<Self>) {
        self.add_jobs(maps, false, cx)
    }
    pub(super) fn add_jobs(&mut self, maps: Vec<Set>, check_lazer: bool, cx: &mut Context<Self>) {
        let count = if check_lazer && self.tab == Tab::Downloads {
            self.library.enqueue_as(maps, true, self.bulk.kind)
        } else {
            self.library.enqueue(maps, check_lazer)
        };
        if count == 0 {
            self.message("已在队列中或已下载", cx);
            return;
        }
        self.message(format!("已将 {count} 张谱面加入下载队列"), cx);
        self.save(cx);
        self.pump(cx);
    }

    pub fn queue_action(&mut self, action: QueueAction, cx: &mut Context<Self>) {
        if self.downloads.apply(&mut self.library, action) {
            self.save(cx);
        }
        self.pump(cx);
    }

    pub fn pump(&mut self, cx: &mut Context<Self>) {
        let location = self.location();
        self.downloads
            .pump(&mut self.library, &self.dl, location, &self.bulk.index);
        cx.notify();
    }

    pub fn send_to_lazer(&mut self, request: ImportRequest, cx: &mut Context<Self>) {
        let Some(batch) = self.library.take_import(request) else {
            self.message("暂无可导入的谱面", cx);
            return;
        };
        let _ = self.downloads.imports.try_send(batch);
        cx.notify();
    }

    pub(super) fn download_event(&mut self, event: DownloadEvent, cx: &mut Context<Self>) {
        match event {
            DownloadEvent::IndexFailed(sid, token, error) => {
                // 已取消或已重试的任务不能因为旧的曲库错误暂停整条队列。
                let Some(job) = self.library.transfer_job_mut(sid, &token) else {
                    return;
                };
                if token.load(Ordering::Relaxed) {
                    job.status = Status::Canceled;
                    self.save(cx);
                } else {
                    job.status = Status::Queued;
                    self.downloads.paused = true;
                    self.bulk.installed = None;
                    self.bulk.library_error = Some(error.into());
                    self.message("无法核对 lazer 曲库，已暂停队列，请检查数据目录", cx);
                }
                self.pump(cx);
            }
            DownloadEvent::Progress(sid, token, latest) => {
                if let Ok((n, total)) = latest.try_recv()
                    && self.library.update_progress(sid, &token, n, total)
                    && self.tab == Tab::Downloads
                {
                    cx.notify();
                }
            }
            DownloadEvent::Complete(sid, token, result) => {
                let auto_import = self.library.auto_import;
                let Some(job) = self.library.transfer_job_mut(sid, &token) else {
                    return;
                };
                job.finish(result, auto_import);
                let stats = self.library.jobs.stats();
                let finished = stats.active == 0;
                self.save_queue(finished, cx);
                self.pump(cx);
                if finished {
                    let failures = stats.failed;
                    if failures > 0 {
                        self.message(format!("队列中有 {failures} 项失败，可在下载页重试"), cx);
                    } else if self.library.settings.notify && !self.library.jobs.stats().importing()
                    {
                        self.message("下载队列已处理完毕", cx);
                    }
                }
            }
            DownloadEvent::Imported(results) => {
                let message = self.library.finish_import(results);
                self.message(message, cx);
                self.watch_imports(cx);
                self.downloads.auto_import(&mut self.library);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queue_search_reuses_matches_and_retries_only_visible_tasks() {
        let mut lib = Library::default();
        lib.enqueue(
            (1..=8000).map(|id| {
                let mut row = Set::from_id(id);
                row.artist = if id % 2 == 0 { "Skyline" } else { "Summer" }.into();
                row
            }),
            false,
        );
        let mut queue = filter::QueueFilter::default();
        lib.jobs[7].status = Status::Canceled;
        for i in [0, 1, 5, 7999] {
            lib.jobs[i].status = Status::Failed("offline".to_string());
        }
        lib.jobs[3].status = Status::Running;
        let token = lib.jobs[3].cancel.clone();
        queue.search("skyline");
        queue.select(QueueScope::Failed);
        queue.update(&lib.jobs);
        assert_eq!(queue.count(QueueScope::All), 4000);
        assert_eq!(queue.len(), 3);
        assert_eq!(queue.index(0), Some(7999));
        assert_eq!(queue.index(2), Some(1));
        let versions = lib.jobs.revisions();
        for n in 1..=300 {
            assert!(lib.update_progress(4, &token, n, 500));
            queue.update(&lib.jobs);
            assert_eq!(lib.jobs.revisions(), versions);
        }
        assert!(queue.retry_listed(&mut lib.jobs));
        queue.update(&lib.jobs);
        assert_eq!(queue.len(), 0);
        assert_eq!(queue.retry_count(), 0);
        assert_eq!(lib.jobs[7].status, Status::Canceled);
        assert!(matches!(lib.jobs[0].status, Status::Failed(_)));
        assert_eq!(lib.jobs[7999].status, Status::Queued);
        let mut replacement = Set::from_id(8);
        replacement.artist = "Summer".into();
        lib.enqueue([replacement], false);
        queue.update(&lib.jobs);
        assert_eq!(queue.count(QueueScope::All), 3999);
        lib.clear_inactive();
        queue.select(QueueScope::Active);
        queue.update(&lib.jobs);
        assert_eq!(queue.index(0), Some(7998));
    }

    #[test]
    fn queue_actions_preserve_running_jobs_and_reset_only_retryable_jobs() {
        let (tx, _rx) = async_channel::unbounded();
        let mut queue = Downloads::new(tx);
        let mut lib = Library::default();
        lib.enqueue((1..=4).map(Set::from_id), false);
        lib.jobs[0].status = Status::Running;
        lib.jobs[2].status = Status::Done;
        lib.jobs[3].status = Status::Failed("offline".into());
        let old = lib.jobs[1].cancel.clone();
        assert!(!queue.apply(&mut lib, QueueAction::TogglePause));
        assert!(queue.paused());
        assert!(!queue.apply(&mut lib, QueueAction::Retry(0)));
        assert!(queue.apply(&mut lib, QueueAction::Cancel(1)));
        assert_eq!(lib.jobs[1].status, Status::Canceled);
        assert!(queue.apply(&mut lib, QueueAction::Retry(1)));
        assert!(lib.transfer_job_mut(2, &old).is_none());
        assert!(queue.apply(&mut lib, QueueAction::RetryAll));
        assert!(!queue.paused());
        assert_eq!(lib.jobs[0].status, Status::Running);
        assert_eq!(lib.jobs[2].status, Status::Done);
        assert_eq!(lib.jobs[3].status, Status::Queued);
        assert!(queue.apply(&mut lib, QueueAction::ClearFinished));
        assert_eq!(lib.jobs.len(), 3);
        assert_eq!(lib.jobs_for(4).next().unwrap().map.sid, 4);
        queue.finish(&mut lib);
    }

    #[cfg(feature = "ui-tests")]
    #[gpui_kit::test]
    fn old_download_events_cannot_pause_or_replace_a_retry(cx: &mut gpui_kit::TestAppContext) {
        use gpui_kit::{AppContext, base::Root, px, size};
        cx.update(gpui_kit::init);
        let home = tempfile::tempdir().unwrap();
        let handle = cx.open_window(size(px(1080.), px(720.)), |window, cx| {
            let mut lib = Library {
                dir: home.path().into(),
                data_dir: Some(home.path().join("empty")),
                ..Default::default()
            };
            lib.enqueue([Set::from_id(42)], false);
            let old = lib.jobs[0].cancel.clone();
            lib.jobs[0].reset();
            lib.jobs[0].status = Status::Running;
            let view = cx.new(|cx| {
                let mut s = Studio::from_library(window, cx, Ok(lib), false);
                s.download_event(
                    DownloadEvent::IndexFailed(42, old.clone(), "offline".into()),
                    cx,
                );
                assert!(!s.downloads.paused());
                s.download_event(DownloadEvent::Complete(42, old, Ok(None)), cx);
                assert_eq!(s.library.jobs[0].status, Status::Running);
                let token = s.library.jobs[0].cancel.clone();
                s.library.jobs[0].cancel();
                s.download_event(DownloadEvent::IndexFailed(42, token, "offline".into()), cx);
                assert!(!s.downloads.paused());
                assert_eq!(s.library.jobs[0].status, Status::Canceled);
                s
            });
            Root::new(view, window, cx)
        });
        cx.update_window(handle.into(), |_, w, _| w.remove_window())
            .unwrap();
    }
}
