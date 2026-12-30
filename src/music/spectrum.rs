//! 唱片频谱与响度表用同一条音轨。音频回调只下混并写入固定大小的环形缓冲，
//! 播放工作线程跟随进度事件取最新一窗做 FFT，UI 每次只读取 32 个归一化值。
use std::{
    f32::consts::TAU,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering},
    },
};
use symphonia_core::dsp::{complex::Complex, fft::Fft};

const BANDS: usize = 32;
const WINDOW: usize = 2048;
const CAPACITY: usize = WINDOW * 2;
type Bands = [f32; BANDS];

/// 与播放句柄同寿命。只在工作线程和 UI 之间交换频带值，音频回调不碰这把锁。
#[derive(Default)]
pub(super) struct Display {
    requested: AtomicBool,
    bands: Mutex<Option<Bands>>,
}
impl Display {
    pub(super) fn enable(&self, enabled: bool) {
        self.requested.store(enabled, Ordering::Relaxed);
    }

    pub(super) fn read(&self) -> Option<Bands> {
        if self.requested.load(Ordering::Relaxed) {
            self.bands.try_lock().ok().and_then(|v| *v)
        } else {
            None
        }
    }

    pub(super) fn reset(&self) {
        *self.bands.lock().unwrap_or_else(|p| p.into_inner()) = None;
    }
}

struct Ring {
    enabled: AtomicBool,
    published: AtomicUsize,
    mono: [AtomicU32; CAPACITY],
}

pub(super) struct Capture {
    ring: Arc<Ring>,
    channels: u16,
    channel: u16,
    sum: f32,
    head: usize,
    recording: bool,
}
impl Capture {
    #[inline]
    pub(super) fn push(&mut self, sample: f32, block_start: bool) {
        if block_start {
            self.recording = self.ring.enabled.load(Ordering::Relaxed);
        }
        if !self.recording {
            return;
        }
        self.sum += sample;
        self.channel += 1;
        if self.channel == self.channels {
            let mono = self.sum / f32::from(self.channels);
            self.ring.mono[self.head % CAPACITY].store(mono.to_bits(), Ordering::Relaxed);
            self.head = self.head.wrapping_add(1);
            // 一次发布 64 个单声道样本，避免每个样本都唤醒或争用工作线程。
            if self.head.is_multiple_of(64) {
                self.ring.published.store(self.head, Ordering::Release);
            }
            self.channel = 0;
            self.sum = 0.;
        }
    }
}

pub(super) struct Reader {
    ring: Arc<Ring>,
    rate: u32,
    last: usize,
    transform: Option<Transform>,
}

pub(super) fn channel(rate: u32, channels: u16) -> (Capture, Reader) {
    let ring = Arc::new(Ring {
        enabled: AtomicBool::new(false),
        published: AtomicUsize::new(0),
        mono: [const { AtomicU32::new(0) }; CAPACITY],
    });
    (
        Capture {
            ring: ring.clone(),
            channels,
            channel: 0,
            sum: 0.,
            head: 0,
            recording: false,
        },
        Reader {
            ring,
            rate,
            last: 0,
            transform: None,
        },
    )
}

impl Reader {
    pub(super) fn update(&mut self, display: &Display, playing: bool) {
        let active = playing && display.requested.load(Ordering::Relaxed);
        let was = self.ring.enabled.swap(active, Ordering::Relaxed);
        if !active {
            if was {
                display.reset();
                self.transform = None;
            }
            return;
        }
        let end = self.ring.published.load(Ordering::Acquire);
        if !was {
            self.last = end;
            return;
        }
        if end == self.last || (self.transform.is_none() && end.wrapping_sub(self.last) < WINDOW) {
            return;
        }
        let transform = self
            .transform
            .get_or_insert_with(|| Transform::new(self.rate));
        // 环形缓冲比分析窗多留一整窗。若读取期间生产者已追上，直接舍弃这批。
        for (i, bin) in transform.bins.iter_mut().enumerate() {
            let j = (end.wrapping_sub(WINDOW).wrapping_add(i)) % CAPACITY;
            let value = f32::from_bits(self.ring.mono[j].load(Ordering::Relaxed));
            *bin = Complex::new(
                if value.is_finite() {
                    value * transform.window[i]
                } else {
                    0.
                },
                0.,
            );
        }
        if self
            .ring
            .published
            .load(Ordering::Acquire)
            .wrapping_sub(end)
            >= WINDOW
        {
            return;
        }
        self.last = end;
        let bands = transform.analyze();
        *display.bands.lock().unwrap_or_else(|p| p.into_inner()) = Some(bands);
    }
}

