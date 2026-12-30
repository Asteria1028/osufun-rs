//! 先把原始按键和判定对齐。每 32 次按键保存一个小快照，跳到任意帧时最多补算
//! 31 次平均值，不用从谱面开头重放，也不会把未来的落点提前画出来。
use super::{Item, Overlay, Scene};
use crate::preview::{
    Point2 as P,
    export::{Look, check_frame},
};
use anyhow::Result;
use std::sync::atomic::AtomicBool;

const GROUP: usize = 32;

#[derive(Clone, Copy)]
pub(super) struct Strike {
    pub ms: f32,
    pub xy: P,
    pub offset: f32,
    pub positional: bool,
    pub omit_aim: bool,
}

#[derive(Clone, Copy, Default)]
pub(super) struct Motion {
    at: f32,
    from: P,
    target: P,
    mean: [f64; 2],
    scatter: f64,
    count: u32,
    old_ur: f32,
    ur: f32,
}

impl Motion {
    pub fn position(&self, ms: f32) -> P {
        let t = ((ms - self.at) / 800.).clamp(0., 1.);
        self.from.lerp(self.target, 1. - (1. - t).powi(2))
    }
    pub fn alpha(&self, ms: f32) -> f32 {
        if self.count == 0 {
            return 0.;
        }
        1. - ((ms - self.at - 4000.) / 1000.).clamp(0., 1.).powi(2)
    }
    pub fn ur(&self, ms: f32, decimals: u8, instant: bool) -> f32 {
        if instant || (self.ur - self.old_ur).abs() < 0.5 / 10f32.powi(i32::from(decimals)) {
            return self.ur;
        }
        let weight = (0.75 - f32::from(decimals) * 0.125).powf((ms - self.at) * 0.06);
        self.ur + (self.old_ur - self.ur) * weight
    }
    fn push(&mut self, ms: f32, value: P, decimals: u8) {
        self.from = self.position(ms);
        self.target = self.target.lerp(value, 0.2);
        self.old_ur = self.ur(ms, decimals, false);
        self.at = ms;
        // 用二维 Welford 累计到均值的距离平方和。时间偏差在 X 轴上，
        // 两种 UR 可以用相同的更新式，连续命中很接近时也没有大数相减。
        self.count += 1;
        let n = f64::from(self.count);
        for (mean, sample) in self.mean.iter_mut().zip([value.0, value.1]) {
            let value = f64::from(sample);
            let delta = value - *mean;
            *mean += delta / n;
            self.scatter += delta * (value - *mean);
        }
        self.ur = (10. * (self.scatter.max(0.) / n).sqrt()) as f32;
    }
}

#[derive(Default, Clone, Copy)]
pub(super) struct State {
    pub aim: Motion,
    pub timing: Motion,
}

impl State {
    fn push(&mut self, s: &Strike, look: Look) {
        if s.positional {
            return;
        }
        self.timing.push(s.ms, P(s.offset, 0.), look.ur_decimals);
        if !s.omit_aim && s.xy.0 * s.xy.0 + s.xy.1 * s.xy.1 <= 1. {
            self.aim.push(s.ms, s.xy, look.aim_ur_decimals);
        }
    }
}

#[derive(Default)]
pub(super) struct Timeline {
    hits: Vec<Strike>,
    prefix: Vec<State>,
}

pub(super) struct Sample<'a> {
    pub recent: &'a [Strike],
    pub state: State,
}

impl Timeline {
    pub fn at(&self, ms: f32, look: Look) -> Sample<'_> {
        let end = self.hits.partition_point(|s| s.ms <= ms);
        let group = end / GROUP;
        let mut state = self.prefix.get(group).copied().unwrap_or_default();
        for s in &self.hits[group * GROUP..end] {
            state.push(s, look);
        }
        Sample {
            recent: &self.hits[end.saturating_sub(512)..end],
            state,
        }
    }

    fn build(scene: &Scene<'_>, cancel: &AtomicBool) -> Result<Self> {
        let track = scene.track;
        let replay = &track.data;
        let j = &track.judgements;
        let look = scene.style.look;
        let radius = scene.mods.radius(scene.chart.cs).max(1.) * 1.00041;
        let mut hits =
            Vec::with_capacity(scene.chart.notes.len().min(j.events.len()) + j.off_circle.len());
        let mut push = |object: usize, pos: P, frame: &crate::replay::Frame, missed: bool| {
            let mut xy = P((frame.x - pos.0) / radius, (frame.y - pos.1) / radius);
            let outside = xy.0 * xy.0 + xy.1 * xy.1 > 1.;
            // 时间窗外本就有可能判 Miss。只把圈外的真实按键标作瞄准失误。
            if missed && !outside {
                return;
            }
            if look.aim_normalize && object != 0 {
                let previous = &scene.chart.notes[object - 1];
                let from = previous.at(previous.end).flip(scene.mods);
                xy = normalized(xy, from, pos);
            }
            hits.push(Strike {
                ms: frame.ms,
                xy,
                offset: frame.ms - scene.chart.notes[object].start,
                positional: missed,
                omit_aim: look.aim_normalize && object == 0,
            });
        };
        for e in &j.events {
            check_frame(cancel)?;
            if e.offset_ms.is_some()
                && let Some(frame) = e.recorded_frame(replay)
            {
                push(e.object, e.pos, frame, false);
            }
        }
        // 超时帧本身不代表按键。使用分配物件时留下的圈外按键，保留先按偏再补中的落点。
        for &(object, index) in &j.off_circle {
            let object = object as usize;
            if let (Some(n), Some(frame)) = (
                scene.chart.notes.get(object),
                replay.frames().get(index as usize),
            ) {
                push(object, n.pos.flip(scene.mods), frame, true);
            }
        }
        if !hits.is_sorted_by(|a, b| a.ms <= b.ms) {
            hits.sort_by(|a, b| a.ms.total_cmp(&b.ms));
        }
        if hits.capacity() > hits.len() * 2 {
            hits.shrink_to_fit();
        }
        check_frame(cancel)?;
        Ok(Self::index(hits, look))
    }

    fn index(hits: Vec<Strike>, look: Look) -> Self {
        let mut state = State::default();
        let mut prefix = Vec::with_capacity(1 + hits.len() / GROUP);
        prefix.push(state);
        for chunk in hits.as_chunks::<GROUP>().0 {
            for s in chunk {
                state.push(s, look);
            }
            prefix.push(state);
        }
        Self { hits, prefix }
    }

    #[cfg(test)]
    pub fn bytes(&self) -> usize {
        self.hits.capacity() * size_of::<Strike>() + self.prefix.capacity() * size_of::<State>()
    }
}

