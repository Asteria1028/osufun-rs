//! 只读本机谱面包里的 .osb 和 .osu 内嵌事件。所有计时均使用谱面毫秒，
//! 快进、倒放查帧和动态变速只需要播放器提供当前时间。

pub(crate) mod offline;
mod parser;
mod render;
mod timeline;
mod triggers;

#[cfg(test)]
mod tests;

pub(crate) use render::layer;

use crate::{
    lazer::music::normalized,
    preview::{Reader, recording::judgement::Judgements},
    replay::Replay,
    skin::{
        Skin,
        sprite::{Transforms, decode},
    },
};
use anyhow::{Result, ensure};
use gpui_kit::{App, RenderImage};
use parser::{Document, Spec};
use render::Scene;
use rosu_map::Beatmap;
use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use triggers::{Health, Triggers};

const MIB: usize = 1024 * 1024;
const IMAGE_BUDGET: usize = 80 * MIB;
const MAX_FRAMES: usize = 4096;

/// 视频解码由独立的播放层负责。这里仅保存脚本中的起点、资源名和偏移。
#[derive(Clone, Debug)]
pub(crate) struct Video {
    pub ms: f32,
    pub name: String,
    pub x: f32,
    pub y: f32,
}

pub(crate) struct Sample {
    pub ms: f32,
    pub name: String,
    pub volume: f32,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Layer {
    Background,
    Fail,
    Pass,
    Foreground,
    Overlay,
}

impl Layer {
    fn visible(self, passing: bool) -> bool {
        match self {
            Self::Fail => !passing,
            Self::Pass => passing,
            _ => true,
        }
    }
}

/// 在加载阶段按原因汇总，同一条缺失贴图只计一次。UI 只需展示一条短提示。
#[derive(Default, PartialEq, Eq, Clone, Copy)]
struct Issues {
    script: bool,
    ambiguous: bool,
    skin: bool,
    commands: bool,
    limit: bool,
    missing: usize,
    failed: usize,
    samples: usize,
}

// 脚本、触发时刻与音效独立于纹理。关掉故事板时只保留这部分，
// 再开启时无需重新解析谱面、计算判定或中断正在播放的音频。
struct Script {
    samples: Vec<Sample>,
    video: Option<Video>,
    widescreen: bool,
    health: Health,
    sprites: Vec<Arc<Spec>>,
    use_skin: bool,
    issues: Issues,
}

pub(crate) struct Storyboard {
    script: Arc<Script>,
    scenes: [Scene; 2],
    images: Vec<Texture>,
    transforms: Transforms,
    issues: Issues,
}

struct Texture {
    image: Arc<RenderImage>,
    // @2x 皮肤和为预算缩小的资源保留原始逻辑尺寸。
    size: [f32; 2],
    borrowed: bool,
    uniform_alpha: Option<f32>,
    solid: Option<[u8; 4]>,
}

impl Texture {
    fn new(image: Arc<RenderImage>, logical: Option<[f32; 2]>) -> Self {
        let dim = image.size(0);
        let size = logical.unwrap_or([dim.width.0 as f32, dim.height.0 as f32]);
        let pixels = image.as_bytes(0).unwrap().as_chunks::<4>().0;
        // 记录固定透明度。颜色动画只需要两个端点纹理，逐帧改变 GPU 混合权重。
        let uniform_alpha = pixels
            .first()
            .map(|p| p[3])
            .filter(|a| pixels.iter().all(|p| p[3] == *a))
            .map(|a| f32::from(a) / 255.);
        let solid = pixels
            .first()
            .copied()
            .filter(|c| pixels.len() <= 4096 && pixels.iter().all(|p| p == c));
        Self {
            image,
            size,
            borrowed: logical.is_some(),
            uniform_alpha,
            solid,
        }
    }
}

struct Sprite {
    spec: Arc<Spec>,
    frames: Frames,
}

type Frames = Arc<[Option<usize>]>;

impl Sprite {
    fn frame(&self, elapsed: f32) -> Option<usize> {
        let n = (elapsed / self.spec.delay) as usize;
        let count = self.frames.len();
        let frame = if self.spec.once {
            n.min(count - 1)
        } else {
            n % count
        };
        self.frames[frame]
    }
}

/// lazer 在同一谱面集只读取一个主 .osb。兼容仅有一份但文件名不标准的旧包，
/// 多份脚本时按元数据选择，避免把其余草稿也叠加并重复播放采样。
fn main_script<'a>(map: &Beatmap, files: &[&'a String]) -> Option<&'a str> {
    match files {
        [] => return None,
        [only] => return Some(only),
        _ => {}
    }
    let mut title = if map.artist.is_empty() {
        let audio = map.audio_file.rsplit(['/', '\\']).next()?;
        audio
            .rsplit_once('.')
            .map_or(audio, |(stem, _)| stem)
            .to_owned()
    } else {
        format!("{} - {}", map.artist, map.title)
    };
    if !map.creator.is_empty() {
        title.push_str(&format!(" ({})", map.creator));
    }
    title.retain(|c| {
        !c.is_control() && !matches!(c, '"' | '*' | '?' | ':' | '/' | '\\' | '<' | '>' | '|')
    });
    let expected = normalized(&format!("{title}.osb"));
    files
        .iter()
        .find(|name| normalized(name) == expected)
        .map(|name| name.as_str())
}

