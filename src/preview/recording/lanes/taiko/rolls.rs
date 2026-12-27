//! 太鼓连打与转盘。一个区间只保存起止、间隔和个数，播放时无需展开整条连打。
//! 连打点和大加分是奖励，不进入 300 / 150 / Miss，也不影响漏击跳转。
use super::{Beatmap, Hit, HitObjectKind, HitSoundType, Kind, Replay, Trace};
use crate::preview::recording::pp;
use rosu_map::section::timing_points::TimingPoint;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Copy)]
pub(crate) struct Section {
    pub start: f32,
    pub end: f32,
    count: u32,
    spacing: f64,
    pub(super) strong: bool,
}

impl Section {
    pub fn swell(self) -> bool {
        self.spacing == 0.
    }

    fn from(self) -> f64 {
        f64::from(self.start) - self.spacing / 2.
    }
    fn until(self) -> f64 {
        if self.swell() {
            f64::from(self.end)
        } else {
            f64::from(self.start) + self.spacing * (f64::from(self.count) - 0.5)
        }
    }
}

#[derive(Default)]
pub(crate) struct Drums {
    sections: Vec<Section>,
    bonuses: Option<Bonuses>,
}

impl Drums {
    pub fn visible(&self, start: f32, end: f32) -> &[Section] {
        if start > end {
            return &[];
        }
        let first = self.sections.partition_point(|s| s.end < start);
        let last = self.sections.partition_point(|s| s.start <= end);
        &self.sections[first.min(last)..last]
    }

    pub fn at(&self, t: f32) -> Option<Section> {
        self.visible(t, t).first().copied()
    }

    pub fn has_sections(&self) -> bool {
        !self.sections.is_empty()
    }

    /// 包括整条连打、未命中的刻度和强击，以及没有完成的转盘。
    pub(super) fn expanded_nodes(&self) -> usize {
        self.sections
            .iter()
            .map(|s| (1 + s.count as usize) * (1 + usize::from(s.strong)))
            .sum()
    }

    pub fn through(&self, t: f32) -> Option<(u32, u32)> {
        if !self.has_bonuses() {
            return None;
        }
        let bonus = self.bonuses.as_ref()?;
        Some((
            bonus.small.partition_point(|v| *v <= t) as u32,
            bonus.large.partition_point(|v| *v <= t) as u32,
        ))
    }

    pub(crate) fn has_bonuses(&self) -> bool {
        self.bonuses
            .as_ref()
            .is_some_and(|b| !b.small.is_empty() || !b.large.is_empty())
    }

    /// 只读核对过的奖励。遇到对手有奖励而本局确实为零时，区分零和无法核对。
    pub(crate) fn between(&self, start: f32, last: f32) -> Option<[u32; 2]> {
        let b = self.bonuses.as_ref()?;
        Some([&b.small, &b.large].map(|v| {
            let begin = v.partition_point(|&t| t < start);
            v[begin..].partition_point(|&t| t <= last) as u32
        }))
    }

