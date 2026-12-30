//! 在 CPU 上反复缩放带有整屏透明留白的皮肤图片，比绘制数字本身慢得多。
//! 仅给静态血条和按键底图各留一个位置。分带栅格化，只保存有内容的行段。
//! 显卡已经复用了原始纹理，动画帧和显卡都不走这份缓存。
use super::{paint::Brush, *};
use resvg::tiny_skia::{FilterQuality, PixmapPaint, Transform};

#[derive(Clone, Copy, PartialEq)]
struct Key {
    image: usize,
    size: [u32; 2],
    bounds: [f32; 4],
    opacity: f32,
    vertical: bool,
}

#[derive(Default)]
pub(super) struct Plate {
    key: Option<Key>,
    pixels: Option<Spans>,
}

struct Spans {
    blocks: Vec<(u32, u32)>,
    pixels: Vec<u8>,
}

impl Plate {
    pub fn bytes(&self) -> usize {
        self.pixels.as_ref().map_or(0, |p| {
            p.pixels.capacity() + p.blocks.capacity() * size_of::<(u32, u32)>()
        })
    }

    fn draw(&mut self, dst: &mut Pixmap, key: Key, source: impl FnOnce() -> Option<Spans>) -> bool {
        if self.key != Some(key) {
            self.pixels = None;
            self.key = Some(key);
            self.pixels = source();
        }
        // 超出预算时仍保留键，下次直接走原来的绘制路径。
        let Some(spans) = &self.pixels else {
            return false;
        };
        let mut remaining = spans.pixels.as_slice();
        let data = dst.data_mut();
        for &(start, bytes) in &spans.blocks {
            let (source, rest) = remaining.split_at(bytes as usize);
            remaining = rest;
            let output = &mut data[start as usize..][..bytes as usize];
            for (s, d) in source
                .as_chunks::<4>()
                .0
                .iter()
                .zip(output.as_chunks_mut::<4>().0)
            {
                let inverse = 255 - u16::from(s[3]);
                for i in 0..4 {
                    d[i] = s[i].saturating_add(((u16::from(d[i]) * inverse + 127) / 255) as u8);
                }
            }
        }
        true
    }
}

impl Key {
    fn scale(self, source: &Pixmap, limit: usize) -> Option<Spans> {
        let [x, y, w, h] = self.bounds;
        let [width, height] = self.size;
        let (left, right, bottom) = if self.vertical {
            (x - h, x, y + w)
        } else {
            (x, x + w, y + h)
        };
        let x0 = (left.floor() as u32).min(width);
        let x1 = (right.ceil() as u32).min(width);
        let y0 = (y.floor() as u32).min(height);
        let y1 = (bottom.ceil() as u32).min(height);
        if x1 <= x0 || y1 <= y0 {
            return None;
        }
        let sx = w / source.width() as f32;
        let sy = h / source.height() as f32;
        let paint = PixmapPaint {
            opacity: self.opacity,
            quality: FilterQuality::Bilinear,
            ..Default::default()
        };
        let mut tile = Pixmap::new(x1 - x0, (y1 - y0).min(32))?;
        let mut spans = Spans {
            blocks: Vec::new(),
            pixels: Vec::new(),
        };
        for top in (y0..y1).step_by(tile.height() as usize) {
            tile.data_mut().fill(0);
            let (tx, ty) = (x - x0 as f32, y - top as f32);
            let transform = if self.vertical {
                Transform::from_row(0., sx, -sy, 0., tx, ty)
            } else {
                Transform::from_row(sx, 0., 0., sy, tx, ty)
            };
            tile.draw_pixmap(0, 0, source.as_ref(), &paint, transform, None);
            for (i, row) in tile
                .data()
                .chunks_exact(tile.width() as usize * 4)
                .take((y1 - top) as usize)
                .enumerate()
            {
                let mut begin = None;
                for (col, block) in row.chunks(64).chain(std::iter::once(&[][..])).enumerate() {
                    if block.iter().any(|&c| c != 0) {
                        begin.get_or_insert(col * 64);
                    } else if let Some(from) = begin.take() {
                        let part = &row[from..(col * 64).min(row.len())];
                        if spans.pixels.len() + part.len() + (spans.blocks.len() + 1) * 8 > limit {
                            return None;
                        }
                        let offset = ((top + i as u32) * width + x0) * 4 + from as u32;
                        spans.blocks.push((offset, part.len() as u32));
                        spans.pixels.extend_from_slice(part);
                    }
                }
            }
        }
        spans.pixels.shrink_to_fit();
        spans.blocks.shrink_to_fit();
        Some(spans)
    }
}

