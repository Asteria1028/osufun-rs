//! 把同一属性的关键帧放在一起。按谱面时间直接求值，循环次数不影响内存，
//! 暂停、跳转和回看都不需要从头执行命令或保存前一帧的状态。

use std::{f32::consts::PI, sync::Arc};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Property {
    Opacity,
    X,
    Y,
    ScaleX,
    ScaleY,
    Rotation,
    Colour,
    FlipX,
    FlipY,
    Additive,
}

const SLOTS: usize = Property::Additive as usize + 1;

#[derive(Clone, Copy)]
pub(super) struct Key {
    pub property: Property,
    pub start: f32,
    pub end: f32,
    pub easing: u8,
    pub from: [f32; 3],
    pub to: [f32; 3],
}

pub(super) enum Repeat {
    Once,
    Loop {
        start: f32,
        count: u32,
    },
    Trigger {
        events: Arc<[f32]>,
        start: f32,
        end: f32,
        number: i32,
    },
}

#[derive(Clone, Copy)]
struct Span {
    first: f32,
    last: f32,
}

impl Span {
    const EMPTY: Self = Self {
        first: f32::INFINITY,
        last: f32::NEG_INFINITY,
    };

    fn include(&mut self, other: Self) {
        self.first = self.first.min(other.first);
        self.last = self.last.max(other.last);
    }

    fn contains(self, ms: f32) -> bool {
        (self.first..=self.last).contains(&ms)
    }

    fn shifted(self, first: f32, last: f32) -> Self {
        if self.first > self.last {
            return Self::EMPTY;
        }
        // 多重循环的理论长度可以远超回放。限制在文件时间戳的表示范围，
        // 防止逐层相乘溢出，回放自身最长仅一天。
        const LIMIT: f32 = 2_147_483_648.;
        Self {
            first: (self.first + first).clamp(-LIMIT, LIMIT),
            last: (self.last + last).clamp(-LIMIT, LIMIT),
        }
    }
}

struct Group {
    keys: Vec<Key>,
    offsets: [u32; SLOTS + 1],
    children: Vec<Group>,
    repeat: Repeat,
    // 可见区间与命令跨度分开。仅有触发器时，两次触发之间不应绘制精灵。
    local: Span,
    normal: Span,
}

impl Group {
    fn new(repeat: Repeat) -> Self {
        Self {
            keys: Vec::new(),
            offsets: [0; SLOTS + 1],
            children: Vec::new(),
            repeat,
            local: Span::EMPTY,
            normal: Span::EMPTY,
        }
    }

    fn number(&self) -> i32 {
        match self.repeat {
            Repeat::Trigger { number, .. } => number,
            _ => 0,
        }
    }

    // 自底向上合并相对时间，返回父级坐标中的完整跨度和常规命令跨度。
    // 循环和触发都只保留一份子树，不按次数或命中记录展开。
    fn prepare(&mut self, depth: usize) -> Option<(Span, Span)> {
        self.keys.sort_by(|a, b| {
            a.property
                .cmp(&b.property)
                .then_with(|| a.start.total_cmp(&b.start))
        });
        for key in &self.keys {
            self.local.include(Span {
                first: key.start,
                last: key.end,
            });
            self.offsets[key.property as usize + 1] += 1;
        }
        for i in 1..=SLOTS {
            self.offsets[i] += self.offsets[i - 1];
        }
        self.normal = self.local;
        self.children.retain_mut(|child| {
            let Some((all, normal)) = child.prepare(depth + 1) else {
                return false;
            };
            self.local.include(all);
            self.normal.include(normal);
            true
        });
        if self.local.first > self.local.last {
            return None;
        }
        self.children.sort_by_key(Self::number);

        Some(match &self.repeat {
            Repeat::Once => (self.local, self.normal),
            Repeat::Loop { start, count } => {
                let period = self.local.last - self.local.first;
                let end = start + period * (count - 1) as f32;
                (
                    self.local.shifted(*start, end),
                    self.normal.shifted(*start, end),
                )
            }
            Repeat::Trigger {
                events, start, end, ..
            } => {
                if events.is_empty() || self.local.last < 0. {
                    return None;
                }
                let (a, b) = if depth == 1 {
                    let i = events.partition_point(|ms| ms < start);
                    let j = events.partition_point(|ms| ms <= end);
                    if i >= j {
                        return None;
                    }
                    (events[i], events[j - 1])
                } else {
                    // 外层可能反复触发。这里仅为区间索引估算包围范围，
                    // 实际命中在采样时根据该轮的绝对起点查找。
                    (*start, *end)
                };
                (self.local.shifted(a, b), Span::EMPTY)
            }
        })
    }

