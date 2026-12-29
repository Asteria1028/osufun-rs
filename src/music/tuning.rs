//! 曲库播放的变速与移调。对外一律报告原曲时间，变速只影响输出帧数。
use super::{
    Audio,
    stretch::{self, CHANNELS, SAMPLE_RATE, Stretch},
};
use rodio::Source;
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Tuning {
    pub percent: u16,
    pub semitones: i8,
    pub follow: bool,
}

impl Default for Tuning {
    fn default() -> Self {
        Self {
            percent: 100,
            semitones: 0,
            follow: false,
        }
    }
}

impl Tuning {
    pub fn rate(self) -> f32 {
        self.percent.clamp(50, 200) as f32 / 100.
    }
    pub fn pitch(self) -> f32 {
        if self.follow {
            self.rate()
        } else {
            2f32.powf(f32::from(self.semitones.clamp(-12, 12)) / 12.)
        }
    }

    pub(super) fn process(self, source: Audio) -> Audio {
        let rate = self.rate();
        let pitch = self.pitch();
        // 原速直接走解码器。速度和音高等比变化时只需重采样，不用做波形匹配。
        if (rate - pitch).abs() < 1e-6 {
            return if rate == 1. {
                source
            } else {
                Box::new(source.speed(rate))
            };
        }
        let duration = source.total_duration().map(|d| d.div_f32(rate));
        let input = Box::new(stretch::stereo(source));
        Box::new(Tuned {
            audio: Stretch::new(input, pitch).for_track(),
            rate: f64::from(rate),
            frame: 0,
            right: None,
            duration,
        })
    }
}

struct Tuned {
    audio: Stretch,
    rate: f64,
    frame: u64,
    right: Option<f32>,
    duration: Option<Duration>,
}

impl Iterator for Tuned {
    type Item = f32;
    fn next(&mut self) -> Option<f32> {
        if let Some(right) = self.right.take() {
            return Some(right);
        }
        // 由总输出帧数直接换算，避免每帧累加浮点毫秒造成长曲漂移。
        let position = self.frame as f64 * self.rate;
        let [l, r] = self.audio.next(position);
        if self.audio.finished(position) {
            return None;
        }
        self.frame += 1;
        self.right = Some(r);
        Some(l)
    }
}
impl Source for Tuned {
    fn current_span_len(&self) -> Option<usize> {
        None
    }
    fn channels(&self) -> rodio::ChannelCount {
        CHANNELS
    }
    fn sample_rate(&self) -> rodio::SampleRate {
        SAMPLE_RATE
    }
    fn total_duration(&self) -> Option<Duration> {
        self.duration
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rodio::source::SineWave;

    #[test]
    fn unknown_duration_ends_at_the_last_real_frame() {
        struct Unstamped(usize);
        impl Iterator for Unstamped {
            type Item = f32;
            fn next(&mut self) -> Option<f32> {
                self.0 = self.0.checked_sub(1)?;
                Some(0.25)
            }
        }
        impl Source for Unstamped {
            fn current_span_len(&self) -> Option<usize> {
                None
            }
            fn channels(&self) -> rodio::ChannelCount {
                CHANNELS
            }
            fn sample_rate(&self) -> rodio::SampleRate {
                SAMPLE_RATE
            }
            fn total_duration(&self) -> Option<Duration> {
                None
            }
        }
        for n in [0, 1, 937, 1024, 2048, 3109, 48_000] {
            for percent in [50, 175, 200] {
                let tune = Tuning {
                    percent,
                    ..Default::default()
                };
                let audio = tune.process(Box::new(Unstamped(n * 2)));
                assert_eq!(audio.total_duration(), None);
                assert_eq!(
                    audio.take(200_000).count(),
                    n.saturating_mul(100).div_ceil(usize::from(percent)) * 2
                );
            }
        }
    }

    #[test]
    fn tempo_and_pitch_are_independent_and_all_streams_stop() {
        for (percent, semitones, follow, hz) in [
            (100, 0, false, 440.),
            (150, 0, true, 660.),
            (75, 0, true, 330.),
            (150, 0, false, 440.),
            (75, 0, false, 440.),
            (100, 12, false, 880.),
            (100, -12, false, 220.),
            (50, 12, false, 880.),
            (200, -12, false, 220.),
        ] {
            let tune = Tuning {
                percent,
                semitones,
                follow,
            };
            let source = SineWave::new(440.).take_duration(Duration::from_secs(2));
            let audio = tune.process(Box::new(source));
            let channels = audio.channels().get() as usize;
            let sample_rate = audio.sample_rate().get() as f64;
            let samples: Vec<_> = audio
                .step_by(channels)
                .take(stretch::HZ as usize * 5)
                .collect();
            let seconds = samples.len() as f64 / sample_rate;
            assert!(
                (seconds - 2. / f64::from(tune.rate())).abs() < 0.02,
                "{tune:?} {seconds}"
            );
            let crossings = samples
                .windows(2)
                .filter(|p| p[0] <= 0. && p[1] > 0.)
                .count() as f64;
            assert!(
                (crossings / seconds - hz).abs() < 6.,
                "{tune:?} {} Hz",
                crossings / seconds
            );
        }
    }
}
