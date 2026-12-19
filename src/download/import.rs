use super::{Job, Library, Status, batch_len};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};

// Allow long date-based queues to make progress without starting the launcher
// once per beatmap. A single download or the end of a queue flushes early.
const GROUP_SIZE: usize = 50;
const MISSING_PACKAGE: &str = "文件已移动或删除";

#[derive(Clone, Debug, Default, PartialEq)]
pub enum ImportState {
    #[default]
    Idle,
    Pending,
    Sending,
    Sent,
    Checking,
    InLibrary,
    Failed(String),
}

#[derive(Clone, Copy)]
pub enum ImportRequest {
    Pending,
    One(usize),
    All,
}

pub struct ImportBatch {
    exe: Option<PathBuf>,
    paths: Vec<PathBuf>,
}

pub type ImportResults = HashMap<PathBuf, Result<(), String>>;

impl Job {
    // lazer may remove the source archive after import. This also recovers
    // entries that older versions marked as missing without checking the SID.
    pub(crate) fn check_download_on_load(&mut self) {
        if self.status == Status::Done
            || matches!(&self.status, Status::Failed(reason) if reason == MISSING_PACKAGE)
        {
            self.status = Status::Done;
            if !self.path.is_file() {
                self.import = ImportState::Checking;
            }
        }
    }

    pub fn has_package(&self) -> bool {
        self.status == Status::Done
            && !matches!(self.import, ImportState::Checking | ImportState::InLibrary)
    }

    pub fn importing(&self) -> bool {
        matches!(self.import, ImportState::Pending | ImportState::Sending)
    }
}

impl Library {
    pub fn reconcile_imports(&mut self, installed: &HashSet<u32>) {
        for job in &mut self.jobs {
            let present = || installed.contains(&job.map.sid);
            match &job.import {
                ImportState::Checking if !present() => {
                    job.status = Status::Failed(MISSING_PACKAGE.into());
                    job.import = ImportState::Idle;
                }
                ImportState::Checking => job.import = ImportState::InLibrary,
                ImportState::Sent if present() && !job.path.is_file() => {
                    job.import = ImportState::InLibrary;
                }
                ImportState::Idle
                    if matches!(&job.status, Status::Failed(e) if e == MISSING_PACKAGE)
                        && present() =>
                {
                    job.status = Status::Done;
                    job.import = ImportState::InLibrary;
                }
                _ => {}
            }
        }
    }

    pub fn set_auto_import(&mut self, enabled: bool) {
        self.auto_import = enabled;
        if !enabled {
            for job in &mut self.jobs {
                if job.import == ImportState::Pending {
                    job.import = ImportState::Idle;
                }
            }
        }
    }

    pub fn auto_import_due(&self, paused: bool) -> bool {
        if !self.auto_import {
            return false;
        }
        let mut busy = false;
        let mut single = false;
        let mut count = 0;
        for job in &self.jobs {
            if job.import == ImportState::Sending {
                return false;
            }
            busy |= job.status == Status::Running || (!paused && job.status == Status::Queued);
            if job.import == ImportState::Pending {
                single |= !job.check_lazer;
                count += 1;
            }
        }
        count > 0 && (single || !busy || count >= GROUP_SIZE)
    }

    pub fn take_import(&mut self, request: ImportRequest) -> Option<ImportBatch> {
        if matches!(request, ImportRequest::Pending) && !self.auto_import {
            return None;
        }
        let mut paths = Vec::new();
        let mut seen = HashSet::new();
        for (i, job) in self.jobs.iter_mut().enumerate().rev() {
            if !job.has_package() || job.import == ImportState::Sending {
                continue;
            }
            match request {
                ImportRequest::Pending if job.import != ImportState::Pending => continue,
                ImportRequest::One(index) if index != i => continue,
                _ => {}
            }
            // Match the manual batch action: send just one package per set.
            if seen.insert(job.map.sid) {
                job.import = ImportState::Sending;
                paths.push(job.path.clone());
            } else if job.import == ImportState::Pending {
                job.import = ImportState::Idle;
            }
        }
        (!paths.is_empty()).then(|| ImportBatch {
            exe: self.lazer.clone(),
            paths,
        })
    }

    pub fn finish_import(&mut self, mut results: ImportResults) -> String {
        let mut sent = 0;
        let mut failures = 0;
        let mut error = String::new();
        for job in &mut self.jobs {
            if job.import != ImportState::Sending {
                continue;
            }
            if let Some(result) = results.remove(&job.path) {
                job.import = match result {
                    Ok(()) => {
                        sent += 1;
                        ImportState::Sent
                    }
                    Err(reason) => {
                        failures += 1;
                        error.clone_from(&reason);
                        ImportState::Failed(reason)
                    }
                };
            }
        }
        match (sent, failures) {
            (_, 0) => format!("已将 {sent} 张谱面交给 osu!lazer 导入"),
            (0, _) => format!("导入失败，{error}"),
            _ => format!("已提交 {sent} 张谱面，另有 {failures} 张导入失败，可在队列中重试"),
        }
    }
}

