//! 回放专用的 osu!standard 皮肤。只从用户提供的目录、.osk 或 lazer 文件索引读取。
//! 构造发生在后台线程，画布不读文件。切换、隐藏及退出时由播放器调用 release。

mod backup;
mod files;
pub(crate) use backup::HudBackup;
mod hud;
pub(crate) use hud::HudFrame;
mod settings;
pub(crate) mod sprite;
#[cfg(test)]
mod tests;

use anyhow::{Result, ensure};
use files::Files;
use gpui_kit::{App, Bounds, Pixels, Point, RenderImage, Window, point, px, size};
use settings::Settings;
use sprite::{SpriteStyle, Transforms};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, atomic::AtomicBool},
};

const MIB: usize = 1024 * 1024;
const IMAGE_BYTES: usize = 96 * MIB;
const SAMPLE_BYTES: usize = 16 * MIB;
const TRANSFORM_BYTES: usize = 24 * MIB;
const MAX_FRAMES: usize = 512;
const MAX_UNIQUE_FRAMES: usize = 128;

const ELEMENTS: &[&str] = &[
    "hitcircle",
    "hitcircleoverlay",
    "approachcircle",
    "cursor",
    "cursortrail",
    "cursormiddle",
    "cursor-ripple",
    "sliderstartcircle",
    "sliderstartcircleoverlay",
    "sliderendcircle",
    "sliderendcircleoverlay",
    "sliderb",
    "sliderb-nd",
    "sliderb-spec",
    "sliderfollowcircle",
    "sliderscorepoint",
    "reversearrow",
    "followpoint",
    "hit300",
    "hit100",
    "hit50",
    "hit0",
    "sliderpoint10",
    "sliderpoint30",
    "hit300g",
    "hit300k",
    "hit100k",
    "lighting",
    "particle300",
    "particle100",
    "particle50",
    "spinner-approachcircle",
    "spinner-spin",
    "spinner-clear",
    "spinner-circle",
    "spinner-background",
    "spinner-metre",
    "spinner-rpm",
    "spinner-osu",
    "spinner-bottom",
    "spinner-middle2",
    "spinner-top",
    "spinner-middle",
    "spinner-glow",
    "scorebar-colour",
    "scorebar-bg",
    "scorebar-marker",
    "scorebar-ki",
    "scorebar-kidanger",
    "scorebar-kidanger2",
    "comboburst",
    "inputoverlay-background",
    "inputoverlay-key",
    "menu-button-background",
];

/// 离线导出可以单独使用皮肤贴图或采样，交互回放则两者都需要。
#[derive(Clone, Copy)]
pub(crate) struct Parts {
    pub images: bool,
    pub samples: bool,
    /// 只读取当前录像实际需要的 Mod 图标，不预载整套选择菜单。
    pub mod_icons: [Option<&'static str>; 6],
}

pub(crate) fn mod_icon(code: &str) -> Option<&'static str> {
    Some(match code {
        "HD" => "selection-mod-hidden",
        "HR" => "selection-mod-hardrock",
        "EZ" => "selection-mod-easy",
        "DT" => "selection-mod-doubletime",
        "HT" => "selection-mod-halftime",
        "NC" => "selection-mod-nightcore",
        "NF" => "selection-mod-nofail",
        "FL" => "selection-mod-flashlight",
        "SO" => "selection-mod-spunout",
        "RX" => "selection-mod-relax",
        "SD" => "selection-mod-suddendeath",
        "PF" => "selection-mod-perfect",
        "LZ" => "selection-mod-lazer",
        "CL" => "selection-mod-classic",
        _ => return None,
    })
}

pub(crate) struct Skin {
    pub name: String,
    pub settings: Settings,
    hud: Vec<hud::Component>,
    frame_width: Option<f32>,
    images: HashMap<&'static str, Vec<Sprite>>,
    fonts: [Digits; 4],
    samples: HashMap<String, Arc<Vec<u8>>>,
    source_bytes: usize,
    transforms: Transforms,
}