impl Storyboard {
    #[cfg(test)]
    pub fn load(
        map_bytes: &[u8],
        map: &Beatmap,
        reader: &mut Reader<'_>,
        replay: &Replay,
        judgements: &Judgements,
        cancel: &AtomicBool,
    ) -> Result<Self> {
        Self::load_with_skin(map_bytes, map, reader, replay, judgements, None, cancel)
    }

    #[cfg(test)]
    fn load_with_skin(
        map_bytes: &[u8],
        map: &Beatmap,
        reader: &mut Reader<'_>,
        replay: &Replay,
        judgements: &Judgements,
        skin: Option<&Skin>,
        cancel: &AtomicBool,
    ) -> Result<Self> {
        Self::parse(map_bytes, map, reader, replay, judgements, cancel)?
            .load_images(reader, skin, cancel)
    }

    pub fn parse(
        map_bytes: &[u8],
        map: &Beatmap,
        reader: &mut Reader<'_>,
        replay: &Replay,
        judgements: &Judgements,
        cancel: &AtomicBool,
    ) -> Result<Self> {
        Self::parse_script(
            map_bytes,
            map,
            reader,
            Triggers::new(map, judgements, replay.health()),
            cancel,
        )
    }

    pub(crate) fn for_music(
        map_bytes: &[u8],
        map: &Beatmap,
        reader: &mut Reader<'_>,
        cancel: &AtomicBool,
    ) -> Result<Self> {
        // 播放器只还原时间轴，保持通过图层，不虚构击打、判定和血量事件。
        Self::parse_script(
            map_bytes,
            map,
            reader,
            Triggers::new(map, &Judgements::default(), &[]),
            cancel,
        )
    }

