//! Only recognised, complete files in our own cache are eligible. Never walk
//! into directories inside a cache bucket or delete a directory.
use crate::{download::Library, preferences::Retention};
use anyhow::{Context, Result, ensure};
use std::{
    collections::HashSet,
    fs, io,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Preview,
    Covers,
    Player,
    Performance,
}
impl Kind {
    pub const ALL: [Self; 4] = [Self::Preview, Self::Covers, Self::Player, Self::Performance];
    pub fn title(self) -> &'static str {
        match self {
            Self::Preview => "谱面预览",
            Self::Covers => "谱面封面与详情",
            Self::Player => "玩家资料与头像",
            Self::Performance => "PP 谱面与统计",
        }
    }
}
#[derive(Default, Debug, Clone, Copy)]
pub struct Usage {
    pub files: usize,
    pub bytes: u64,
}
impl Usage {
    fn add(&mut self, bytes: u64) {
        self.files += 1;
        self.bytes += bytes
    }
}
#[derive(Clone, Copy, Debug)]
pub enum Clean {
    All,
    Only(Kind),
    Policy(Retention),
}
impl Clean {
    pub fn title(self) -> &'static str {
        match self {
            Self::All => "全部缓存",
            Self::Only(k) => k.title(),
            Self::Policy(_) => "过期及超额缓存",
        }
    }
}
#[derive(Debug)]
struct File {
    path: PathBuf,
    kind: Kind,
    bytes: u64,
    modified: SystemTime,
}
#[derive(Default, Debug)]
pub struct Inventory {
    root: PathBuf,
    items: Vec<File>,
    pub usage: [Usage; 4],
    pub total: Usage,
    pub protected: usize,
}
#[derive(Default)]
pub struct Report {
    pub removed: Usage,
    pub skipped: usize,
    pub art: HashSet<PathBuf>,
}
pub struct Store {
    root: PathBuf,
    exclusions: HashSet<PathBuf>,
}

fn link(m: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        m.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        m.is_symlink()
    }
}
fn bucket(dir: &str, name: &str) -> Option<Kind> {
    let numeric = |s: &str| {
        !s.is_empty()
            && s.bytes().all(|b| b.is_ascii_digit())
            && s.parse::<u32>().is_ok_and(|v| v > 0)
    };
    let id = |prefix: &str, suffix: &str| {
        name.strip_prefix(prefix)
            .and_then(|s| s.strip_suffix(suffix))
            .is_some_and(numeric)
    };
    match dir {
        "preview" if id("", " - mini.osz") || id("sample-", ".mp3") => Some(Kind::Preview),
        "covers" if id("", ".jpg") || id("detail-", ".json") || id("feed-", ".json") => {
            Some(Kind::Covers)
        }
        "player" if id("map-", ".osu") || id("fails-", ".json") => Some(Kind::Performance),
        "player" if id("avatar-", ".img") => Some(Kind::Player),
        "player"
            if ["best-", "popular-", "passed-"].iter().any(|prefix| {
                name.strip_prefix(prefix)
                    .and_then(|s| s.strip_suffix(".json"))
                    .and_then(|s| s.rsplit_once('-'))
                    .is_some_and(|(player, key)| {
                        crate::profile::valid_user(player) && key.parse::<u32>().is_ok()
                    })
            }) =>
        {
            Some(Kind::Player)
        }
        "player" => {
            let (name, mode) = name
                .strip_prefix("profile-")?
                .strip_suffix(".json")?
                .rsplit_once('-')?;
            (crate::profile::valid_user(name) && matches!(mode, "0" | "1" | "2" | "3"))
                .then_some(Kind::Player)
        }
        _ => None,
    }
}

