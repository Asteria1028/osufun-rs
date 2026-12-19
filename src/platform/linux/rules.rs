//! Read type-2 AppImages without launching the game or depending on FUSE.
//! Keep one extraction per session. In-flight helpers retain their own lease.
use super::*;
use std::{
    ffi::OsStr,
    os::unix::fs::MetadataExt,
    sync::{Arc, Mutex},
};
use tempfile::TempDir;

pub struct Rules {
    path: PathBuf,
    _image: Option<Arc<TempDir>>,
}
impl std::ops::Deref for Rules {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.path
    }
}
impl AsRef<OsStr> for Rules {
    fn as_ref(&self) -> &OsStr {
        self.path.as_os_str()
    }
}

#[derive(PartialEq)]
struct Archive(u64, u64, u64, i64, i64);
impl Archive {
    fn identify(path: &Path) -> Option<Self> {
        let m = path.metadata().ok()?;
        Some(Self(m.dev(), m.ino(), m.len(), m.mtime(), m.mtime_nsec()))
    }
}
static SESSION: Mutex<Option<(Archive, Arc<TempDir>)>> = Mutex::new(None);

pub fn release_rules() {
    if let Ok(mut session) = SESSION.lock() {
        session.take();
    }
}

fn extract(path: &Path) -> Option<Rules> {
    let id = Archive::identify(path)?;
    let mut session = SESSION.lock().ok()?;
    if let Some((cached, temp)) = session.as_ref()
        && cached == &id
    {
        return Some(Rules {
            path: super::appimage::rules_dir(temp),
            _image: Some(temp.clone()),
        });
    }
    let (root, temp) = super::appimage::unpack(path)?;
    if Archive::identify(path)? != id {
        return None;
    }
    let temp = Arc::new(temp);
    if !cfg!(test) {
        *session = Some((id, temp.clone()));
    }
    Some(Rules {
        path: root,
        _image: Some(temp),
    })
}

pub fn rules_root(exe: &Path) -> Option<Rules> {
    if !valid_client(exe) {
        return None;
    }
    let mut paths = Vec::new();
    paths.extend(env::var_os("OSUFUN_LAZER_ROOT").map(PathBuf::from));
    if flatpak(exe) {
        let data = dirs::data_local_dir()?;
        for base in [data.join("flatpak"), PathBuf::from("/var/lib/flatpak")] {
            paths.push(base.join("app/sh.ppy.osu/current/active/files/bin"));
        }
    } else if !appimage(exe) {
        paths.push(exe.canonicalize().ok()?.parent()?.to_owned());
    }
    if let Some(path) = paths
        .into_iter()
        .find(|p| p.is_absolute() && p.join("osu.Game.dll").is_file())
    {
        return Some(Rules { path, _image: None });
    }
    if appimage(exe) && (cfg!(lazer_library) || cfg!(lazer_calculator)) {
        extract(exe)
    } else {
        None
    }
}
