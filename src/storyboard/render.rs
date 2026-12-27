//! 主线程只查询当前时间命中的精灵。Background / Fail / Pass / Foreground
//! 在游戏区下方，Overlay 在物件上方，层内顺序始终按源文件排列。

use super::{Sprite, Storyboard, Texture, timeline::Pose};
use crate::skin::sprite::SpriteStyle;
use gpui_kit::*;
use std::sync::Arc;

const MAX_DRAWS: usize = 2048;
const MAX_FADES: usize = 96;
const NEW_PIXELS: usize = 1024 * 1024;
const NEW_VARIANTS: usize = 96;

pub(super) struct Scene {
    pub(super) sprites: Vec<Sprite>,
    index: Vec<Interval>,
}

// 按起点排序，左右半段递归分组，段中点另存整个子树的最晚结束时间。
// 绘制时可跳过整段已结束和未开始的精灵。常驻背景不会迫使每帧扫描全部命令。
struct Interval {
    id: usize,
    first: f32,
    last: f32,
    maximum: f32,
}

impl Scene {
    pub fn new(mut sprites: Vec<Sprite>) -> Self {
        sprites.sort_by_key(|s| s.spec.layer);
        let mut index: Vec<_> = sprites
            .iter()
            .enumerate()
            .map(|(id, s)| Interval {
                id,
                first: s.spec.timeline.first,
                last: s.spec.timeline.last,
                maximum: 0.,
            })
            .collect();
        index.sort_unstable_by(|a, b| a.first.total_cmp(&b.first));
        Self::build(&mut index);
        Self { sprites, index }
    }

    fn build(index: &mut [Interval]) -> f32 {
        if index.is_empty() {
            return f32::NEG_INFINITY;
        }
        let (left, rest) = index.split_at_mut(index.len() / 2);
        let (mid, right) = rest.split_first_mut().unwrap();
        mid.maximum = mid.last.max(Self::build(left)).max(Self::build(right));
        mid.maximum
    }

    fn visible(index: &[Interval], ms: f32, output: &mut Vec<usize>) {
        if index.is_empty() || index[0].first > ms {
            return;
        }
        let (left, rest) = index.split_at(index.len() / 2);
        let (mid, right) = rest.split_first().unwrap();
        if mid.maximum < ms {
            return;
        }
        Self::visible(left, ms, output);
        if mid.first <= ms && ms <= mid.last {
            output.push(mid.id);
        }
        Self::visible(right, ms, output);
    }

    pub(super) fn active(&self, ms: f32) -> Vec<usize> {
        let mut ids = Vec::new();
        self.active_into(ms, &mut ids);
        ids
    }

    /// 离屏连续导出时复用输出数组，绘制顺序仍按原脚本排列。
    pub(super) fn active_into(&self, ms: f32, ids: &mut Vec<usize>) {
        ids.clear();
        Self::visible(&self.index, ms, ids);
        ids.sort_unstable();
    }
}

pub(crate) fn layer(story: Arc<Storyboard>, ms: f32, foreground: bool) -> impl IntoElement {
    let board = story.clone();
    canvas(
        move |bounds, window, cx| {
            let scene = &story.scenes[usize::from(foreground)];
            let center = bounds.center();
            let width = if story.script.widescreen {
                480. * 16. / 9.
            } else {
                640.
            };
            let scale =
                (f32::from(bounds.size.width) / 640.).min(f32::from(bounds.size.height) / 480.);
            let dim = size(px(width * scale), px(480. * scale));
            let rect = Bounds::new(center - point(dim.width / 2., dim.height / 2.), dim)
                .intersect(&bounds);
            let mut draws = Vec::new();
            let mut covers = Vec::new();
            let mut fades = MAX_FADES;
            let passing = story.script.health.passing(ms);
            let ids = scene.active(ms);
            for id in ids {
                let sprite = &scene.sprites[id];
                if !sprite.spec.layer.visible(passing) {
                    continue;
                }
                let Some(pose) = sprite.spec.timeline.sample(ms) else {
                    continue;
                };
                let Some(frame) = sprite.frame(ms - pose.animation_start) else {
                    continue;
                };
                let image = &story.images[frame];
                if image.uniform_alpha == Some(0.) {
                    continue;
                }
                let fade = pose.colour_fade;
                let Some((bounds, style)) = layout(rect, scale, sprite.spec.origin, pose, image)
                else {
                    continue;
                };
                let mut item = Paint {
                    frame,
                    bounds,
                    style,
                    backdrop: None,
                };
                let footprint = item.footprint().intersect(&rect);
                if style.additive {
                    item.backdrop = known_colour(&covers, footprint);
                    if item.backdrop == Some(0) {
                        // 黑底上的普通 alpha 混合和加法恰好相同。
                        item.style.additive = false;
                        item.backdrop = None;
                    }
                }
                let fill = item.solid(image).and_then(|(color, opacity)| {
                    (opacity == 1. && style.radians == 0.).then_some(color)
                });
                covers.push(Cover {
                    bounds: footprint,
                    fill,
                });
                // GPUI 图片没有染色器。对透明度均匀且不转动的图片，叠加两个固定关键色，
                // GPU 插值即可还原动态染色和渐隐，不用每帧生成一张全屏新图。
                if let Some(alpha) = image.uniform_alpha
                    && image.solid.is_none()
                    && !item.style.additive
                    && style.radians == 0.
                    && fades >= 2
                    && let Some((a, b, amount)) = fade
                {
                    let [back, front] = crossfade(style.opacity, amount, alpha);
                    let mut base = item;
                    base.style.tint = a;
                    base.style.opacity = back;
                    item.style.tint = b;
                    item.style.opacity = front;
                    draws.push(base.prepare(&story, window, cx, &mut fades));
                }
                draws.push(item.prepare(&story, window, cx, &mut fades));
                if draws.len() >= MAX_DRAWS - 1 {
                    break;
                }
            }
            (ContentMask { bounds: rect }, draws)
        },
        move |_, (mask, draws), window, cx| {
            board.transforms.begin_layer(NEW_PIXELS, NEW_VARIANTS);
            window.with_content_mask(Some(mask), |window| {
                for draw in draws {
                    match draw {
                        Draw::Direct(paint) => paint.draw(&board, window),
                        Draw::Fade(mut element) => element.paint(window, cx),
                    }
                }
            });
        },
    )
    .size_full()
}

