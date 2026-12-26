//! 保存请求由窗口合并，序列化和磁盘写入由单个工作线程顺序完成。
//! 只有正常关闭窗口时才等待最后一次写入，避免旧快照晚到覆盖新配置。

use super::{Event, Studio};
use crate::download::{Library, library_path};
use anyhow::{Result, anyhow};
use async_channel::Sender;
use gpui_kit::Context;
use std::{
    thread,
    time::{Duration, Instant},
};

struct Writer {
    tx: Sender<(u64, Library)>,
    thread: thread::JoinHandle<Result<()>>,
}

impl Writer {
    fn start(
        mut write: impl FnMut(&Library) -> Result<()> + Send + 'static,
        events: Sender<Event>,
    ) -> Result<Self> {
        let (tx, rx) = async_channel::bounded::<(u64, Library)>(1);
        let thread = thread::Builder::new()
            .name("library-save".into())
            .spawn(move || {
                let mut last = Ok(());
                // close 后仍会取出最后一份排队的快照，直到队列清空才结束循环。
                while let Ok((revision, snapshot)) = rx.recv_blocking() {
                    last = write(&snapshot);
                    if let Err(error) = &last {
                        let _ = events.try_send(Event::SaveFailed(revision, format!("{error:#}")));
                    }
                }
                last
            })?;
        Ok(Self { tx, thread })
    }

    fn submit(&self, revision: u64, library: &Library) -> Result<()> {
        // 快照包含全部状态，慢磁盘下只保留最新的等待项。正在写入的文件不受影响。
        self.tx
            .force_send((revision, library.snapshot()))
            .map_err(|_| anyhow!("保存线程已退出"))?;
        Ok(())
    }

    fn finish(self) -> Result<()> {
        self.tx.close();
        self.thread
            .join()
            .map_err(|_| anyhow!("保存线程异常退出"))?
    }
}

pub(super) struct Persistence {
    pub(super) enabled: bool,
    scheduled: bool,
    dirty: bool,
    revision: u64,
    last_save: Instant,
    writer: Option<Writer>,
}

impl Persistence {
    pub fn new(enabled: bool) -> Self {
        Self {
            enabled,
            scheduled: false,
            dirty: false,
            revision: 0,
            last_save: Instant::now(),
            writer: None,
        }
    }

    // 只在第一条修改到达时启动定时器。连续操作不会无限推迟实际写入。
    pub(super) fn request(&mut self, immediate: bool) -> bool {
        if !self.enabled {
            return false;
        }
        self.dirty = true;
        if self.scheduled || (!immediate && self.last_save.elapsed() < Duration::from_secs(4)) {
            return false;
        }
        self.scheduled = true;
        true
    }

    fn submit(&mut self, library: &Library, events: &Sender<Event>) -> Result<()> {
        self.scheduled = false;
        if !self.dirty {
            return Ok(());
        }
        let writer = match &mut self.writer {
            Some(writer) => writer,
            None => self.writer.insert(Writer::start(
                |lib| lib.save_to(&library_path()),
                events.clone(),
            )?),
        };
        self.revision += 1;
        writer.submit(self.revision, library)?;
        self.last_save = Instant::now();
        self.dirty = false;
        Ok(())
    }

    pub fn failed(&mut self, revision: u64) -> bool {
        if revision != self.revision {
            return false;
        }
        self.dirty = true;
        true
    }

    pub fn finish(&mut self, library: &Library, events: &Sender<Event>) -> Result<()> {
        let submitted = self.submit(library, events);
        if let Some(writer) = self.writer.take() {
            writer.finish()?;
        }
        submitted
    }
}

impl Studio {
    pub fn save(&mut self, cx: &mut Context<Self>) {
        self.schedule_save(true, cx);
    }

    /// 大队列频繁完成任务时限制快照频率。首批和收尾仍优先保存。
    pub(super) fn save_queue(&mut self, boundary: bool, cx: &mut Context<Self>) {
        self.schedule_save(boundary || self.library.jobs.len() < 128, cx);
    }

    fn schedule_save(&mut self, immediate: bool, cx: &mut Context<Self>) {
        if !self.persistence.request(immediate) {
            return;
        }
        cx.spawn(async move |view, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(120))
                .await;
            let _ = view.update(cx, |s, cx| {
                if let Err(e) = s.persistence.submit(&s.library, &s.tx) {
                    s.message(format!("保存记录失败：{e}"), cx);
                }
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::Set;
    use std::sync::mpsc;

    #[test]
    fn slow_writer_keeps_only_the_latest_waiting_snapshot() -> Result<()> {
        let (events, _) = async_channel::unbounded();
        let (entered, started) = mpsc::channel();
        let (release, gate) = mpsc::channel();
        let (saved, values) = mpsc::channel();
        let worker = Writer::start(
            move |lib| {
                if lib.concurrency == 1 {
                    entered.send(()).unwrap();
                    gate.recv_timeout(Duration::from_secs(5)).unwrap();
                }
                saved.send(lib.concurrency).unwrap();
                Ok(())
            },
            events,
        )?;
        let mut lib = Library {
            concurrency: 1,
            ..Default::default()
        };
        worker.submit(1, &lib)?;
        started.recv_timeout(Duration::from_secs(5))?;
        for i in 2..=5 {
            lib.concurrency = i;
            worker.submit(i as u64, &lib)?;
        }
        release.send(())?;
        worker.finish()?;
        assert_eq!(values.iter().collect::<Vec<_>>(), [1, 5]);
        Ok(())
    }

    #[test]
    fn close_flushes_unscheduled_changes_and_preserves_json_format() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("library.json");
        let out = path.clone();
        let (tx, _) = async_channel::unbounded();
        let mut state = Persistence::new(true);
        state.writer = Some(Writer::start(move |lib| lib.save_to(&out), tx.clone())?);
        let mut library = Library::default();
        library.enqueue([Set::from_id(42)], false);
        assert!(state.request(true));
        assert!(!state.request(true));
        state.submit(&library, &tx)?;
        library.settings.animations = !library.settings.animations;
        library.enqueue([Set::from_id(87)], false);
        assert!(!state.request(false));
        state.finish(&library, &tx)?;
        let actual: serde_json::Value = serde_json::from_reader(std::fs::File::open(path)?)?;
        assert_eq!(actual, serde_json::to_value(&library)?);
        Ok(())
    }

    #[test]
    fn read_only_never_writes_and_stale_errors_do_not_overwrite_newer_results() -> Result<()> {
        let (tx, rx) = async_channel::unbounded();
        let mut state = Persistence::new(false);
        assert!(!state.request(true));
        assert!(!state.dirty);
        let mut state = Persistence::new(true);
        state.writer = Some(Writer::start(|_| Err(anyhow!("disk full")), tx.clone())?);
        let lib = Library::default();
        state.request(true);
        state.submit(&lib, &tx)?;
        let Event::SaveFailed(old, error) = rx.recv_blocking()? else {
            panic!("missing failure")
        };
        assert_eq!(error, "disk full");
        state.request(true);
        state.submit(&lib, &tx)?;
        assert!(!state.failed(old));
        assert!(!state.dirty);
        assert!(state.finish(&lib, &tx).is_err());
        Ok(())
    }
}
