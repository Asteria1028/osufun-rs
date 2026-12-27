//! HUD 采用归一化坐标，位置按扣除组件尺寸后的剩余空间计算，换分辨率后也能贴边。
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::{io::Write, path::Path};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub(crate) enum Item {
    Song,
    Player,
    Score,
    Accuracy,
    Combo,
    Pp,
    Keys,
    Kps,
    Ur,
    Grade,
    Time,
}
pub const COUNT: usize = 11;
impl Item {
    pub const ALL: [Self; COUNT] = [
        Self::Song,
        Self::Player,
        Self::Score,
        Self::Accuracy,
        Self::Combo,
        Self::Pp,
        Self::Keys,
        Self::Kps,
        Self::Ur,
        Self::Grade,
        Self::Time,
    ];
    pub fn label(self) -> &'static str {
        [
            "歌曲",
            "玩家",
            "得分",
            "准确率",
            "连击",
            "PP",
            "按键",
            "KPS",
            "UR",
            "评级",
            "进度",
        ][self as usize]
    }
    pub fn dimensions(self) -> (f32, f32) {
        match self {
            Self::Song => (446., 76.),
            Self::Player => (254., 52.),
            Self::Score => (266., 74.),
            Self::Accuracy => (221., 65.),
            Self::Combo => (208., 84.),
            Self::Pp => (179., 66.),
            Self::Keys => (164., 54.),
            Self::Grade => (96., 84.),
            Self::Time => (1350., 14.),
            Self::Kps | Self::Ur => (164., 53.),
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Slot {
    pub x: f32,
    pub y: f32,
    pub scale: f32,
    pub opacity: f32,
    pub color: u32,
    pub enabled: bool,
}

impl Slot {
    pub fn rect(self, item: Item) -> [f32; 4] {
        let (w, h) = item.dimensions();
        let w = (w * self.scale / 1920.).min(1.);
        let h = (h * self.scale / 1080.).min(1.);
        [self.x * (1. - w), self.y * (1. - h), w, h]
    }
    pub fn place(&mut self, item: Item, x: f32, y: f32) {
        let [_, _, w, h] = self.rect(item);
        self.x = (x / (1. - w).max(0.001)).clamp(0., 1.);
        self.y = (y / (1. - h).max(0.001)).clamp(0., 1.);
    }
    fn valid(self) -> bool {
        (0.0..=1.).contains(&self.x)
            && (0.0..=1.).contains(&self.y)
            && (0.5..=1.8).contains(&self.scale)
            && (0.1..=1.).contains(&self.opacity)
            && self.color <= 0xffffff
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Layout {
    version: u8,
    pub slots: [Slot; COUNT],
}
impl Default for Layout {
    fn default() -> Self {
        Self::preset(0)
    }
}

impl Layout {
    pub const NAMES: [&'static str; 3] = ["经典", "精简", "实战分析"];
    pub fn preset(which: usize) -> Self {
        let specs = [
            (0.024, 0.034, 0xff8ab0),
            (0.021, 0.121, 0xbac8ef),
            (0.978, 0.033, 0xf5f6ff),
            (0.979, 0.117, 0x6fe5c3),
            (0.023, 0.918, 0xff7da8),
            (0.022, 0.823, 0xffce78),
            (0.98, 0.54, 0x6cd4ff),
            (0.98, 0.60, 0x70e6c6),
            (0.98, 0.66, 0xc8a6ff),
            (0.982, 0.917, 0x6de5c5),
            (0.5, 0.968, 0xff70a2),
        ];
        let slots = std::array::from_fn(|i| {
            let (x, y, color) = specs[i];
            let enabled = match which {
                1 => matches!(
                    Item::ALL[i],
                    Item::Score | Item::Combo | Item::Time | Item::Accuracy
                ),
                2 => true,
                _ => !matches!(Item::ALL[i], Item::Kps | Item::Ur | Item::Grade),
            };
            Slot {
                x,
                y,
                scale: if which == 1 { 0.85 } else { 1. },
                opacity: 1.,
                color,
                enabled,
            }
        });
        Self { version: 1, slots }
    }
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.version == 1 && self.slots.iter().copied().all(Slot::valid),
            "HUD 布局版本或参数无效"
        );
        Ok(())
    }
    pub fn read(path: &Path) -> Result<Self> {
        use std::io::Read;
        let file = std::fs::File::open(path)?;
        let meta = file.metadata()?;
        ensure!(
            meta.is_file() && meta.len() <= 64 * 1024,
            "请选择不超过 64 KiB 的布局文件"
        );
        let mut raw = vec![];
        file.take(64 * 1024 + 1).read_to_end(&mut raw)?;
        ensure!(raw.len() <= 64 * 1024, "布局文件过大");
        let v: Self = serde_json::from_slice(&raw)?;
        v.validate()?;
        Ok(v)
    }
    pub fn save(&self, path: &Path) -> Result<()> {
        self.validate()?;
        let path = if path.extension().is_none() {
            path.with_extension("json")
        } else {
            path.to_owned()
        };
        ensure!(
            path.extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("json")),
            "布局文件请使用 .json 后缀"
        );
        let mut tmp = tempfile::NamedTempFile::new_in(path.parent().unwrap_or(Path::new(".")))?;
        tmp.write_all(&serde_json::to_vec_pretty(self)?)?;
        tmp.flush()?;
        tmp.persist_noclobber(path)
            .map_err(|_| anyhow::anyhow!("保存失败，请检查目录或更换文件名"))?;
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn normalized_presets_and_roundtrip() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("hud.json");
        let mut v = Layout::preset(2);
        for (s, item) in v.slots.iter_mut().zip(Item::ALL) {
            s.scale = 1.8;
            s.place(item, 2., 3.);
            let [x, y, w, h] = s.rect(item);
            assert!(x >= 0. && y >= 0. && x + w <= 1.0001 && y + h <= 1.0001);
        }
        v.save(&file)?;
        assert_eq!(Layout::read(&file)?, v);
        assert!(v.save(&file).is_err());
        v.slots[0].opacity = f32::NAN;
        assert!(v.validate().is_err());
        std::fs::write(&file, vec![0; 65537])?;
        assert!(Layout::read(&file).is_err());
        Ok(())
    }
}