    fn parse_script(
        map_bytes: &[u8],
        map: &Beatmap,
        reader: &mut Reader<'_>,
        mut triggers: Triggers<'_>,
        cancel: &AtomicBool,
    ) -> Result<Self> {
        ensure!(!cancel.load(Ordering::Relaxed), "已取消");
        let mut doc = Document::default();
        let mut names = reader.names()?;
        names.sort_unstable();
        // 同层中主难度的精灵先画，外置脚本追加在其后。变量也按相同次序解析。
        doc.parse(map_bytes, map.format_version, &mut triggers, cancel)?;
        let scripts: Vec<_> = names
            .iter()
            .filter(|n| {
                n.rsplit_once('.')
                    .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("osb"))
            })
            .collect();
        if let Some(name) = main_script(map, &scripts) {
            match reader.read(name, 24 * MIB as u64, cancel) {
                Ok(bytes) => doc.parse(&bytes, map.format_version, &mut triggers, cancel)?,
                Err(_) => doc.issues.script = true,
            }
        } else if !scripts.is_empty() {
            doc.issues.ambiguous = true;
        }
        doc.samples.sort_by(|a, b| a.ms.total_cmp(&b.ms));
        let mut assets = HashMap::new();
        if !doc.samples.is_empty() || !doc.videos.is_empty() {
            for name in names {
                if name.len() <= 1024 {
                    assets.entry(normalized(&name)).or_insert(name);
                }
            }
        }
        // 视频层仅播放一个文件。选择同层最后一条存在的声明，外置脚本写错
        // 文件名时仍能使用内嵌视频。全部丢失则把声明留给视频层显示具体原因。
        let video = doc
            .videos
            .iter()
            .rev()
            .find_map(|v| {
                let name = assets.get(&v.name)?;
                Some(Video {
                    name: name.clone(),
                    ..v.clone()
                })
            })
            .or_else(|| doc.videos.pop());
        doc.samples.retain(|sample| {
            if !assets.contains_key(&sample.name)
                && !["wav", "ogg", "mp3"]
                    .iter()
                    .any(|ext| assets.contains_key(&format!("{}.{ext}", sample.name)))
            {
                doc.issues.samples += 1;
                return false;
            }
            true
        });
        Ok(Self::from_script(Arc::new(Script {
            samples: doc.samples,
            video,
            widescreen: doc.widescreen.unwrap_or(map.widescreen_storyboard),
            health: triggers.health,
            sprites: doc.sprites.into_iter().map(Arc::new).collect(),
            use_skin: doc.use_skin,
            issues: doc.issues,
        })))
    }

    fn from_script(script: Arc<Script>) -> Self {
        Self {
            issues: script.issues,
            script,
            scenes: std::array::from_fn(|_| Scene::new(Vec::new())),
            images: Vec::new(),
            transforms: Transforms::new(24 * MIB),
        }
    }

    pub fn without_images(&self) -> Self {
        Self::from_script(self.script.clone())
    }

    pub fn has_sprites(&self) -> bool {
        !self.script.sprites.is_empty()
    }

    pub(crate) fn uses_skin_images(&self) -> bool {
        self.script.use_skin && self.has_sprites()
    }

    pub fn samples(&self) -> &[Sample] {
        &self.script.samples
    }

    pub fn load_images(
        mut self,
        reader: &mut Reader<'_>,
        skin: Option<&Skin>,
        cancel: &AtomicBool,
    ) -> Result<Self> {
        ensure!(!cancel.load(Ordering::Relaxed), "已取消");
        if !self.has_sprites() {
            return Ok(self);
        }
        let mut textures = Textures {
            skin: skin.filter(|_| self.script.use_skin),
            issues: self.script.issues,
            ..Default::default()
        };
        let mut names = reader.names()?;
        names.sort_unstable();
        for name in names {
            if name.len() <= 1024 {
                textures.names.entry(normalized(&name)).or_insert(name);
            }
        }
        let mut scenes: [Vec<Sprite>; 2] = Default::default();
        for spec in &self.script.sprites {
            ensure!(!cancel.load(Ordering::Relaxed), "已取消");
            let overlay = usize::from(spec.layer == Layer::Overlay);
            if let Some(frames) = textures.frames(spec, reader, cancel)? {
                scenes[overlay].push(Sprite {
                    spec: spec.clone(),
                    frames,
                });
            }
        }
        ensure!(!cancel.load(Ordering::Relaxed), "已取消");
        textures.issues.skin =
            self.script.use_skin && textures.skin.is_none() && textures.issues.missing > 0;
        self.images = textures.images;
        self.scenes = scenes.map(Scene::new);
        self.issues = textures.issues;
        Ok(self)
    }

    pub fn is_empty(&self) -> bool {
        !self.has_visuals() && self.samples().is_empty() && self.video().is_none()
    }

    pub fn video(&self) -> Option<&Video> {
        self.script.video.as_ref()
    }

    pub fn has_visuals(&self) -> bool {
        !self.images.is_empty()
    }

    pub fn incomplete(&self) -> bool {
        self.issues != Issues::default()
    }

    pub fn warning(&self) -> Option<String> {
        if !self.incomplete() {
            return None;
        }
        let issues = &self.issues;
        let mut reasons = Vec::new();
        if issues.script {
            reasons.push("脚本无法读取".to_owned());
        }
        if issues.ambiguous {
            reasons.push("多份脚本中未匹配到主文件".to_owned());
        }
        if issues.skin {
            reasons.push("未加载旧皮肤精灵".to_owned());
        }
        if issues.missing > 0 {
            reasons.push(format!("缺少 {} 张贴图", issues.missing));
        }
        if issues.failed > 0 {
            reasons.push(format!("{} 张贴图无效或过大", issues.failed));
        }
        if issues.samples > 0 {
            reasons.push(format!("缺少 {} 个音效", issues.samples));
        }
        if issues.commands {
            reasons.push("跳过无效或不支持的命令".to_owned());
        }
        if issues.limit {
            reasons.push("已达资源上限".to_owned());
        }
        let label = if !self.has_visuals()
            && self.video().is_none()
            && (issues.missing > 0 || issues.failed > 0 || issues.script || issues.ambiguous)
        {
            "故事板已回退到谱面背景"
        } else {
            "故事板"
        };
        Some(format!("{label} · {}", reasons.join("，")))
    }

    pub fn release(&self, cx: &mut App) {
        self.transforms.release(cx);
        for texture in &self.images {
            if !texture.borrowed {
                cx.drop_image(texture.image.clone(), None);
            }
        }
    }
}