    pub(super) fn new(
        map: &Beatmap,
        converted: Option<&rosu_pp::Beatmap>,
        cancel: &AtomicBool,
    ) -> Option<Self> {
        let mut sections = Vec::<Section>::new();
        // 转谱器会把短滑条拆成单点。只为转换后保留的滑条生成连打，
        // 从原谱读取滑条长度和速度，避免复制转谱或重新采样曲线。
        let mut retained = converted
            .into_iter()
            .flat_map(|map| &map.hit_objects)
            .filter(|o| o.is_slider())
            .peekable();
        let mut nodes = 0;
        for (i, note) in map.hit_objects.iter().enumerate() {
            if i.is_multiple_of(1024) && cancel.load(Ordering::Relaxed) {
                return None;
            }
            let start = note.start_time;
            let (duration, spacing, count, strong) = match &note.kind {
                HitObjectKind::Circle(_) => continue,
                HitObjectKind::Slider(s) => {
                    if converted.is_some() {
                        let Some(kept) = retained.peek() else {
                            continue;
                        };
                        if kept.start_time > start {
                            continue;
                        }
                        if kept.start_time != start {
                            return None;
                        }
                        retained.next();
                    }
                    // TaikoBeatmapConverter 用文件标注的长度，不能按曲线采样估算。
                    let beat = map
                        .control_points
                        .timing_point_at(start)
                        .map_or(TimingPoint::DEFAULT_BEAT_LEN, |p| p.beat_len);
                    let rate = map.slider_tick_rate;
                    let spacing = beat / if rate == 3. { 3. } else { 4. };
                    let speed = map
                        .control_points
                        .difficulty_point_at(start)
                        .map_or(1., |p| p.slider_velocity);
                    let effective =
                        beat * f64::from(((100. / speed) as f32).clamp(10., 10_000.)) / 100.;
                    let mult = f64::from(1.4f32);
                    let length = s.path.expected_dist()? * mult * f64::from(s.span_count());
                    let velocity = 100. * (map.slider_multiplier * mult) / rate * rate;
                    let duration = (length / velocity * effective).trunc();
                    if !spacing.is_finite() || spacing <= 0. || !duration.is_finite() {
                        return None;
                    }
                    let count = (duration / spacing + 0.5).ceil();
                    let sound = HitSoundType::from(note.samples.as_slice());
                    (
                        duration,
                        spacing,
                        count,
                        sound.has_flag(HitSoundType::FINISH),
                    )
                }
                HitObjectKind::Spinner(s) => {
                    // RequiredSwellHitsPerSecond 在 HR / EZ / DA 调整之前读取原谱 OD。
                    let od = f64::from(map.overall_difficulty);
                    let per_second =
                        (5. + (od - 5.) * if od < 5. { 0.4 } else { 0.5 }) * f64::from(1.65f32);
                    let count = (s.duration / 1000. * per_second).trunc().max(1.);
                    (s.duration, 0., count, false)
                }
                HitObjectKind::Hold(_) => return None,
            };
            if !start.is_finite()
                || !(1.0..=14_400_000.).contains(&duration)
                || !(1.0..=pp::MAX_NODES as f64).contains(&count)
            {
                return None;
            }
            nodes += count as usize;
            if nodes > pp::MAX_NODES || sections.len() >= pp::MAX_OBJECTS {
                return None;
            }
            let section = Section {
                start: start as f32,
                end: (start + duration) as f32,
                count: count as u32,
                spacing,
                strong,
            };
            if sections.last().is_some_and(|s| s.end >= section.start) {
                return None;
            }
            sections.push(section);
        }
        if retained.next().is_some() {
            return None;
        }
        Some(Self {
            sections,
            bonuses: None,
        })
    }

    /// lazer 按物件起始时间分发按键。后一个普通鼓点若仅提前窗有交集，
    /// 先问前面的连打或转盘是否消费本次输入。反向交集、区间相交与旧版仍不推断。
    pub(super) fn can_route(&self, hits: &[Hit], ok: f64, miss: f64, lazer: bool) -> bool {
        let mut next = 0;
        let mut prev = f64::NEG_INFINITY;
        for &section in &self.sections {
            let from = section.from();
            let until = section.until();
            if from <= prev {
                return false;
            }
            while let Some(note) = hits.get(next) {
                if note.at - miss > until || (lazer && note.at > until) {
                    break;
                }
                if note.at + ok + if note.strong { 30. } else { 0. } >= from {
                    return false;
                }
                next += 1;
            }
            prev = until;
        }
        true
    }

    pub(super) fn finish(&mut self, tracker: Tracker, replay: &Replay) -> Option<Trace> {
        let b = tracker.bonuses;
        if !replay.is_lazer
            || tracker.ambiguous
            || b.small.len() != replay.recorded.small_bonus as usize
            || b.large.len() != replay.recorded.large_bonus as usize
        {
            return None;
        }
        // 零奖励同样保留核验状态。单局界面不展示空的奖励栏。
        self.bonuses = Some(b);
        tracker.trace.filter(|trace| !trace.events.is_empty())
    }

    pub(super) fn complete_by(&self, last: f32) -> bool {
        self.sections.last().is_some_and(|s| s.end <= last)
    }
}

#[derive(Default)]
struct Bonuses {
    small: Vec<f32>,
    large: Vec<f32>,
}

#[derive(Default)]
pub(super) struct Swell {
    pub(super) count: u32,
    last_rim: Option<bool>,
    last_press: Option<f32>,
}