    fn origin(&self, ms: f32, parent: f32) -> Option<f32> {
        Some(match &self.repeat {
            Repeat::Once => parent,
            Repeat::Loop { start, count } => {
                let period = self.local.last - self.local.first;
                if period <= 0. {
                    return Some(parent + start);
                }
                let n = ((ms - parent - start - self.local.first) / period)
                    .floor()
                    .clamp(0., (count - 1) as f32);
                parent + start + n * period
            }
            Repeat::Trigger {
                events, start, end, ..
            } => {
                let last = ms.min(parent + end);
                let i = events.partition_point(|t| *t <= last);
                let hit = *events.get(i.checked_sub(1)?)?;
                if hit < parent + start {
                    return None;
                }
                hit
            }
        })
    }

    fn sample(&self, ms: f32, origin: f32, pose: &mut Pose, starts: &mut [f32; SLOTS]) -> bool {
        let local = ms - origin;
        if matches!(self.repeat, Repeat::Trigger { .. }) && !self.local.contains(local) {
            return false;
        }
        let mut visible = self.normal.contains(local);
        if visible && matches!(self.repeat, Repeat::Trigger { .. }) {
            pose.animation_start = pose.animation_start.max(origin + self.normal.first.max(0.));
        }
        if !self.keys.is_empty() {
            self.apply(ms, origin, pose, starts);
        }
        // 同一非零编号的触发器彼此打断。必须先选最后一次命中，再判断时长，
        // 否则新触发器播放完，会错误地恢复已被它打断的旧触发器。
        for siblings in self
            .children
            .chunk_by(|a, b| a.number() != 0 && a.number() == b.number())
        {
            let latest = siblings
                .iter()
                .filter_map(|g| Some((g, g.origin(ms, origin)?)))
                .max_by(|a, b| a.1.total_cmp(&b.1));
            if let Some((group, at)) = latest {
                visible |= group.sample(ms, at, pose, starts);
            }
        }
        visible
    }

    fn apply(&self, ms: f32, origin: f32, pose: &mut Pose, starts: &mut [f32; SLOTS]) {
        let local = ms - origin;
        for (slot, range) in self.offsets.windows(2).enumerate() {
            let keys = &self.keys[range[0] as usize..range[1] as usize];
            if keys.is_empty() {
                continue;
            }
            let i = keys.partition_point(|key| key.start <= local);
            let key = &keys[i.saturating_sub(1)];
            let time = origin + key.start;
            // 一条属性在第一条命令之前沿用初值。遇到重叠的命令组，
            // 优先取已生效的最后一条，全部未生效时取最早一条的初值。
            if starts[slot] <= ms {
                if time < starts[slot] || time > ms {
                    continue;
                }
            } else if time > starts[slot] {
                continue;
            }
            starts[slot] = time;
            let t = if local < key.start {
                0.
            } else if local >= key.end {
                1.
            } else {
                ease(key.easing, (local - key.start) / (key.end - key.start))
            };
            let value = |c: usize| key.from[c] + (key.to[c] - key.from[c]) * t;
            let active = local >= key.start && (key.start == key.end || local < key.end);
            use Property::*;
            match key.property {
                Opacity => pose.alpha = value(0).clamp(0., 1.),
                X => pose.x = value(0),
                Y => pose.y = value(0),
                ScaleX => pose.sx = value(0),
                ScaleY => pose.sy = value(0),
                Rotation => pose.rotation = value(0),
                Colour => {
                    let pack = |rgb: [f32; 3]| {
                        let [r, g, b] = rgb.map(|v| v.round().clamp(0., 255.) as u32);
                        r << 16 | g << 8 | b
                    };
                    pose.tint = pack([value(0), value(1), value(2)]);
                    // 不透明贴图可按关键色交叉淡化。弹性曲线超出端点时继续逐通道截断。
                    pose.colour_fade = (t > 0. && t < 1. && key.from != key.to)
                        .then(|| (pack(key.from), pack(key.to), t));
                }
                FlipX => pose.flip_x = active,
                FlipY => pose.flip_y = active,
                Additive => pose.additive = active,
            }
        }
    }
}

pub(super) struct Pose {
    pub animation_start: f32,
    pub x: f32,
    pub y: f32,
    pub sx: f32,
    pub sy: f32,
    pub alpha: f32,
    pub rotation: f32,
    pub tint: u32,
    pub colour_fade: Option<(u32, u32, f32)>,
    pub flip_x: bool,
    pub flip_y: bool,
    pub additive: bool,
}

pub(super) struct Timeline {
    root: Group,
    pub first: f32,
    pub last: f32,
    pos: [f32; 2],
}

impl Timeline {
    pub fn new(pos: [f32; 2]) -> Self {
        Self {
            root: Group::new(Repeat::Once),
            first: f32::INFINITY,
            last: f32::NEG_INFINITY,
            pos,
        }
    }

