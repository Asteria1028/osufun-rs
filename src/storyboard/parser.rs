//! .osu 和 .osb 共用 Events 语法。只保存可绘制的精灵和有效的采样，
//! 未知或损坏的单条命令不影响其余部分，也不阻断主回放。

use super::{
    Issues, Layer, Sample, Video,
    timeline::{Key, Property, Repeat, Timeline},
    triggers::Triggers,
};
use anyhow::{Result, ensure};
use std::{
    borrow::Cow,
    collections::HashMap,
    sync::atomic::{AtomicBool, Ordering},
};

const MAX_LINE: usize = 8192;
const MAX_SPRITES: usize = 32_768;
const MAX_SAMPLES: usize = 16_384;
const MAX_KEYS: usize = 400_000;
const MAX_DEPTH: usize = 8;

pub(super) struct Spec {
    pub layer: Layer,
    pub origin: [f32; 2],
    pub name: String,
    pub frames: usize,
    pub delay: f32,
    pub once: bool,
    pub timeline: Timeline,
}

#[derive(Default)]
pub(super) struct Document {
    pub sprites: Vec<Spec>,
    pub samples: Vec<Sample>,
    pub videos: Vec<Video>,
    pub issues: Issues,
    pub widescreen: Option<bool>,
    pub use_skin: bool,
    variables: HashMap<String, String>,
    variable_bytes: usize,
    keys: usize,
    groups: usize,
    expanded: usize,
}

impl Document {
    fn finish(&mut self, current: &mut Option<Spec>) {
        if let Some(mut sprite) = current.take()
            && sprite.timeline.prepare()
        {
            self.sprites.push(sprite);
        }
    }