impl ImportBatch {
    pub fn send(self) -> ImportResults {
        self.send_with(crate::platform::launch)
    }

    fn send_with(
        self,
        mut launch: impl FnMut(&Path, &[PathBuf]) -> std::io::Result<()>,
    ) -> ImportResults {
        let mut results = ImportResults::new();
        let Some(exe) = self.exe.filter(|p| crate::platform::valid_client(p)) else {
            for path in self.paths {
                results.insert(path, Err(crate::platform::CLIENT_HINT.into()));
            }
            return results;
        };

        // One missing file must not block the other completed jobs.
        let mut files = Vec::new();
        for path in self.paths {
            if path.is_absolute() && path.extension().is_some_and(|e| e == "osz") && path.is_file()
            {
                files.push(path);
            } else {
                results.insert(path, Err("谱面文件已移动或删除".into()));
            }
        }
        let mut remaining = files.as_slice();
        while !remaining.is_empty() {
            let (count, result) = match batch_len(remaining) {
                Ok(n) => (
                    n,
                    launch(&exe, &remaining[..n]).map_err(|e| format!("无法启动 osu!lazer，{e}")),
                ),
                Err(e) => (1, Err(e.to_string())),
            };
            for path in &remaining[..count] {
                results.insert(path.clone(), result.clone());
            }
            remaining = &remaining[count..];
        }
        results
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{api::Set, download::Receipt};
    use std::fs;

    fn complete(job: &mut Job, enabled: bool) {
        job.status = Status::Running;
        job.finish(
            Ok(Some(Receipt {
                bytes: 42,
                title: "Test".into(),
                artist: "Artist".into(),
                creator: "Mapper".into(),
            })),
            enabled,
        );
    }

    #[test]
    fn setting_defaults_off_and_restoring_history_never_starts_lazer() {
        let mut lib: Library = serde_json::from_str("{}").unwrap();
        assert!(!lib.auto_import);
        lib.enqueue([Set::from_id(1), Set::from_id(2)], false);
        complete(&mut lib.jobs[0], lib.auto_import);
        lib.set_auto_import(true);
        assert!(!lib.auto_import_due(false));
        complete(&mut lib.jobs[1], lib.auto_import);
        let saved = serde_json::to_string(&lib).unwrap();
        let mut restored: Library = serde_json::from_str(&saved).unwrap();
        assert!(restored.auto_import);
        assert!(restored.take_import(ImportRequest::Pending).is_none());
        assert_eq!(
            restored
                .take_import(ImportRequest::All)
                .unwrap()
                .paths
                .len(),
            2
        );
    }

    #[test]
    fn consumed_archives_are_checked_by_sid_including_old_missing_file_errors() {
        let dir = tempfile::tempdir().unwrap();
        let mut lib = Library {
            dir: dir.path().to_owned(),
            ..Default::default()
        };
        lib.enqueue((1..=4).map(Set::from_id), true);
        for job in &mut lib.jobs {
            complete(job, false);
        }
        lib.jobs[1].status = Status::Failed(MISSING_PACKAGE.into());
        fs::write(&lib.jobs[3].path, []).unwrap();
        for job in &mut lib.jobs {
            job.check_download_on_load();
        }
        assert_eq!(lib.jobs[0].import, ImportState::Checking);
        lib.reconcile_imports(&HashSet::from([1, 2]));
        for job in &lib.jobs[..2] {
            assert_eq!(job.status, Status::Done);
            assert_eq!(job.import, ImportState::InLibrary);
            assert!(!job.has_package());
        }
        assert_eq!(lib.jobs[2].status, Status::Failed(MISSING_PACKAGE.into()));
        assert_eq!(
            lib.take_import(ImportRequest::All).unwrap().paths,
            [lib.jobs[3].path.clone()]
        );
        // The game may still have been loading when the app restarted.
        lib.reconcile_imports(&HashSet::from([1, 2, 3]));
        assert_eq!(lib.jobs[2].import, ImportState::InLibrary);
    }

    #[test]
    fn observing_a_partial_batch_does_not_confirm_the_remaining_sets() {
        let dir = tempfile::tempdir().unwrap();
        let mut lib = Library {
            dir: dir.path().to_owned(),
            auto_import: true,
            ..Default::default()
        };
        lib.enqueue([Set::from_id(11), Set::from_id(12)], true);
        for job in &mut lib.jobs {
            complete(job, true);
        }
        let batch = lib.take_import(ImportRequest::Pending).unwrap();
        lib.finish_import(batch.paths.into_iter().map(|path| (path, Ok(()))).collect());
        lib.reconcile_imports(&HashSet::from([12]));
        assert_eq!(lib.jobs[0].import, ImportState::Sent);
        assert_eq!(lib.jobs[1].import, ImportState::InLibrary);
        lib.reconcile_imports(&HashSet::from([11, 12]));
        assert!(lib.jobs.iter().all(|j| j.import == ImportState::InLibrary));
        assert!(lib.take_import(ImportRequest::All).is_none());
    }

    #[test]
    fn single_submits_immediately_and_skips_canceled_failed_and_installed_jobs() {
        let mut lib = Library::default();
        lib.set_auto_import(true);
        lib.enqueue([Set::from_id(1)], false);
        lib.enqueue((2..=6).map(Set::from_id), true);
        for job in &mut lib.jobs[..5] {
            job.status = Status::Running;
        }
        lib.jobs[1].finish(Ok(None), true);
        lib.jobs[2].finish(Err(anyhow::anyhow!("network error")), true);
        lib.jobs[3].cancel();
        lib.jobs[3].finish(Err(anyhow::anyhow!("canceled")), true);
        lib.jobs[4].cancel();
        complete(&mut lib.jobs[4], true);
        assert_eq!(lib.jobs[1].status, Status::Installed);
        assert_eq!(lib.jobs[3].status, Status::Canceled);
        complete(&mut lib.jobs[0], true);
        assert!(lib.auto_import_due(false));
        let pending = lib.take_import(ImportRequest::Pending).unwrap();
        assert_eq!(pending.paths, [lib.jobs[0].path.clone()]);
        assert!(lib.take_import(ImportRequest::Pending).is_none());
        lib.finish_import(HashMap::from([(lib.jobs[0].path.clone(), Ok(()))]));
        assert_eq!(lib.jobs[0].import, ImportState::Sent);
        assert!(!lib.auto_import_due(false));
    }

    #[test]
    fn group_at_threshold_and_flush_small_remainder_on_pause_or_completion() {
        let mut lib = Library::default();
        lib.set_auto_import(true);
        lib.enqueue((1..=GROUP_SIZE as u32 + 2).map(Set::from_id), true);
        for job in &mut lib.jobs[..GROUP_SIZE - 1] {
            complete(job, true);
        }
        assert!(!lib.auto_import_due(false));
        assert!(lib.auto_import_due(true));
        complete(&mut lib.jobs[GROUP_SIZE - 1], true);
        assert!(lib.auto_import_due(false));
        let group = lib.take_import(ImportRequest::Pending).unwrap();
        assert_eq!(group.paths.len(), GROUP_SIZE);
        complete(&mut lib.jobs[GROUP_SIZE], true);
        lib.jobs.last_mut().unwrap().cancel();
        assert!(!lib.auto_import_due(false));
        lib.finish_import(group.paths.into_iter().map(|p| (p, Ok(()))).collect());
        assert!(lib.auto_import_due(false));
        assert_eq!(
            lib.take_import(ImportRequest::Pending).unwrap().paths.len(),
            1
        );
    }

    #[test]
    fn disabling_drops_waiting_group_and_manual_action_consumes_pending_job() {
        let mut lib = Library::default();
        lib.set_auto_import(true);
        lib.enqueue((1..=3).map(Set::from_id), true);
        complete(&mut lib.jobs[0], true);
        complete(&mut lib.jobs[1], true);
        assert_eq!(
            lib.take_import(ImportRequest::One(1)).unwrap().paths.len(),
            1
        );
        lib.set_auto_import(false);
        lib.set_auto_import(true);
        assert_eq!(lib.jobs[0].import, ImportState::Idle);
        assert_eq!(lib.jobs[1].import, ImportState::Sending);
        assert!(lib.take_import(ImportRequest::Pending).is_none());
    }

    #[test]
    fn missing_launcher_or_file_does_not_lose_download_or_block_manual_retry() {
        let root = tempfile::tempdir().unwrap();
        let mut lib = Library {
            dir: root.path().join("谱面 文件"),
            lazer: None,
            auto_import: true,
            ..Default::default()
        };
        fs::create_dir(&lib.dir).unwrap();
        lib.enqueue((1..=3).map(Set::from_id), true);
        for job in &mut lib.jobs {
            complete(job, true);
        }
        let batch = lib.take_import(ImportRequest::Pending).unwrap();
        let failed = batch.send_with(|_, _| panic!("launcher not configured"));
        lib.finish_import(failed);
        assert!(
            lib.jobs
                .iter()
                .all(|j| j.status == Status::Done && matches!(j.import, ImportState::Failed(_)))
        );
        assert!(!lib.auto_import_due(false));

        let exe = root.path().join(crate::platform::CLIENT_NAME);
        fs::write(&exe, []).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&exe, fs::Permissions::from_mode(0o700)).unwrap();
        }
        lib.lazer = Some(exe.clone());
        for job in &lib.jobs[..2] {
            fs::write(&job.path, []).unwrap();
        }
        let mut calls = 0;
        let results = lib
            .take_import(ImportRequest::All)
            .unwrap()
            .send_with(|program, files| {
                calls += 1;
                assert_eq!(program, exe);
                assert_eq!(files, [lib.jobs[1].path.clone(), lib.jobs[0].path.clone()]);
                Ok(())
            });
        lib.finish_import(results);
        assert_eq!(calls, 1);
        assert_eq!(lib.jobs[0].import, ImportState::Sent);
        assert_eq!(lib.jobs[1].import, ImportState::Sent);
        assert!(matches!(lib.jobs[2].import, ImportState::Failed(_)));
    }
}

