//! 下载任务和本地持久化。[`Library`] 是 osu!fun 自己的配置、收藏和队列，
//! 游戏已有的谱面则由 [`crate::lazer::Index`] 查询。

pub mod import;

use self::import::ImportState;
use crate::api::{Api, Set};
use crate::network::{Service, transient};
use anyhow::{Context, Result, ensure};
use rosu_map::section::{events::Events, metadata::Metadata};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    fs::{self, File},
    io::{BufReader, BufWriter, Read, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use tempfile::NamedTempFile;
use zip::ZipArchive;

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub enum Package {
    Full,
    #[default]
    NoVideo,
    Mini,
}

impl Package {
    pub const OPTIONS: [Self; 3] = [Self::Full, Self::NoVideo, Self::Mini];
    pub fn title(self) -> &'static str {
        match self {
            Self::Full => "完整包",
            Self::NoVideo => "无视频",
            Self::Mini => "Mini",
        }
    }
    fn slug(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::NoVideo => "novideo",
            Self::Mini => "mini",
        }
    }
    pub fn path(self, dir: &Path, sid: u32) -> PathBuf {
        dir.join(format!("{sid} - {}.osz", self.slug()))
    }
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub enum Status {
    Queued,
    Running,
    Done,
    Canceled,
    Installed,
    Failed(String),
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Job {
    pub map: Set,
    pub kind: Package,
    pub path: PathBuf,
    pub status: Status,
    pub bytes: u64,
    pub total: u64,
    #[serde(default)]
    pub check_lazer: bool,
    // serde(skip) 让这些字段只在本次运行中生效。重启后加载下载历史不会再次触发自动导入。
    #[serde(skip)]
    pub import: ImportState,
    #[serde(skip)]
    pub fallback: bool,
    #[serde(skip)]
    pub transfer: Transfer,
    #[serde(skip)]
    pub cancel: Arc<AtomicBool>,
}

impl Job {
    pub fn new(map: Set, kind: Package, dir: &Path) -> Self {
        Self {
            path: kind.path(dir, map.sid),
            map,
            kind,
            status: Status::Queued,
            bytes: 0,
            total: 0,
            check_lazer: false,
            import: ImportState::default(),
            fallback: false,
            transfer: Default::default(),
            cancel: Default::default(),
        }
    }
    pub fn active(&self) -> bool {
        matches!(self.status, Status::Queued | Status::Running)
    }
    pub fn reset(&mut self) {
        // 重试要分配新的 Arc。仅把原来的布尔值改回 false 会让旧线程与新任务共享身份。
        self.cancel = Default::default();
        self.import = ImportState::default();
        self.status = Status::Queued;
        self.bytes = 0;
        self.total = 0;
    }
    pub fn cancel(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        if self.status == Status::Queued {
            self.status = Status::Canceled
        }
    }

    /// `Ok(None)` 表示已在游戏曲库中，跳过下载。只有 `Ok(Some(receipt))` 产生了可导入的文件。
    pub fn finish(&mut self, result: Result<Option<Receipt>>, auto_import: bool) {
        if self.status != Status::Running {
            return;
        }
        let canceled = self.cancel.load(Ordering::Relaxed);
        self.status = match result {
            Ok(None) => Status::Installed,
            Ok(Some(receipt)) => {
                self.bytes = receipt.bytes;
                self.total = receipt.bytes;
                if self.map.artist.is_empty() && !receipt.title.is_empty() {
                    self.map.title = receipt.title;
                    self.map.artist = receipt.artist;
                    self.map.creator = receipt.creator;
                }
                // 用户点击取消时，文件可能已经落盘。保留下载成功的事实，但不再自动导入。
                if auto_import && !canceled {
                    self.import = ImportState::Pending;
                }
                Status::Done
            }
            Err(_) if canceled => Status::Canceled,
            Err(e) => Status::Failed(format!("{e:#}")),
        };
    }
}

#[derive(Serialize, Deserialize)]
#[serde(default)]
pub struct Library {
    #[serde(default = "crate::preferences::Preferences::upgraded")]
    pub settings: crate::preferences::Preferences,
    pub dir: PathBuf,
    pub lazer: Option<PathBuf>,
    pub auto_import: bool,
    pub profile: crate::profile::Preferences,
    pub tapping: crate::tapping::Preferences,
    pub kind: Package,
    pub jobs: Vec<Job>,
    // 队列只持久化 jobs。这个按 (SID, 下标) 排序的辅助索引在加载或清理历史后重建。
    // 同一 SID 可以有多个下载规格和目录，入队去重还要比较目标路径。
    #[serde(skip)]
    pub(crate) job_slots: BTreeSet<(u32, usize)>,
    pub favorites: Vec<Set>,
    pub concurrency: usize,
    pub data_dir: Option<PathBuf>,
    pub catalog: crate::batch::Options,
    pub fallback: bool,
}

fn portable() -> Option<PathBuf> {
    std::env::var_os("OSUFUN_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
}
pub fn cache_dir() -> PathBuf {
    if let Some(home) = portable() {
        return home.join("cache");
    }
    dirs::cache_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("osuFun")
        .join("cache")
}
pub(crate) fn library_path() -> PathBuf {
    if let Some(home) = portable() {
        return home.join("library.json");
    }
    dirs::config_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("osuFun")
        .join("library.json")
}
impl Default for Library {
    fn default() -> Self {
        Self {
            settings: Default::default(),
            dir: portable().map(|p| p.join("downloads")).unwrap_or_else(|| {
                dirs::download_dir()
                    .or_else(dirs::home_dir)
                    .unwrap_or_else(std::env::temp_dir)
                    .join("osuFun")
            }),
            lazer: crate::preferences::environment::default_client(),
            auto_import: false,
            profile: Default::default(),
            tapping: Default::default(),
            kind: Package::Full,
            jobs: vec![],
            job_slots: Default::default(),
            favorites: vec![],
            concurrency: 4,
            data_dir: None,
            catalog: Default::default(),
            fallback: true,
        }
    }
}
impl Library {
    pub fn load() -> Result<Self> {
        Self::load_from(&library_path())
    }
    fn load_from(path: &Path) -> Result<Self> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let mut lib: Self = serde_json::from_reader(BufReader::new(File::open(path)?))?;
        lib.reindex_jobs();
        if lib.lazer.is_none() {
            lib.lazer = crate::preferences::environment::default_client()
        }
        lib.concurrency = lib.concurrency.clamp(1, 5);
        lib.catalog.mode = lib.catalog.mode.min(3);
        lib.profile.mode = lib.profile.mode.filter(|&m| m < 4);
        lib.tapping.validate();
        lib.settings.validate();
        for job in &mut lib.jobs {
            if job.active() {
                job.status = Status::Canceled;
            }
            job.check_download_on_load();
        }
        Ok(lib)
    }

    /// 只复制需要持久化的状态。job_slots 由加载时重建，避免复制整个 BTreeSet。
    /// 显式列出字段，增加配置项时编译器会提醒我们同步更新快照。
    pub(crate) fn snapshot(&self) -> Self {
        Self {
            settings: self.settings.clone(),
            dir: self.dir.clone(),
            lazer: self.lazer.clone(),
            auto_import: self.auto_import,
            profile: self.profile.clone(),
            tapping: self.tapping.clone(),
            kind: self.kind,
            jobs: self.jobs.clone(),
            job_slots: Default::default(),
            favorites: self.favorites.clone(),
            concurrency: self.concurrency,
            data_dir: self.data_dir.clone(),
            catalog: self.catalog.clone(),
            fallback: self.fallback,
        }
    }
    pub(crate) fn save_to(&self, path: &Path) -> Result<()> {
        let dir = path.parent().unwrap();
        fs::create_dir_all(dir)?;
        // 在目标目录内写临时文件，完整序列化并刷新缓冲区后再替换原文件。
        // 中途返回错误时，临时文件随所有者释放，原有配置仍可读取。
        let mut tmp = NamedTempFile::new_in(dir)?;
        {
            let mut writer = BufWriter::new(&mut tmp);
            serde_json::to_writer(&mut writer, self)?;
            writer.flush()?;
        }
        tmp.persist(path)?;
        Ok(())
    }

    fn reindex_jobs(&mut self) {
        self.job_slots = self
            .jobs
            .iter()
            .enumerate()
            .map(|(i, j)| (j.map.sid, i))
            .collect();
    }
    pub fn clear_inactive(&mut self) {
        self.jobs.retain(|j| j.active() || j.importing());
        self.jobs.shrink_to_fit();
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
    pub fn transfer_job_mut(&mut self, sid: u32, token: &Arc<AtomicBool>) -> Option<&mut Job> {
        // 清理历史会改变下标，同一张谱面也可能重试。Arc::ptr_eq 比较是否指向
        // 同一次分配，即使两个任务的取消标记都为 false，也能分辨迟到的进度。
        let i = self
            .slots(sid)
            .find(|&i| Arc::ptr_eq(&self.jobs[i].cancel, token))?;
        self.jobs.get_mut(i)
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
                let old = &mut self.jobs[i];
                if old.active() || (old.status == Status::Done && old.path.is_file()) {
                    continue;
                }
                *old = job;
            } else {
                self.job_slots.insert((job.map.sid, self.jobs.len()));
                self.jobs.push(job);
            }
            added += 1;
        }
        added
    }
}

