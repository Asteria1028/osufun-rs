//! 回放的打击与瞄准分析。只读取判定完成后的事件与原始输入，不反过来影响重演。
//! 所有类别都存事件下标，时间轴、列表和逐项跳转使用同一顺序。
use super::judgement::{Event, Grade, Judgements, Part};
use crate::{
    preview::{Chart, Mods, Point2},
    replay::{Frame, Replay},
};
use anyhow::{Result, ensure};
use std::sync::atomic::{AtomicBool, Ordering};

const TIMING_BLOCK: usize = 32;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Filter {
    #[default]
    All,
    Ok,
    Meh,
    Miss,
    Tick,
    Tail,
}

impl Filter {
    pub const ALL: [Self; 6] = [
        Self::All,
        Self::Ok,
        Self::Meh,
        Self::Miss,
        Self::Tick,
        Self::Tail,
    ];

    pub fn classify(event: &Event) -> Option<Self> {
        // Classic 在尾部另发一条整条滑条的汇总判定。定位失误时只计导致降级的具体节点。
        match (event.part, event.result) {
            (Part::Slider, _) | (_, Grade::Great | Grade::Hit) => None,
            (_, Grade::Ok) => Some(Self::Ok),
            (_, Grade::Meh) => Some(Self::Meh),
            (Part::Tick | Part::Repeat(_), Grade::Drop) => Some(Self::Tick),
            (Part::Tail, Grade::Drop) => Some(Self::Tail),
            (_, Grade::Miss | Grade::Drop) => Some(Self::Miss),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Detail {
    /// 谱面空间的坐标，叠打与镜像已经由判定层处理。
    pub center: Point2,
    pub cursor: Option<Point2>,
    pub distance: Option<f32>,
    pub radius: Option<f32>,
    /// 原局真实毫秒，负值为早。仅有按键证据时才提供。
    pub offset_ms: Option<f32>,
    /// 原始按键的谱面时间，用于定位。邻近按键未必属于当前物件。
    pub press_ms: Option<f32>,
    pub matched: bool,
    /// 只描述按下时的几何位置，无法推断玩家意图或失误原因。
    pub direction: Option<Direction>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Overshoot,
    Short,
}

struct MissedHead {
    object: u32,
    start: f32,
    frame: u32,
    direction: Option<Direction>,
}

pub struct AimStats {
    indices: [Box<[usize]>; Filter::ALL.len()],
    nearby: Vec<MissedHead>,
    timing: Vec<(f64, u32)>,
    radius: f32,
    pub early: u32,
    pub late: u32,
    pub exact: u32,
    pub mean_ms: Option<f32>,
    /// 每柱 5 ms，中心柱为 0，两端包含超出 ±100 ms 的样本。
    pub histogram: [u32; 41],
}

/// WU、WD、AS 在两个时刻间可能变速。先映射到真实时间，再做差。
fn offset(replay: &Replay, pressed: f32, start: f32) -> f32 {
    (replay.real_time(pressed.into()) - replay.real_time(start.into())) as f32
}

impl AimStats {
    pub fn build(
        chart: &Chart,
        mods: Mods,
        replay: &Replay,
        judgements: &Judgements,
        cancel: &AtomicBool,
    ) -> Result<Self> {
        ensure!(!cancel.load(Ordering::Relaxed), "已取消");
        let mut indices: [Vec<usize>; Filter::ALL.len()] = Default::default();
        let mut nearby = Vec::new();
        let (mut early, mut late, mut exact) = (0, 0, 0);
        let mut sum = 0.;
        let mut histogram = [0; 41];
        let mut timing = Vec::with_capacity(judgements.events.len() / TIMING_BLOCK + 1);
        timing.push((0., 0));
        for (i, event) in judgements.events.iter().enumerate() {
            ensure!(!cancel.load(Ordering::Relaxed), "已取消");
            if let Some(filter) = Filter::classify(event) {
                indices[Filter::All as usize].push(i);
                indices[filter as usize].push(i);
                if filter == Filter::Miss && matches!(event.part, Part::Circle | Part::Head) {
                    nearby.push(MissedHead {
                        object: event.object as u32,
                        start: chart.notes[event.object].start,
                        frame: u32::MAX,
                        direction: None,
                    });
                }
            }
            // 超时 Miss 的时间、尾部宽限、转盘结算都不代表一次按键。
            if event.offset_ms.is_some() {
                let delta = offset(replay, event.ms, chart.notes[event.object].start);
                if delta < 0. {
                    early += 1;
                } else if delta > 0. {
                    late += 1;
                } else {
                    exact += 1;
                }
                sum += f64::from(delta);
                let bin = (delta / 5.).round().clamp(-20., 20.) as i32 + 20;
                histogram[bin as usize] += 1;
            }
            if (i + 1).is_multiple_of(TIMING_BLOCK) {
                timing.push((sum, early + late + exact));
            }
        }

        let count = early + late + exact;
        // 与实际重演的圆圈判定保持一致，包含边缘容差。
        let radius = mods.radius(chart.cs) * 1.00041;
        if !nearby.is_empty() {
            match_presses(&mut nearby, replay, judgements, cancel)?;
            nearby.retain(|m| m.frame != u32::MAX);
            for head in &mut nearby {
                ensure!(!cancel.load(Ordering::Relaxed), "已取消");
                head.direction = direction(head, chart, replay, judgements, radius);
            }
            nearby.shrink_to_fit();
        }
        Ok(Self {
            indices: indices.map(Vec::into_boxed_slice),
            nearby,
            timing,
            radius,
            early,
            late,
            exact,
            mean_ms: (count > 0).then(|| (sum / f64::from(count)) as f32),
            histogram,
        })
    }

    pub fn indices(&self, filter: Filter) -> &[usize] {
        &self.indices[filter as usize]
    }

    /// 原局过去两秒内的平均打击偏差。每块保留一次前缀，查询只读两端各至多 31 条。
    pub fn timing_at(
        &self,
        chart: &Chart,
        replay: &Replay,
        j: &Judgements,
        ms: f32,
    ) -> Option<f32> {
        let prefix = |time| {
            let end = j.events.partition_point(|e| e.ms <= time);
            let block = end / TIMING_BLOCK;
            let (mut sum, mut n) = self.timing[block];
            for e in &j.events[block * TIMING_BLOCK..end] {
                if e.offset_ms.is_some() {
                    sum += f64::from(offset(replay, e.ms, chart.notes[e.object].start));
                    n += 1;
                }
            }
            (sum, n)
        };
        let (a, first) = prefix(replay.advance(ms, -2000.));
        let (b, end) = prefix(ms);
        let count = end - first;
        (count >= 3).then(|| ((b - a) / f64::from(count)) as f32)
    }

    pub fn detail(&self, index: usize, replay: &Replay, judgements: &Judgements) -> Option<Detail> {
        let event = judgements.events.get(index)?;
        let frames = replay.frames();
        let mut detail = Detail {
            center: event.pos,
            cursor: None,
            distance: None,
            radius: None,
            offset_ms: None,
            press_ms: None,
            matched: false,
            direction: None,
        };
        match event.part {
            Part::Circle | Part::Head => {
                detail.radius = Some(self.radius);
                // 同毫秒可以先按再松。命中位置必须读判定绑定的那一帧，不能拿最后一帧替代。
                let press = if let Some(delta) = event.offset_ms {
                    event
                        .recorded_frame(replay)
                        .map(|f| (f, event.ms - delta, true))
                } else {
                    self.nearby
                        .binary_search_by_key(&(event.object as u32), |m| m.object)
                        .ok()
                        .and_then(|i| {
                            let m = &self.nearby[i];
                            detail.direction = m.direction;
                            Some((frames.get(m.frame as usize)?, m.start, false))
                        })
                };
                if let Some((frame, target, matched)) = press {
                    detail.cursor = Some(Point2(frame.x, frame.y));
                    detail.offset_ms = Some(offset(replay, frame.ms, target));
                    detail.press_ms = Some(frame.ms);
                    detail.matched = matched;
                }
            }
            Part::Tick | Part::Repeat(_) | Part::Tail => {
                // 节点检查的是跟随状态，不能把记录到的光标位置解释成一次按键。
                detail.cursor = event
                    .recorded_frame(replay)
                    .map(|f| Point2(f.x, f.y))
                    .or_else(|| {
                        (replay.first_ms..=replay.last_ms)
                            .contains(&event.ms)
                            .then(|| {
                                let (x, y) = replay.cursor(event.ms);
                                Point2(x, y)
                            })
                    });
            }
            Part::Slider | Part::Spinner => {}
        }
        detail.distance = detail
            .cursor
            .map(|point| (point.0 - detail.center.0).hypot(point.1 - detail.center.1));
        Some(detail)
    }
}

// 只看从上一个实际命中的圆圈到本次按下的连续录帧。叠打、滑条、邻近按键
// 归属不清以及明显偏离连线时都不标方向。计算只在首次展开复盘时执行。
fn direction(
    head: &MissedHead,
    chart: &Chart,
    replay: &Replay,
    j: &Judgements,
    radius: f32,
) -> Option<Direction> {
    let i = head.object as usize;
    let previous = j.first_event(i.checked_sub(1)?)?;
    let target = j.first_event(i)?;
    if previous.part != Part::Circle || previous.offset_ms.is_none() {
        return None;
    }
    let frames = replay
        .frames()
        .get(previous.frame as usize..=head.frame as usize)?;
    let pressed = frames.last()?;
    if frames.first()?.ms != previous.ms
        || (pressed.ms - head.start).abs() > j.windows[0]
        || pressed.ms - chart.notes[i - 1].start <= j.windows[2]
        || chart
            .notes
            .get(i + 1)
            .is_some_and(|n| n.start - pressed.ms <= j.windows[2])
    {
        return None;
    }
    approach(frames, previous.pos, target.pos, radius, replay)
}

fn approach(
    frames: &[Frame],
    origin: Point2,
    target: Point2,
    radius: f32,
    replay: &Replay,
) -> Option<Direction> {
    let start = frames.first()?;
    let last = frames.last()?;
    let dx = target.0 - origin.0;
    let dy = target.1 - origin.1;
    let length = dx.hypot(dy);
    if !(4..=64).contains(&frames.len())
        || !(40. ..=350.).contains(&offset(replay, last.ms, start.ms))
        || length < 3. * radius
        || (start.x - origin.0).hypot(start.y - origin.1) > radius
        || frames
            .iter()
            .any(|f| !(0. ..=512.).contains(&f.x) || !(0. ..=384.).contains(&f.y))
    {
        return None;
    }
    let projection = |f: &Frame| {
        let x = f.x - target.0;
        let y = f.y - target.1;
        ((x * dx + y * dy) / length, (x * dy - y * dx) / length)
    };
    let (along, across) = projection(last);
    if !(1.05 * radius..=2. * radius).contains(&along.abs()) || across.abs() > radius * 0.45 {
        return None;
    }
    let mut entered = false;
    let mut moves = 0;
    let mut furthest = projection(start).0;
    for (i, pair) in frames.windows(2).enumerate() {
        let (a, b) = (&pair[0], &pair[1]);
        let (progress, off_axis) = projection(b);
        let expected_down = u32::from(i + 2 == frames.len());
        if (b.buttons & !a.buttons).count_ones() != expected_down
            || !(0. ..=45.).contains(&offset(replay, b.ms, a.ms))
            || off_axis.abs() > radius
            || progress < furthest - 0.2 * radius
        {
            return None;
        }
        entered |= progress.hypot(off_axis) <= radius;
        if b.ms > a.ms && progress - furthest > radius * 0.1 {
            moves += 1;
        }
        furthest = furthest.max(progress);
    }
    match (moves >= 3, entered, along.is_sign_positive()) {
        (true, true, true) => Some(Direction::Overshoot),
        (true, false, false) if furthest < -radius => Some(Direction::Short),
        _ => None,
    }
}

/// 失误按判定时间排序，未必按物件开始时间排序。先恢复谱面顺序，再单次扫描按键。
/// 每次按下只分配给时间最近的一个漏头或圆圈，已经打中别的物件的帧一律不借用。
fn match_presses(
    missed: &mut [MissedHead],
    replay: &Replay,
    judgements: &Judgements,
    cancel: &AtomicBool,
) -> Result<()> {
    missed.sort_unstable_by_key(|m| m.object);
    let mut hits = judgements
        .events
        .iter()
        .filter_map(|e| e.offset_ms.map(|_| e.frame))
        .peekable();
    let frames = replay.frames();
    let mut previous = 0;
    let mut next = 0;
    for (i, frame) in frames.iter().enumerate() {
        ensure!(!cancel.load(Ordering::Relaxed), "已取消");
        let down = frame.buttons & !previous;
        previous = frame.buttons;
        if down == 0 {
            continue;
        }
        while hits.next_if(|&index| index < i as u32).is_some() {}
        if hits.peek() == Some(&(i as u32)) {
            continue;
        }
        while next + 1 < missed.len()
            && (missed[next + 1].start - frame.ms).abs() <= (missed[next].start - frame.ms).abs()
        {
            next += 1;
        }
        let head = &mut missed[next];
        let Some(event) = judgements.first_event(head.object as usize) else {
            continue;
        };
        // 按得过早也可能提前结束这个物件的判定，不能用结束后的输入解释它。
        if frame.ms > event.ms || (frame.ms == event.ms && i as u32 > event.frame) {
            continue;
        }
        let gap = (frame.ms - head.start).abs();
        // 即使早于判定窗口，按键也可能在物件上直接触发 Miss。其余候选只看单侧 50 窗口。
        let early_press = event.frame == i as u32 && event.ms == frame.ms && frame.ms < head.start;
        if gap > judgements.windows[2] && !early_press {
            continue;
        }
        if frames
            .get(head.frame as usize)
            .is_none_or(|last| gap < (last.ms - head.start).abs())
        {
            head.frame = i as u32;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rosu_map::Beatmap;

    fn fixture() -> Replay {
        Replay::parse(&crate::replay::test_osr("0123456789abcdef0123456789abcdef")).unwrap()
    }

    fn analyse(replay: &Replay, objects: &str) -> (Judgements, AimStats) {
        let input = format!(
            "osu file format v14\n[Difficulty]\nCircleSize:4\nOverallDifficulty:5\nSliderMultiplier:1\nSliderTickRate:2\n[TimingPoints]\n0,100,4,2,1,75,1,0\n[HitObjects]\n{objects}\n"
        );
        let cancel = AtomicBool::new(false);
        let mut map = Beatmap::from_bytes(input.as_bytes()).unwrap();
        let mods = super::super::layout(&replay.mods, &mut map).mods;
        let chart = Chart::new(&mut map, Some(replay.last_ms), &cancel).unwrap();
        let j = Judgements::build(&map, &chart, mods, replay, &cancel).unwrap();
        let stats = AimStats::build(&chart, mods, replay, &j, &cancel).unwrap();
        (j, stats)
    }

    #[test]
    fn directional_labels_require_a_continuous_unambiguous_approach() {
        let replay = fixture();
        let mut frames = [replay.frames()[0]; 7];
        for (i, frame) in frames.iter_mut().enumerate() {
            frame.ms = 200. + 25. * i as f32;
            frame.x = 100. + 40. * i as f32;
            frame.y = 100.;
            frame.buttons = u8::from(i == 0 || i == 6);
        }
        let classify = |frames: &[Frame]| {
            approach(frames, Point2(100., 100.), Point2(300., 100.), 30., &replay)
        };
        assert_eq!(classify(&frames), Some(Direction::Overshoot));
        let mut ambiguous = frames;
        ambiguous[5].x = 265.;
        assert_eq!(classify(&ambiguous), None);
        ambiguous = frames;
        ambiguous[4].buttons = 1;
        assert_eq!(classify(&ambiguous), None);
        ambiguous = frames;
        ambiguous[6].ms += 25.;
        assert_eq!(classify(&ambiguous), None);
        for (i, frame) in frames.iter_mut().enumerate() {
            frame.x = 100. + 27. * i as f32;
        }
        assert_eq!(classify(&frames), Some(Direction::Short));
        frames[6].y += 20.;
        assert_eq!(classify(&frames), None);
    }

    #[test]
    fn recent_offsets_exclude_timeouts_and_expire_in_real_time() {
        let mut replay = fixture();
        replay.clock_rate = 2.;
        let raw = "osu file format v14\n[HitObjects]\n100,50,451,1,0\n180,120,850,1,0\n240,180,1100,1,0\n15,20,1400,1,0\n";
        let mut map: Beatmap = raw.parse().unwrap();
        let cancel = AtomicBool::new(false);
        let c = Chart::new(&mut map, None, &cancel).unwrap();
        let mut j = Judgements::build(&map, &c, Mods::default(), &replay, &cancel).unwrap();
        let stats = AimStats::build(&c, Mods::default(), &replay, &j, &cancel).unwrap();
        assert_eq!(stats.timing_at(&c, &replay, &j, 1000.), None);
        assert_eq!(stats.timing_at(&c, &replay, &j, 4499.), Some(16.5));
        assert_eq!(stats.timing_at(&c, &replay, &j, 4500.), None);
        assert_eq!(stats.timing_at(&c, &replay, &j, 1900.), Some(16.5));
        // 覆盖多块前缀和同毫秒事件，窗口左端恰好跨过第一块。
        j.events = j
            .events
            .iter()
            .take(3)
            .flat_map(|&e| std::iter::repeat_n(e, TIMING_BLOCK))
            .collect();
        let stats = AimStats::build(&c, Mods::default(), &replay, &j, &cancel).unwrap();
        assert_eq!(stats.timing_at(&c, &replay, &j, 4500.), Some(12.5));
        assert_eq!(stats.timing_at(&c, &replay, &j, 4499.), Some(16.5));
    }

    #[test]
    fn timeline_filters_and_histogram_only_include_actual_timing_samples() {
        let mut replay = fixture();
        replay.clock_rate = 2.;
        let (j, stats) = analyse(
            &replay,
            "100,50,451,1,0\n180,120,850,1,0\n240,180,1100,1,0\n15,20,1400,1,0\n10,20,5100,1,0",
        );
        assert_eq!(stats.indices(Filter::All), [1, 2, 3]);
        assert_eq!(stats.indices(Filter::Ok), [1]);
        assert_eq!(stats.indices(Filter::Meh), [2]);
        assert_eq!(stats.indices(Filter::Miss), [3]);
        assert_eq!((stats.early, stats.exact, stats.late), (1, 0, 2));
        assert_eq!(stats.mean_ms, Some(16.5));
        assert_eq!(stats.histogram.iter().sum::<u32>(), 3);
        for bin in [15, 25, 30] {
            assert_eq!(stats.histogram[bin], 1);
        }
        let hit = stats.detail(1, &replay, &j).unwrap();
        assert!(hit.matched);
        assert_eq!(hit.offset_ms, Some(-25.));
        assert_eq!(hit.press_ms, Some(800.));
        assert!(stats.detail(j.events.len(), &replay, &j).is_none());
    }

    #[test]
    fn miss_does_not_claim_a_successful_objects_input_or_the_expiry_frame() {
        let replay = fixture();
        let (j, stats) = analyse(&replay, "20,20,430,1,0\n100,50,500,1,0");
        let miss = stats.detail(0, &replay, &j).unwrap();
        assert!(!miss.matched);
        assert_eq!(
            (miss.cursor, miss.offset_ms, miss.press_ms),
            (None, None, None)
        );
        assert_eq!(stats.exact, 1);
        let (j, stats) = analyse(&replay, "440,190,785,1,0");
        let near = stats.detail(0, &replay, &j).unwrap();
        assert!(!near.matched);
        assert_eq!(near.cursor, Some(Point2(180., 120.)));
        assert_eq!(near.press_ms, Some(800.));
        assert_eq!(near.offset_ms, Some(15.));
        assert!(near.distance.unwrap() > near.radius.unwrap());
        assert_eq!(stats.mean_ms, None);
        assert_eq!(stats.histogram.iter().sum::<u32>(), 0);
    }

    #[test]
    fn exported_marker_uses_the_press_frame_when_release_has_the_same_time() {
        let bytes = crate::replay::test_frames_osr(
            "0123456789abcdef0123456789abcdef",
            "0|100|50|0,500|103|48|1,0|311|216|0,400|320|225|0,",
        );
        let replay = Replay::parse(&bytes).unwrap();
        let (j, stats) = analyse(&replay, "100,50,500,1,0");
        let event = &j.events[0];
        assert_eq!(event.result, Grade::Great);
        let frame = event.recorded_frame(&replay).unwrap();
        assert_eq!((frame.x, frame.y), (103., 48.));
        assert_eq!(
            stats.detail(0, &replay, &j).unwrap().cursor,
            Some(Point2(103., 48.))
        );
        assert_ne!(replay.cursor(event.ms), (frame.x, frame.y));
    }

    #[test]
    fn a_later_tap_cannot_replace_the_press_that_ended_an_object_early() {
        let replay = fixture();
        let (j, stats) = analyse(&replay, "100,50,795,1,0");
        assert_eq!(j.events[0].result, Grade::Miss);
        let evidence = stats.detail(0, &replay, &j).unwrap();
        assert_eq!(evidence.press_ms, Some(500.));
        assert_eq!(evidence.offset_ms, Some(-295.));
        assert!(!evidence.matched);
    }

    #[test]
    fn classic_summaries_do_not_duplicate_slider_nodes() {
        let mut replay = fixture();
        replay.mods = vec![serde_json::json!({"acronym":"CL"})];
        let (j, stats) = analyse(&replay, "100,50,500,2,0,L|220:50,2,120");
        assert_eq!(j.events.last().unwrap().part, Part::Slider);
        assert_eq!(j.events.last().unwrap().result, Grade::Ok);
        assert_eq!(stats.indices(Filter::All), j.mistakes());
        assert!(stats.indices(Filter::Ok).is_empty());
        let mut tick = j.events[1];
        tick.result = Grade::Drop;
        assert_eq!(Filter::classify(&tick), Some(Filter::Tick));
        tick.part = Part::Repeat(1);
        assert_eq!(Filter::classify(&tick), Some(Filter::Tick));
        let tail = stats.indices(Filter::Tail)[0];
        let evidence = stats.detail(tail, &replay, &j).unwrap();
        assert!(evidence.cursor.is_some());
        assert_eq!(
            (evidence.offset_ms, evidence.press_ms, evidence.radius),
            (None, None, None)
        );
        assert_eq!(stats.exact, 1);
    }

    #[test]
    fn modded_centres_and_ramp_use_original_coordinates_and_real_time() {
        let mut replay = fixture();
        replay.mods = vec![
            serde_json::json!({"acronym":"WU"}),
            serde_json::json!({"acronym":"MR"}),
            serde_json::json!({"acronym":"HR"}),
        ];
        replay.configure_ramp(0., 1000.);
        let (j, stats) = analyse(&replay, "412,334,451,1,0");
        let hit = stats.detail(0, &replay, &j).unwrap();
        let expected = (replay.real_time(500.) - replay.real_time(451.)) as f32;
        assert_eq!(hit.center, Point2(100., 50.));
        assert_eq!(hit.distance, Some(0.));
        assert_eq!(hit.offset_ms, Some(expected));
        assert_eq!(stats.mean_ms, Some(expected));
        assert!((expected - 49. / replay.rate_at(500.)).abs() > 0.01);
    }
}