pub(super) fn layout(
    rect: Bounds<Pixels>,
    scale: f32,
    origin: [f32; 2],
    pose: Pose,
    image: &Texture,
) -> Option<(Bounds<Pixels>, SpriteStyle)> {
    let w = image.size[0] * pose.sx.abs() * scale;
    let h = image.size[1] * pose.sy.abs() * scale;
    if !(0.1..=1_000_000.).contains(&w) || !(0.1..=1_000_000.).contains(&h) {
        return None;
    }
    // 绘图接口绕中心旋转，故事板却可指定九种锚点。先旋转中心相对于锚点的偏移。
    let (sin, cos) = pose.rotation.sin_cos();
    let x = (0.5 - origin[0]) * w;
    let y = (0.5 - origin[1]) * h;
    let offset_x = (pose.x - 320.) * scale + cos * x - sin * y;
    let offset_y = (pose.y - 240.) * scale + sin * x + cos * y;
    if 2. * offset_x.abs() > f32::from(rect.size.width) + w * cos.abs() + h * sin.abs()
        || 2. * offset_y.abs() > f32::from(rect.size.height) + h * cos.abs() + w * sin.abs()
    {
        return None;
    }
    let corner = rect.center() + point(px(offset_x - w / 2.), px(offset_y - h / 2.));
    let style = SpriteStyle {
        tint: pose.tint,
        opacity: pose.alpha,
        radians: pose.rotation,
        flip_x: pose.flip_x ^ (pose.sx < 0.),
        flip_y: pose.flip_y ^ (pose.sy < 0.),
        additive: pose.additive,
        ..Default::default()
    };
    Some((Bounds::new(corner, size(px(w), px(h))), style))
}

enum Draw {
    Direct(Paint),
    Fade(AnyElement),
}

// 设图片透明度为 a，两次 source-over 的贡献依次是 a*back*(1-a*front) 和 a*front。
fn crossfade(opacity: f32, t: f32, alpha: f32) -> [f32; 2] {
    let front = opacity * t;
    let back = if alpha * front >= 1. {
        0.
    } else {
        (opacity - front) / (1. - alpha * front)
    };
    [back, front]
}

struct Cover {
    bounds: Bounds<Pixels>,
    fill: Option<u32>,
}

// 只对已确定的底色做饱和加法。遇到视频、游戏区或其他遮挡时，不回读 GPU，
// 也不假设底图为黑色。查找上限防止大量粒子让每帧开销变成平方级。
fn known_colour(covers: &[Cover], area: Bounds<Pixels>) -> Option<u32> {
    if area.size.width <= px(0.) || area.size.height <= px(0.) {
        return None;
    }
    for cover in covers.iter().rev().take(16) {
        let overlap = cover.bounds.intersect(&area);
        if overlap.size.width > px(0.) && overlap.size.height > px(0.) {
            return if overlap == area { cover.fill } else { None };
        }
    }
    None
}

#[derive(Clone, Copy)]
struct Paint {
    frame: usize,
    bounds: Bounds<Pixels>,
    style: SpriteStyle,
    backdrop: Option<u32>,
}

impl Paint {
    fn footprint(&self) -> Bounds<Pixels> {
        if self.style.radians == 0. {
            return self.bounds;
        }
        let (s, c) = self.style.radians.sin_cos();
        let (w, h) = (self.bounds.size.width, self.bounds.size.height);
        let dim = size(w * c.abs() + h * s.abs(), h * c.abs() + w * s.abs());
        Bounds::new(
            self.bounds.center() - point(dim.width / 2., dim.height / 2.),
            dim,
        )
    }

