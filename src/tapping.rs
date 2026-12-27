use chrono::Local;
use serde::{Deserialize, Serialize};
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

pub const DURATIONS: [u32; 4] = [5, 10, 15, 30];

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Record {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub day: Option<chrono::NaiveDate>,
    pub date: String,
    pub seconds: u32,
    pub total: u32,
    pub peak: u32,
    pub stability: Option<f32>,
}
impl Record {
    pub fn kps(&self) -> f32 {
        self.total as f32 / self.seconds.max(1) as f32
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub keys: [String; 2],
    pub seconds: u32,
    pub history: Vec<Record>,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            keys: ["z".into(), "x".into()],
            seconds: 10,
            history: vec![],
        }
    }
}

fn valid(key: &str) -> bool {
    key.len() == 1 && key.as_bytes()[0].is_ascii_graphic()
        || matches!(key, "space" | "left" | "right" | "up" | "down")
}
impl Preferences {
    pub fn validate(&mut self) {
        if self.keys[0] == self.keys[1] || !self.keys.iter().all(|k| valid(k)) {
            self.keys = Self::default().keys
        }
        if !DURATIONS.contains(&self.seconds) {
            self.seconds = 10
        }
        self.history.truncate(20);
    }

    pub fn assign(&mut self, which: usize, key: &str) -> bool {
        if !valid(key) || key == self.keys[1 - which] {
            return false;
        }
        self.keys[which] = key.to_owned();
        true
    }
}

#[derive(Default)]
pub struct Tapping {
    pub binding: Option<usize>,
    pub held: [bool; 2],
    pub counts: [u32; 2],
    pub peak: u32,
    pub series: Vec<f32>,
    pub stability_series: Vec<Option<f32>>,
    pub elapsed: f32,
    pub finished: bool,
    pub switches: u32,
    pub stability: Option<f32>,
    pub interval: Option<f32>,
    started: Option<Instant>,
    last: Option<(usize, Duration)>,
    window: VecDeque<Duration>,
    mean: f32,
    squared: f32,
}

/// Use the same interval CV as the whole-round value. Empty windows are
/// intentionally gaps in the graph, never a fabricated 0% or 100%.
fn rolling_stability(window: &VecDeque<Duration>) -> Option<f32> {
    if window.len() < 3 {
        return None;
    }
    let n = (window.len() - 1) as f64;
    let mean = (*window.back()? - *window.front()?).as_secs_f64() / n;
    if mean <= 0. {
        return None;
    }
    let sum: f64 = window
        .iter()
        .zip(window.iter().skip(1))
        .map(|(&a, &b)| ((b - a).as_secs_f64() - mean).powi(2))
        .sum();
    Some(((1. - (sum / n).sqrt() / mean).clamp(0., 1.) * 100.) as f32)
}