#[derive(Clone)]
pub(crate) struct Sprite {
    pub(crate) image: Arc<RenderImage>,
    /// 从 @2x 还原后的皮肤坐标尺寸，保留图片四周的透明边距。
    pub width: f32,
    pub height: f32,
}

#[derive(Default)]
pub(crate) struct Digits {
    glyphs: HashMap<char, Sprite>,
    pub overlap: f32,
}

#[derive(Clone, Copy)]
pub(crate) enum Typeface {
    Circle,
    Score,
    Combo,
    Key,
}

/// lazer 的 LegacyMainCirclePiece 先按底图选整套资源。皮肤常用一张透明的
/// sliderendcircle 隐藏尾圈，这时缺少同名 overlay 就应留空。
#[derive(Clone, Copy)]
pub(crate) enum CirclePart {
    Hit,
    Head,
    Tail,
}

impl CirclePart {
    pub fn layers(self, skin: Option<&Skin>) -> (&'static str, &'static str) {
        let pair = match self {
            Self::Hit => return ("hitcircle", "hitcircleoverlay"),
            Self::Head => ("sliderstartcircle", "sliderstartcircleoverlay"),
            Self::Tail => ("sliderendcircle", "sliderendcircleoverlay"),
        };
        if skin.is_some_and(|s| s.images.contains_key(pair.0)) {
            pair
        } else {
            ("hitcircle", "hitcircleoverlay")
        }
    }
}

impl Digits {
    pub fn glyph(&self, c: char) -> Option<&Sprite> {
        self.glyphs.get(&c)
    }

    /// 缺任一数字时整串使用文字回退，避免部分丢字。
    pub fn measure(&self, text: &str) -> Option<(f32, f32)> {
        let mut width = 0.;
        let mut height = 0f32;
        for (index, c) in text.chars().enumerate() {
            let glyph = self.glyph(c)?;
            width += glyph.width;
            if index != 0 {
                width -= self.overlap;
            }
            height = height.max(glyph.height);
        }
        (width > 0.).then_some((width, height))
    }
}

impl Skin {
    #[cfg(test)]
    pub fn load(path: &Path, cancel: &AtomicBool) -> Result<Self> {
        Self::load_parts(
            path,
            Parts {
                images: true,
                samples: true,
                mod_icons: [None; 6],
            },
            cancel,
        )
    }

    pub fn load_parts(path: &Path, parts: Parts, cancel: &AtomicBool) -> Result<Self> {
        let name = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("本地皮肤");
        Self::read(Files::open(path, cancel)?, name, parts)
    }

    #[cfg(test)]
    pub fn from_library(files: &HashMap<String, PathBuf>, cancel: &AtomicBool) -> Result<Self> {
        Self::library_parts(
            files,
            Parts {
                images: true,
                samples: true,
                mod_icons: [None; 6],
            },
            cancel,
        )
    }

    pub fn library_parts(
        files: &HashMap<String, PathBuf>,
        parts: Parts,
        cancel: &AtomicBool,
    ) -> Result<Self> {
        Self::read(Files::library(files, cancel)?, "osu!lazer", parts)
    }

