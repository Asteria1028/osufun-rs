//! 每个节点同时记录谱面时间和游玩时间。两个方向都用二分定位，
//! 跳转、慢放和低帧率不会改变原始按键间隔。对应 lazer 的 ModTimeRamp、ModAdaptiveSpeed。
use super::Replay;

const K: f64 = std::f64::consts::LN_2 / 50.;

#[derive(Debug)]
struct Knot {
    map: f64,
    real: f64,
    rate: f64,
    target: f64,
}

impl Knot {
    fn rate(&self, map: f64) -> f64 {
        if self.target == self.rate {
            return self.rate;
        }
        self.target + (self.rate - self.target) * (-K * (map - self.map)).exp()
    }

    // AS 用半衰期 50 ms 指数逼近目标速度。积分 1 / rate(t)，避免每隔几毫秒存一个样本。
    fn real(&self, map: f64) -> f64 {
        let extra = if self.rate == self.target {
            0.
        } else {
            (self.rate(map) / self.rate).ln() / K
        };
        self.real + (map - self.map + extra) / self.target
    }

    fn map(&self, real: f64) -> f64 {
        let elapsed = (real - self.real) * self.target;
        let extra = if self.rate == self.target {
            0.
        } else {
            ((self.rate + (self.target - self.rate) * (-K * elapsed).exp()) / self.target).ln() / K
        };
        self.map + elapsed + extra
    }
}

#[derive(Debug)]
pub(super) struct Curve(Vec<Knot>);

impl Curve {
    fn new(rate: f32) -> Self {
        Self(vec![Knot {
            map: 0.,
            real: 0.,
            rate: rate.into(),
            target: rate.into(),
        }])
    }
    fn at(&self, ms: f64) -> &Knot {
        &self.0[self.0.partition_point(|p| p.map <= ms).saturating_sub(1)]
    }
    fn last(&self) -> &Knot {
        self.0.last().unwrap()
    }
    fn push(&mut self, map: f64, rate: f64, target: f64) {
        let real = self.last().real(map);
        self.0.push(Knot {
            map,
            real,
            rate,
            target,
        });
    }
}

impl Replay {
    /// 缺少原谱时不能重建 WU / WD 的变速区间，也不能用 AS 的初始倍率
    /// 代表全局。只看操作的会话直接用谱面毫秒，固定倍率录像沿用原局速度。
    pub(crate) fn use_input_clock(&mut self) -> bool {
        if !self
            .mods
            .iter()
            .any(|m| matches!(m["acronym"].as_str(), Some("WU" | "WD" | "AS")))
        {
            return false;
        }
        self.curve = None;
        self.clock_rate = 1.;
        let mut last = None;
        for press in &mut self.presses {
            press.interval_ms = last.map(|prev| press.ms - prev);
            last = Some(press.ms);
        }
        true
    }

    pub fn rate_at(&self, ms: f32) -> f32 {
        self.curve
            .as_ref()
            .map_or(self.clock_rate, |c| c.at(ms.into()).rate(ms.into()) as f32)
    }

    /// 播放头以 f32 毫秒定位。取最早能进入新区间的时刻，避免跳到舍入前的上一档。
    pub(crate) fn rate_changes(&self) -> impl Iterator<Item = f32> {
        self.curve
            .iter()
            .flat_map(|c| c.0.iter().skip(1))
            .map(|k| super::first_time_at_or_after(k.map))
    }
    /// 音频以双精度时间定位，避免长图的 f32 毫秒精度丢失造成相位抖动。
    pub(crate) fn real_time(&self, ms: f64) -> f64 {
        self.curve
            .as_ref()
            .map_or(ms / f64::from(self.clock_rate), |c| c.at(ms).real(ms))
    }
    pub(crate) fn map_time(&self, ms: f64) -> f64 {
        self.curve
            .as_ref()
            .map_or(ms * f64::from(self.clock_rate), |c| {
                let i = c.0.partition_point(|p| p.real <= ms).saturating_sub(1);
                c.0[i].map(ms)
            })
    }

    /// 音乐的固定音高倍率。None 表示随原局一起升降，打击音始终跟随原局速度。
    pub fn music_pitch(&self) -> Option<f32> {
        self.mods.iter().find_map(|m| {
            let adjust = m["settings"]["adjust_pitch"].as_bool();
            match m["acronym"].as_str()? {
                "NC" => Some(1.5),
                "DC" => Some(0.75),
                "DT" | "HT" if !adjust.unwrap_or(false) => Some(1.),
                "WU" | "WD" | "AS" if adjust == Some(false) => Some(1.),
                _ => None,
            }
        })
    }
    pub(crate) fn is_variable(&self) -> bool {
        self.curve.is_some()
    }

    /// ReplayRecorder 按当前速率限制普通轨迹帧。只有整个观察区间处在同一
    /// 恒速段内，才能把多出来的帧视作判定证据。两端各留 1 ms 取整余量。
    pub(crate) fn constant_rate_between(&self, from: f32, to: f32) -> Option<f32> {
        let Some(curve) = &self.curve else {
            return Some(self.clock_rate);
        };
        let first = curve.at(f64::from(from) - 1.);
        let last = curve.at(f64::from(to) + 1.);
        (std::ptr::eq(first, last) && first.rate == first.target).then_some(first.rate as f32)
    }
    pub fn real_ms(&self, ms: f32) -> f32 {
        self.real_time(ms.into()) as f32
    }
    pub fn map_ms(&self, ms: f32) -> f32 {
        self.map_time(ms.into()) as f32
    }
    pub fn advance(&self, ms: f32, elapsed: f32) -> f32 {
        if self.curve.is_none() {
            ms + elapsed * self.clock_rate
        } else {
            self.map_time(self.real_time(ms.into()) + f64::from(elapsed)) as f32
        }
    }
    fn install(&mut self, curve: Curve) {
        let mut prev = None;
        for press in &mut self.presses {
            let t = curve.at(press.ms.into()).real(press.ms.into());
            press.interval_ms = prev.map(|at: f64| (t - at) as f32);
            prev = Some(t);
        }
        self.curve = Some(curve);
    }

