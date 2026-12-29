//! 可见页面共享一份队列统计。它完全由当前任务推导，不写入配置。
//! 对单个任务取得可变引用时先使统计失效，只有字节进度可绕过此步骤。
use super::{ImportState, Job, Library, Package, Set, Status};
use serde::{Deserialize, Serialize};
use std::{
    ops::{Deref, DerefMut},
    sync::{Arc, OnceLock, atomic::AtomicBool},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct QueueStats {
    pub active: usize,
    pub running: usize,
    pub done: usize,
    pub skipped: usize,
    pub failed: usize,
    pub retry: bool,
    pub can_import: bool,
    pub first_queued: Option<usize>,
    pub sending: bool,
    pub pending: usize,
    pub pending_single: bool,
}

impl QueueStats {
    pub fn importing(self) -> bool {
        self.pending > 0 || self.sending
    }

    fn summarize(jobs: &[Job]) -> Self {
        let mut out = Self::default();
        for (i, job) in jobs.iter().enumerate() {
            match job.status {
                Status::Done => {
                    out.done += 1;
                    out.can_import |= job.has_package() && job.import != ImportState::Sending;
                }
                Status::Installed => out.skipped += 1,
                Status::Failed(_) => {
                    out.failed += 1;
                    out.retry = true;
                }
                Status::Canceled => out.retry = true,
                Status::Queued => {
                    out.active += 1;
                    out.first_queued.get_or_insert(i);
                }
                Status::Running => {
                    out.active += 1;
                    out.running += 1;
                }
            }
            match job.import {
                ImportState::Sending => out.sending = true,
                ImportState::Pending => {
                    out.pending += 1;
                    out.pending_single |= !job.check_lazer;
                }
                _ => {}
            }
        }
        out
    }
}

// 保持原有 JSON 数组格式。对外仅暴露切片，增删仍由 Library 同步维护 SID 索引。
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct Jobs {
    rows: Vec<Job>,
    #[serde(skip)]
    stats: OnceLock<QueueStats>,
    // 只供当前会话判断列表索引是否失效。字节进度既不改状态，也不改曲名。
    #[serde(skip)]
    revision: u64,
    #[serde(skip)]
    catalog_revision: u64,
}

impl Jobs {
    pub(crate) fn revisions(&self) -> (u64, u64) {
        (self.catalog_revision, self.revision)
    }

    fn changed(&mut self) {
        self.stats.take();
        self.revision = self.revision.wrapping_add(1);
    }

    fn catalog_changed(&mut self) {
        self.changed();
        self.catalog_revision = self.revision;
    }

    pub(crate) fn stats(&self) -> QueueStats {
        *self.stats.get_or_init(|| QueueStats::summarize(&self.rows))
    }
}

impl Deref for Jobs {
    type Target = [Job];

    fn deref(&self) -> &Self::Target {
        &self.rows
    }
}

impl DerefMut for Jobs {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.changed();
        &mut self.rows
    }
}

impl<'a> IntoIterator for &'a Jobs {
    type Item = &'a Job;
    type IntoIter = std::slice::Iter<'a, Job>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<'a> IntoIterator for &'a mut Jobs {
    type Item = &'a mut Job;
    type IntoIter = std::slice::IterMut<'a, Job>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter_mut()
    }
}

