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
    Health,
    Mods,
    Hits,
    Density,
    Aim,
    Timing,
    Pie,
}
const ORIGINAL: usize = 11;
pub const COUNT: usize = 18;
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
        Self::Health,
        Self::Mods,
        Self::Hits,
        Self::Density,
        Self::Aim,
        Self::Timing,
        Self::Pie,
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
            "血条",
            "Mods",
            "判定",
            "难度",
            "落点",
            "偏差",
            "进度环",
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
            Self::Health => (576., 154.),
            Self::Mods => (228., 90.),
            Self::Hits => (202.5, 32.),
            Self::Density => (182., 99.),
            Self::Aim => (180., 180.),
            Self::Timing => (254., 27.),
            Self::Pie => (42., 42.),
        }
    }

    /// 实况样式以皮肤计数器的可视尺寸作为拖放范围，装饰图片可以向内延伸。
    fn game_dimensions(self) -> (f32, f32) {
        match self {
            Self::Player => (202., 90.),
            Self::Score => (302., 54.),
            Self::Accuracy => (128., 33.),
            Self::Combo => (269., 70.),
            Self::Pp => (190., 54.),
            Self::Keys => (70., 202.),
            Self::Ur => (140., 22.),
            _ => self.dimensions(),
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
        self.bounds(item.dimensions())
    }
    fn bounds(self, (w, h): (f32, f32)) -> [f32; 4] {
        let w = (w * self.scale / 1920.).min(1.);
        let h = (h * self.scale / 1080.).min(1.);
        [self.x * (1. - w), self.y * (1. - h), w, h]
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
    #[serde(default)]
    pub game: bool,
    #[serde(deserialize_with = "read_slots")]
    pub slots: [Slot; COUNT],
}

fn read_slots<'de, D: serde::Deserializer<'de>>(reader: D) -> Result<[Slot; COUNT], D::Error> {
    let slots = Vec::<Slot>::deserialize(reader)?;
    if slots.len() == ORIGINAL {
        // 老布局保留全部位置、颜色和开关，新组件默认关闭。
        let mut upgraded = Layout::default().slots;
        upgraded[..ORIGINAL].copy_from_slice(&slots);
        return Ok(upgraded);
    }
    slots
        .try_into()
        .map_err(|_| serde::de::Error::custom("HUD 组件数无效"))
}
impl Default for Layout {
    fn default() -> Self {
        Self::preset(0)
    }
}

impl Layout {
    pub const NAMES: [&'static str; 4] = ["经典", "精简", "分析", "实况"];
    pub fn live_layer(&self, item: Item) -> bool {
        item as usize >= ORIGINAL
            || (self.game
                && matches!(
                    item,
                    Item::Player
                        | Item::Score
                        | Item::Accuracy
                        | Item::Combo
                        | Item::Pp
                        | Item::Keys
                        | Item::Ur
                ))
    }

    pub fn rect(&self, item: Item) -> [f32; 4] {
        let slot = self.slots[item as usize];
        if self.game {
            slot.bounds(item.game_dimensions())
        } else {
            slot.rect(item)
        }
    }
    pub fn place(&mut self, item: Item, x: f32, y: f32) {
        let [_, _, w, h] = self.rect(item);
        let s = &mut self.slots[item as usize];
        s.x = (x / (1. - w).max(0.001)).clamp(0., 1.);
        s.y = (y / (1. - h).max(0.001)).clamp(0., 1.);
    }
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
            (0., 0., 0xf5b4e4),
            (1., 0.168, 0xf5f6ff),
            (0.005, 0.254, 0xffffff),
            (0.005, 0.302, 0xae44ff),
            (0.985, 0.89, 0xf5f6ff),
            (0.5, 0.996, 0xffffff),
            (0.931, 0.054, 0xf5cde9),
        ];
        let slots = std::array::from_fn(|i| {
            let (x, y, color) = specs[i];
            let enabled = match which {
                1 => matches!(
                    Item::ALL[i],
                    Item::Score | Item::Combo | Item::Time | Item::Accuracy
                ),
                2 => i < ORIGINAL,
                3 => !matches!(
                    Item::ALL[i],
                    Item::Song | Item::Kps | Item::Grade | Item::Time
                ),
                _ => i < ORIGINAL && !matches!(Item::ALL[i], Item::Kps | Item::Ur | Item::Grade),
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
        let mut layout = Self {
            version: 1,
            game: which == 3,
            slots,
        };
        if layout.game {
            for (item, x, y) in [
                (Item::Score, 1., 0.),
                (Item::Health, 0., 0.),
                (Item::Mods, 1., 0.16761),
                (Item::Accuracy, 1., 0.058),
                (Item::Combo, 0.002726, 0.991),
                (Item::Player, 0., 0.44886),
                (Item::Pp, 0.005, 0.138),
                (Item::Ur, 0.5, 0.9695),
                (Item::Timing, 0.5, 1.),
                (Item::Aim, 0.9876, 0.89375),
                (Item::Keys, 1., 0.5125),
            ] {
                let slot = &mut layout.slots[item as usize];
                slot.x = x;
                slot.y = y;
                slot.color = 0xffffff;
            }
        }
        layout
    }
    /// 整屏 scorebar-bg 往往在分数下方画有固定标题。切换皮肤时只移动
    /// 仍在预设锚点的项目，手动摆放的坐标、颜色、尺寸和开关都保留。
    pub fn fit_frame(&mut self, framed: bool) {
        if !self.game {
            return;
        }
        let base = Self::preset(3);
        for (item, fx, fy) in [
            (Item::Score, 0.994, 0.017),
            (Item::Accuracy, 0.986, 0.104),
            (Item::Pie, 0.931, 0.100),
            (Item::Mods, 0.997, 0.182),
        ] {
            let normal = base.slots[item as usize];
            let slot = &mut self.slots[item as usize];
            let original = (normal.x, normal.y);
            let adjusted = (fx, fy);
            let (from, to) = if framed {
                (original, adjusted)
            } else {
                (adjusted, original)
            };
            if (slot.x - from.0).abs() < 0.00001 && (slot.y - from.1).abs() < 0.00001 {
                (slot.x, slot.y) = to;
            }
        }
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
    fn old_layout_keeps_every_position_and_only_adds_hidden_components() -> Result<()> {
        let mut layout = Layout::preset(2);
        layout.slots[Item::Pp as usize].x = 0.34;
        let raw = serde_json::json!({"version":1,"slots":&layout.slots[..ORIGINAL]});
        let before: Layout = serde_json::from_value(raw)?;
        assert_eq!(layout, before);
        assert!(before.slots[ORIGINAL..].iter().all(|s| !s.enabled));
        let mut live = Layout::preset(3);
        for item in Item::ALL {
            live.place(item, 1., 1.);
            let [x, y, w, h] = live.rect(item);
            assert!((x + w - 1.).abs() < 0.0001 && (y + h - 1.).abs() < 0.0001);
        }
        Ok(())
    }
    #[test]
    fn full_frame_skin_adjustments_are_reversible_and_preserve_dragged_slots() {
        let mut layout = Layout::preset(3);
        let initial = layout.clone();
        layout.fit_frame(true);
        assert!(layout.rect(Item::Accuracy)[1] > 0.095);
        assert!(layout.rect(Item::Score)[1] > 0.);
        layout.fit_frame(false);
        assert_eq!(initial, layout);
        layout.place(Item::Accuracy, 0.5, 0.3);
        let placed = layout.rect(Item::Accuracy);
        layout.fit_frame(true);
        assert_eq!(layout.rect(Item::Accuracy), placed);
    }

    #[test]
    fn normalized_presets_and_roundtrip() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("hud.json");
        let mut v = Layout::preset(2);
        for item in Item::ALL {
            v.slots[item as usize].scale = 1.8;
            v.place(item, 2., 3.);
            let [x, y, w, h] = v.rect(item);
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
