//! 帧调度只决定何时请求下一次重绘。谱面时间仍由 Player 按实际经过时间与音轨推进。
use super::{Playback, Studio};
use crate::{preferences::PlaybackDisplay, preview::Player};
use gpui_kit::{App, Context, Window};
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

const HORIZON: Duration = Duration::from_secs(5);
const UPDATE: Duration = Duration::from_millis(250);
const MAX_SAMPLES: usize = 4096;
const BINS: usize = 100;

#[derive(Clone, Copy)]
struct Stamp {
    at: Instant,
    interval: f32,
    map_ms: f32,
    epoch: u64,
}

#[derive(Default)]
struct Meter {
    samples: VecDeque<Stamp>,
    scratch: Vec<f32>,
    last_report: Option<Instant>,
    report: Report,
}

pub(crate) struct Report {
    pub fps: f32,
    pub mean_ms: f32,
    pub low: Option<f32>,
    pub speed: Option<f32>,
    pub graph: [f32; BINS],
}

impl Default for Report {
    fn default() -> Self {
        Self {
            fps: 0.,
            mean_ms: 0.,
            low: None,
            speed: None,
            graph: [0.; BINS],
        }
    }
}

impl Meter {
    fn sample(&mut self, at: Instant, map_ms: f32, epoch: u64) {
        let previous = self.samples.back();
        let interval = previous.map_or(0., |p| (at - p.at).as_secs_f32() * 1000.);
        if previous.is_some_and(|p| p.epoch != epoch) {
            self.report.speed = None;
        }
        if self.samples.len() == MAX_SAMPLES {
            self.samples.pop_front();
        }
        self.samples.push_back(Stamp {
            at,
            interval,
            map_ms,
            epoch,
        });
        while self.samples.front().is_some_and(|p| at - p.at > HORIZON) {
            self.samples.pop_front();
        }
        let last = self.last_report.get_or_insert(at);
        if at - *last < UPDATE {
            return;
        }
        self.last_report = Some(at);
        let mut recent = 0;
        let mut time = 0.;
        let mut speed_start = None;
        let mut graph = [0.0_f32; BINS];
        self.scratch.clear();
        // 曲线每 50ms 保留最长帧，短促的卡顿不会被平均值淹没。
        for point in &self.samples {
            let age = at - point.at;
            if age <= Duration::from_secs(1) {
                if point.epoch == epoch && speed_start.is_none() {
                    speed_start = Some(*point);
                }
                if point.interval > 0. {
                    recent += 1;
                    time += point.interval;
                }
            }
            if point.interval > 0. {
                self.scratch.push(point.interval);
                let bin = (BINS - 1).saturating_sub((age.as_millis() / 50) as usize);
                graph[bin] = graph[bin].max(point.interval);
            }
        }
        if recent == 0 {
            return;
        }
        let mean_ms = time / recent as f32;
        // 1% Low 采用最慢 1% 帧的平均间隔折算。只在报告更新时做一次分区。
        let low = if self.scratch.len() >= 60 {
            let n = self.scratch.len().div_ceil(100);
            self.scratch
                .select_nth_unstable_by(n - 1, |a, b| b.total_cmp(a));
            Some(1000. * n as f32 / self.scratch[..n].iter().sum::<f32>())
        } else {
            None
        };
        let speed = speed_start
            .filter(|pt| at - pt.at >= UPDATE)
            .map(|pt| (map_ms - pt.map_ms) / ((at - pt.at).as_secs_f32() * 1000.));
        self.report = Report {
            mean_ms,
            fps: 1000. / mean_ms,
            low,
            speed,
            graph,
        };
    }
}

#[derive(Default)]
struct Cadence {
    interval: Option<Duration>,
    tolerance: Duration,
    next: Option<Instant>,
}

impl Cadence {
    fn configure(&mut self, screen: Option<Duration>, limit: u16) {
        let cap = (limit > 0).then(|| Duration::from_secs_f64(1. / f64::from(limit)));
        self.interval = screen.max(cap);
        self.tolerance = screen.unwrap_or(Duration::from_millis(2)) / 3;
        self.next = None;
    }

    fn due(&self, at: Instant) -> bool {
        self.next.is_none_or(|next| at + self.tolerance >= next)
    }

    fn drawn(&mut self, at: Instant) {
        if let Some(step) = self.interval
            && self.due(at)
        {
            // 绝对期限保留不足一帧的余量。160 Hz 上限 60 FPS 时会交替等待 2/3 次刷新。
            let next = self.next.unwrap_or(at) + step;
            self.next = Some(if next <= at { at + step } else { next });
        }
    }
}

pub(crate) struct FrameClock {
    pub settings: PlaybackDisplay,
    pub screen: Option<(u32, u32)>,
    pub hz: Option<f32>,
    changed: bool,
    pending: bool,
    cadence: Cadence,
    meter: Option<Box<Meter>>,
}

impl FrameClock {
    pub(super) fn new(settings: PlaybackDisplay) -> Self {
        Self {
            settings,
            screen: None,
            hz: None,
            changed: true,
            pending: false,
            cadence: Cadence::default(),
            meter: None,
        }
    }