#[cfg(all(test, target_os = "linux"))]
#[test]
#[ignore = "Opt-in Linux game import. Use a disposable Linux HOME and data directory"]
fn linux_import_round_trip() -> anyhow::Result<()> {
    use crate::{
        api::{Sayo, Set},
        download::{Downloader, Package},
        lazer::{Index, Location},
    };
    use std::time::{Duration, Instant};
    let Some(sids) = std::env::var_os("OSUFUN_TEST_LINUX_IMPORT") else {
        anyhow::bail!("Set OSUFUN_TEST_LINUX_IMPORT to three comma-separated test SIDs");
    };
    let ids = sids
        .to_string_lossy()
        .split(',')
        .map(str::parse::<u32>)
        .collect::<Result<Vec<_>, _>>()?;
    assert_eq!(ids.len(), 3);
    let dir = tempfile::tempdir()?;
    let mut lib = Library {
        dir: dir.path().join("测试 downloads"),
        auto_import: true,
        ..Library::default()
    };
    let home = dirs::home_dir().unwrap();
    let data = if std::env::var_os("OSUFUN_TEST_FLATPAK").is_some() {
        lib.lazer = crate::platform::flatpak_client();
        home.join(".var/app/sh.ppy.osu/data/osu")
    } else {
        anyhow::ensure!(
            lib.lazer
                .as_deref()
                .is_some_and(|p| p.extension().is_some_and(|x| x == "AppImage")),
            "Install a test AppImage in ~/Applications first"
        );
        dirs::data_local_dir().unwrap().join("osu")
    };
    anyhow::ensure!(
        lib.lazer.as_ref().is_some_and(|p| p.starts_with(&home))
            && data.starts_with(&home)
            && !data.join("client.realm").try_exists()?
            && !data.join("storage.ini").try_exists()?,
        "Use a disposable home with a private client and an empty test library"
    );
    let loc = Location {
        exe: lib.lazer.clone(),
        manual: None,
    };
    let downloader = Downloader::new(Sayo::new()?);
    for (batch, group) in [(false, &ids[..1]), (true, &ids[1..])] {
        lib.enqueue_as(
            group.iter().copied().map(Set::from_id),
            batch,
            Package::Mini,
        );
        for job in lib
            .jobs
            .iter_mut()
            .filter(|job| group.contains(&job.map.sid))
        {
            job.status = Status::Running;
            let receipt = downloader.fetch(job, |_, _| {})?;
            job.finish(Ok(Some(receipt)), lib.auto_import);
        }
        assert!(lib.auto_import_due(false));
        let pending = lib.take_import(ImportRequest::Pending).unwrap();
        assert_eq!(pending.paths.len(), group.len());
        let results = pending.send();
        assert!(results.values().all(Result::is_ok), "{results:?}");
        lib.finish_import(results);
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            if let Ok(root) = loc.resolve()
                && root == data
                && let Ok(found) = Index::default().load(&root)
                && group.iter().all(|sid| found.contains(sid))
            {
                println!(
                    "batch={batch}, confirmed {} SIDs in client.realm",
                    group.len()
                );
                break;
            }
            anyhow::ensure!(
                Instant::now() < deadline,
                "Import was not confirmed in the test library"
            );
            std::thread::sleep(Duration::from_millis(500));
        }
    }
    Ok(())
}
