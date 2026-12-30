use serde::{Deserialize, Serialize};

pub mod environment;

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Order {
    #[default]
    Loop,
    One,
    Shuffle,
}

impl Order {
    pub fn next(self) -> Self {
        match self {
            Self::Loop => Self::One,
            Self::One => Self::Shuffle,
            Self::Shuffle => Self::Loop,
        }
    }
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Engine {
    #[default]
    Auto,
    Official,
    Rust,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Retention {
    pub automatic: bool,
    pub gib: u32,
    pub days: u32,
}
impl Retention {
    pub fn limit(self) -> u64 {
        self.gib as u64 * 1024 * 1024 * 1024
    }
}
pub const IMAGE_LIMITS_MIB: [u32; 4] = [64, 128, 256, 512];
pub const DEFAULT_KEYS: [&str; 11] = [
    "k", "1", "2", "3", "4", "5", ",", "space", "left", "right", "m",
];
pub const KEY_LABELS: [&str; 11] = [
    "聚焦当前页搜索",
    "发现谱面",
    "我的收藏",
    "下载队列",
    "个人数据",
    "手速测试",
    "设置中心",
    "播放 / 暂停",
    "后退 5 秒",
    "前进 5 秒",
    "静音",
];
pub const NAV_KEYS: usize = 7;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Scrolling {
    pub smooth: bool,
    pub speed_percent: u16,
    pub duration_ms: u16,
    pub bounce: bool,
}

impl Default for Scrolling {
    fn default() -> Self {
        Self {
            smooth: true,
            speed_percent: 100,
            duration_ms: 320,
            bounce: false,
        }
    }
}

impl Scrolling {
    pub const SPEEDS: [u16; 5] = [50, 75, 100, 150, 200];
    pub const DURATIONS: [u16; 5] = [100, 140, 180, 240, 320];

    fn validate(&mut self) {
        if !Self::SPEEDS.contains(&self.speed_percent) {
            self.speed_percent = Self::default().speed_percent;
        }
        if !Self::DURATIONS.contains(&self.duration_ms) {
            self.duration_ms = Self::default().duration_ms;
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReplaySkin {
    #[default]
    Native,
    Lazer,
    File(std::path::PathBuf),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct ReplayOptions {
    pub skin: ReplaySkin,
    pub hits: bool,
    pub storyboard: bool,
    pub video: bool,
    pub skin_hud: bool,
    pub dim: Option<u8>,
}

impl ReplayOptions {
    pub fn background_visible(&self) -> bool {
        self.dim.is_none_or(|dim| dim < 100)
    }

    pub fn video_visible(&self) -> bool {
        self.video && self.background_visible()
    }
}

impl Default for ReplayOptions {
    fn default() -> Self {
        Self {
            skin: ReplaySkin::Native,
            hits: true,
            storyboard: true,
            video: true,
            skin_hud: true,
            dim: None,
        }
    }
}

/// 预览和回放共享实时显示偏好，独立于导出帧率和回放速度。
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct PlaybackDisplay {
    pub monitor: bool,
    pub limit: u16,
}

impl PlaybackDisplay {
    pub const RATES: [u16; 7] = [0, 60, 120, 144, 160, 240, 320];
    pub const LABELS: [&'static str; 7] = ["跟随屏幕", "60", "120", "144", "160", "240", "320"];
    pub fn index(self) -> usize {
        Self::RATES
            .iter()
            .position(|v| *v == self.limit)
            .unwrap_or(0)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub onboarded: bool,
    pub start: usize,
    pub accent: usize,
    pub palette: usize,
    pub animations: bool,
    pub scroll: Scrolling,
    pub replay: ReplayOptions,
    pub playback_display: PlaybackDisplay,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) movie_layout: Option<Box<crate::preview::export::layout::Layout>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) movie: Option<Box<crate::preview::export::Settings>>,
    /// 皮肤目录只随本机偏好保存，不写进可分享的录像方案。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) movie_skin: Option<ReplaySkin>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) movie_hud_skin: Option<std::path::PathBuf>,
    pub network: crate::network::Settings,
    pub tray: bool,
    pub shortcuts: [String; DEFAULT_KEYS.len()],
    pub retention: Retention,
    // Retain the on-disk key for upgrades from 0.9.1 and downgrades.
    #[serde(rename = "cover_mib")]
    pub image_mib: u32,
    pub trim_hidden: bool,
    pub sample_volume: u8,
    pub music_volume: u8,
    pub music_order: Order,
    pub music_resume: Option<crate::lazer::music::Bookmark>,
    pub online_lyrics: bool,
    pub lyric_translation: bool,
    #[serde(default)]
    pub lyric_source: Option<crate::lyrics::Source>,
    pub live: bool,
    pub refresh_ms: u64,
    pub recent: usize,
    pub passed_only: bool,
    pub engine: Engine,
    pub fc: bool,
    pub ss: bool,
    pub skip_installed: bool,
    pub retries: u8,
    pub speed_mib: u32,
    pub direct_first: bool,
    pub notify: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            onboarded: false,
            start: 0,
            accent: 0,
            palette: 0,
            animations: true,
            scroll: Scrolling::default(),
            replay: Default::default(),
            playback_display: Default::default(),
            movie_layout: None,
            movie: None,
            movie_skin: None,
            movie_hud_skin: None,
            network: Default::default(),
            tray: false,
            shortcuts: DEFAULT_KEYS.map(String::from),
            image_mib: 128,
            trim_hidden: true,
            sample_volume: 35,
            music_volume: 35,
            music_order: Order::Loop,
            music_resume: None,
            online_lyrics: false,
            lyric_translation: true,
            lyric_source: Some(crate::lyrics::Source::Auto),
            retention: Retention {
                automatic: false,
                gib: 5,
                days: 90,
            },
            live: true,
            refresh_ms: 1500,
            recent: 100,
            passed_only: false,
            engine: Engine::Auto,
            fc: true,
            ss: true,
            skip_installed: true,
            retries: 3,
            speed_mib: 0,
            direct_first: false,
            notify: true,
        }
    }
}
impl Preferences {
    pub fn lyric_mode(&self) -> crate::lyrics::Source {
        use crate::lyrics::Source;
        // 旧版的联网授权只涉及 LRCLIB。用户显式选择「自动」后才启用其他来源。
        self.lyric_source.unwrap_or(if self.online_lyrics {
            Source::Lrclib
        } else {
            Source::Auto
        })
    }

    pub fn upgraded() -> Self {
        Self {
            onboarded: true,
            ..Self::default()
        }
    }
    pub fn validate(&mut self) {
        if self.movie.as_deref().is_some_and(|v| v.validate().is_err()) {
            self.movie = None;
        }
        self.playback_display.limit = PlaybackDisplay::RATES[self.playback_display.index()];
        self.scroll.validate();
        self.network.validate();
        self.sample_volume = self.sample_volume.min(100);
        self.music_volume = self.music_volume.min(100);
        if self.start >= 5 {
            self.start = 0
        }
        if self.accent >= 4 {
            self.accent = 0
        }
        if self.palette >= 3 {
            self.palette = 0
        }
        if !IMAGE_LIMITS_MIB.contains(&self.image_mib) {
            self.image_mib = 128;
        }
        if ![1000, 1500, 3000, 5000].contains(&self.refresh_ms) {
            self.refresh_ms = 1500
        }
        if ![20, 50, 100].contains(&self.recent) {
            self.recent = 100
        }
        if ![0, 1, 2, 3].contains(&self.retries) {
            self.retries = 3
        }
        if ![0, 1, 5, 10, 20].contains(&self.speed_mib) {
            self.speed_mib = 0
        }
        if ![0, 1, 3, 5, 10].contains(&self.retention.gib) {
            self.retention.automatic = false;
            self.retention.gib = 5
        }
        if ![0, 30, 90, 180].contains(&self.retention.days) {
            self.retention.automatic = false;
            self.retention.days = 90
        }
        if self
            .shortcuts
            .iter()
            .enumerate()
            .any(|(i, k)| !self.can_assign(i, k))
        {
            self.shortcuts = DEFAULT_KEYS.map(String::from)
        }
    }
    /// 固定的播放器操作都让位给用户指定的播放键。带 Ctrl 的导航键互不影响。
    pub(crate) fn player_key_free(&self, key: &str) -> bool {
        !self.shortcuts[NAV_KEYS..].iter().any(|k| k == key)
    }

    pub fn can_assign(&self, i: usize, key: &str) -> bool {
        let valid = key.len() == 1 && key.as_bytes()[0].is_ascii_graphic()
            || matches!(key, "space" | "left" | "right" | "up" | "down");
        valid
            && i < self.shortcuts.len()
            && !self
                .shortcuts
                .iter()
                .enumerate()
                .any(|(j, k)| i != j && (i < NAV_KEYS) == (j < NAV_KEYS) && key == k)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::download::{Library, Package};
    #[test]
    fn legacy_lyrics_stay_on_the_previously_enabled_site() {
        use crate::lyrics::Source;
        let mut old: Preferences = serde_json::from_str(r#"{"online_lyrics":true}"#).unwrap();
        assert_eq!(old.lyric_mode(), Source::Lrclib);
        assert!(old.lyric_translation);
        let fresh: Preferences = serde_json::from_str("{}").unwrap();
        assert!(!fresh.online_lyrics);
        assert_eq!(fresh.lyric_mode(), Source::Auto);
        old.lyric_source = Some(Source::Kugou);
        old.lyric_translation = false;
        let saved: Preferences =
            serde_json::from_value(serde_json::to_value(old).unwrap()).unwrap();
        assert_eq!(saved.lyric_mode(), Source::Kugou);
        assert!(!saved.lyric_translation);
    }
    #[test]
    fn onboarding_is_only_automatic_for_new_installs() {
        assert!(!Library::default().settings.onboarded);
        let old:Library=serde_json::from_str(r#"{"kind":"Mini","concurrency":3,"auto_import":true,"tapping":{"keys":["s","d"]},"profile":{"name":"Test"},"catalog":{"mode":1}}"#).unwrap();
        assert!(old.settings.onboarded && old.auto_import && old.settings.skip_installed);
        assert_eq!(old.kind, Package::Mini);
        assert_eq!(old.tapping.keys, ["s", "d"]);
        assert_eq!(old.profile.name, "Test");
        assert_eq!(old.concurrency, 3);
        assert_eq!(old.catalog.mode, 1);
        let mut new = Library::default();
        new.settings.onboarded = true;
        new.settings.start = 3;
        new.settings.retention.automatic = true;
        let restored: Library = serde_json::from_slice(&serde_json::to_vec(&new).unwrap()).unwrap();
        assert!(restored.settings.retention.automatic && restored.settings.onboarded);
        assert_eq!(restored.settings.start, 3);
    }
    #[test]
    fn scroll_defaults_and_saved_presets() {
        let old: Preferences = serde_json::from_str("{}").unwrap();
        assert_eq!(old.scroll, Scrolling::default());
        let mut p: Preferences = serde_json::from_str(
            r#"{"scroll":{"smooth":false,"duration_ms":0,"speed_percent":65535}}"#,
        )
        .unwrap();
        p.validate();
        assert_eq!(
            p.scroll,
            Scrolling {
                smooth: false,
                ..Default::default()
            }
        );
        p.scroll = Scrolling {
            speed_percent: 150,
            duration_ms: 240,
            bounce: true,
            smooth: true,
        };
        let mut restored: Preferences =
            serde_json::from_slice(&serde_json::to_vec(&p).unwrap()).unwrap();
        restored.validate();
        assert_eq!(restored.scroll, p.scroll);
    }
    #[test]
    fn image_budget_preserves_existing_cover_preferences() {
        let mut p: Preferences =
            serde_json::from_str(r#"{"cover_mib":256,"trim_hidden":false}"#).unwrap();
        p.validate();
        assert_eq!(p.image_mib, 256);
        assert!(!p.trim_hidden);
        assert_eq!(serde_json::to_value(p).unwrap()["cover_mib"], 256);
    }
    #[test]
    fn invalid_saved_values_cannot_cause_fast_polling_or_accidental_cleanups() {
        let mut p = Preferences {
            refresh_ms: 0,
            start: 10,
            image_mib: 0,
            retention: Retention {
                automatic: true,
                gib: 9,
                days: 1,
            },
            ..Default::default()
        };
        assert!(!p.can_assign(0, "2"));
        assert!(p.can_assign(7, "2"));
        p.shortcuts[1] = "k".into();
        p.validate();
        assert!(!p.retention.automatic);
        assert_eq!(p.start, 0);
        assert_eq!(p.refresh_ms, 1500);
        assert_eq!(p.image_mib, 128);
        assert_eq!(p.shortcuts[1], "1");
    }
}