    pub(crate) fn display_changed(&mut self) {
        self.changed = true;
        self.suspend();
    }

    pub(crate) fn suspend(&mut self) {
        self.cadence.next = None;
        if let Some(m) = self.meter.as_mut() {
            m.samples.clear();
            m.last_report = None;
        }
    }

    pub(crate) fn report(&self) -> Option<&Report> {
        self.meter
            .as_ref()
            .map(|m| &m.report)
            .filter(|r| r.fps > 0.)
    }

    pub(crate) fn target_ms(&self) -> f32 {
        self.cadence
            .interval
            .map_or(1000. / 60., |step| step.as_secs_f32() * 1000.)
    }

    fn refresh(&mut self, w: &Window, cx: &App) {
        let period = w.refresh_interval(cx).filter(|v| !v.is_zero());
        self.hz = period.map(|d| 1. / d.as_secs_f32());
        self.screen = w.display(cx).map(|d| {
            let bounds = d.bounds().size;
            let physical = |v| (f32::from(v) * w.scale_factor()).round() as u32;
            (physical(bounds.width), physical(bounds.height))
        });
        self.cadence.configure(period, self.settings.limit);
        self.meter = None;
        self.changed = false;
    }

    pub(crate) fn render(&mut self, player: &Player, w: &mut Window, cx: &mut Context<Playback>) {
        if self.changed {
            self.refresh(w, cx);
        }
        if !w.is_visible() || !player.playing {
            self.suspend();
            return;
        }
        let now = Instant::now();
        if self.settings.monitor {
            let m = self.meter.get_or_insert_with(Default::default);
            if m.samples.is_empty() {
                m.report = Report::default();
            }
            m.sample(now, player.position(), player.clock_epoch);
        }
        self.cadence.drawn(now);
        self.request(w, cx);
    }

    fn request(&mut self, w: &Window, cx: &Context<Playback>) {
        if self.pending {
            return;
        }
        self.pending = true;
        let view = cx.weak_entity();
        w.on_next_frame(move |w, cx| {
            let _ = view.update(cx, |v, cx| {
                v.frames.pending = false;
                if !w.is_visible() || !v.player.playing {
                    return;
                }
                if v.frames.cadence.due(Instant::now()) {
                    cx.notify();
                } else {
                    // 在显示器的下一次刷新重试，不忙等、不单独开计时线程、不重复构造画布。
                    v.frames.request(w, cx);
                }
            });
        });
    }
}

impl Studio {
    pub(crate) fn change_playback_display(
        &mut self,
        change: impl FnOnce(&mut PlaybackDisplay),
        cx: &mut Context<Self>,
    ) {
        let settings = &mut self.library.settings.playback_display;
        change(settings);
        let current = *settings;
        if let Some(v) = self.visible_playback() {
            v.update(cx, |p, cx| {
                p.frames.settings = current;
                p.frames.display_changed();
                cx.notify();
            });
        }
        self.save(cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switching_screens_and_non_divisor_limits_keep_phase() {
        let mut cadence = Cadence::default();
        let mut now = Instant::now();
        for (hz, limit, expected) in [
            (320, 0, 320),
            (160, 0, 160),
            (160, 320, 160),
            (160, 60, 60),
            (320, 144, 144),
            (320, 240, 240),
            (160, 120, 120),
        ] {
            let step = Duration::from_secs_f64(1. / f64::from(hz));
            cadence.configure(Some(step), limit);
            let mut drawn = 0;
            for _ in 0..hz * 10 {
                if cadence.due(now) {
                    cadence.drawn(now);
                    drawn += 1;
                }
                now += step;
            }
            assert_eq!(drawn, expected * 10, "{hz} Hz, cap {limit}");
        }
        now += Duration::from_secs(2);
        cadence.drawn(now);
        assert!(!cadence.due(now));
        cadence.configure(None, 0);
        cadence.drawn(now);
        assert!(cadence.due(now));
    }

    #[test]
    fn measurement_distinguishes_speed_from_cadence_and_drops_seeks() {
        let mut m = Meter::default();
        let step = Duration::from_micros(6250);
        let start = Instant::now();
        for i in 0..=160 {
            m.sample(start + step * i, i as f32 * 6.25, 0);
        }
        assert_eq!(m.report.fps, 160.);
        assert_eq!(m.report.mean_ms, 6.25);
        assert_eq!(m.report.low, Some(160.));
        assert_eq!(m.report.speed, Some(1.));
        for i in 161..=200 {
            m.sample(start + step * i, 50000. + i as f32 * 6.25 * 1.5, 1);
        }
        assert_eq!(m.report.speed, None);
        for i in 201..=1000 {
            m.sample(start + step * i, 50000. + i as f32 * 6.25 * 1.5, 1);
        }
        assert_eq!(m.report.speed, Some(1.5));
        assert!(m.samples.len() <= 801);
        m.sample(start + step * 1040, 61000., 1);
        assert!(m.report.low.unwrap() < m.report.fps);
        assert_eq!(m.report.graph[BINS - 1], 250.);
    }
}