    pub fn configure_ramp(&mut self, first: f32, last: f32) {
        let Some(m) = self
            .mods
            .iter()
            .find(|m| matches!(m["acronym"].as_str(), Some("WU" | "WD")))
        else {
            return;
        };
        let default = if m["acronym"] == "WU" { 1.5 } else { 0.75 };
        let end = m["settings"]["final_rate"].as_f64().unwrap_or(default);
        let a = (f64::from(self.clock_rate) * 100.).round_ties_even() as i32;
        let b = (end * 100.).round_ties_even() as i32;
        let start = f64::from(a) / 100.;
        let change = f64::from(b) / 100. - start;
        let first = f64::from(first);
        let duration = ((f64::from(last) - first) * 0.75).max(1.);
        let mut curve = Curve::new(start as f32);
        // 速度保留两位小数，跨过半个百分比时才切换。失败回放也按整张图的长度计算。
        for i in 1..=(b - a).abs() {
            let next = a + i * (b - a).signum();
            let rate = next as f64 / 100.;
            // ModTimeRamp.ApplyToRate 以 Math.Round(ramp, 2) 取最近偶数。
            // 恰逢半档且仍属上一档时，将切换点推至下一个可表示的时间。
            let mut map = first + duration * f64::from(2 * i - 1) / f64::from(2 * (b - a).abs());
            let value = start + change * ((map - first) / duration).clamp(0., 1.);
            if (value * 100.).round_ties_even() as i32 != next {
                map = map.next_up();
            }
            curve.push(map.max(0.), rate, rate);
        }
        self.install(curve);
    }

    /// AS 录像没有逐帧的实际变速记录，按时间顺序由命中反馈重建。None 表示 Miss。
    pub fn configure_adaptive(&mut self, hits: impl Iterator<Item = (f32, f32, Option<f32>)>) {
        let mut curve = Curve::new(self.clock_rate);
        let mut recent = [f64::from(self.clock_rate); 8];
        for (ms, interval, offset) in hits {
            if interval <= 0. || ms < 0. {
                continue;
            }
            let ms = f64::from(ms);
            let rate = curve.last().rate(ms);
            let relative = offset.map_or(0.95, |delta| {
                let interval = f64::from(interval);
                (interval / (interval + f64::from(delta))).clamp(0.9, 1.11)
            });
            recent.rotate_left(1);
            recent[7] = (rate * relative).clamp(0.4, 2.5);
            let weight = recent
                .windows(2)
                .map(|w| {
                    if w[1] > w[0] {
                        1
                    } else if w[1] < w[0] {
                        -1
                    } else {
                        0
                    }
                })
                .sum::<i32>()
                .abs() as f64
                / 7.;
            let prev = curve.last().target;
            let target = prev + (recent.iter().sum::<f64>() / 8. - prev) * weight;
            if target != prev {
                curve.push(ms, rate, target);
            }
        }
        self.install(curve);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn adaptive_sample() -> Replay {
        let mut replay = Replay::parse(&crate::replay::test_modded_osr(
            &"a".repeat(32),
            r#"{"mods":[{"acronym":"AS"}]}"#,
        ))
        .unwrap();
        // 32 个相距 300 ms 的圆圈。第一个没有更早的物件，不影响目标速率。
        let offsets = [
            0, -22, -16, -18, -5, -30, -20, 17, 20, 16, 19, 21, 30, 7, 80, 0, -33, 15, -20, 28,
            189, -18, -29, -31, -7, 2, 33, 13, 30, 18, 2, -3,
        ];
        replay.configure_adaptive(offsets.into_iter().enumerate().skip(1).map(|(i, delta)| {
            (
                (500 + i as i32 * 300 + delta) as f32,
                300.,
                (delta != 189).then_some(delta as f32),
            )
        }));
        replay
    }

    #[test]
    fn adaptive_feedback_tracks_the_official_playfield_clock() {
        let replay = adaptive_sample();
        // osu!lazer 2026.1223.1 的 ModAdaptiveSpeed，用相同的合成判定、
        // 每 1 ms 更新一次 Playfield 记录。只对照给定输入下的速率，不声称还原了原局帧率。
        for (ms, rate) in [
            (778., 1.),
            (850., 1.0008923123911162),
            (1134., 1.00140299606549),
            (2500., 1.0101923208091825),
            (3400., 1.0267064601640241),
            (4100., 1.0141955476147129),
            (5250., 0.9676126606738227),
            (6080., 0.9662906925591161),
            (6690., 0.9652129761494889),
            (7485., 0.9831582040780991),
            (9300., 0.987850278695341),
            (11000., 0.9799793762604619),
        ] {
            let observed = replay.curve.as_ref().unwrap().at(ms).rate(ms);
            assert!(
                (observed - rate).abs() < 1e-7,
                "{ms} ms: {observed} vs {rate}"
            );
        }
    }

    #[test]
    fn inverse_is_stable_for_long_pauses_and_speed_changes() {
        let mut c = Curve::new(1.);
        c.push(500., 1., 1.5);
        c.push(1000., c.last().rate(1000.), 0.6);
        for ms in [0., 500., 555., 999., 1000., 1020., 90_000., 86_400_000.] {
            let k = c.at(ms);
            assert!((k.map(k.real(ms)) - ms).abs() < 1e-6);
        }
        assert!((c.at(550.).rate(550.) - 1.25).abs() < 1e-6);
    }
}
