//! 皮肤元素按左上角定位。血量用裁剪控制，不能缩放整条贴图，否则边框会跟着抖动。
use super::*;
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Palette(HashMap<(usize, u32), Pixmap>);

impl Palette {
    #[cfg(test)]
    pub fn bytes(&self) -> usize {
        self.0.values().map(|p| p.data().len()).sum()
    }
    fn glyph<'a>(&'a mut self, index: usize, color: u32, source: &'a Pixmap) -> &'a Pixmap {
        if color == WHITE {
            return source;
        }
        // 仅供 CPU 绘制。移动或反复改色不会使缓存超过约 1 MiB。
        if self.0.len() >= 48 && !self.0.contains_key(&(index, color)) {
            self.0.clear();
        }
        self.0.entry((index, color)).or_insert_with(|| {
            let mut pixels = source.clone();
            let [_, r, g, b] = color.to_be_bytes();
            for p in pixels.data_mut().as_chunks_mut::<4>().0 {
                let a = u16::from(p[3]);
                p[..3].copy_from_slice(&[r, g, b].map(|c| ((a * u16::from(c) + 127) / 255) as u8));
            }
            pixels
        })
    }
}
use crate::skin::sprite::SpriteStyle;
use resvg::tiny_skia::{FilterQuality, Paint, Pattern, PixmapPaint, Rect, SpreadMode, Transform};

#[derive(Clone, Copy)]
pub(super) struct Brush {
    pub tint: u32,
    pub additive: bool,
    pub alpha: f32,
    pub fill: f32,
    pub vertical: bool,
}

impl Brush {
    pub fn new(alpha: f32) -> Self {
        Self {
            tint: WHITE,
            additive: false,
            alpha,
            fill: 1.,
            vertical: false,
        }
    }
}