impl Tapping {
    pub fn running(&self) -> bool {
        self.started.is_some()
    }
    pub fn total(&self) -> u32 {
        self.counts.iter().sum()
    }
    pub fn average(&self) -> f32 {
        self.total() as f32 / self.elapsed.max(1.)
    }
    pub fn rate(&self) -> f32 {
        if self.finished {
            self.average()
        } else {
            self.window.len() as f32
        }
    }
    pub fn reset(&mut self) {
        *self = Self::default()
    }
    pub fn unfocus(&mut self) {
        if self.running() {
            self.reset()
        }
        self.binding = None;
        self.held = [false; 2];
    }
    fn slide(&mut self, t: Duration) {
        while self
            .window
            .front()
            .is_some_and(|&v| t.saturating_sub(v) >= Duration::from_secs(1))
        {
            self.window.pop_front();
        }
    }
    // A rolling one-second window sampled every 100 ms, independent of paint rate.
    fn advance(&mut self, t: Duration) {
        let samples = (t.as_millis() / 100) as usize;
        while self.series.len() < samples {
            self.slide(Duration::from_millis((self.series.len() + 1) as u64 * 100));
            self.series.push(self.window.len() as f32);
            self.stability_series.push(rolling_stability(&self.window));
        }
        self.slide(t);
        self.elapsed = t.as_secs_f32();
    }
    pub fn tick(&mut self, now: Instant, prefs: &mut Preferences) -> bool {
        let Some(start) = self.started else {
            return false;
        };
        let dt = now.saturating_duration_since(start);
        self.advance(dt.min(Duration::from_secs(prefs.seconds as u64)));
        if dt < Duration::from_secs(prefs.seconds as u64) {
            return false;
        }
        self.started = None;
        self.finished = true;
        self.held = [false; 2];
        let now = Local::now();
        prefs.history.insert(
            0,
            Record {
                day: Some(now.date_naive()),
                date: now.format("%m-%d %H:%M").to_string(),
                seconds: prefs.seconds,
                total: self.total(),
                peak: self.peak,
                stability: self.stability,
            },
        );
        prefs.history.truncate(20);
        true
    }
    pub fn press(&mut self, key: usize, repeat: bool, now: Instant, prefs: &Preferences) {
        if repeat || self.held[key] || self.finished || self.binding.is_some() {
            return;
        }
        let start = *self.started.get_or_insert(now);
        let dt = now.saturating_duration_since(start);
        if dt >= Duration::from_secs(prefs.seconds as u64) {
            return;
        }
        let time = dt;
        self.advance(time);
        self.held[key] = true;
        self.counts[key] += 1;
        self.window.push_back(time);
        self.peak = self.peak.max(self.window.len() as u32);
        if let Some((previous, then)) = self.last {
            self.switches += u32::from(key != previous);
            let interval = (time - then).as_secs_f32() * 1000.;
            let n = (self.total() - 1) as f32;
            let diff = interval - self.mean;
            self.mean += diff / n;
            self.squared += diff * (interval - self.mean);
            self.interval = Some(self.mean);
            if n >= 2. && self.mean > 0. {
                let cv = (self.squared.max(0.) / n).sqrt() / self.mean;
                self.stability = Some((1. - cv).clamp(0., 1.) * 100.);
            }
        }
        self.last = Some((key, time));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ten_kps_alternating_ignores_key_repeat_and_deadline() {
        let mut prefs = Preferences::default();
        let mut test = Tapping::default();
        let start = Instant::now();
        for n in 0..=100 {
            let t = start + Duration::from_millis(100 * n);
            let key = (n % 2) as usize;
            test.press(key, false, t, &prefs);
            test.press(key, true, t, &prefs);
            test.press(key, false, t, &prefs);
            test.held[key] = false;
        }
        assert!(test.tick(start + Duration::from_secs(12), &mut prefs));
        assert!(!test.tick(start + Duration::from_secs(14), &mut prefs));
        assert_eq!(test.counts, [50, 50]);
        assert_eq!(test.switches, 99);
        assert_eq!(test.rate() * 15., 150.);
        assert!(test.stability.unwrap() > 99.9);
        assert_eq!(test.peak, 10);
        assert_eq!(test.series.len(), 100);
        assert_eq!(test.stability_series.len(), 100);
        assert!(test.stability_series[0].is_none());
        assert!(test.stability_series.last().unwrap().unwrap() > 99.99);
        assert_eq!(prefs.history.len(), 1);
    }
    #[test]
    fn chart_shows_a_break_in_rhythm_and_gaps_after_a_pause() {
        let mut test = Tapping::default();
        let mut prefs = Preferences::default();
        let now = Instant::now();
        for ms in [0, 100, 200, 300, 650, 750] {
            test.press(0, false, now + Duration::from_millis(ms), &prefs);
            test.held[0] = false;
        }
        test.tick(now + Duration::from_secs(2), &mut prefs);
        assert_eq!(test.stability_series[3], Some(100.));
        assert!(test.stability_series[7].unwrap() < 60.);
        assert_eq!(test.stability_series[19], None);
        test.reset();
        assert!(test.stability_series.is_empty());
    }
    #[test]
    fn rebinding_and_focus_loss() {
        let mut prefs = Preferences::default();
        assert!(!prefs.assign(0, "x"));
        assert!(prefs.assign(0, "c"));
        let mut test = Tapping::default();
        test.press(1, false, Instant::now(), &prefs);
        test.unfocus();
        assert_eq!(test.total(), 0);
        assert!(prefs.history.is_empty())
    }
}