fn batch_len(paths: &[PathBuf]) -> Result<usize> {
    let mut length = 0;
    for (i, path) in paths.iter().enumerate() {
        length += path.to_string_lossy().encode_utf16().count() + 3;
        if length > 28_000 {
            ensure!(i > 0, "文件路径太长，无法交给 lazer");
            return Ok(i);
        }
    }
    Ok(paths.len())
}

#[derive(Debug, PartialEq)]
pub struct Receipt {
    pub bytes: u64,
    pub title: String,
    pub artist: String,
    pub creator: String,
}

#[derive(Clone, Copy, Default)]
pub struct Transfer {
    pub direct: bool,
    pub retries: u8,
    pub speed_mib: u32,
}
type Locks = HashMap<u32, Weak<Mutex<()>>>;

#[derive(Clone)]
pub struct Downloader {
    pub api: Api,
    locks: Arc<Mutex<Locks>>,
    next_slice: Arc<Mutex<Instant>>,
    #[cfg(test)]
    mock_origin: Option<String>,
}

impl Downloader {
    pub fn new(api: Api) -> Self {
        Self {
            api,
            locks: Default::default(),
            next_slice: Arc::new(Mutex::new(Instant::now())),
            #[cfg(test)]
            mock_origin: None,
        }
    }

    // Preview and downloads of different package types share a per-set lock.
    pub fn fetch(&self, job: &Job, mut progress: impl FnMut(u64, u64)) -> Result<Receipt> {
        let sid = job.map.sid;
        let lock = {
            let mut locks = self.locks.lock().unwrap();
            locks.retain(|_, v| v.strong_count() > 0);
            let lock = locks.get(&sid).and_then(Weak::upgrade).unwrap_or_default();
            locks.insert(sid, Arc::downgrade(&lock));
            lock
        };
        let _guard = lock.lock().unwrap();
        let check = || {
            ensure!(!job.cancel.load(Ordering::Relaxed), "已取消");
            Ok::<_, anyhow::Error>(())
        };
        check()?;
        if job.path.is_file() {
            let f = File::open(&job.path)?;
            return validate(&f, sid).context("目标处已有无效文件，请先移动该文件");
        }
        let dir = job.path.parent().context("无效下载路径")?;
        fs::create_dir_all(dir)?;
        for attempt in 0..=job.transfer.retries {
            if attempt > 0 {
                Self::wait(job, Duration::from_secs(1 << (attempt - 1)))?;
            }
            check()?;
            match self.try_mirrors(job, dir, &mut progress) {
                Err(e) if attempt < job.transfer.retries && transient(&e) => continue,
                result => return result,
            }
        }
        unreachable!()
    }
    fn wait(job: &Job, duration: Duration) -> Result<()> {
        let end = Instant::now() + duration;
        while let Some(left) = end.checked_duration_since(Instant::now()) {
            ensure!(!job.cancel.load(Ordering::Relaxed), "已取消");
            std::thread::sleep(left.min(Duration::from_millis(80)));
        }
        Ok(())
    }
    fn source(&self, job: &Job, direct: bool) -> reqwest::Result<reqwest::blocking::Response> {
        let sid = job.map.sid;
        #[cfg(test)]
        if let Some(base) = &self.mock_origin {
            return self
                .api
                .client()
                .get(format!("{base}/{direct}/{sid}"))
                .send()?
                .error_for_status();
        }
        let request = if direct {
            let req = self
                .api
                .client()
                .get(format!("https://osu.direct/api/d/{sid}"));
            if job.kind == Package::Full {
                req
            } else {
                req.query(&[("noVideo", "1")])
            }
        } else {
            self.api.client().get(format!(
                "https://dl.sayobot.cn/beatmaps/download/{}/{sid}",
                job.kind.slug()
            ))
        };
        request
            .timeout(Duration::from_secs(900))
            .send()
            .and_then(|r| r.error_for_status())
            .map_err(|e| e.without_url())
    }
    fn try_mirrors(
        &self,
        job: &Job,
        dir: &Path,
        progress: &mut impl FnMut(u64, u64),
    ) -> Result<Receipt> {
        let routes = self.api.routes();
        // Do not drain a large queue into failed jobs during a temporary outage.
        let primary = if job.transfer.direct {
            Service::Direct
        } else {
            Service::Download
        };
        let wait = if job.fallback {
            routes
                .wait_for(Service::Download)
                .min(routes.wait_for(Service::Direct))
        } else {
            routes.wait_for(primary)
        };
        if !wait.is_zero() {
            Self::wait(job, wait)?;
        }
        let mut error = None;
        for direct in [job.transfer.direct, !job.transfer.direct]
            .into_iter()
            .take(if job.fallback { 2 } else { 1 })
        {
            let service = if direct {
                Service::Direct
            } else {
                Service::Download
            };
            if wait.is_zero() && routes.cooling(service) {
                continue;
            }
            ensure!(!job.cancel.load(Ordering::Relaxed), "已取消");
            let start = Instant::now();
            match self.attempt(job, direct, dir, progress) {
                Ok(value) => {
                    routes.record(service, Some(start.elapsed()));
                    return Ok(value);
                }
                Err(e) => {
                    if transient(&e) {
                        routes.record(service, None);
                    } else if !e
                        .downcast_ref::<reqwest::Error>()
                        .is_some_and(|x| x.status().is_some_and(|s| s.as_u16() == 404))
                        && !e.is::<InvalidArchive>()
                    {
                        return Err(e);
                    }
                    error = Some(e.context(service.label()));
                }
            }
        }
        Err(error.unwrap_or_else(|| anyhow::anyhow!("下载源暂时不可用，请稍后重试")))
    }
    fn attempt(
        &self,
        job: &Job,
        direct: bool,
        dir: &Path,
        progress: &mut impl FnMut(u64, u64),
    ) -> Result<Receipt> {
        let sid = job.map.sid;
        let check = || {
            ensure!(!job.cancel.load(Ordering::Relaxed), "已取消");
            Ok::<_, anyhow::Error>(())
        };
        let mut tmp = NamedTempFile::new_in(dir)?;
        let mut response = self.source(job, direct)?;
        let total = response.content_length().unwrap_or(0);
        let mut n = 0u64;
        let mut buf = [0u8; 65536];
        let mut last = Instant::now();
        loop {
            check()?;
            let len = response.read(&mut buf)?;
            if len == 0 {
                break;
            }
            if job.transfer.speed_mib > 0 {
                let wait = {
                    let mut next = self.next_slice.lock().unwrap();
                    let now = Instant::now();
                    *next = (*next).max(now)
                        + Duration::from_secs_f64(
                            len as f64 / (job.transfer.speed_mib as f64 * 1048576.),
                        );
                    *next - now
                };
                Self::wait(job, wait)?;
            }
            tmp.write_all(&buf[..len])?;
            n += len as u64;
            // 每次读取都更新本地计数，只定期通知界面。最终字节数由 Receipt 交付。
            if last.elapsed() >= Duration::from_millis(100) {
                progress(n, total);
                last = Instant::now();
            }
        }
        if n == 0 || (total != 0 && total != n) {
            return Err(std::io::Error::from(std::io::ErrorKind::UnexpectedEof))
                .context("下载不完整，请重试");
        }
        tmp.flush()?;
        if direct && job.kind != Package::Full {
            check()?;
            tmp = filter_archive(tmp, job.kind, dir).context(InvalidArchive)?;
        }
        let receipt = validate(tmp.as_file(), sid).context(InvalidArchive)?;
        check()?;
        tmp.persist_noclobber(&job.path)?;
        Ok(receipt)
    }
}

