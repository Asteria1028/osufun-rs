//! 本机曲库音效。变速完成后按输出采样率处理，每个声道独立保存滤波历史。
//! 参数在音频块边界切换，回调里不访问曲库、不分配缓冲，也不持有界面锁。
mod level;
use super::Audio;
pub(super) use level::Analyzer;
use rodio::Source;
use serde::{Deserialize, Serialize};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
    },
    time::Duration,
};

pub(crate) const BANDS: [u32; 5] = [80, 250, 1000, 4000, 12000];
pub(crate) const PRESETS: [(&str, [i8; 5]); 4] = [
    ("平直", [0; 5]),
    ("低音", [5, 3, 0, -1, 0]),
    ("人声", [-2, 0, 3, 2, 0]),
    ("明亮", [-1, -1, 0, 2, 4]),
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Sound {
    pub normalize: bool,
    pub fade: bool,
    pub equalizer: bool,
    pub bands: [i8; 5],
}
impl Sound {
    pub fn clamp(&mut self) {
        self.bands = self.bands.map(|db| db.clamp(-12, 12));
    }
    fn pack(mut self) -> u64 {
        self.clamp();
        let mut raw = [0; 8];
        raw[..5].copy_from_slice(&self.bands.map(|db| db as u8));
        raw[5] = self.normalize as u8;
        raw[6] = self.fade as u8;
        raw[7] = self.equalizer as u8;
        u64::from_le_bytes(raw)
    }
    fn unpack(bits: u64) -> Self {
        let raw = bits.to_le_bytes();
        Self {
            bands: std::array::from_fn(|i| raw[i] as i8),
            normalize: raw[5] != 0,
            fade: raw[6] != 0,
            equalizer: raw[7] != 0,
        }
    }
}

const BLOCK: usize = 128;
const SKIP_MS: u64 = 120;

#[derive(Default)]
pub(super) struct Bus {
    settings: AtomicU64,
    gain: AtomicU32,
    pub(super) switching: AtomicBool,
    fading: AtomicBool,
}
impl Bus {
    pub(super) fn change(&self, sound: Sound) {
        self.settings.store(sound.pack(), Ordering::Release);
    }
    pub(super) fn sound(&self) -> Sound {
        Sound::unpack(self.settings.load(Ordering::Acquire))
    }
    pub(super) fn retire(&self) {
        if self.switching.load(Ordering::Acquire) && self.sound().fade {
            // 只在本机曲库的串行工作线程等待。快速连点仍只会打开最后一首。
            self.fading.store(true, Ordering::Release);
            std::thread::sleep(Duration::from_millis(SKIP_MS + 12));
        }
    }
    pub(super) fn process(
        self: &Arc<Self>,
        input: Audio,
        remaining: Option<Duration>,
        opening: bool,
    ) -> Audio {
        let hz = input.sample_rate().get() as f32;
        let channels = usize::from(input.channels().get());
        let sound = self.sound();
        let initial = self.level(sound);
        Box::new(Processed {
            input,
            bus: self.clone(),
            sound,
            hz,
            channels,
            filters: Bank::new(hz, sound),
            history: vec![[[0.; 2]; 5]; channels],
            gain: initial,
            target: initial,
            smooth: 1. - (-1. / (hz * 0.12)).exp(),
            age: 0,
            remaining: remaining.map(|d| (d.as_secs_f64() * f64::from(hz)).round() as u64),
            channel: 0,
            intro: opening && sound.fade,
            outro: None,
            envelope: 1.,
            wet: if sound.equalizer && sound.bands != [0; 5] {
                1.
            } else {
                0.
            },
        })
    }
    fn level(&self, sound: Sound) -> f32 {
        let gain = f32::from_bits(self.gain.load(Ordering::Acquire));
        if sound.normalize && gain > 0. {
            gain
        } else {
            1.
        }
    }
}

// 峰值均衡器的二阶 IIR 系数。增益为零和超过奈奎斯特频率的频段直接旁路。
#[derive(Clone, Copy, Default)]
struct Peak {
    b0: f32,
    b1: f32,
    b2: f32,
    a2: f32,
}
impl Peak {
    fn new(hz: f32, center: u32, db: i8) -> Option<Self> {
        if db == 0 || center as f32 >= hz * 0.49 {
            return None;
        }
        let omega = std::f32::consts::TAU * center as f32 / hz;
        let a = 10f32.powf(f32::from(db) / 40.);
        let alpha = omega.sin() / (2. * 0.85);
        let norm = 1. / (1. + alpha / a);
        Some(Self {
            b0: (1. + alpha * a) * norm,
            b1: -2. * omega.cos() * norm,
            b2: (1. - alpha * a) * norm,
            a2: (1. - alpha / a) * norm,
        })
    }
    fn apply(self, x: f32, state: &mut [f32; 2]) -> f32 {
        let y = self.b0 * x + state[0];
        state[0] = self.b1 * (x - y) + state[1];
        state[1] = self.b2 * x - self.a2 * y;
        y
    }
}

struct Bank([Option<Peak>; 5]);
impl Bank {
    fn new(hz: f32, sound: Sound) -> Self {
        Self(std::array::from_fn(|i| {
            Peak::new(hz, BANDS[i], sound.bands[i])
        }))
    }
    fn apply(&self, mut x: f32, history: &mut [[f32; 2]; 5]) -> f32 {
        for (filter, h) in self.0.iter().zip(history) {
            if let Some(filter) = filter {
                x = filter.apply(x, h);
            }
        }
        x
    }
}

struct Processed {
    input: Audio,
    bus: Arc<Bus>,
    sound: Sound,
    hz: f32,
    channels: usize,
    channel: usize,
    filters: Bank,
    history: Vec<[[f32; 2]; 5]>,
    gain: f32,
    target: f32,
    smooth: f32,
    wet: f32,
    age: u64,
    remaining: Option<u64>,
    intro: bool,
    outro: Option<u64>,
    envelope: f32,
}

impl Processed {
    fn update(&mut self) {
        let next = self.bus.sound();
        // 修改参数前先用约 6 毫秒回到原声，清空旧系数对应的延迟线，再平滑淡入。
        if next.bands != self.sound.bands && self.wet == 0. {
            self.filters = Bank::new(self.hz, next);
            self.history.fill([[0.; 2]; 5]);
            self.sound.bands = next.bands;
        }
        self.sound.equalizer =
            next.equalizer && next.bands != [0; 5] && self.sound.bands == next.bands;
        self.sound.normalize = next.normalize;
        self.sound.fade = next.fade;
        self.target = self.bus.level(next);
        if self.bus.fading.load(Ordering::Acquire) {
            self.outro.get_or_insert(self.age);
        }
        for channel in &mut self.history {
            for v in channel.iter_mut().flatten() {
                if v.abs() < 1e-20 || !v.is_finite() {
                    *v = 0.;
                }
            }
        }
    }

    fn frame(&mut self) {
        if self.age.is_multiple_of(BLOCK as u64) {
            self.update();
        }
        if !self.sound.equalizer
            && self.wet == 0.
            && self.gain == 1.
            && self.target == 1.
            && !self.sound.fade
            && self.outro.is_none()
        {
            self.envelope = 1.;
            self.age += 1;
            return;
        }
        let step = 1. / (self.hz * 0.006);
        self.wet = if self.sound.equalizer {
            (self.wet + step).min(1.)
        } else {
            (self.wet - step).max(0.)
        };
        self.gain += (self.target - self.gain) * self.smooth;
        if (self.target - self.gain).abs() < 0.0005 {
            self.gain = self.target;
        }
        let mut fade = 1f32;
        if self.sound.fade {
            if self.intro {
                fade = fade.min(self.age as f32 / (self.hz * 0.35));
            }
            if let Some(length) = self.remaining {
                fade = fade.min(length.saturating_sub(self.age) as f32 / (self.hz * 0.45));
            }
        }
        if let Some(start) = self.outro {
            fade = fade
                .min((1. - (self.age - start) as f32 / (self.hz * SKIP_MS as f32 / 1000.)).max(0.));
        }
        self.envelope = self.gain * fade * fade * (3. - 2. * fade);
        self.age += 1;
    }
}

impl Iterator for Processed {
    type Item = f32;
    fn next(&mut self) -> Option<f32> {
        let mut x = self.input.next()?;
        if self.channel == 0 {
            self.frame();
        }
        if !x.is_finite() {
            x = 0.;
        }
        if self.wet > 0. {
            let filtered = self.filters.apply(x, &mut self.history[self.channel]);
            x += self.wet * (filtered - x);
        }
        self.channel += 1;
        if self.channel == self.channels {
            self.channel = 0;
        }
        x *= self.envelope;
        if !x.is_finite() {
            return Some(0.);
        }
        if (self.wet > 0. || self.gain > 1.) && x.abs() > 0.92 {
            let excess = x.abs() - 0.92;
            x = x.signum() * (0.92 + 0.08 * excess / (0.08 + excess));
        }
        Some(x)
    }
}

impl Source for Processed {
    fn channels(&self) -> rodio::ChannelCount {
        self.input.channels()
    }
    fn sample_rate(&self) -> rodio::SampleRate {
        self.input.sample_rate()
    }
    fn current_span_len(&self) -> Option<usize> {
        self.input.current_span_len()
    }
    fn total_duration(&self) -> Option<Duration> {
        self.input.total_duration()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rodio::{ChannelCount, SampleRate, buffer::SamplesBuffer};

    fn stereo(samples: Vec<f32>) -> Audio {
        Box::new(SamplesBuffer::new(
            ChannelCount::new(2).unwrap(),
            SampleRate::new(48000).unwrap(),
            samples,
        ))
    }

    #[test]
    fn disabled_and_flat_are_transparent_and_settings_are_bounded() {
        let bus = Arc::new(Bus::default());
        let samples = (0..3000)
            .map(|i| ((i as f32) * 0.004).sin())
            .collect::<Vec<_>>();
        for equalizer in [false, true] {
            bus.change(Sound {
                equalizer,
                ..Default::default()
            });
            let out = bus.process(stereo(samples.clone()), None, true);
            assert_eq!(out.collect::<Vec<_>>(), samples);
        }
        bus.change(Sound {
            bands: [-120, -10, 0, 9, 45],
            ..Default::default()
        });
        assert_eq!(bus.sound().bands, [-12, -10, 0, 9, 12]);
    }

    #[test]
    fn bands_hit_their_target_without_leaking_to_the_other_channel() {
        let bus = Arc::new(Bus::default());
        for (band, frequency) in BANDS.iter().enumerate() {
            let samples = (0..24000)
                .flat_map(|i| {
                    let phase = std::f32::consts::TAU * i as f32 * *frequency as f32 / 48000.;
                    [phase.sin() * 0.1, 0.]
                })
                .collect::<Vec<_>>();
            for gain in [-6, 6] {
                let mut bands = [0; 5];
                bands[band] = gain;
                bus.change(Sound {
                    equalizer: true,
                    bands,
                    ..Default::default()
                });
                let out: Vec<_> = bus.process(stereo(samples.clone()), None, true).collect();
                assert!(out.iter().skip(1).step_by(2).all(|&v| v == 0.));
                let power = |s: &[f32]| {
                    s[24000..]
                        .iter()
                        .map(|v| f64::from(*v).powi(2))
                        .sum::<f64>()
                };
                let db = 10. * (power(&out) / power(&samples)).log10();
                assert!((db - f64::from(gain)).abs() < 0.08, "{frequency}Hz: {db}");
            }
        }
    }

    #[test]
    fn fades_follow_output_frames_and_seeking_does_not_replay_intro() {
        let bus = Arc::new(Bus::default());
        bus.change(Sound {
            fade: true,
            ..Default::default()
        });
        let source = || stereo(vec![0.5; 96_000]);
        let out: Vec<_> = bus
            .process(source(), Some(Duration::from_secs(1)), true)
            .collect();
        assert_eq!(out[0], 0.);
        assert_eq!(out[48000], 0.5);
        assert!(out[95999] < 1e-5 && out.as_chunks::<2>().0.iter().all(|ch| ch[0] == ch[1]));
        let mut seek = bus.process(source(), None, false);
        assert_eq!(seek.next(), Some(0.5));
        bus.fading.store(true, Ordering::Release);
        assert_eq!(seek.nth(14400), Some(0.));
    }

    #[test]
    fn live_changes_keep_samples_finite_and_restore_original_gain() {
        let bus = Arc::new(Bus::default());
        let mut out = bus.process(stereo(vec![0.75; 200_000]), None, false);
        bus.gain.store(2.8f32.to_bits(), Ordering::Release);
        bus.change(Sound {
            normalize: true,
            equalizer: true,
            bands: [12; 5],
            fade: false,
        });
        assert!(
            out.by_ref()
                .take(48000)
                .all(|v| v.is_finite() && v.abs() <= 1.)
        );
        bus.change(Sound::default());
        assert_eq!(out.last(), Some(0.75));
    }
}