fn normalized(value: P, from: P, to: P) -> P {
    // 投影到沿移动方向和垂直于移动方向的两个坐标轴，再将前方对齐右上角。
    // 叠打没有可用方向，沿用向左的基准，避免除零。
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    let distance2 = dx * dx + dy * dy;
    let (x, y, length) = if distance2 > 0.0001 {
        (dx, dy, distance2.sqrt())
    } else {
        (-1., 0., 1.)
    };
    let along = value.0 * x + value.1 * y;
    let across = value.1 * x - value.0 * y;
    let k = std::f32::consts::FRAC_1_SQRT_2 / length;
    P((along + across) * k, (across - along) * k)
}

impl Overlay {
    pub fn reset_strikes(&mut self) {
        self.strikes = Timeline::default();
    }

    pub fn prepare_strikes(&mut self, scene: &Scene<'_>, cancel: &AtomicBool) -> Result<()> {
        let layout = &scene.style.overlay;
        if ![Item::Aim, Item::Timing, Item::Ur]
            .into_iter()
            .any(|i| layout.slots[i as usize].enabled && layout.live_layer(i))
        {
            self.strikes = Timeline::default();
        } else if self.strikes.prefix.is_empty() {
            self.strikes = Timeline::build(scene, cancel)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smooth_pointer_interrupts_without_jumps_and_rewinds_to_exact_samples() {
        let look = Look::default();
        let make = |ms, x, positional| Strike {
            ms,
            xy: P(x, 0.),
            offset: x * 10.,
            positional,
            omit_aim: false,
        };
        let mut points = vec![
            make(5., 0.5, false),
            make(405., -0.5, false),
            make(500., 2., true),
        ];
        let t = Timeline::index(points.clone(), look);
        assert_eq!(t.at(4., look).state.aim.alpha(4.), 0.);
        let moving = t.at(405., look).state.aim;
        assert!((moving.position(405.).0 - 0.075).abs() < 1e-5);
        let late = t.at(5000., look).state;
        assert!((late.aim.position(5000.).0 + 0.02).abs() < 1e-5);
        assert_eq!(late.aim.alpha(4905.), 0.75);
        assert_eq!(late.aim.alpha(5405.), 0.);
        assert_eq!(late.aim.ur(5000., 0, true), 5.);
        assert_eq!(late.timing.ur(5000., 0, true), 50.);
        for i in 1..=100 {
            points.push(make(500. + i as f32 * 90., (i % 7) as f32 / 8., false));
        }
        let timeline = Timeline::index(points.clone(), look);
        for end in [96, 32, 65, 31, 64, 97, 70, 32] {
            let at = points[end - 1].ms;
            let mut expected = State::default();
            for s in &points[..end] {
                expected.push(s, look);
            }
            let actual = timeline.at(at, look).state;
            assert_eq!(actual.aim.position(at), expected.aim.position(at));
            assert_eq!(
                actual.timing.position(at + 100.),
                expected.timing.position(at + 100.)
            );
        }
    }

    #[test]
    fn scatter_handles_large_constant_offsets_and_diagonal_motion() {
        let mut motion = Motion::default();
        for i in 0..8192 {
            motion.push(i as f32, P(2048., -2048.), 1);
        }
        assert_eq!(motion.ur(9000., 1, true), 0.);
        let mut motion = Motion::default();
        motion.push(10., P(1., -2.), 0);
        motion.push(31., P(7., 6.), 0);
        assert_eq!(motion.ur(32., 0, true), 50.);
        for dest in [P(0., 0.), P(3., 4.), P(-8., 1.)] {
            let p = normalized(P(0.3, 0.4), P(0., 0.), dest);
            assert!((p.0.hypot(p.1) - 0.5).abs() < 1e-5);
        }
    }

    #[test]
    fn angle_aligned_hits_always_move_towards_the_top_right() {
        let diagonal = std::f32::consts::FRAC_1_SQRT_2;
        for delta in [P(1., 0.), P(-1., 0.), P(0., 1.), P(0., -1.)] {
            let p = normalized(delta, P(0., 0.), delta);
            assert!((p.0 - diagonal).abs() < 1e-5 && (p.1 + diagonal).abs() < 1e-5);
        }
    }
}