struct Transform {
    fft: Fft,
    window: Box<[f32]>,
    bins: Box<[Complex]>,
    range: [usize; BANDS + 1],
    last: Bands,
}
impl Transform {
    fn new(rate: u32) -> Self {
        let hz = rate.max(1) as f32 / WINDOW as f32;
        let high = (rate as f32 * 0.48).min(16_000.);
        // 低频端至少占一个 FFT 格，避免在高采样率下生成空的频段。
        let mut edge = 1;
        let range = std::array::from_fn(|i| {
            let freq = 55. * (high / 55.).powf(i as f32 / BANDS as f32);
            let start = edge.max((freq / hz).round() as usize).min(WINDOW / 2);
            edge = start + 1;
            start
        });
        Self {
            fft: Fft::new(WINDOW),
            window: (0..WINDOW)
                .map(|i| 0.5 - 0.5 * (TAU * i as f32 / WINDOW as f32).cos())
                .collect(),
            bins: vec![Complex::default(); WINDOW].into_boxed_slice(),
            range,
            last: [0.; BANDS],
        }
    }
    fn analyze(&mut self) -> Bands {
        self.fft.fft_inplace(&mut self.bins);
        for (i, band) in self.last.iter_mut().enumerate() {
            let power = self.bins[self.range[i]..self.range[i + 1]]
                .iter()
                .map(|v| v.re * v.re + v.im * v.im)
                .sum::<f32>();
            let relative = power * (4. / WINDOW as f32).powi(2);
            let db = 10. * relative.max(1.0e-8_f32).log10();
            let target = ((db + 61. + 8. * i as f32 / BANDS as f32) / 58.).clamp(0., 1.);
            // 快起慢落，低音过后让相邻刻度自然收回。
            *band += (target - *band) * if target > *band { 0.78 } else { 0.23 };
        }
        self.last
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(rate: u32, freq: f32, channels: u16) -> usize {
        let (mut capture, mut reader) = channel(rate, channels);
        let display = Display::default();
        display.enable(true);
        reader.update(&display, true);
        for i in 0..WINDOW * 3 {
            let sample = (i as f32 * TAU * freq / rate as f32).sin() * 0.4;
            for j in 0..channels {
                capture.push(sample, i.is_multiple_of(512) && j == 0);
            }
        }
        reader.update(&display, true);
        let bands = display.read().unwrap();
        let peak = (0..BANDS)
            .max_by(|&i, &j| bands[i].total_cmp(&bands[j]))
            .unwrap();
        assert!(bands[peak] > 0.55);
        let edges = reader.transform.as_ref().unwrap().range;
        let bin = (freq * WINDOW as f32 / rate as f32).round() as usize;
        assert!((edges[peak]..edges[peak + 1]).contains(&bin));
        peak
    }

    #[test]
    fn frequencies_peak_in_their_bands_after_ring_wraparound() {
        for rate in [44_100, 48_000, 96_000] {
            let bass = tone(rate, 141., 1);
            let mid = tone(rate, 1_125., 2);
            let high = tone(rate, 9_000., 2);
            assert!(bass < mid && mid < high);
        }
    }

    #[test]
    fn inactive_visuals_leave_no_history_in_next_window() {
        let (mut capture, mut reader) = channel(48_000, 2);
        let display = Display::default();
        let push = |c: &mut Capture, value: f32, n: usize| {
            for i in 0..n * 2 {
                c.push(value, i.is_multiple_of(1024));
            }
        };
        reader.update(&display, true);
        push(&mut capture, 0.7, WINDOW);
        assert_eq!(capture.head, 0);
        display.enable(true);
        reader.update(&display, true);
        push(&mut capture, 0.8, WINDOW);
        reader.update(&display, true);
        assert!(display.read().is_some());
        reader.update(&display, false);
        assert!(display.read().is_none() && reader.transform.is_none());
        reader.update(&display, true);
        push(&mut capture, 0., WINDOW / 2);
        reader.update(&display, true);
        assert!(display.read().is_none());
        push(&mut capture, f32::NAN, WINDOW / 2);
        reader.update(&display, true);
        assert_eq!(display.read(), Some([0.; BANDS]));
        display.enable(false);
        reader.update(&display, true);
        assert!(!capture.ring.enabled.load(Ordering::Relaxed));
    }
}
