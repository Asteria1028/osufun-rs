//! 回放中只对需要固定音高的本机音乐使用波形相似重叠相加（WSOLA）。
//! 每段的搜索中心都来自谱面时钟，匹配得到的偏移不会传递给下一段或打击音。
use super::super::sounds::{CHANNELS, HZ, SAMPLE_RATE};
use rodio::conversions::SampleRateConverter;

pub(super) type Stereo = [f32; 2];
pub(in crate::preview) type Pcm = Box<dyn Iterator<Item = f32> + Send>;

// 输出步长约 23 ms，重叠约 9 ms，搜索约 ±7 ms。每次匹配两声道共用同一偏移。
const HOP: usize = 1024;
const OVERLAP: usize = 384;
const SEARCH: usize = 320;
const WINDOW: usize = SEARCH * 2 + HOP + OVERLAP;

pub(super) struct Stretch {
    input: Pcm,
    pitch: f64,
    base: usize,
    window: Vec<Stereo>,
    tail: Box<[Stereo]>,
    out: Box<[Stereo]>,
    cursor: usize,
}

impl Stretch {
    pub(super) fn new(input: Pcm, pitch: f32) -> Self {
        // 自定义 NC/DC 倍率依旧维持原始的 1.5 / 0.75 音高，先换算为对应采样率。
        let input = if pitch == 1. {
            input
        } else {
            Box::new(
                SampleRateConverter::new(
                    input,
                    rodio::SampleRate::new((HZ as f32 * pitch) as u32).unwrap_or(SAMPLE_RATE),
                    SAMPLE_RATE,
                    CHANNELS,
                )
                .fuse(),
            ) as Pcm
        };
        Self {
            input,
            pitch: f64::from(pitch),
            base: 0,
            window: Vec::with_capacity(WINDOW),
            tail: vec![[0.; 2]; OVERLAP].into_boxed_slice(),
            out: vec![[0.; 2]; HOP].into_boxed_slice(),
            cursor: HOP,
        }
    }

    pub(super) fn next(&mut self, position: f64) -> Stereo {
        if self.cursor == HOP {
            self.fill((position / self.pitch).round() as usize);
        }
        let pair = self.out[self.cursor];
        self.cursor += 1;
        pair
    }

    fn fill(&mut self, center: usize) {
        let first = self.window.is_empty();
        let low = center.saturating_sub(SEARCH);
        let drop = low - self.base;
        // 仅滑动已有窗口，不在音频回调中分配内存。高速播放可能跨过整个窗口。
        if drop > self.window.len() {
            for _ in self.window.len()..drop {
                if self.input.next().is_none() {
                    break;
                }
                self.input.next();
            }
        }
        self.window.drain(..drop.min(self.window.len()));
        self.base = low;
        while self.window.len() < WINDOW {
            let Some(l) = self.input.next() else {
                self.window.resize(WINDOW, [0.; 2]);
                break;
            };
            self.window.push([l, self.input.next().unwrap_or(l)]);
        }
        let head = if first {
            0
        } else {
            self.best_offset(center - low)
        };
        let block = &self.window[head..head + HOP + OVERLAP];
        self.out.copy_from_slice(&block[..HOP]);
        if !first {
            for (i, (new, old)) in self.out.iter_mut().zip(self.tail.iter()).enumerate() {
                let t = (i + 1) as f32 / (OVERLAP + 1) as f32;
                *new = lerp(*old, *new, t);
            }
        }
        self.tail.copy_from_slice(&block[HOP..]);
        self.cursor = 0;
    }

    fn best_offset(&self, center: usize) -> usize {
        let end = center + SEARCH;
        // 粗搜时对两个声道的差分降采样，再逐样本精确定位。保留靠近目标时间的同分候选。
        let error = |offset: usize, step: usize, cutoff: f32| {
            let mut sum = 0.;
            let segment = &self.window[offset..offset + OVERLAP];
            for i in (0..OVERLAP).step_by(step) {
                let l = self.tail[i][0] - segment[i][0];
                let r = self.tail[i][1] - segment[i][1];
                sum += l * l + r * r;
                if sum > cutoff {
                    break;
                }
            }
            sum
        };
        let mut best = center;
        let mut min = error(best, 4, f32::INFINITY);
        if min == 0. {
            return best;
        }
        for offset in (0..=end).step_by(4) {
            let value = error(offset, 4, min);
            if value < min || (value == min && offset.abs_diff(center) < best.abs_diff(center)) {
                best = offset;
                min = value;
            }
        }
        min = error(best, 1, f32::INFINITY);
        for offset in best.saturating_sub(4)..=(best + 4).min(end) {
            let value = error(offset, 1, min);
            if value < min || (value == min && offset.abs_diff(center) < best.abs_diff(center)) {
                best = offset;
                min = value;
            }
        }
        best
    }
}

pub(super) fn lerp(a: Stereo, b: Stereo, t: f32) -> Stereo {
    [a[0] + t * (b[0] - a[0]), a[1] + t * (b[1] - a[1])]
}