    fn read(mut files: Files<'_>, fallback: &str, parts: Parts) -> Result<Self> {
        let hud = if parts.images {
            hud::read(&mut files)
        } else {
            Vec::new()
        };
        let ini = files.read("skin.ini", 256 * 1024);
        let mut settings = Settings::parse(ini.as_deref().unwrap_or_default());
        let name = if !parts.images {
            String::new()
        } else if settings.name.is_empty() {
            files
                .read("skininfo.json", 64 * 1024)
                .and_then(|data| serde_json::from_slice::<serde_json::Value>(&data).ok())
                .and_then(|v| {
                    v["Name"].as_str().map(|s| {
                        s.chars()
                            .filter(|c| !c.is_control())
                            .take(80)
                            .collect::<String>()
                    })
                })
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| fallback.to_owned())
        } else {
            std::mem::take(&mut settings.name)
        };
        let mut source_bytes = 0;
        let mut samples = HashMap::new();
        let mut add_sample = |name: String| {
            for ext in ["wav", "ogg", "mp3"] {
                if let Some(bytes) = files.read(
                    &format!("{name}.{ext}"),
                    (SAMPLE_BYTES - source_bytes).min(4 * MIB),
                ) {
                    source_bytes += bytes.len();
                    samples.insert(name, Arc::new(bytes));
                    break;
                }
            }
        };
        if parts.samples {
            for bank in ["normal", "soft", "drum"] {
                for kind in [
                    "hitnormal",
                    "hitwhistle",
                    "hitfinish",
                    "hitclap",
                    "slidertick",
                    "sliderslide",
                    "sliderwhistle",
                ] {
                    add_sample(format!("{bank}-{kind}"));
                }
            }
            for name in ["spinnerspin", "combobreak"] {
                add_sample(name.to_owned());
            }
        }
        if !parts.images {
            // 音效仍要读取 skin.ini 中的分层播放设置，不必读取 HUD、字体及动画。
            files.check()?;
            return Ok(Self {
                name,
                settings,
                hud,
                frame_width: None,
                samples,
                source_bytes,
                images: HashMap::new(),
                fonts: Default::default(),
                transforms: Transforms::new(TRANSFORM_BYTES),
            });
        }
        let mut left = IMAGE_BYTES;
        // 字体和静态素材优先，多个字体共用一个前缀时只解码一次。
        // 传统 .osk 通常没有 lazer 的布局文件，离屏实况 HUD 仍可使用成套按键图片。
        let has_keys = hud.iter().any(|c| c.kind == hud::Kind::Keys)
            || (files.has_sprite("inputoverlay-background")
                && files.has_sprite("inputoverlay-key"));
        let fonts = read_fonts(
            &mut files,
            &settings,
            &mut left,
            256 * 256 * 4,
            &[
                Typeface::Circle,
                Typeface::Score,
                Typeface::Combo,
                Typeface::Key,
            ],
        )?;
        let mut images = HashMap::new();
        let mut animations = Vec::new();
        let mut animation_cache = FrameCache::default();
        let mut remaining = 0;
        for &name in ELEMENTS {
            files.check()?;
            // 这些元素互为替代项，大型皮肤常同时携带两套转盘素材。
            let unused = match name {
                "inputoverlay-background" | "inputoverlay-key" => !has_keys,
                "spinner-bottom" | "spinner-middle2" | "spinner-top" | "spinner-middle"
                | "spinner-glow" => images.contains_key("spinner-circle"),
                "spinner-background" | "spinner-metre" | "spinner-osu" => {
                    !images.contains_key("spinner-circle")
                }
                "sliderb-nd" | "sliderb-spec" => images.contains_key("sliderb"),
                "scorebar-ki" | "scorebar-kidanger" | "scorebar-kidanger2" => {
                    images.contains_key("scorebar-marker")
                        || !images.contains_key("scorebar-colour")
                }
                "scorebar-marker" => !images.contains_key("scorebar-colour"),
                "scorebar-bg" => {
                    !images.contains_key("scorebar-colour")
                        && !hud.iter().any(|c| c.kind == hud::Kind::Health)
                }
                _ => false,
            };
            if unused {
                continue;
            }
            let prefix = if name == "sliderb" {
                name.to_owned()
            } else {
                format!("{name}-")
            };
            // 可能是含分数框、边框与按键槽的整屏底图。给静态首帧保留足够清晰度。
            let budget = if name == "scorebar-bg" {
                1536 * 864 * 4
            } else {
                element_budget(name)
            };
            if let Some(first) =
                animation_cache.read(&mut files, name, &format!("{prefix}0"), &mut left, budget)
            {
                let count = (1..MAX_FRAMES)
                    .find(|i| !files.has_sprite(&format!("{prefix}{i}")))
                    .unwrap_or(MAX_FRAMES);
                remaining += count - 1;
                animations.push((name, prefix, count));
                images.insert(name, vec![first]);
            } else if let Some(single) = sprite(&mut files, name, &mut left, budget) {
                images.insert(name, vec![single]);
            }
        }
        for name in parts.mod_icons.into_iter().flatten() {
            if !images.contains_key(name)
                && let Some(icon) = sprite(&mut files, name, &mut left, 256 * 256 * 4)
            {
                images.insert(name, vec![icon]);
            }
        }
        // 按尚未载入的帧数平摊余量。1×1 占位图用不完的预算自动回流给后面的动画。
        for (name, prefix, count) in animations {
            let frames = images.get_mut(name).unwrap();
            let mut unique = 1;
            for index in 1..count {
                files.check()?;
                let budget = element_budget(name).min(left / remaining);
                let allowance = if unique < MAX_UNIQUE_FRAMES {
                    budget
                } else {
                    0
                };
                let before = left;
                let Some(frame) = animation_cache.read(
                    &mut files,
                    name,
                    &format!("{prefix}{index}"),
                    &mut left,
                    allowance,
                ) else {
                    remaining -= count - index;
                    break;
                };
                remaining -= 1;
                unique += usize::from(before != left);
                frames.push(frame);
            }
        }
        files.check()?;
        ensure!(
            !images.is_empty()
                || !hud.is_empty()
                || fonts.iter().any(|font| !font.glyphs.is_empty())
                || !samples.is_empty()
                || !settings.colors.is_empty()
                || settings.slider_track.is_some()
                || settings.slider_border.is_some(),
            "未找到可用的 osu!standard 皮肤元素"
        );
        let frame_width = images
            .get("scorebar-bg")
            .and_then(|frames| frames.first())
            .and_then(|bg| hud::frame_width(&hud, bg));
        Ok(Self {
            name,
            hud,
            frame_width,
            settings,
            images,
            fonts,
            samples,
            source_bytes: source_bytes + IMAGE_BYTES - left,
            transforms: Transforms::new(TRANSFORM_BYTES),
        })
    }

    pub fn sample(&self, name: &str) -> Option<Arc<Vec<u8>>> {
        let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
        self.samples
            .get(stem)
            .or_else(|| self.samples.get(&stem.to_ascii_lowercase()))
            .cloned()
    }

    // 混音器已持有解码后的采样。切换音效只调整混音开关，不再读取压缩原件。
    pub fn discard_samples(&mut self) {
        let samples = std::mem::take(&mut self.samples);
        self.source_bytes -= samples.values().map(|bytes| bytes.len()).sum::<usize>();
    }

    pub fn shows_score(&self) -> bool {
        self.hud.iter().any(|c| matches!(c.kind, hud::Kind::Score))
    }

    pub fn has_hud(&self) -> bool {
        !self.hud.is_empty()
    }

    pub fn layered_hitsounds(&self) -> bool {
        self.settings.layered_hitsounds
    }

    pub fn bytes(&self) -> usize {
        self.source_bytes + self.transforms.bytes()
    }

    // 限制冷缓存时一帧内新生成的旋转、染色和透明度变体。
    // 击打特效、拖尾不能耗尽分数栏和光标本身的绘制预算。
    pub fn begin_objects(&self) {
        self.transforms.begin_layer(2 * MIB, 128);
    }

    pub fn begin_hud(&self) {
        self.transforms.begin_layer(512 * 1024, 64);
    }

    pub fn begin_cursor(&self) {
        self.transforms.begin_layer(640 * 640, 2);
    }

    pub fn release(&self, cx: &mut App) {
        self.transforms.release(cx);
        for sprite in self
            .images
            .values()
            .flatten()
            .chain(self.fonts.iter().flat_map(|f| f.glyphs.values()))
        {
            cx.drop_image(sprite.image.clone(), None);
        }
    }

    pub fn color(&self, combo: usize) -> Option<u32> {
        let colors = &self.settings.colors;
        // 传统皮肤首个 combo 使用 Combo2，最后一个回到 Combo1。
        (!colors.is_empty()).then(|| colors[(combo + 1) % colors.len()])
    }

    pub(crate) fn has_hud_frame(&self) -> bool {
        self.frame_width.is_some()
    }

    pub(crate) fn animated(&self, name: &str) -> bool {
        self.images.get(name).is_some_and(|images| images.len() > 1)
    }

    pub fn frame(&self, name: &str, ms: f32) -> Option<&Sprite> {
        let frames = self.images.get(name)?;
        if frames.len() == 1 {
            return frames.first();
        }
        let fps = self.settings.fps.unwrap_or(frames.len() as f32);
        let index = (ms.max(0.) * 0.001 * fps) as usize;
        if name.starts_with("hit") && !name.starts_with("hitcircle") {
            frames.get(index.min(frames.len() - 1))
        } else {
            frames.get(index % frames.len())
        }
    }

    /// 实况判定序列固定按 60 Hz 播放一次，最后一帧保持到淡出结束。
    /// 单帧图（含只有 -0 的序列）由上层额外做缩放和旋转。
    pub(crate) fn result_frame(&self, name: &str, age: f32) -> Option<(&Sprite, bool)> {
        let frames = self.images.get(name)?;
        let index = (age * 0.06) as usize;
        let sprite = frames.get(index).or_else(|| frames.last())?;
        Some((sprite, frames.len() == 1))
    }

    pub fn font(&self, face: Typeface) -> &Digits {
        &self.fonts[face as usize]
    }

    /// comboburst-0、-1 等是多张备选图而非连续动画帧。
    /// 随机模式以物件号作种子，反复拖回同一时刻仍然得到相同结果。
    pub fn burst(&self, index: usize, object: usize) -> Option<&Sprite> {
        let images = self.images.get("comboburst")?;
        let choice = if self.settings.random_burst {
            object.wrapping_mul(0x9e3779b9) ^ index
        } else {
            index
        };
        images.get(choice % images.len())
    }

    pub fn paint(
        &self,
        window: &mut Window,
        frame: &Sprite,
        center: Point<Pixels>,
        scale: f32,
        style: SpriteStyle,
    ) -> bool {
        let dim = size(px(frame.width * scale), px(frame.height * scale));
        let origin = center - point(dim.width * 0.5, dim.height * 0.5);
        self.transforms
            .paint(window, &frame.image, Bounds::new(origin, dim), style)
    }
}