    pub fn parse(
        &mut self,
        bytes: &[u8],
        version: i32,
        triggers: &mut Triggers<'_>,
        cancel: &AtomicBool,
    ) -> Result<()> {
        let mut section = "";
        let mut current: Option<Spec> = None;
        // 官方格式通常只有一层 L/T。对多层写法按相对缩进扩展，
        // 记录实际空格数，使一个 Tab、双空格和下划线都能形成层级。
        let mut indent = Vec::with_capacity(MAX_DEPTH);
        let mut skipped = None;
        let mut version = version;
        let text = decode_text(bytes);
        for (index, raw) in text.trim_start_matches('\u{feff}').lines().enumerate() {
            if index % 256 == 0 {
                ensure!(!cancel.load(Ordering::Relaxed), "已取消");
            }
            let line = raw.trim();
            if let Some(v) = line.strip_prefix("osu file format v")
                && let Ok(format) = v.parse::<i32>()
            {
                version = format;
                continue;
            }
            if line.starts_with('[') {
                self.finish(&mut current);
                section = line;
                continue;
            }
            if section == "[General]" {
                if let Some((name, value)) = line.split_once(':') {
                    match name.trim() {
                        "WidescreenStoryboard" => self.widescreen = Some(value.trim() == "1"),
                        "UseSkinSprites" => self.use_skin = value.trim() == "1",
                        _ => {}
                    }
                }
                continue;
            }
            if !matches!(section, "[Events]" | "[Variables]")
                || line.is_empty()
                || line.starts_with("//")
            {
                continue;
            }
            if section == "[Variables]" {
                if raw.len() > MAX_LINE
                    || self.variables.len() >= 4096
                    || self.variable_bytes + raw.len() > 2 * 1024 * 1024
                {
                    self.issues.limit = true;
                    continue;
                }
                if let Some((name, value)) = line.split_once('=')
                    && name.starts_with('$')
                    && (2..=65).contains(&name.len())
                {
                    self.variables
                        .insert(name.trim().to_owned(), value.to_owned());
                    self.variable_bytes += raw.len();
                }
                continue;
            }

            // 变量可能包含整条命令及其缩进，先替换再判断父子关系。
            let expanded = if raw.len() > MAX_LINE {
                None
            } else {
                expand(raw, &self.variables)
            };
            let line = expanded.as_deref().unwrap_or(raw);
            let content = line.trim_start_matches([' ', '_', '\t']);
            let depth = line.len() - content.len();
            if depth == 0 {
                self.finish(&mut current);
                indent.clear();
            }
            if skipped.is_some_and(|bad| depth > bad) {
                continue;
            }
            skipped = None;
            while indent.last().is_some_and(|&i| i >= depth) {
                indent.pop();
            }
            if expanded.is_none() {
                self.issues.limit = true;
                skipped = Some(depth);
                continue;
            }
            if self.sprites.len() >= MAX_SPRITES
                || self.keys >= MAX_KEYS
                || self.groups >= MAX_SPRITES
                || self.expanded >= 64 * 1024 * 1024
            {
                self.issues.limit = true;
                break;
            }
            self.expanded += line.len();
            let mut quoted = false;
            let fields: Vec<_> = content
                .split(|c| {
                    if c == '"' {
                        quoted = !quoted;
                    }
                    !quoted && c == ','
                })
                .map(|f| f.trim().trim_matches('"'))
                .collect();
            if quoted || fields.len() > 512 {
                self.issues.commands = true;
                skipped = Some(depth);
                continue;
            }

            if depth == 0 {
                match fields[0] {
                    "Sprite" | "4" | "Animation" | "6" => {
                        current = sprite(&fields, version);
                        self.issues.commands |= current.is_none();
                    }
                    "Sample" | "5" => {
                        if let Some((sample, layer)) = sample(&fields) {
                            if self.samples.len() >= MAX_SAMPLES {
                                self.issues.limit = true;
                            } else if layer.visible(triggers.health.passing(sample.ms))
                                && sample.volume > 0.
                            {
                                self.samples.push(sample);
                            }
                        } else {
                            self.issues.commands = true;
                        }
                    }
                    // 古早谱面会把静态背景误写为 Video。只接受视频扩展名。
                    "Video" | "1" if fields.get(2).is_some_and(|name| is_video(name)) => {
                        if self.videos.len() >= 64 {
                            self.issues.limit = true;
                        } else if let Some(video) = video(&fields) {
                            self.videos.push(video);
                        } else {
                            self.issues.commands = true;
                        }
                    }
                    _ => {}
                }
                continue;
            }

            let Some(spec) = &mut current else { continue };
            if matches!(fields[0], "L" | "T") {
                if indent.len() >= MAX_DEPTH {
                    self.issues.limit = true;
                    skipped = Some(depth);
                } else if let Some(group) = repeat(&fields, triggers, !indent.is_empty()) {
                    spec.timeline.begin(group, indent.len());
                    self.groups += 1;
                    indent.push(depth);
                } else {
                    // 子命令不应因为父触发器无效而变成常驻效果。
                    self.issues.commands = true;
                    skipped = Some(depth);
                }
                continue;
            }
            if keys(&fields, &mut spec.timeline, indent.len(), &mut self.keys).is_none() {
                self.issues.commands = true;
            }
        }
        self.finish(&mut current);
        Ok(())
    }
}

fn decode_text(bytes: &[u8]) -> Cow<'_, str> {
    if bytes.starts_with(&[0xff, 0xfe]) || bytes.starts_with(&[0xfe, 0xff]) {
        let little = bytes[0] == 0xff;
        let units = bytes[2..].as_chunks::<2>().0.iter().map(|pair| {
            if little {
                u16::from_le_bytes([pair[0], pair[1]])
            } else {
                u16::from_be_bytes([pair[0], pair[1]])
            }
        });
        return Cow::Owned(
            char::decode_utf16(units)
                .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
                .collect(),
        );
    }
    String::from_utf8_lossy(bytes)
}