#[derive(Debug)]
struct InvalidArchive;
impl std::fmt::Display for InvalidArchive {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("下载文件未通过谱面校验")
    }
}

// The backup mirror has no native Mini format. Keep charts, music, samples
// and per-difficulty backgrounds without extracting any file into the game.
fn filter_archive(source: NamedTempFile, kind: Package, dir: &Path) -> Result<NamedTempFile> {
    let mut zip = ZipArchive::new(source.as_file())?;
    let mut backgrounds = HashSet::new();
    if kind == Package::Mini {
        let charts = zip
            .file_names()
            .enumerate()
            .filter_map(|(i, name)| name.to_ascii_lowercase().ends_with(".osu").then_some(i))
            .collect::<Vec<_>>();
        ensure!(charts.len() <= 512, "压缩包内谱面过多");
        for i in charts {
            let mut bytes = Vec::new();
            zip.by_index(i)?
                .take(16 * 1024 * 1024 + 1)
                .read_to_end(&mut bytes)?;
            ensure!(bytes.len() <= 16 * 1024 * 1024, "谱面文件过大");
            let events: Events = rosu_map::from_bytes(&bytes)?;
            backgrounds.insert(events.background_file.replace('\\', "/").to_lowercase());
        }
    }
    let out = NamedTempFile::new_in(dir)?;
    let mut writer = zip::ZipWriter::new(out);
    for i in 0..zip.len() {
        let entry = zip.by_index(i)?;
        if entry.is_dir() || entry.enclosed_name().is_none() {
            continue;
        }
        let name = entry.name().replace('\\', "/").to_lowercase();
        let ext = name.rsplit('.').next().unwrap_or_default();
        let keep = if kind == Package::Mini {
            matches!(ext, "osu" | "mp3" | "ogg" | "wav" | "flac" | "m4a" | "aac")
                || backgrounds.contains(&name)
        } else {
            !matches!(
                ext,
                "mp4" | "avi" | "mkv" | "webm" | "flv" | "wmv" | "mov" | "mpeg" | "mpg" | "m4v"
            )
        };
        if keep {
            writer.raw_copy_file(entry)?;
        }
    }
    Ok(writer.finish()?)
}