impl Library {
    pub(super) fn reindex_jobs(&mut self) {
        self.job_slots = self
            .jobs
            .iter()
            .enumerate()
            .map(|(i, j)| (j.map.sid, i))
            .collect();
    }
    pub fn clear_inactive(&mut self) {
        self.jobs.catalog_changed();
        self.jobs.rows.retain(|j| j.active() || j.importing());
        self.jobs.rows.shrink_to_fit();
        self.reindex_jobs();
    }
    fn slots(&self, sid: u32) -> impl DoubleEndedIterator<Item = usize> + '_ {
        self.job_slots
            .range((sid, 0)..=(sid, usize::MAX))
            .map(|&(_, i)| i)
    }
    pub fn jobs_for(&self, sid: u32) -> impl DoubleEndedIterator<Item = &Job> {
        self.slots(sid).map(|i| &self.jobs[i])
    }
    pub fn current_job(&self, sid: u32) -> Option<&Job> {
        self.jobs_for(sid)
            .find(|job| job.kind == self.kind && job.path.parent() == Some(&self.dir))
    }
    fn transfer_index(&self, sid: u32, token: &Arc<AtomicBool>) -> Option<usize> {
        // 清理历史会改变下标，同一张谱面也可能重试。Arc::ptr_eq 比较是否指向
        // 同一次分配，即使两个任务的取消标记都为 false，也能分辨迟到的进度。
        self.slots(sid)
            .find(|&i| Arc::ptr_eq(&self.jobs[i].cancel, token))
    }

    pub fn transfer_job_mut(&mut self, sid: u32, token: &Arc<AtomicBool>) -> Option<&mut Job> {
        let i = self.transfer_index(sid, token)?;
        self.jobs.get_mut(i)
    }

    pub fn update_progress(
        &mut self,
        sid: u32,
        token: &Arc<AtomicBool>,
        bytes: u64,
        total: u64,
    ) -> bool {
        let Some(i) = self.transfer_index(sid, token) else {
            return false;
        };
        let job = &mut self.jobs.rows[i];
        if job.status != Status::Running {
            return false;
        }
        job.bytes = bytes;
        job.total = total;
        true
    }

    pub fn enqueue(&mut self, maps: impl IntoIterator<Item = Set>, check_lazer: bool) -> usize {
        self.enqueue_as(maps, check_lazer, self.kind)
    }
    pub fn enqueue_as(
        &mut self,
        maps: impl IntoIterator<Item = Set>,
        check_lazer: bool,
        kind: Package,
    ) -> usize {
        if self.job_slots.len() != self.jobs.len() {
            self.reindex_jobs();
        }
        let mut added = 0;
        for map in maps {
            let mut job = Job::new(map, kind, &self.dir);
            job.check_lazer = check_lazer;
            let existing = self
                .slots(job.map.sid)
                .find(|&i| self.jobs[i].path == job.path);
            if let Some(i) = existing {
                let old = &self.jobs[i];
                if old.active() || (old.status == Status::Done && old.path.is_file()) {
                    continue;
                }
                self.jobs[i] = job;
            } else {
                self.job_slots.insert((job.map.sid, self.jobs.len()));
                self.jobs.rows.push(job);
            }
            added += 1;
        }
        if added != 0 {
            self.jobs.catalog_changed();
        }
        added
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_reuses_stats_while_retry_and_import_recompute_them() {
        let mut library = Library::default();
        library.enqueue([Set::from_id(17), Set::from_id(25)], false);
        let initial = library.jobs.stats();
        assert_eq!((initial.first_queued, initial.active), (Some(0), 2));
        library.jobs[0].status = Status::Running;
        let token = library.jobs[0].cancel.clone();
        let stats = library.jobs.stats();
        assert_eq!((stats.first_queued, stats.running), (Some(1), 1));
        for n in 1..=100 {
            assert!(library.update_progress(17, &token, n, 100));
            assert_eq!(library.jobs.stats.get(), Some(&stats));
        }
        assert_eq!(library.jobs[0].bytes, 100);
        library.jobs[0].finish(Err(anyhow::anyhow!("offline")), false);
        assert!(!library.update_progress(17, &token, 3, 100));
        assert_eq!(library.jobs.stats().failed, 1);
        assert!(library.jobs.stats().retry);
        library.jobs[0].reset();
        library.jobs[0].status = Status::Running;
        assert!(!library.update_progress(17, &token, 3, 100));
        assert_eq!(library.jobs[0].bytes, 0);
        assert_eq!(library.jobs.stats(), stats);
        for job in &mut library.jobs {
            job.status = Status::Done;
            job.import = ImportState::Pending;
        }
        let stats = library.jobs.stats();
        assert!(stats.importing() && stats.can_import && stats.pending_single);
        assert_eq!((stats.active, stats.done, stats.pending), (0, 2, 2));
        library.set_auto_import(false);
        assert!(!library.jobs.stats().importing());
        library.clear_inactive();
        assert_eq!(library.jobs.stats(), QueueStats::default());
    }

    #[test]
    fn persisted_job_list_is_still_an_array_and_rebuilds_stats_from_its_rows() {
        let mut lib = Library::default();
        lib.enqueue([Set::from_id(13)], true);
        lib.jobs[0].status = Status::Done;
        lib.jobs[0].import = ImportState::Sending;
        assert!(lib.jobs.stats().sending);
        let json = serde_json::to_value(&lib).unwrap();
        assert_eq!(json["jobs"].as_array().unwrap().len(), 1);
        let loaded: Library = serde_json::from_value(json).unwrap();
        let stats = loaded.jobs.stats();
        assert!(stats.can_import && !stats.importing());
        assert_eq!(stats.done, 1);
    }

    #[test]
    #[ignore = "本地队列渲染统计开销对比，不下载谱面"]
    fn large_queue_redraws() {
        use std::{hint::black_box, time::Instant};
        let mut lib = Library::default();
        lib.enqueue((1..=20_000).map(Set::from_id), true);
        for job in &mut lib.jobs[..19_990] {
            job.status = Status::Done;
        }
        lib.jobs[19_990].status = Status::Running;
        let token = lib.jobs[19_990].cancel.clone();
        let expected = lib.jobs.stats();
        assert_eq!((expected.done, expected.active), (19_990, 10));
        let start = Instant::now();
        for _ in 0..600 {
            let active = black_box(&lib.jobs)
                .iter()
                .filter(|job| job.active())
                .count();
            assert_eq!(black_box(active), 10);
        }
        let before = start.elapsed();
        let start = Instant::now();
        for n in 1..=600 {
            assert!(lib.update_progress(19_991, &token, n, 600));
            assert_eq!(black_box(&lib.jobs).stats(), expected);
        }
        println!(
            "20k jobs / 600 samples: sidebar scan {before:?}, progress + cached queue stats {:?}",
            start.elapsed()
        );
    }
}
