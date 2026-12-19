use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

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