impl Swell {
    // DrawableSwell.OnPressed 先检查颜色交替，再限制同帧只能击中一次。
    // 已完成的转盘和无效的同色按键都允许继续向后分发。
    pub(super) fn press(
        &mut self,
        ms: f32,
        rim: bool,
        centre: bool,
        prefer_rim: bool,
        quota: u32,
    ) -> bool {
        let valid_rim = rim && self.last_rim != Some(true);
        let valid_centre = centre && self.last_rim != Some(false);
        if self.count == quota || (!valid_rim && !valid_centre) {
            return false;
        }
        if self.last_press != Some(ms) {
            self.last_rim = Some(valid_rim && (prefer_rim || !valid_centre));
            self.last_press = Some(ms);
            self.count += 1;
        }
        true
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Route {
    Free,
    Consumed,
    Unclear,
}

#[derive(Default)]
pub(super) struct Tracker {
    index: usize,
    done: u32,
    // 首次敲击就有双色时，掩码没有记下哪一色先按。分别模拟两种起始色，
    // 只有完成时刻一致才记录奖励，不展开刻度表或复制录像帧。
    swell: [Swell; 2],
    ambiguous: bool,
    bonuses: Bonuses,
    trace: Option<Trace>,
}

impl Tracker {
    pub(super) fn new(trace: Option<Trace>) -> Self {
        Self {
            trace,
            ..Default::default()
        }
    }

    pub(super) fn into_notes(self) -> Option<Vec<super::super::scoring::Event>> {
        self.trace?.into_ordered()
    }

    pub(super) fn event(&mut self, at: f32, target: f32, kind: Kind) {
        if let Some(trace) = &mut self.trace {
            trace.add(at, target, kind);
        }
    }

    pub(super) fn large(&mut self, at: f32, target: f32, kind: Kind) {
        if self.bonuses.large.len() < pp::MAX_NODES {
            self.bonuses.large.push(at);
            self.event(at, target, kind);
        } else {
            self.ambiguous = true;
            self.trace = None;
        }
    }

    /// 只消费新按下的键。每次计入的刻度下标严格递增，漏掉一长段也只做一次除法。
    pub(super) fn press(&mut self, drums: &Drums, ms: f32, rim: bool, centre: bool) -> Route {
        let at = f64::from(ms);
        while let Some(&s) = drums.sections.get(self.index) {
            if at < s.from() {
                return Route::Free;
            }
            if at > s.until() {
                self.index += 1;
                self.done = 0;
                self.swell = Default::default();
                continue;
            }
            if s.swell() {
                let a = self.swell[0].press(ms, rim, centre, true, s.count);
                let b = self.swell[1].press(ms, rim, centre, false, s.count);
                let finish_a = a && self.swell[0].count == s.count;
                let finish_b = b && self.swell[1].count == s.count;
                if finish_a != finish_b {
                    self.ambiguous = true;
                    self.trace = None;
                } else if finish_a {
                    self.large(ms, s.start, Kind::Swell);
                }
                return match (a, b) {
                    (true, true) => Route::Consumed,
                    (false, false) => Route::Free,
                    _ => Route::Unclear,
                };
            }
            // 鼓点中心前后半个间隔内有效。恰在公共边界时，先给较早的未判刻度。
            let offset = (at - f64::from(s.start)) / s.spacing;
            let candidate = ((offset - 0.5).ceil() as u32).max(self.done);
            if candidate < s.count && (f64::from(candidate) - offset).abs() <= 0.5 {
                self.bonuses.small.push(ms);
                self.done = candidate + 1;
                let target = (f64::from(s.start) + f64::from(candidate) * s.spacing) as f32;
                self.event(ms, target, Kind::DrumTick);
                if s.strong {
                    self.large(ms, target, Kind::StrongTick);
                }
                return Route::Consumed;
            }
            return Route::Free;
        }
        Route::Free
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoints_and_adjacent_windows_are_unambiguous() {
        let map=Beatmap::from_bytes(b"osu file format v14\n[General]\nMode:1\n[Difficulty]\nSliderMultiplier:1\nSliderTickRate:3\nOverallDifficulty:5\n[TimingPoints]\n0,600,4,1,0,100,1,0\n[HitObjects]\n256,192,1000,2,0,L|356:192,1,100\n256,192,2300,8,0,2800\n").unwrap();
        let d = Drums::new(&map, None, &AtomicBool::new(false)).unwrap();
        assert_eq!(d.sections[0].spacing, 200.);
        assert_eq!(d.sections[0].count, 4);
        assert_eq!(d.sections[1].count, 4);
        let mut tracker = Tracker::default();
        for at in [900., 1100., 1100., 1390., 1699.] {
            tracker.press(&d, at, true, false);
        }
        assert_eq!(tracker.bonuses.small, [900., 1100., 1390., 1699.]);
        assert_eq!(tracker.press(&d, 1701., true, false), Route::Free);
        // 同一时刻连按不能完成转盘，同色连续点击不能替代交替输入。
        for (at, rim) in [
            (2300., true),
            (2300., false),
            (2350., true),
            (2400., false),
            (2500., true),
        ] {
            let route = tracker.press(&d, at, rim, !rim);
            assert_eq!(
                route,
                if at == 2350. {
                    Route::Free
                } else {
                    Route::Consumed
                }
            );
        }
        assert!(tracker.bonuses.large.is_empty());
        tracker.press(&d, 2700., false, true);
        assert_eq!(tracker.bonuses.large, [2700.]);
        assert_eq!(tracker.press(&d, 2700., true, false), Route::Free);
    }

    // https://github.com/ppy/osu/blob/master/osu.Game.Rulesets.Taiko.Tests/Judgements/TestSceneSwellJudgements.cs#L155-L194
    #[test]
    fn mixed_swell_actions_choose_the_alternating_colour_once_per_frame() {
        let drums = Drums {
            sections: vec![Section {
                start: 1000.,
                end: 2000.,
                count: 10,
                spacing: 0.,
                strong: false,
            }],
            bonuses: None,
        };
        let mut tracker = Tracker::default();
        for (time, count) in [(1250., 1), (1250., 1), (1500., 2)] {
            assert_eq!(tracker.press(&drums, time, true, true), Route::Consumed);
            assert!(tracker.swell.iter().all(|s| s.count == count));
        }
        assert!(!tracker.ambiguous && tracker.bonuses.large.is_empty());
        // 连续双色的顺序虽未知，但每次都有合法的交替色，两种顺序都在同一时刻达标。
        for i in 1..=8 {
            tracker.press(&drums, 1500. + i as f32 * 50., true, true);
        }
        assert!(!tracker.ambiguous);
        assert_eq!(tracker.bonuses.large, [1900.]);

        // 起始色已知时，后续双色不能固定选鼓边。交替成功后重复同色要放行。
        let mut known = Tracker::default();
        known.press(&drums, 1100., true, false);
        known.press(&drums, 1150., true, true);
        assert_eq!(known.press(&drums, 1200., false, true), Route::Free);
        assert!(known.swell.iter().all(|s| s.count == 2));
    }

    #[test]
    fn bounded_dense_rollers_and_unordered_queries() {
        let flag = AtomicBool::new(false);
        let mut map=Beatmap::from_bytes(b"osu file format v14\n[General]\nMode:1\n[Difficulty]\nOverallDifficulty:10\n[HitObjects]\n256,192,1000,8,0,3000\n").unwrap();
        let HitObjectKind::Spinner(h) = &mut map.hit_objects[0].kind else {
            unreachable!()
        };
        h.duration = 14_399_000.;
        assert!(Drums::new(&map, None, &flag).is_none());
        flag.store(true, Ordering::Release);
        assert!(Drums::new(&map, None, &flag).is_none());
        let drums = Drums {
            sections: vec![Section {
                start: 0.,
                end: 1_999_980.,
                spacing: 20.,
                count: 100000,
                strong: true,
            }],
            bonuses: None,
        };
        let mut tracker = Tracker::default();
        for at in [0., 3., 100_000., 1_999_980.] {
            tracker.press(&drums, at, true, false);
        }
        assert_eq!(tracker.bonuses.small, [0., 100000., 1999980.]);
        assert_eq!(tracker.bonuses.small, tracker.bonuses.large);
        assert!(drums.visible(220., 20.).is_empty());
        assert!(drums.visible(2_000_000., 2_100_000.).is_empty());
    }
}