    // 解析器按缩进维护打开的命令组。资源加载完成前还没有排序，
    // 所以每层最后添加的组就是当前父级。
    fn group_mut(&mut self, depth: usize) -> &mut Group {
        let mut group = &mut self.root;
        for _ in 0..depth {
            group = group.children.last_mut().expect("open storyboard group");
        }
        group
    }

    pub fn begin(&mut self, repeat: Repeat, depth: usize) {
        self.group_mut(depth).children.push(Group::new(repeat));
    }

    pub fn add(&mut self, key: Key, depth: usize) {
        self.group_mut(depth).keys.push(key);
    }

    pub fn prepare(&mut self) -> bool {
        let Some((span, _)) = self.root.prepare(0) else {
            return false;
        };
        self.first = span.first;
        self.last = span.last;
        true
    }

    pub fn sample(&self, ms: f32) -> Option<Pose> {
        if ms < self.first || ms > self.last {
            return None;
        }
        let mut pose = Pose {
            animation_start: self.first,
            x: self.pos[0],
            y: self.pos[1],
            sx: 1.,
            sy: 1.,
            alpha: 1.,
            rotation: 0.,
            tint: 0xffffff,
            colour_fade: None,
            flip_x: false,
            flip_y: false,
            additive: false,
        };
        let mut starts = [f32::INFINITY; SLOTS];
        let visible = self.root.sample(ms, 0., &mut pose, &mut starts);
        // 常驻动画保持全局相位，仅由触发器显示的动画在每次触发后从头开始。
        if self.root.normal.contains(ms) {
            pose.animation_start = self.root.normal.first;
        }
        (visible && pose.alpha > 0.).then_some(pose)
    }
}

fn bounce(x: f32) -> f32 {
    let (offset, y) = if x < 1. / 2.75 {
        (0., 0.)
    } else if x < 2. / 2.75 {
        (1.5 / 2.75, 0.75)
    } else if x < 2.5 / 2.75 {
        (2.25 / 2.75, 0.9375)
    } else {
        (2.625 / 2.75, 0.984375)
    };
    7.5625 * (x - offset).powi(2) + y
}

// osu! 的 easing 编号是文件格式的一部分。弹性/回退曲线允许超出 [0,1]，
// 只在写入透明度和颜色时截断，避免位置、缩放丢失回弹效果。
pub(super) fn ease(code: u8, x: f32) -> f32 {
    if x <= 0. || x >= 1. {
        return x.clamp(0., 1.);
    }
    let both = |f: fn(f32) -> f32| {
        if x < 0.5 {
            f(2. * x) * 0.5
        } else {
            1. - f(2. - 2. * x) * 0.5
        }
    };
    // 对指数和弹性曲线消除两端的微小偏差，保证接续帧连续。
    let expo = |u: f32| (10. * (u - 1.)).exp2() - (1. - u) / 1024.;
    let elastic = |u: f32, period: f32| {
        let phase = 2. * PI / period;
        (10. * (u - 1.)).exp2() * ((u - 1.) * phase).cos() - phase.cos() * (1. - u) / 1024.
    };
    let back = |u: f32, k: f32| u * u * ((1. + k) * u - k);
    match code {
        1 | 4 => 1. - (1. - x).powi(2),
        2 | 3 => x * x,
        5 => both(|u| u * u),
        6 => x.powi(3),
        7 => 1. - (1. - x).powi(3),
        8 => both(|u| u.powi(3)),
        9 => x.powi(4),
        10 => 1. - (1. - x).powi(4),
        11 => both(|u| u.powi(4)),
        12 => x.powi(5),
        13 => 1. - (1. - x).powi(5),
        14 => both(|u| u.powi(5)),
        15 => 1. - (x * PI / 2.).cos(),
        16 => (x * PI / 2.).sin(),
        17 => (1. - (x * PI).cos()) * 0.5,
        18 => expo(x),
        19 => 1. - expo(1. - x),
        20 => both(expo),
        21 => 1. - (1. - x * x).sqrt(),
        22 => (1. - (x - 1.).powi(2)).sqrt(),
        23 => both(|u| 1. - (1. - u * u).sqrt()),
        24 => elastic(x, 0.3),
        25 => 1. - elastic(1. - x, 0.3),
        26 => 1. - elastic(1. - x, 0.6),
        27 => 1. - elastic(1. - x, 1.2),
        28 if x < 0.5 => 0.5 * elastic(2. * x, 0.45),
        28 => 1. - 0.5 * elastic(2. - 2. * x, 0.45),
        29 => back(x, 1.70158),
        30 => 1. - back(1. - x, 1.70158),
        31 if x < 0.5 => 0.5 * back(2. * x, 1.70158 * 1.525),
        31 => 1. - 0.5 * back(2. - 2. * x, 1.70158 * 1.525),
        32 => 1. - bounce(1. - x),
        33 => bounce(x),
        34 => both(|u| 1. - bounce(1. - u)),
        _ => x,
    }
}