// 只在后台加载阶段保留文件名和索引表。原图在多精灵和动画间共享，
// 读取失败也缓存结果，避免缺失文件触发大量重复 IO。
#[derive(Default)]
struct Textures<'a> {
    skin: Option<&'a Skin>,
    skin_ids: HashMap<usize, usize>,
    names: HashMap<String, String>,
    sequences: HashMap<(String, usize), Option<Frames>>,
    ids: HashMap<String, Option<usize>>,
    images: Vec<Texture>,
    decoded: usize,
    encoded: usize,
    frame_count: usize,
    issues: Issues,
}

impl Textures<'_> {
    fn frames(
        &mut self,
        spec: &Spec,
        reader: &mut Reader<'_>,
        cancel: &AtomicBool,
    ) -> Result<Option<Frames>> {
        let key = (spec.name.clone(), spec.frames);
        if let Some(frames) = self.sequences.get(&key) {
            return Ok(frames.clone());
        }
        // 与 lazer 一致，皮肤存在同名动画时采用皮肤的完整序列；
        // 缺少该资源才读取谱面文件。借用的贴图由皮肤独立管理和释放。
        if let Some(skin) = self.skin
            && let Some(frames) = skin.storyboard_frames(&spec.name)
        {
            let count = if spec.frames == 0 { 1 } else { frames.len() };
            if self.frame_count + count > MAX_FRAMES {
                self.issues.limit = true;
                return Ok(None);
            }
            self.frame_count += count;
            let mut sequence = Vec::with_capacity(count);
            for (image, w, h) in frames.take(count) {
                let id = self.skin_ids.entry(image.id.0).or_insert_with(|| {
                    let index = self.images.len();
                    self.images.push(Texture::new(image, Some([w, h])));
                    index
                });
                sequence.push(Some(*id));
            }
            let sequence = Some(Frames::from(sequence));
            self.sequences.insert(key, sequence.clone());
            return Ok(sequence);
        }
        let count = spec.frames.max(1);
        if self.frame_count + count > MAX_FRAMES {
            self.issues.limit = true;
            return Ok(None);
        }
        self.frame_count += count;
        let mut frames = Vec::with_capacity(count);
        for i in 0..count {
            ensure!(!cancel.load(Ordering::Relaxed), "已取消");
            let name = if spec.frames == 0 {
                spec.name.clone()
            } else if let Some((stem, ext)) = spec.name.rsplit_once('.') {
                format!("{stem}{i}.{ext}")
            } else {
                format!("{}{i}", spec.name)
            };
            let id = if let Some(cached) = self.ids.get(&name) {
                *cached
            } else {
                let id = self.load(&name, reader, cancel);
                self.ids.insert(name, id);
                id
            };
            frames.push(id);
        }
        // 少数动画帧丢失时保留上一张，开头缺帧则沿用第一张可用图。
        // 仍以原始帧下标播放，避免删掉缺帧后动画整体提前。
        let sequence = if let Some(mut previous) = frames.iter().flatten().copied().next() {
            for frame in &mut frames {
                previous = *frame.get_or_insert(previous);
            }
            Some(Frames::from(frames))
        } else {
            None
        };
        self.sequences.insert(key, sequence.clone());
        Ok(sequence)
    }

    fn load(&mut self, name: &str, reader: &mut Reader<'_>, cancel: &AtomicBool) -> Option<usize> {
        let max_pixels = ((IMAGE_BUDGET - self.decoded) / 4).min(8 * MIB);
        let limit = (96 * MIB - self.encoded).min(16 * MIB);
        if max_pixels == 0 || limit == 0 {
            self.issues.limit = true;
            return None;
        }
        let Some(name) = self.names.get(name) else {
            self.issues.missing += 1;
            return None;
        };
        let Ok(bytes) = reader.read(name, limit as u64, cancel) else {
            self.issues.failed += 1;
            return None;
        };
        self.encoded += bytes.len();
        let Ok(image) = decode(&bytes, max_pixels) else {
            self.issues.failed += 1;
            return None;
        };
        self.decoded += image.as_bytes(0)?.len();
        let id = self.images.len();
        self.images.push(Texture::new(image, None));
        Some(id)
    }
}
