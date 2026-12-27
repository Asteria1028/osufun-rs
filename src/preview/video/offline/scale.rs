//! 全屏背景视频的双线性放大。输出画布由调用方复用，临时空间仅与输出宽度有关。
use image::RgbaImage;
use resvg::tiny_skia::Pixmap;

#[derive(Default)]
pub(super) struct Scaler {
    columns: Vec<Tap>,
    rows: [Vec<u16>; 2],
}

#[derive(Clone, Copy)]
struct Tap {
    left: usize,
    right: usize,
    weight: u16,
}

/// 目标像素中心映射回源图。两端重复边缘像素，和通用绘制的 Pad 模式一致。
fn tap(i: usize, src: usize, dst: usize) -> Tap {
    let coord = ((2 * i + 1) * src).saturating_sub(dst);
    let left = coord / (2 * dst);
    let fraction = coord % (2 * dst);
    Tap {
        left,
        right: (left + 1).min(src - 1),
        weight: ((fraction * 256 + dst) / (2 * dst)) as u16,
    }
}

impl Scaler {
    /// 仅用于 960×540 以内的源画面与至多 4K 的无偏移、同宽高比输出。
    pub(super) fn draw(&mut self, dst: &mut Pixmap, image: &RgbaImage) {
        let (iw, ih) = (image.width() as usize, image.height() as usize);
        let (w, h) = (dst.width() as usize, dst.height() as usize);
        let src = image.as_raw().as_chunks::<4>().0;
        self.columns.clear();
        self.columns.extend((0..w).map(|x| tap(x, iw, w)));
        for row in &mut self.rows {
            row.resize(w * 4, 0);
        }
        // 一行横向采样值最多 255×256，纵向混合后再统一取整。
        // 顺序放大只需保留相邻两行，上一轮的下行会成为下一轮的上行。
        let mut next = 0;
        for (y, output) in dst.data_mut().chunks_exact_mut(w * 4).enumerate() {
            let line = tap(y, ih, h);
            while next <= line.right {
                let input = &src[next * iw..(next + 1) * iw];
                let row = &mut self.rows[next % 2];
                for (px, t) in row.as_chunks_mut::<4>().0.iter_mut().zip(&self.columns) {
                    let a = input[t.left];
                    let b = input[t.right];
                    for k in 0..4 {
                        px[k] = u16::from(a[k]) * (256 - t.weight) + u16::from(b[k]) * t.weight;
                    }
                }
                next += 1;
            }
            let top = &self.rows[line.left % 2];
            let bottom = &self.rows[line.right % 2];
            let wt = u32::from(line.weight);
            for ((v, &a), &b) in output.iter_mut().zip(top).zip(bottom) {
                *v = ((u32::from(a) * (256 - wt) + u32::from(b) * wt + 32768) >> 16) as u8;
            }
        }
    }
}