impl Store {
    pub fn for_library(root: &Path, lib: &Library, game: Option<&Path>) -> Self {
        let mut exclusions = HashSet::from([lib.dir.clone()]);
        exclusions.extend(lib.data_dir.iter().cloned());
        exclusions.extend(game.map(Path::to_owned));
        for job in &lib.jobs {
            if let Some(dir) = job.path.parent() {
                exclusions.insert(dir.to_owned());
            }
        }
        Self {
            root: root.to_owned(),
            exclusions,
        }
    }
    fn root(&self) -> Result<Option<PathBuf>> {
        match self.root.symlink_metadata() {
            Ok(meta) => ensure!(
                meta.is_dir() && !link(&meta),
                "缓存根目录异常或为链接，已停止操作"
            ),
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(err.into()),
        }
        Ok(Some(self.root.canonicalize()?))
    }
    fn exclusions(&self) -> Result<Vec<PathBuf>> {
        let mut protected = vec![];
        for path in &self.exclusions {
            match path.canonicalize() {
                Ok(p) => protected.push(p),
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(e).context("无法确认下载与游戏目录，已停止操作"),
            }
        }
        Ok(protected)
    }
    fn safe_folder(dir: &Path, root: &Path, protected: &[PathBuf]) -> bool {
        dir.symlink_metadata()
            .is_ok_and(|m| m.is_dir() && !link(&m))
            && dir.canonicalize().is_ok_and(|p| {
                p.parent() == Some(root)
                    && !protected.iter().any(|excluded| p.starts_with(excluded))
            })
    }
    pub fn scan(&self) -> Result<Inventory> {
        let Some(root) = self.root()? else {
            return Ok(Inventory::default());
        };
        let protected = self.exclusions()?;
        let mut out = Inventory {
            root,
            ..Default::default()
        };
        for folder in ["covers", "preview", "player"] {
            let dir = self.root.join(folder);
            if !dir.try_exists()? {
                continue;
            }
            if !Self::safe_folder(&dir, &out.root, &protected) {
                out.protected += 1;
                continue;
            }
            for file in fs::read_dir(&dir)? {
                let entry = file?;
                let Some(kind) = entry.file_name().to_str().and_then(|s| bucket(folder, s)) else {
                    continue;
                };
                let Ok(m) = entry.path().symlink_metadata() else {
                    continue;
                };
                if !m.is_file() || link(&m) {
                    continue;
                }
                let Ok(modified) = m.modified() else { continue };
                out.total.add(m.len());
                out.usage[kind as usize].add(m.len());
                out.items.push(File {
                    kind,
                    path: entry.path(),
                    bytes: m.len(),
                    modified,
                });
            }
        }
        out.items.sort_unstable_by_key(|f| f.modified);
        Ok(out)
    }
    // Use exactly the inventory shown at confirmation time. A file that has
    // changed, appeared or moved in the meantime is left for a future scan.
    pub fn clean(&self, inventory: &Inventory, action: Clean, now: SystemTime) -> Result<Report> {
        let mut report = Report::default();
        let Some(root) = self.root()? else {
            return Ok(report);
        };
        ensure!(inventory.root == root, "缓存位置已更改，请刷新后重试");
        let protected = self.exclusions()?;
        for f in inventory.selected(action, now) {
            let path = &f.path;
            let dir = path.parent().context("缓存路径无效")?;
            if !Self::safe_folder(dir, &root, &protected)
                || !path.symlink_metadata().is_ok_and(|m| {
                    m.is_file()
                        && !link(&m)
                        && m.len() == f.bytes
                        && m.modified().ok() == Some(f.modified)
                })
                || fs::remove_file(path).is_err()
            {
                report.skipped += 1;
            } else {
                report.removed.add(f.bytes);
                if matches!(f.kind, Kind::Covers | Kind::Player) {
                    report.art.insert(path.clone());
                }
            }
        }
        Ok(report)
    }
}
impl Inventory {
    fn selected(&self, action: Clean, now: SystemTime) -> impl Iterator<Item = &File> {
        let mut left = self.total.bytes;
        self.items.iter().filter(move |f| {
            let select = match action {
                Clean::Only(kind) => f.kind == kind,
                Clean::All => true,
                Clean::Policy(p) => {
                    (p.days > 0
                        && now
                            .duration_since(f.modified)
                            .is_ok_and(|age| age >= Duration::from_secs(p.days as u64 * 86400)))
                        || (p.gib > 0 && left > p.limit())
                }
            };
            if select {
                left = left.saturating_sub(f.bytes)
            }
            select
        })
    }
    pub fn estimate(&self, action: Clean, now: SystemTime) -> Usage {
        let mut stats = Usage::default();
        for f in self.selected(action, now) {
            stats.add(f.bytes)
        }
        stats
    }
}