    fn solid(&self, texture: &Texture) -> Option<(u32, f32)> {
        let [b, g, r, a] = if self.style.tint == 0 && texture.uniform_alpha == Some(1.) {
            [0, 0, 0, 255]
        } else {
            texture.solid?
        };
        let [tb, tg, tr, _] = self.style.tint.to_le_bytes();
        let mix = |x: u8, y: u8| ((u32::from(x) * u32::from(y) + 127) / 255) as u8;
        let mut channels = [mix(b, tb), mix(g, tg), mix(r, tr)];
        let mut alpha = f32::from(a) * self.style.opacity / 255.;
        if self.style.additive {
            if let Some(bg) = self.backdrop {
                for (value, base) in channels.iter_mut().zip(bg.to_le_bytes()) {
                    *value = base.saturating_add((f32::from(*value) * alpha).round() as u8);
                }
                alpha = 1.;
            } else {
                let peak = *channels.iter().max().unwrap();
                if peak > 0 {
                    channels = channels.map(|v| (u32::from(v) * 255 / u32::from(peak)) as u8);
                }
                alpha *= f32::from(peak) / 255.;
            }
        }
        let [b, g, r] = channels;
        Some((u32::from_le_bytes([b, g, r, 0]), alpha))
    }

    fn prepare(
        mut self,
        story: &Arc<Storyboard>,
        window: &mut Window,
        cx: &mut App,
        fades: &mut usize,
    ) -> Draw {
        let image = &story.images[self.frame];
        if self.style.opacity >= 1.
            || self.solid(image).is_some()
            || self.backdrop.is_some()
            || *fades == 0
        {
            return Draw::Direct(self);
        }
        // 渐隐走 GPUI 元素透明度。给每层的布局节点设限，避免粒子特效带来过多布局。
        *fades -= 1;
        let story = story.clone();
        let bounds = self.bounds;
        let alpha = self.style.opacity;
        self.style.opacity = 1.;
        let mut element = div()
            .size_full()
            .opacity(alpha)
            .child(
                canvas(
                    |_, _, _| (),
                    move |_, _, window, _| self.draw(&story, window),
                )
                .size_full(),
            )
            .into_any_element();
        element.prepaint_as_root(
            bounds.origin,
            bounds.size.map(AvailableSpace::Definite),
            window,
            cx,
        );
        Draw::Fade(element)
    }

    fn draw(self, story: &Storyboard, window: &mut Window) {
        let image = &story.images[self.frame];
        if let Some((tint, alpha)) = self.solid(image) {
            // 故事板常将纯色像素拉伸成遮罩、线段或粒子，直接绘制能保留轮廓精度。
            let color = Hsla::from(rgb(tint)).opacity(alpha);
            if self.style.radians == 0. {
                window.paint_quad(fill(self.bounds, color));
            } else {
                let (s, c) = self.style.radians.sin_cos();
                let x = self.bounds.size.width / 2.;
                let y = self.bounds.size.height / 2.;
                let at = |x: Pixels, y: Pixels| {
                    self.bounds.center() + point(x * c - y * s, x * s + y * c)
                };
                let mut path = PathBuilder::fill();
                path.move_to(at(-x, -y));
                path.line_to(at(x, -y));
                path.line_to(at(x, y));
                path.line_to(at(-x, y));
                path.close();
                if let Ok(path) = path.build() {
                    window.paint_path(path, color);
                }
            }
            return;
        }
        story
            .transforms
            .paint_over(window, &image.image, self.bounds, self.style, self.backdrop);
    }
}

#[cfg(test)]
mod tests {
    use super::{Cover, crossfade, known_colour};
    use gpui_kit::{Bounds, point, px, size};

    #[test]
    fn colour_fade_matches_combined_tint_and_opacity() {
        for opacity in [0., 0.1, 0.5, 0.99, 1.] {
            for t in [0., 0.25, 0.5, 0.73, 1.] {
                for alpha in [0., 0.56, 1.] {
                    let [back, front] = crossfade(opacity, t, alpha);
                    let mix = |a: f32, b: f32, u: f32| a * (1. - u) + b * u;
                    let layers = mix(mix(0.4, 0.7, alpha * back), 0.2, alpha * front);
                    let expected = mix(0.4, mix(0.7, 0.2, t), alpha * opacity);
                    assert!((layers - expected).abs() < 1e-5, "{opacity}, {t}, {alpha}");
                }
            }
        }
    }

    #[test]
    fn additive_requires_covering_colour_without_intervening_images() {
        let area = |x: f32, w: f32| Bounds::new(point(px(x), px(0.)), size(px(w), px(80.)));
        let target = area(5., 12.);
        let mut history = vec![Cover {
            bounds: area(0., 30.),
            fill: Some(0x777777),
        }];
        assert_eq!(known_colour(&history, target), Some(0x777777));
        history.push(Cover {
            bounds: area(33., 4.),
            fill: None,
        });
        assert_eq!(known_colour(&history, target), Some(0x777777));
        history.push(Cover {
            bounds: area(15., 4.),
            fill: Some(0x112233),
        });
        assert_eq!(known_colour(&history, target), None);
        history.push(Cover {
            bounds: area(4., 16.),
            fill: None,
        });
        assert_eq!(known_colour(&history, target), None);
    }
}