fn validate(file: &File, sid: u32) -> Result<Receipt> {
    let mut zip = ZipArchive::new(file).context("服务器未返回有效的 .osz 文件")?;
    let i = zip
        .file_names()
        .position(|s| s.to_ascii_lowercase().ends_with(".osu"))
        .context("压缩包中缺少 .osu 文件")?;
    let mut chart = zip.by_index(i)?;
    ensure!(
        chart.size() > 0 && chart.size() <= 16 * 1024 * 1024,
        "谱面文件大小异常"
    );
    let mut buf = Vec::new();
    (&mut chart)
        .take(16 * 1024 * 1024 + 1)
        .read_to_end(&mut buf)?;
    ensure!(buf.len() as u64 == chart.size(), "谱面文件不完整");
    let meta: Metadata = rosu_map::from_bytes(&buf)?;
    ensure!(
        !meta.title.is_empty() || !meta.artist.is_empty(),
        "谱面缺少歌曲信息"
    );
    ensure!(
        meta.beatmap_set_id <= 0 || meta.beatmap_set_id as u32 == sid,
        "谱面集 ID 与下载请求不符"
    );
    Ok(Receipt {
        bytes: file.metadata()?.len(),
        title: meta.title,
        artist: meta.artist,
        creator: meta.creator,
    })
}