fn expand<'a>(line: &'a str, vars: &HashMap<String, String>) -> Option<Cow<'a, str>> {
    let mut result = Cow::Borrowed(line);
    if vars.is_empty() {
        return Some(result);
    }
    // 变量可以嵌套，也可以直接拼在文件名/命令里。限制替换层数和输出，
    // 防止自引用变量或恶意放大导致工作线程占满内存。
    for _ in 0..4 {
        if !result.contains('$') {
            break;
        }
        let mut rest = result.as_ref();
        let mut output = String::with_capacity(rest.len());
        let mut changed = false;
        while let Some(i) = rest.find('$') {
            output.push_str(&rest[..i]);
            rest = &rest[i..];
            // 只试当前字段内的最长前缀。尤其在 "$a,$b,$c" 这类高频用法中，
            // 无须反复用整条命令的后半部分查表。
            let limit = rest.floor_char_boundary(rest.len().min(65));
            let field = &rest[1..limit];
            let end = 1 + field.find([',', '"', '$']).unwrap_or(field.len());
            let found = rest[..end]
                .char_indices()
                .rev()
                .take_while(|&(i, _)| i > 0)
                .find_map(|(i, c)| {
                    let n = i + c.len_utf8();
                    vars.get(&rest[..n]).map(|value| (n, value.as_str()))
                });
            if let Some((len, value)) = found {
                output.push_str(value);
                rest = &rest[len..];
                changed = true;
            } else {
                output.push('$');
                rest = &rest[1..];
            }
            if output.len() > MAX_LINE {
                return None;
            }
        }
        if !changed {
            break;
        }
        output.push_str(rest);
        if output.len() > MAX_LINE {
            return None;
        }
        result = Cow::Owned(output);
    }
    Some(result)
}

fn number(field: &str) -> Option<f32> {
    let v: f32 = field.parse().ok()?;
    (v.is_finite() && v.abs() <= 2_147_483_648.).then_some(v)
}

fn optional(field: Option<&&str>, default: f32) -> Option<f32> {
    match field {
        None | Some(&"") => Some(default),
        Some(value) => number(value),
    }
}

fn asset(name: &str) -> Option<String> {
    let name = crate::lazer::music::normalized(name);
    if name.is_empty()
        || name.len() > 512
        || name.contains(':')
        || name.chars().any(char::is_control)
        || name.starts_with('/')
        || name.split('/').any(|part| matches!(part, ".." | "." | ""))
    {
        return None;
    }
    Some(name)
}

fn layer(name: &str) -> Option<Layer> {
    Some(match name {
        "Background" | "0" => Layer::Background,
        "Fail" | "1" => Layer::Fail,
        "Pass" | "2" => Layer::Pass,
        "Foreground" | "3" => Layer::Foreground,
        "Overlay" | "4" => Layer::Overlay,
        _ => return None,
    })
}

fn sprite(f: &[&str], version: i32) -> Option<Spec> {
    let origin = match *f.get(2)? {
        "TopLeft" | "0" | "Custom" | "6" => [0., 0.],
        "Centre" | "Center" | "1" => [0.5, 0.5],
        "CentreLeft" | "CenterLeft" | "2" => [0., 0.5],
        "TopRight" | "3" => [1., 0.],
        "BottomCentre" | "BottomCenter" | "4" => [0.5, 1.],
        "TopCentre" | "TopCenter" | "5" => [0.5, 0.],
        "CentreRight" | "CenterRight" | "7" => [1., 0.5],
        "BottomLeft" | "8" => [0., 1.],
        "BottomRight" | "9" => [1., 1.],
        _ => return None,
    };
    let mut frames = 0;
    let mut delay = 1.;
    if matches!(f[0], "Animation" | "6") {
        frames = f.get(6)?.parse().ok()?;
        delay = number(f.get(7)?)?;
        if version < 6 {
            delay = (0.015 * delay).round() * 1.186 * (1000. / 60.);
        }
        if !(1..=1024).contains(&frames) || delay <= 0. {
            return None;
        }
    }
    Some(Spec {
        layer: layer(f[1])?,
        origin,
        name: asset(f.get(3)?)?,
        frames,
        delay,
        once: matches!(f.get(8), Some(&"LoopOnce" | &"1")),
        timeline: Timeline::new([number(f.get(4)?)?, number(f.get(5)?)?]),
    })
}

