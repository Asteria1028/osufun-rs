//! 在音频线程独立执行原局变速。UI 卡顿时也按原始谱面和实际时间的映射取样。
//! 观看倍速由外层 Sink 控制，因此不会重复应用 DT/HT 或动态变速。
use super::{
    Mix, Sounds,
    stretch::{Pcm, Stereo, Stretch, lerp},
};
use crate::{preview::sounds::HZ, replay::Replay};
use rodio::Source;
use std::{sync::Arc, time::Duration};

const FRAMES_PER_MS: f64 = HZ as f64 / 1000.;
const BLOCK: u64 = 64;

pub(super) struct Original {
    data: Arc<Replay>,
    mix: Mix,
    music: Option<Stretch>,
    start: f64,
    real_start: f64,
    pos: f64,
    end: f64,
    rate: f64,
    elapsed: u64,
    index: u64,
    a: Stereo,
    b: Stereo,
    right: Option<f32>,
}

fn read_pair(mix: &mut Mix) -> Stereo {
    [
        mix.next().unwrap_or_default(),
        mix.next().unwrap_or_default(),
    ]
}

impl Original {
    pub(super) fn new(
        data: Arc<Replay>,
        bank: Arc<Sounds>,
        ms: f32,
        mut music: Option<Pcm>,
    ) -> Self {
        let end = data.last_ms;
        let stretch = data
            .music_pitch()
            .filter(|&pitch| data.is_variable() || (pitch - data.clock_rate).abs() > 1e-5)
            .and_then(|pitch| music.take().map(|input| Stretch::new(input, pitch)));
        let mut mix = Mix::new(bank, ms, end, music);
        let start = f64::from(ms);
        Self {
            rate: f64::from(data.clock_rate),
            real_start: data.real_time(start),
            start,
            end: (f64::from(end) - start) * FRAMES_PER_MS,
            pos: 0.,
            a: read_pair(&mut mix),
            b: read_pair(&mut mix),
            mix,
            music: stretch,
            data,
            elapsed: 0,
            index: 0,
            right: None,
        }
    }

    pub(super) fn map_position(&self) -> Duration {
        Duration::from_secs_f64((self.start + self.pos / FRAMES_PER_MS).max(0.) / 1000.)
    }

    fn align_block(&mut self) {
        // 直接查询每 64 个采样帧的端点，中间线性插值。端点由累计输出样本数决定，
        // 高频 AS 曲线只需约 690 次查询/秒，不在每个采样点做二分和指数运算。
        let at = |frame: u64| {
            (self
                .data
                .map_time(self.real_start + frame as f64 / FRAMES_PER_MS)
                - self.start)
                * FRAMES_PER_MS
        };
        self.pos = at(self.elapsed).max(0.);
        self.rate = (at(self.elapsed + BLOCK) - self.pos) / BLOCK as f64;
    }
}

impl Iterator for Original {
    type Item = f32;
    fn next(&mut self) -> Option<f32> {
        if let Some(right) = self.right.take() {
            return Some(right);
        }
        if self.data.is_variable() && self.elapsed.is_multiple_of(BLOCK) {
            self.align_block();
        }
        if self.pos >= self.end {
            return None;
        }
        while self.index < self.pos as u64 {
            self.a = self.b;
            self.b = read_pair(&mut self.mix);
            self.index += 1;
        }
        let mut pair = lerp(self.a, self.b, (self.pos - self.index as f64) as f32);
        if let Some(music) = &mut self.music {
            let [l, r] = music.next(self.pos);
            pair[0] = (pair[0] + l).clamp(-1.5, 1.5);
            pair[1] = (pair[1] + r).clamp(-1.5, 1.5);
        }
        self.elapsed += 1;
        self.pos += self.rate;
        self.right = Some(pair[1]);
        Some(pair[0])
    }
}

impl Source for Original {
    fn current_span_len(&self) -> Option<usize> {
        None
    }
    fn channels(&self) -> u16 {
        2
    }
    fn sample_rate(&self) -> u32 {
        HZ
    }
    fn total_duration(&self) -> Option<Duration> {
        let duration = self.data.real_time(self.data.last_ms.into()) - self.real_start;
        Some(Duration::from_secs_f64(duration.max(0.) / 1000.))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::replay::test_modded_osr;

    fn playback(settings: &str, seek: f32) -> Original {
        let bytes = test_modded_osr("0123456789abcdef0123456789abcdef", settings);
        let mut data = Replay::parse(&bytes).unwrap();
        data.configure_ramp(100., 4400.);
        if data.mods.iter().any(|m| m["acronym"] == "AS") {
            data.configure_adaptive((1..18).map(|i| (i as f32 * 260., 260., Some(-20.))));
        }
        // 单频测试信号，左右声道反相，便于检查速度变化和立体声相位。
        let input = (0..HZ * 6).flat_map(|i| {
            let s = (std::f64::consts::TAU * 440. * i as f64 / f64::from(HZ)).sin() as f32;
            [s, -s]
        });
        Original::new(
            Arc::new(data),
            Arc::new(Sounds::default()),
            seek,
            Some(Box::new(input)),
        )
    }

    #[test]
    fn audio_clock_is_independent_of_ui_ticks_and_seeks() {
        for name in ["WU", "WD", "AS", "DT", "HT"] {
            for start in [0., 1324.5, 4123.] {
                let json = format!(r#"{{"mods":[{{"acronym":"{name}"}}]}}"#);
                let mut output = playback(&json, start);
                let expected = output.total_duration().unwrap().as_secs_f64() * HZ as f64;
                let mut count = 0;
                while let Some(l) = output.next() {
                    assert_eq!(Some(-l), output.next());
                    count += 1;
                    if count % 4019 == 0 {
                        let ms = output.map_position().as_secs_f64() * 1000.;
                        let real = output.data.real_time(ms) - output.data.real_time(start as f64);
                        assert!(
                            (real - count as f64 / FRAMES_PER_MS).abs() < 0.012,
                            "{name} {start} {ms} {real}"
                        );
                    }
                }
                assert!(
                    (expected - count as f64).abs() <= 1.1,
                    "{name} {start} {expected} {count}"
                );
            }
        }
    }

    #[test]
    fn adjust_pitch_changes_frequency_but_not_elapsed_time() {
        for (name, options, hz) in [
            ("DT", "{}", 440.),
            ("HT", "{}", 440.),
            ("DT", r#"{"adjust_pitch":true}"#, 660.),
            ("NC", r#"{"speed_change":1.2}"#, 660.),
            ("DC", r#"{"speed_change":0.9}"#, 330.),
            ("AS", r#"{"adjust_pitch":false}"#, 440.),
            ("WU", r#"{"adjust_pitch":false}"#, 440.),
        ] {
            let json = format!(r#"{{"mods":[{{"acronym":"{name}","settings":{options}}}]}}"#);
            let output = playback(&json, 1250.);
            let mut prev = 0.;
            let mut cycles = 0;
            for v in output.step_by(2).take(HZ as usize * 2) {
                if prev <= 0. && v > 0. {
                    cycles += 1;
                }
                prev = v;
            }
            let measured = cycles as f32 / 2.;
            assert!(
                (measured - hz).abs() < 2.,
                "{name} {options} measured {measured} expected {hz}"
            );
        }
    }
}
