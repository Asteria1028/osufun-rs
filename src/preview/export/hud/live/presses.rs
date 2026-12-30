//! 实况 HUD 只累计谱面进行中的按键，复盘分析和按键亮灭仍取完整原始输入。
use super::Scene;
use crate::replay::Replay;

#[derive(Clone, Copy)]
pub(super) struct Key {
    pub size: f32,
    pub tint: u32,
}

/// 短按时，先保持松开瞬间的大小，到按下后 100 ms 再回弹。颜色在松开后立即恢复。
/// 只追溯最近一次按下、松开，不把渲染帧率或上一帧状态带入结果。
pub(super) fn key(data: &Replay, ms: f32, lane: usize, down: bool) -> Key {
    let bit = [1, 2, 16][lane];
    let state =
        |f: &crate::replay::Frame| (if lane == 2 { f.raw_actions } else { f.buttons }) & bit != 0;
    let frames = data.frames();
    let end = data.frame_number(ms);
    let now = data.real_time(f64::from(ms));
    let (mut press, mut release) = (200., if down { 0. } else { 100. });
    for i in (end.saturating_sub(256)..end).rev() {
        let active = state(&frames[i]);
        if active == (i > 0 && state(&frames[i - 1])) {
            continue;
        }
        let age = (now - data.real_time(f64::from(frames[i].ms))) as f32;
        if active {
            press = age;
            break;
        }
        release = age;
        if age >= 100. {
            break;
        }
    }
    let ease = |t: f32| 1. - (1. - t.clamp(0., 1.)).powi(2);
    let held = (press - release).max(0.);
    let returning = if down {
        0.
    } else if held <= 0. {
        1.
    } else {
        ease((release - (100. - held).max(0.)) / held.min(100.))
    };
    let size = 1. - 0.2 * ease(held / 100.) * (1. - returning);
    let amount = if down {
        ease(press / 100.)
    } else {
        1. - ease(release / 100.)
    };
    // 软件画布按 16 档复用着色图块，显卡直接乘色。两条路径取相同的量化值。
    let amount = (amount * 16.).round() / 16.;
    let base: [u8; 3] = if lane == 2 {
        [248, 0, 158]
    } else {
        [255, 222, 0]
    };
    let [r, g, b] = base.map(|c| (255. - f32::from(255 - c) * amount).round() as u8);
    Key {
        size,
        tint: u32::from_be_bytes([0, r, g, b]),
    }
}

struct Gap {
    start: f32,
    end: f32,
    removed: [usize; 3],
}

pub(super) struct Counts {
    start: f32,
    end: f32,
    initial: [usize; 3],
    gaps: Vec<Gap>,
}

fn counts(data: &Replay, ms: f32) -> [usize; 3] {
    let sample = data.sample(ms);
    let (a, b) = sample.key_counts;
    [a, b, data.smoke_at(&sample).1]
}

impl Counts {
    pub fn new(s: &Scene<'_>) -> Self {
        let data = &s.track.data;
        let start = s
            .chart
            .notes
            .first()
            .map_or(data.first_ms, |n| n.start - s.mods.approach(s.chart.ar));
        let end = s
            .chart
            .notes
            .last()
            .map_or(data.last_ms, |n| n.end + s.track.judgements.windows[2])
            .min(s.track.played_until)
            .max(start);
        Self::build(data, start, end, &s.track.breaks)
    }
    fn build(data: &Replay, start: f32, end: f32, breaks: &[(f32, f32)]) -> Self {
        let initial = counts(data, start.next_down());
        let mut removed = initial;
        let mut gaps = Vec::new();
        for &(from, to) in breaks {
            let (a, b) = (from.max(start), to.min(end));
            if b < a {
                continue;
            }
            let before = counts(data, a.next_down());
            let after = counts(data, b);
            for i in 0..3 {
                removed[i] += after[i].saturating_sub(before[i]);
            }
            gaps.push(Gap {
                start: a,
                end: b,
                removed,
            });
        }
        Self {
            start,
            end,
            initial,
            gaps,
        }
    }
    pub fn at(&self, data: &Replay, ms: f32) -> [usize; 3] {
        if ms < self.start {
            return [0; 3];
        }
        let ms = ms.min(self.end);
        let i = self.gaps.partition_point(|g| g.end < ms);
        let cut = self.gaps[..i].last().map_or(self.initial, |g| g.removed);
        let until = self
            .gaps
            .get(i)
            .filter(|g| g.start <= ms)
            .map_or(ms, |g| g.start.next_down());
        let total = counts(data, until);
        std::array::from_fn(|n| total[n].saturating_sub(cut[n]))
    }
}

#[test]
fn key_tap_keeps_its_release_size_then_returns_on_the_original_clock() {
    let bytes = crate::replay::test_frames_osr(
        &"a".repeat(32),
        "0|100|100|0,100|100|100|1,50|100|100|0,200|100|100|16,160|100|100|0,",
    );
    let data = Replay::parse(&bytes).unwrap();
    assert_eq!(key(&data, 100., 0, true).size, 1.);
    assert_eq!(key(&data, 150., 0, false).size, 0.85);
    assert_eq!(key(&data, 200., 0, false).size, 0.85);
    assert_eq!(key(&data, 250., 0, false).size, 1.);
    assert_eq!(key(&data, 455., 2, true).tint, 0xf8009e);
    assert_eq!(key(&data, 455., 2, true).size, 0.8);
    assert_eq!(key(&data, 455., 1, false).tint, 0xffffff);
    assert!(key(&data, 225., 0, false).size > 0.85);
}

#[test]
fn excludes_preplay_breaks_and_outro_even_after_seeking() {
    let bytes = crate::replay::test_frames_osr(
        &"a".repeat(32),
        "0|0|0|0,100|8|8|1,100|8|8|0,100|8|8|2,100|8|8|0,100|8|8|1,100|8|8|0,100|8|8|1,100|8|8|0,100|8|8|2,100|8|8|0,",
    );
    let data = Replay::parse(&bytes).unwrap();
    let table = Counts::build(&data, 200., 800., &[(500., 600.)]);
    for (ms, want) in [
        (100., [0, 0, 0]),
        (300., [0, 1, 0]),
        (550., [0, 1, 0]),
        (900., [1, 1, 0]),
        (500., [0, 1, 0]),
        (700., [1, 1, 0]),
    ] {
        assert_eq!(table.at(&data, ms), want);
    }
    assert_eq!(data.key_counts(900.), (3, 2));
}