fn is_video(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(_, ext)| {
        [
            "mp4", "mov", "avi", "flv", "mpg", "wmv", "m4v", "webm", "mkv", "mpeg",
        ]
        .iter()
        .any(|kind| kind.eq_ignore_ascii_case(ext))
    })
}

fn video(f: &[&str]) -> Option<Video> {
    Some(Video {
        ms: number(f.get(1)?)?,
        name: asset(f.get(2)?)?,
        x: optional(f.get(3), 0.)?,
        y: optional(f.get(4), 0.)?,
    })
}

fn sample(f: &[&str]) -> Option<(Sample, Layer)> {
    Some((
        Sample {
            ms: number(f.get(1)?)?,
            name: asset(f.get(3)?)?,
            volume: optional(f.get(4), 100.)?.clamp(0., 100.) / 100.,
        },
        layer(f.get(2)?)?,
    ))
}

fn repeat(f: &[&str], triggers: &mut Triggers<'_>, nested: bool) -> Option<Repeat> {
    if f[0] == "L" {
        let count = f.get(2)?.parse::<i32>().ok()?.max(1) as u32;
        if count > 1_000_000 {
            return None;
        }
        Some(Repeat::Loop {
            start: number(f.get(1)?)?,
            count,
        })
    } else {
        let start = optional(f.get(2), if nested { 0. } else { f32::NEG_INFINITY })?;
        let end = optional(f.get(3), f32::INFINITY)?;
        let number = match f.get(4) {
            None | Some(&"") => 0,
            Some(n) => n.parse().ok()?,
        };
        // 嵌套触发器以父组起点为零，必须给出有限窗口，才能确定父循环周期。
        if end < start || (nested && (start < 0. || !end.is_finite())) {
            return None;
        }
        Some(Repeat::Trigger {
            events: triggers.events(f.get(1)?)?,
            start,
            end,
            number,
        })
    }
}

fn keys(f: &[&str], timeline: &mut Timeline, nested: usize, count: &mut usize) -> Option<()> {
    use Property::*;
    let start = number(f.get(2)?)?;
    let end = optional(f.get(3), start)?.max(start);
    let easing = f[1].parse().ok()?;
    if easing > 34 {
        return None;
    }
    let (width, first, second) = match f[0] {
        "F" => (1, Opacity, None),
        "M" => (2, X, Some(Y)),
        "MX" => (1, X, None),
        "MY" => (1, Y, None),
        "S" => (1, ScaleX, Some(ScaleY)),
        "V" => (2, ScaleX, Some(ScaleY)),
        "R" => (1, Rotation, None),
        "C" => (3, Colour, None),
        "P" => {
            let property = match *f.get(4)? {
                "H" => FlipX,
                "V" => FlipY,
                "A" => Additive,
                _ => return None,
            };
            timeline.add(
                Key {
                    property,
                    start,
                    end,
                    easing,
                    from: [0.; 3],
                    to: [0.; 3],
                },
                nested,
            );
            *count += 1;
            return Some(());
        }
        _ => return None,
    };

    let mut fields = f.get(4..)?;
    while fields.last() == Some(&"") {
        fields = &fields[..fields.len() - 1];
    }
    if fields.is_empty() || !fields.len().is_multiple_of(width) {
        return None;
    }
    let n = fields.len() / width;
    let value = |index: usize| {
        let mut v = [0.; 3];
        for i in 0..width {
            v[i] = number(fields[index * width + i])?;
        }
        Some(v)
    };
    // 连写命令如 F,0,0,100,0,1,0 是两个等长区间。
    let mut from = value(0)?;
    for segment in 0..(n - 1).max(1) {
        let to = value((segment + 1).min(n - 1))?;
        let offset = (end - start) * segment as f32;
        let mut key = Key {
            property: first,
            start: start + offset,
            end: end + offset,
            easing,
            from,
            to,
        };
        timeline.add(key, nested);
        *count += 1;
        if let Some(property) = second {
            key.property = property;
            key.from[0] = from[width - 1];
            key.to[0] = to[width - 1];
            timeline.add(key, nested);
            *count += 1;
        }
        from = to;
    }
    Some(())
}