impl Frame<'_, '_> {
    pub(super) fn backplate(&mut self, name: &str, a: Area, vertical: bool) {
        let Some(skin) = self.skin else { return };
        let Some(bg) = skin.frame(name, self.ms) else {
            return;
        };
        let w = bg.width * a.scale * if vertical { 1.05 } else { 1. };
        let h = bg.height * a.scale;
        let bounds = [if vertical { a.x + a.w } else { a.x }, a.y, w, h];
        if w * h > self.unit * self.unit * 1920. * 1080. * 6. {
            return;
        }
        if let Target::Cpu(dst) = self.out
            && !skin.animated(name)
        {
            let key = Key {
                image: bg.image.id.0,
                size: [dst.width(), dst.height()],
                bounds,
                opacity: a.opacity,
                vertical,
            };
            let limit = if dst.width() <= 960 {
                512 * 1024
            } else {
                4 * 1024 * 1024
            };
            let slot = &mut self.plates[usize::from(vertical)];
            if slot.draw(dst, key, || key.scale(self.images.hud(bg, WHITE)?.1, limit)) {
                return;
            }
        }
        self.graphic(
            bg,
            bounds,
            Brush {
                vertical,
                ..Brush::new(a.opacity)
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use resvg::tiny_skia::Color;

    #[test]
    fn static_plates_preserve_clipped_edges_opacity_and_rotation() {
        let mut src = Pixmap::new(187, 101).unwrap();
        for (i, p) in src.data_mut().as_chunks_mut::<4>().0.iter_mut().enumerate() {
            if i % 187 < 32 || i % 187 > 144 || i / 187 > 90 {
                *p = [30, 15, 50, ((i % 190) + 55) as u8];
            }
        }
        let mut plate = Plate::default();
        for (x, y, vertical) in [
            (1.5, -1.6, false),
            (123.5, 10.4, true),
            (120., 0., true),
            (12., 3.8, false),
        ] {
            let mut dst = Pixmap::new(128, 96).unwrap();
            dst.fill(Color::from_rgba8(34, 56, 29, 255));
            let mut expected = dst.clone();
            let k = Key {
                image: 1,
                size: [128, 96],
                bounds: [x, y, 128., 85.],
                opacity: 0.67,
                vertical,
            };
            assert!(k.scale(&src, 2).is_none());
            assert!(plate.draw(&mut dst, k, || k.scale(&src, 128 * 1024)));
            let (sx, sy) = (128. / 187., 85. / 101.);
            let transform = if vertical {
                Transform::from_row(0., sx, -sy, 0., x, y)
            } else {
                Transform::from_row(sx, 0., 0., sy, x, y)
            };
            expected.draw_pixmap(
                0,
                0,
                src.as_ref(),
                &PixmapPaint {
                    opacity: 0.67,
                    quality: FilterQuality::Bilinear,
                    ..Default::default()
                },
                transform,
                None,
            );
            let delta = dst
                .data()
                .iter()
                .zip(expected.data())
                .map(|(a, b)| a.abs_diff(*b))
                .max()
                .unwrap();
            assert!(delta <= 2, "{delta}, angle={vertical}, x={x}");
            assert!(plate.draw(&mut dst, k, || panic!("不应重复栅格化")));
        }
    }
}