pub fn size(n: u64) -> String {
    if n < 1024 {
        return format!("{n} B");
    }
    let mut value = n as f64;
    for unit in ["KB", "MB", "GB", "TB"] {
        value /= 1024.;
        if value < 1024. || unit == "TB" {
            return format!("{value:.1} {unit}");
        }
    }
    unreachable!()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "Read-only inventory of the existing application cache"]
    fn local_cache_inventory() -> Result<()> {
        let library = Library::load()?;
        let info = Store::for_library(&crate::download::cache_dir(), &library, None).scan()?;
        let bytes: u64 = info.usage.iter().map(|u| u.bytes).sum();
        assert_eq!(info.total.bytes, bytes);
        println!("{} items / {}", info.total.files, size(bytes));
        for (kind, usage) in Kind::ALL.iter().zip(info.usage) {
            println!("{} {} · {}", kind.title(), usage.files, size(usage.bytes))
        }
        Ok(())
    }
    fn new_store(root: &Path) -> Store {
        for dir in ["covers", "preview", "player", "preview/nested"] {
            fs::create_dir_all(root.join(dir)).unwrap()
        }
        Store {
            root: root.into(),
            exclusions: HashSet::new(),
        }
    }
    #[test]
    fn clean_only_owned_files_and_recheck_after_confirmation() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let store = new_store(root);
        let keep = [
            "library.json",
            "client.realm",
            "preview/42 - full.osz",
            "preview/user.osz",
            "preview/nested/1 - mini.osz",
            "player/profile-x-7.json",
            "player/download_config.json",
            "covers/.partial",
        ];
        for item in keep.into_iter().chain([
            "preview/1 - mini.osz",
            "covers/1.jpg",
            "player/profile-test-a-2.json",
            "player/avatar-2.img",
            "player/map-5.osu",
            "player/fails-1.json",
        ]) {
            fs::write(root.join(item), b"abc")?;
        }
        let inv = store.scan()?;
        assert_eq!((inv.total.files, inv.total.bytes), (6, 18));
        let now = SystemTime::now();
        let cleared = store.clean(&inv, Clean::Only(Kind::Player), now)?;
        assert_eq!(cleared.removed.files, 2);
        let inv = store.scan()?;
        fs::write(root.join("covers/1.jpg"), "updated")?;
        fs::write(root.join("covers/2.jpg"), "new")?;
        let report = store.clean(&inv, Clean::All, now)?;
        assert_eq!((report.removed.files, report.skipped), (3, 1));
        for p in keep.into_iter().chain(["covers/1.jpg", "covers/2.jpg"]) {
            assert!(root.join(p).exists())
        }
        Ok(())
    }
    #[test]
    fn overlapping_download_dir_is_protected_and_oldest_goes_first() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let mut store = new_store(tmp.path());
        let preview = tmp.path().join("preview/5 - mini.osz");
        fs::write(&preview, b"personal")?;
        let before = store.scan()?;
        store.exclusions.insert(tmp.path().join("preview"));
        let now = SystemTime::now();
        assert_eq!(store.clean(&before, Clean::All, now)?.removed.files, 0);
        assert!(preview.exists());
        assert_eq!(store.scan()?.protected, 1);
        let mut inv = Inventory::default();
        for days in [100, 60, 1] {
            let bytes = 600 * 1024 * 1024;
            inv.items.push(File {
                path: PathBuf::new(),
                kind: Kind::Covers,
                modified: now - Duration::from_secs(days * 86400),
                bytes,
            });
            inv.total.add(bytes);
        }
        let mut policy = Retention {
            days: 90,
            gib: 0,
            automatic: true,
        };
        assert_eq!(inv.estimate(Clean::Policy(policy), now).files, 1);
        policy.gib = 1;
        assert_eq!(inv.estimate(Clean::Policy(policy), now).files, 2);
        Ok(())
    }
}
