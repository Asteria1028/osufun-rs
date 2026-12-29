//! 在音频线程独立执行原局变速。UI 卡顿时也按原始谱面和实际时间的映射取样。
//! 观看倍速由外层音频播放器 控制，因此不会重复应用 DT/HT 或动态变速。
use super::{
    Mix, Sounds,
    stretch::{Pcm, Stereo, Stretch, lerp},
};
use crate::{
    preview::sounds::{CHANNELS, HZ, SAMPLE_RATE},
    replay::Replay,
};
use rodio::Source;
use std::{sync::Arc, time::Duration};

const FRAMES_PER_MS: f64 = HZ as f64 / 1000.;
const BLOCK: u64 = 64;

pub(in crate::preview) struct Original {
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
    pub(super) fn new(data: Arc<Replay>, bank: Arc<Sounds>, ms: f32, music: Option<Pcm>) -> Self {
        Self::with_switches(data, bank, f64::from(ms), music, None)
    }

    /// 离线导出固定音效开关和起始时间，实时播放则继续按帧读取面板开关。
    pub(in crate::preview) fn with_switches(
        data: Arc<Replay>,
        bank: Arc<Sounds>,
        start: f64,
        mut music: Option<Pcm>,
        switches: Option<(bool, bool)>,
    ) -> Self {
        let end = data.last_ms;
        let stretch = data
            .music_pitch()
            .filter(|&pitch| data.is_variable() || (pitch - data.clock_rate).abs() > 1e-5)
            .and_then(|pitch| music.take().map(|input| Stretch::new(input, pitch)));
        let mut mix = Mix::new(bank, start, end, music);
        mix.switches = switches;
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
    fn channels(&self) -> rodio::ChannelCount {
        CHANNELS
    }
    fn sample_rate(&self) -> rodio::SampleRate {
        SAMPLE_RATE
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

    /// 在立体声左右两个通道放相反的短脉冲，按输出采样计数定位。
    /// 整个测试只保留当前采样，不建立和曲长成比例的 PCM 数组，也不开音频设备。
    fn measure_markers(name: &str, start_ms: f64, duration: f64) -> (usize, f64) {
        let settings =
            format!(r#"{{"mods":[{{"acronym":"{name}","settings":{{"adjust_pitch":true}}}}]}}"#);
        let raw = test_modded_osr("0123456789abcdef0123456789abcdef", &settings);
        let mut data = Replay::parse(&raw).unwrap();
        data.last_ms = duration as f32;
        if name == "AS" {
            // 每两秒交替早按、迟按并混入漏击。真正的变速点不与测量脉冲对齐。
            data.configure_adaptive((1..(duration / 125.) as u32).map(|i| {
                let d = if i % 32 < 16 { -12. } else { 16. };
                (i as f32 * 125., 125., (!i.is_multiple_of(37)).then_some(d))
            }));
        } else {
            data.configure_ramp(250., data.last_ms);
        }
        let data = Arc::new(data);
        let weak = Arc::downgrade(&data);
        let gap = u64::from(HZ) / 3 + 49;
        let first = (start_ms * FRAMES_PER_MS).round() as u64;
        let last = (duration * FRAMES_PER_MS).round() as u64;
        let markers = (first..last).flat_map(move |n| {
            let level = if n % gap < 24 { 0.8 } else { 0. };
            [level, -level]
        });
        let mut stream = Original::with_switches(
            data.clone(),
            Arc::new(Sounds::default()),
            start_ms,
            Some(Box::new(markers)),
            Some((false, false)),
        );
        let zero = data.real_time(start_ms);
        let mut count = 0;
        let mut samples = 0;
        // 定位在脉冲中途时，只听到剩余部分，不把它当作新的上升沿。
        let partial = (1..24).contains(&(first % gap));
        let mut previous = if partial { 0.8 } else { 0. };
        let mut largest = 0f64;
        let mut next = first.div_ceil(gap) * gap;
        while let Some(left) = stream.next() {
            assert_eq!(stream.next(), Some(-left));
            if samples == 0 {
                assert_eq!(left > 0.4, first % gap < 24);
            }
            if previous <= 0.4 && left > 0.4 {
                let ideal = data.real_time(start_ms + (next - first) as f64 / FRAMES_PER_MS) - zero;
                let actual = samples as f64 / FRAMES_PER_MS;
                largest = largest.max((actual - ideal).abs());
                next += gap;
                count += 1;
            }
            previous = left;
            samples += 1;
        }
        assert_eq!(next, last.div_ceil(gap) * gap);
        assert!(
            (stream.total_duration().unwrap().as_secs_f64() * f64::from(HZ) - samples as f64).abs()
                < 1.1
        );
        drop(stream);
        drop(data);
        assert!(weak.upgrade().is_none());
        (count, largest)
    }

    #[test]
    fn adaptive_rate_preserves_markers_after_a_non_integer_seek() {
        for name in ["WU", "WD", "AS"] {
            let (count, ms) = measure_markers(name, 321.125, 6700.);
            assert!(count >= 18);
            assert!(ms < 0.075, "{name} drift {ms} ms");
        }
    }

    #[test]
    #[ignore = "长时间动态变速，流式脉冲测量及反向跳转"]
    fn local_variable_pulse_boundaries() {
        for name in ["WU", "WD", "AS"] {
            let now = std::time::Instant::now();
            let mut pulses = 0;
            let mut max = 0f64;
            for start in [105_360.25, 61_203.75, 323.125] {
                let (n, ms) = measure_markers(name, start, 120_000.);
                pulses += n;
                max = max.max(ms);
            }
            println!(
                "{name}: {pulses} markers, peak drift {max:.4} ms, {:?}",
                now.elapsed()
            );
            assert!(max < 0.075);
        }
    }
}