fn element_budget(name: &str) -> usize {
    // 回放画布下方的血量条只占 161×15 个逻辑像素，保留整屏尺寸的逐帧
    // @2x 贴图会浪费几十 MiB。按像素面积设上限，宽高比和透明留白保持不变。
    match name {
        "spinner-background" | "spinner-clear" | "spinner-metre" => 1024 * 768 * 4,
        "scorebar-colour" => 384 * 80 * 4,
        "cursor" | "cursortrail" | "cursormiddle" | "cursor-ripple" | "followpoint"
        | "scorebar-marker" | "scorebar-ki" | "scorebar-kidanger" | "scorebar-kidanger2"
        | "sliderscorepoint" | "sliderpoint10" | "sliderpoint30" => 256 * 256 * 4,
        "particle300" | "particle100" | "particle50" => 128 * 128 * 4,
        "menu-button-background" => 1024 * 160 * 4,
        _ => 512 * 512 * 4,
    }
}

/// 许多长动画用同一张 PNG 停留数十帧。只在读皮肤期间保留最多 4 MiB 的压缩数据，
/// 相同内容共享 RenderImage 和 GPU 图集位置，保留原始播放周期。
#[derive(Default)]
struct FrameCache {
    entries: HashMap<(&'static str, bool), HashMap<Vec<u8>, Sprite>>,
    bytes: usize,
}

impl FrameCache {
    fn read(
        &mut self,
        files: &mut Files<'_>,
        name: &'static str,
        stem: &str,
        left: &mut usize,
        budget: usize,
    ) -> Option<Sprite> {
        read_sprite(files, stem, left, budget, Some((self, name)))
    }
}

fn sprite(files: &mut Files<'_>, stem: &str, left: &mut usize, budget: usize) -> Option<Sprite> {
    read_sprite(files, stem, left, budget, None)
}

fn read_sprite(
    files: &mut Files<'_>,
    stem: &str,
    left: &mut usize,
    budget: usize,
    mut cache: Option<(&mut FrameCache, &'static str)>,
) -> Option<Sprite> {
    let budget = budget.min(*left);
    // 血条背景可能有不同的署名和布局，按皮肤作者提供的高清版优先。动画保持同一套像素预算。
    let mut variants = [("@2x.png", 2.), (".png", 1.)];
    if (stem.starts_with("scorebar-") && !stem.starts_with("scorebar-bg"))
        || matches!(
            stem,
            "spinner-background" | "spinner-clear" | "spinner-metre"
        )
    {
        variants.reverse();
    }
    for (suffix, factor) in variants {
        let Some(bytes) = files.read(&format!("{stem}{suffix}"), 12 * MIB) else {
            continue;
        };
        if let Some((cache, name)) = cache.as_ref()
            && let Some(frame) = cache
                .entries
                .get(&(name, factor == 2.))
                .and_then(|group| group.get(&bytes))
        {
            return Some(frame.clone());
        }
        if budget < 4 {
            return None;
        }
        let Ok((image, width, height)) = sprite::decode_skin(&bytes, budget) else {
            continue;
        };
        *left -= image.as_bytes(0).unwrap().len();
        let frame = Sprite {
            width: width as f32 / factor,
            height: height as f32 / factor,
            image,
        };
        if let Some((cache, name)) = cache.as_mut()
            && cache.bytes + bytes.len() <= 4 * MIB
        {
            cache.bytes += bytes.len();
            cache
                .entries
                .entry((name, factor == 2.))
                .or_default()
                .insert(bytes, frame.clone());
        }
        return Some(frame);
    }
    None
}

fn read_fonts(
    files: &mut Files<'_>,
    settings: &Settings,
    left: &mut usize,
    cap: usize,
    faces: &[Typeface],
) -> Result<[Digits; 4]> {
    let mut fonts = <[Digits; 4]>::default();
    let mut glyphs = HashMap::<String, Sprite>::new();
    for face in faces {
        let font = &mut fonts[*face as usize];
        let cfg = &settings.fonts[*face as usize];
        let characters = match face {
            Typeface::Circle => "0123456789",
            Typeface::Score => "0123456789.%",
            Typeface::Combo => "0123456789x",
            Typeface::Key => "0123456789,x",
        };
        font.overlap = cfg.overlap;
        for c in characters.chars() {
            files.check()?;
            let suffix = match c {
                '.' => "dot".to_owned(),
                '%' => "percent".to_owned(),
                ',' => "comma".to_owned(),
                _ => c.to_string(),
            };
            let name = format!("{}-{suffix}", cfg.prefix);
            let glyph = if let Some(glyph) = glyphs.get(&name) {
                glyph.clone()
            } else if let Some(glyph) = sprite(files, &name, left, cap) {
                glyphs.insert(name, glyph.clone());
                glyph
            } else {
                continue;
            };
            font.glyphs.insert(c, glyph);
        }
    }
    Ok(fonts)
}