impl<'a> Frame<'a, '_> {
    fn face(&self, kind: Typeface, text: &str) -> Option<&'a skin::Digits> {
        self.skin
            .map(|s| s.font(kind))
            .into_iter()
            .chain(std::iter::once(self.backup.font(kind)))
            .find(|font| font.measure(text).is_some())
    }

    /// scoreentry 的图宽包含透明边距，玩家卡和按键栏各自有独立的字距。
    /// 整串使用同一套图，避免缺一个逗号时字体与基线突然改变。
    pub(super) fn entry(&mut self, area: Area, value: &str, align: f32, key: bool) -> bool {
        let Some(font) = self.face(Typeface::Key, value) else {
            return false;
        };
        let Some(five) = font.glyph('5') else {
            return false;
        };
        let advance = |c: char| {
            if !key && c.is_ascii_digit() {
                five.width
            } else {
                font.glyph(c).unwrap().width
            }
        };
        let overlap = if key { 1.6 } else { 2.5 };
        let width = overlap + value.chars().map(|c| advance(c) - overlap).sum::<f32>();
        if width <= 0. || five.height <= 0. {
            return false;
        }
        let k = area
            .scale
            .min(area.w / width)
            .min(area.h * 1.6 / five.height);
        let mut x = area.x + (area.w - width * k) * align;
        let y = area.y
            + if key {
                (area.h - five.height * k) * 0.5
            } else {
                0.
            };
        for c in value.chars() {
            let glyph = font.glyph(c).unwrap();
            let cell = advance(c);
            self.graphic(
                glyph,
                [
                    x + 0.5 * (cell - glyph.width) * k,
                    y,
                    glyph.width * k,
                    glyph.height * k,
                ],
                Brush {
                    tint: area.color,
                    ..Brush::new(area.opacity)
                },
            );
            x += (cell - overlap) * k;
        }
        true
    }

    pub(super) fn circle(&mut self, center: [f32; 2], r: f32, line: f32, color: u32, alpha: f32) {
        match self.out {
            Target::Cpu(out) => field::hud_circle(out, center, r, line, color, alpha),
            Target::Gpu(batch) => batch.circle(center, r, line, color, alpha),
        }
    }

    pub(super) fn graphic(&mut self, sprite: &Sprite, [x, y, w, h]: [f32; 4], brush: Brush) {
        if brush.alpha <= 0.
            || w <= 0.
            || h <= 0.
            || brush.fill <= 0.
            || w * h > self.unit * self.unit * 1920. * 1080. * 6.
        {
            return;
        }
        let cache_color = if matches!(self.out, Target::Gpu(_)) {
            WHITE
        } else {
            brush.tint
        };
        let Some((key, bitmap)) = self.images.hud(sprite, cache_color) else {
            return;
        };
        let alpha = brush.alpha.min(1.);
        match self.out {
            Target::Cpu(out) => {
                let sx = w / bitmap.width() as f32;
                let sy = h / bitmap.height() as f32;
                let transform = if brush.vertical {
                    Transform::from_row(0., sx, -sy, 0., x, y)
                } else {
                    Transform::from_row(sx, 0., 0., sy, x, y)
                };
                if brush.fill < 1. {
                    if let Some(rect) = Rect::from_xywh(x, y, w * brush.fill, h) {
                        let paint = Paint {
                            shader: Pattern::new(
                                bitmap.as_ref(),
                                SpreadMode::Pad,
                                FilterQuality::Bilinear,
                                alpha,
                                transform,
                            ),
                            anti_alias: false,
                            ..Default::default()
                        };
                        out.fill_rect(rect, &paint, Transform::identity(), None);
                    }
                } else {
                    out.draw_pixmap(
                        0,
                        0,
                        bitmap.as_ref(),
                        &PixmapPaint {
                            opacity: alpha,
                            blend_mode: if brush.additive {
                                resvg::tiny_skia::BlendMode::Plus
                            } else {
                                resvg::tiny_skia::BlendMode::SourceOver
                            },
                            quality: FilterQuality::Bilinear,
                        },
                        transform,
                        None,
                    );
                }
            }
            Target::Gpu(batch) => {
                let center = if brush.vertical {
                    [x - h * 0.5, y + w * 0.5, w, h]
                } else {
                    [x + w * 0.5, y + h * 0.5, w, h]
                };
                if brush.fill < 1. {
                    let right = ((x + w * brush.fill).round() as u32).min(batch.size[0]);
                    if right == 0 {
                        return;
                    }
                    batch.clip[2] = right;
                }
                batch.image(
                    gpu::Key::Game(key),
                    bitmap,
                    center,
                    SpriteStyle {
                        opacity: alpha,
                        tint: brush.tint,
                        additive: brush.additive,
                        radians: if brush.vertical {
                            std::f32::consts::FRAC_PI_2
                        } else {
                            0.
                        },
                        ..Default::default()
                    },
                );
                if brush.fill < 1. {
                    batch.reset_clip();
                }
            }
        }
    }

    pub(super) fn number(&mut self, area: Area, value: &str, face: Option<Typeface>, align: f32) {
        self.digits(area, value, face, align, false);
    }

    pub(super) fn digits(
        &mut self,
        area: Area,
        value: &str,
        face: Option<Typeface>,
        align: f32,
        additive: bool,
    ) {
        let Area {
            x,
            y,
            w,
            h,
            opacity,
            color,
            ..
        } = area;
        let font = face.and_then(|kind| self.face(kind, value));
        if let Some(font) = font
            && let Some((width, height)) = font.measure(value)
        {
            let k = (w / width).min(h / height);
            let mut left = x + (w - width * k) * align;
            for ch in value.chars() {
                let glyph = font.glyph(ch).unwrap();
                let (gw, gh) = (glyph.width * k, glyph.height * k);
                self.graphic(
                    glyph,
                    [left, y + (h - gh) * 0.5, gw, gh],
                    Brush {
                        tint: color,
                        additive,
                        ..Brush::new(opacity)
                    },
                );
                left += (glyph.width - font.overlap) * k;
            }
        } else {
            let face = if matches!(face, Some(Typeface::Key)) {
                self.board_font
            } else {
                self.hud_font
            };
            self.label(face, area, value, align, h / 0.71);
        }
    }

    pub(super) fn caption(&mut self, area: Area, value: &str, align: f32, em: f32) {
        let shadow = Area {
            x: area.x + area.scale,
            y: area.y + area.scale,
            opacity: area.opacity * 0.8,
            color: 0,
            ..area
        };
        self.label(self.hud_font, shadow, value, align, em);
        self.label(self.hud_font, area, value, align, em);
    }

    pub(super) fn label(
        &mut self,
        font: &lettering::Font,
        area: Area,
        value: &str,
        align: f32,
        em: f32,
    ) {
        let Area { opacity, color, .. } = area;
        if opacity <= 0. {
            return;
        }
        font.draw(value, area, align, em, |glyph, x, y, k| {
            let id = glyph.data().as_ptr() as usize;
            match self.out {
                Target::Cpu(out) => {
                    super::super::stamp(out, self.palette.glyph(id, color, glyph), x, y, k, opacity)
                }
                Target::Gpu(batch) => {
                    let w = glyph.width() as f32 * k;
                    let h = glyph.height() as f32 * k;
                    batch.image(
                        gpu::Key::Hud(id),
                        glyph,
                        [x + w * 0.5, y + h * 0.5, w, h],
                        SpriteStyle {
                            tint: color,
                            opacity,
                            ..Default::default()
                        },
                    );
                }
            }
        });
    }
}