#[cfg(test)]
mod tests {
    #[test]
    #[ignore = "Local benchmark of paged enqueue and queue persistence, no downloads"]
    fn large_queue_roundtrip() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("library.json");
        let mut lib = Library {
            dir: temp.path().join("downloads"),
            ..Default::default()
        };
        let start = Instant::now();
        for page in 0..400 {
            let ids = (page * 50 + 1)..=(page * 50 + 50);
            assert_eq!(lib.enqueue(ids.map(Set::from_id), true), 50);
        }
        let enqueue = start.elapsed();
        let start = Instant::now();
        let snapshot = lib.snapshot();
        let copy = start.elapsed();
        let start = Instant::now();
        snapshot.save_to(&path)?;
        let save = start.elapsed();
        let start = Instant::now();
        let restored = Library::load_from(&path)?;
        assert_eq!(restored.jobs.len(), 20_000);
        println!(
            "20k sets, 400 pages: enqueue {enqueue:?}, snapshot {copy:?}, save {save:?}, load {:?}, {} bytes",
            start.elapsed(),
            path.metadata()?.len()
        );
        Ok(())
    }
    use super::*;
    #[test]
    fn batch_package_does_not_change_default_or_existing_jobs() {
        let mut library = Library::default();
        library.enqueue_as([Set::from_id(50)], true, Package::Mini);
        library.enqueue([Set::from_id(51)], false);
        assert_eq!(library.jobs[0].kind, Package::Mini);
        assert_eq!(library.jobs[1].kind, Package::Full);
        assert_eq!(library.kind, Package::Full);
    }
    #[test]
    fn dedup_and_retry() {
        let dir = tempfile::tempdir().unwrap();
        let mut lib = Library {
            dir: dir.path().to_owned(),
            ..Default::default()
        };
        assert_eq!(lib.enqueue([Set::from_id(1), Set::from_id(1)], true), 1);
        lib.jobs[0].cancel();
        assert_eq!(lib.enqueue([Set::from_id(1)], true), 1);
        assert!(!lib.jobs[0].cancel.load(Ordering::Relaxed));
        assert_eq!(lib.jobs.len(), 1);
        lib.kind = Package::Mini;
        assert_eq!(lib.enqueue([Set::from_id(1)], true), 1);
        assert_eq!(lib.jobs.len(), 2);
        let full = lib.jobs[0].cancel.clone();
        let mini = lib.jobs[1].cancel.clone();
        lib.jobs[0].cancel();
        lib.dir = dir.path().join("another");
        assert!(lib.current_job(1).is_none());
        assert_eq!(lib.enqueue([Set::from_id(1)], true), 1);
        lib.clear_inactive();
        assert!(lib.transfer_job_mut(1, &full).is_none());
        assert_eq!(
            lib.transfer_job_mut(1, &mini).unwrap().path,
            Package::Mini.path(dir.path(), 1)
        );
        assert_eq!(
            lib.current_job(1).unwrap().path,
            Package::Mini.path(&lib.dir, 1)
        );
        assert_eq!(lib.enqueue([Set::from_id(1)], true), 0);
    }

    #[test]
    fn reject_html_and_leave_existing_file_alone() {
        let dir = tempfile::tempdir().unwrap();
        let job = Job::new(Set::from_id(1), Package::Mini, dir.path());
        fs::write(&job.path, b"<html>").unwrap();
        let dl = Downloader::new(Api::new().unwrap());
        assert!(dl.fetch(&job, |_, _| {}).is_err());
        assert_eq!(fs::read(&job.path).unwrap(), b"<html>");
    }
    #[test]
    fn split_large_import_without_splitting_paths() {
        let paths = vec![PathBuf::from(r"C:\谱面 文件夹\873811 - mini.osz"); 1500];
        let n = batch_len(&paths).unwrap();
        assert!(n > 0 && n < paths.len());
        assert_eq!(batch_len(&paths[..n]).unwrap(), n);
        assert_eq!(batch_len(&paths[n..]).unwrap(), paths.len() - n);
    }
    #[test]
    fn single_and_batch_fall_back_even_if_the_primary_sent_an_invalid_archive() -> Result<()> {
        use std::{
            io::{BufRead, BufReader, Cursor},
            net::TcpListener,
        };
        let tmp = tempfile::tempdir()?;
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let mut dl = Downloader::new(Api::with(&crate::network::Settings {
            proxy: crate::network::ProxyMode::Direct,
            ..Default::default()
        })?);
        dl.mock_origin = Some(format!("http://{}", listener.local_addr()?));
        let worker = std::thread::spawn(move || {
            for path in ["/false/1", "/true/1", "/false/2", "/true/2", "/false/3"] {
                let (mut socket, _) = listener.accept().unwrap();
                let mut line = String::new();
                let mut reader = BufReader::new(&mut socket);
                while !line.ends_with("\r\n\r\n") {
                    assert_ne!(reader.read_line(&mut line).unwrap(), 0);
                }
                assert!(line.starts_with(&format!("GET {path} ")));
                let (status, data) = match path {
                    "/false/2" => ("200 OK", b"invalid archive".to_vec()),
                    "/false/1" | "/false/3" => ("503 Unavailable", vec![]),
                    _ => {
                        let sid = path.chars().last().unwrap();
                        let mut zip = zip::ZipWriter::new(Cursor::new(vec![]));
                        zip.start_file("map.osu", zip::write::SimpleFileOptions::default())
                            .unwrap();
                        writeln!(zip,"osu file format v14\n[Metadata]\nTitle:Test\nArtist:Artist\nBeatmapSetID:{sid}").unwrap();
                        ("200 OK", zip.finish().unwrap().into_inner())
                    }
                };
                write!(
                    socket,
                    "HTTP/1.1 {status}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",
                    data.len()
                )
                .unwrap();
                socket.write_all(&data).unwrap();
            }
        });
        for id in 1..=3 {
            if id == 3 {
                dl.api
                    .routes()
                    .record(Service::Download, Some(Duration::ZERO));
            }
            let mut job = Job::new(Set::from_id(id), Package::Full, tmp.path());
            job.check_lazer = id == 2;
            job.fallback = id != 3;
            let result = dl.fetch(&job, |_, _| {});
            assert_eq!(result.is_ok(), id != 3, "{result:?}");
            assert_eq!(job.path.is_file(), id != 3);
        }
        worker.join().unwrap();
        Ok(())
    }
    #[test]
    fn backup_mini_keeps_referenced_assets_only() {
        let temp = tempfile::tempdir().unwrap();
        let file = NamedTempFile::new_in(temp.path()).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        for name in [
            "sample.osu",
            "music.mp3",
            "BG.JPG",
            "story.osb",
            "film.avi",
            "other.jpg",
        ] {
            zip.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            if name == "sample.osu" {
                zip.write_all(b"osu file format v14\n[Metadata]\nTitle:Test\nBeatmapSetID:111\n[Events]\n0,0,\"bg.jpg\",0,0\n").unwrap();
            } else {
                zip.write_all(b"test").unwrap();
            }
        }
        let filtered = filter_archive(zip.finish().unwrap(), Package::Mini, temp.path()).unwrap();
        assert_eq!(validate(filtered.as_file(), 111).unwrap().title, "Test");
        let archive = ZipArchive::new(filtered.as_file()).unwrap();
        assert_eq!(
            archive.file_names().collect::<HashSet<_>>(),
            HashSet::from(["sample.osu", "music.mp3", "BG.JPG"])
        );
    }
    #[test]
    fn check_archive_set_id_and_metadata() {
        let tmp = NamedTempFile::new().unwrap();
        let mut archive = zip::ZipWriter::new(tmp.as_file());
        archive
            .start_file("sample.osu", zip::write::SimpleFileOptions::default())
            .unwrap();
        archive
            .write_all(
                b"osu file format v14\n[Metadata]\nTitle:sample\nArtist:name\nBeatmapSetID:8\n",
            )
            .unwrap();
        archive.finish().unwrap();
        assert_eq!(validate(tmp.as_file(), 8).unwrap().title, "sample");
        assert!(validate(tmp.as_file(), 7).is_err());
    }
}
