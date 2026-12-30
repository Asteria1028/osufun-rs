//! 非标准模式只读操作分析。不能把 mania 的列掩码、太鼓的四键或接水果的移动坐标
//! 当作标准模式的光标和两键。按住区间一次建索引，拖动时只读与视窗相交的部分。
mod activity;
mod adaptive;
mod catch;
pub(crate) mod compare;
mod mania;
mod scoring;
mod taiko;
use super::*;
use crate::preview::Chart;
use crate::replay::MAX_COLUMNS;
pub(crate) use catch::statistics as catch_statistics;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Held {
    pub from: f32,
    pub to: f32,
}
#[derive(Default, Debug, PartialEq)]
pub(crate) struct Lane {
    pub spans: Vec<Held>,
}

impl Lane {
    /// 只统计区间内新按下的次数，跨越起点的按住不重复计算。
    pub fn presses_between(&self, start: f32, end: f32) -> usize {
        let from = self.spans.partition_point(|p| p.from < start);
        self.spans[from..].partition_point(|p| p.from <= end)
    }

    pub fn visible(&self, start: f32, end: f32) -> &[Held] {
        let first = self.spans.partition_point(|p| p.to < start);
        let last = self.spans.partition_point(|p| p.from <= end);
        &self.spans[first.min(last)..last]
    }
    pub fn at(&self, ms: f32, second: f32) -> (bool, usize, usize) {
        let n = self.spans.partition_point(|p| p.from <= ms);
        let before = self.spans[..n].partition_point(|p| p.from <= second);
        let held = n > 0 && self.spans[n - 1].to > ms;
        (held, n, n - before)
    }
}

/// 只按判定档位保留物件时间，每个结果占一个 f32。按键时间图和 Miss 跳转
/// 仍以原来的位置为准，拖动时不会重新模拟，也不需要存每帧的累计值。
#[derive(Default)]
struct GradeTimes([Vec<f32>; 6]);

impl GradeTimes {
    fn add(&mut self, grade: u8, time: f32) {
        self.0[grade as usize].push(time);
    }

    fn counts(&self) -> [u32; 6] {
        self.0.each_ref().map(|v| v.len() as u32)
    }

    fn through(&self, ms: f32) -> [u32; 6] {
        self.0
            .each_ref()
            .map(|v| v.partition_point(|&t| t <= ms) as u32)
    }
}

#[derive(Default)]
struct Audit {
    score_events: Option<scoring::Trace>,
    timeline: Option<scoring::Timeline>,
    feedback: adaptive::Feedback,
    times: GradeTimes,
    misses: Vec<(f32, u8)>,
    mean_error: Option<f32>,
    rounded_tails: Option<mania::RoundedTails>,
}

impl Audit {
    fn matches(&self, replay: &Replay) -> bool {
        let r = &replay.recorded;
        self.times.counts() == [r.perfect, r.great, r.good, r.ok, r.meh, r.miss]
    }
}

/// DA 未覆盖的属性沿用原谱。扩展范围按各自规则集解释，未知值不能用于核对。
fn da_value(
    settings: &serde_json::Value,
    name: &str,
    base: f32,
    extended: std::ops::RangeInclusive<f64>,
) -> Option<f32> {
    if settings[name].is_null() {
        return Some(base);
    }
    let value = settings[name].as_f64()?;
    let accept = if settings["extended_limits"] == true {
        extended
    } else {
        0.0..=10.0
    };
    accept.contains(&value).then_some(value as f32)
}

/// 转谱生成器需要 PP 库的原始物件与采样。转换后只留下时间和列，及时释放几何数据。
fn converted_chart(raw: &[u8], replay: &Replay, cancel: &AtomicBool) -> Option<rosu_pp::Beatmap> {
    use rosu_map::section::general::GameMode;
    use rosu_pp::{Beatmap, model::hit_object::HitObjectKind};
    if raw.len() > 8 * 1024 * 1024 || cancel.load(Ordering::Relaxed) {
        return None;
    }
    // 太鼓短滑条会在原列表中插入多个鼓点，限制大量移动带来的耗时。
    let limit = match replay.mode {
        1 => 4096,
        3 => pp::MAX_OBJECTS,
        _ => return None,
    };
    let chart = crate::beatmap::decode::<Beatmap>(raw, cancel).ok()?;
    let target = GameMode::from(replay.mode);
    // 转谱可能按滑条折返数扩展物件。先检查输入规模，再限制生成结果。
    if chart.mode != GameMode::Osu
        || chart.hit_objects.is_empty()
        || chart.hit_objects.len() > limit
        || chart.check_suspicion().is_err()
        || !crate::beatmap::check_replay(&chart, target, pp::MAX_NODES)
        || chart
            .hit_objects
            .iter()
            .any(|o| matches!(&o.kind, HitObjectKind::Slider(s) if s.repeats > 128))
        || cancel.load(Ordering::Relaxed)
    {
        return None;
    }
    let mods = crate::performance::game_mods(replay.mode, &replay.mods).ok()?;
    // 生成器只用于辅助核对。遇到不支持的旧谱时仍允许查看原始输入。
    let output = std::panic::catch_unwind(move || chart.convert(target, &mods))
        .ok()?
        .ok()?;
    if output.hit_objects.is_empty() || output.hit_objects.len() > pp::MAX_NODES {
        return None;
    }
    Some(output)
}

pub(crate) struct Inputs {
    // 部分判定或奖励分无法还原时，单独保留核验过的连击。与完整计分时间线互斥。
    combo_only: Box<[(f32, u32)]>,
    timeline: Option<scoring::Timeline>,
    #[cfg(test)]
    pub mania_result: Option<(u32, u32)>,
    #[cfg(test)]
    pub mania_counts: Option<[u32; 6]>,
    pub targets: Vec<catch::Target>,
    // None 表示没有可核对的香蕉雨。空切片表示雨中确实没接到香蕉。
    bananas: Option<Box<[(f32, f32)]>>,
    pub drums: taiko::Drums,
    pub reference: Option<Reference>,
    pub mode: u8,
    pub lanes: Vec<Lane>,
    pub total: usize,
    pub activity: activity::Activity,
    /// 按 (谱面时刻, 列号) 排序，和弦中的漏键只标出对应轨道。
    pub missed: Vec<(f32, u8)>,
    /// 可能受取整影响的太鼓按键或 mania 松键，和漏击标记分开保存。
    pub borders: Box<[(f32, u8)]>,
    times: GradeTimes,
    pub checked: bool,
    accuracy_available: bool,
    pub mean: Option<f32>,
    pub converted: bool,
    pub input_only: bool,
    map_clock: bool,
    pub estimated_rate: bool,
    /// 失败动画仍有移动和按键帧。保留其原始输入，仅限制判定的截止位置。
    until: f32,
    pub partial: bool,
}

pub(crate) struct Reference {
    pub columns: Vec<Vec<Held>>,
    pub holds: usize,
    pub coverage: Option<f32>,
    pub largest: Option<(usize, f32, f32)>,
}

impl Reference {
    /// 原谱长按区间与真实按键区间求交。只量两者重叠的时长，不推测头尾判定。
    fn build(
        map: &Beatmap,
        replay: &Replay,
        lanes: &[Lane],
        indices: &mut Option<Vec<Vec<u32>>>,
        cancel: &AtomicBool,
    ) -> Result<Option<Self>> {
        use rosu_map::section::hit_objects::HitObjectKind;
        // 原生谱超过 10 轨时按两个等宽舞台解码，旧版文件还会限制在 18 轨。
        // 例如谱面写 13 或 20，客户端可能按 12 或 18 轨生成音符。保留
        // 录像中的全部按键，不能直接用不确定的列数画白框。
        if map.mode as u8 != 3
            || map.circle_size.round_ties_even() as usize != lanes.len()
            || !matches!(lanes.len(), 1..=10 | 12 | 14 | 16 | 18)
            || replay.mods.iter().any(|m| {
                !matches!(
                    m["acronym"].as_str(),
                    Some(
                        "CL" | "NM"
                            | "MR"
                            | "RD"
                            | "DA"
                            | "NF"
                            | "DT"
                            | "NC"
                            | "HT"
                            | "DC"
                            | "WU"
                            | "WD"
                            | "AS"
                            | "CS"
                            | "HO"
                            | "NR"
                            | "FL"
                            | "FI"
                            | "HD"
                            | "EZ"
                            | "HR"
                            | "SD"
                            | "PF"
                            | "V2"
                            | "SV2"
                    )
                )
            })
        {
            return Ok(None);
        }
        let Some(order) = mania::layout::order(lanes.len(), replay) else {
            return Ok(None);
        };
        let Some(hold_rule) = mania::hold_rule(replay) else {
            return Ok(None);
        };
        let tap_only = hold_rule == mania::HoldRule::Tap;
        let mut columns = vec![Vec::<Held>::new(); lanes.len()];
        // 新版计分区分普通单点和长度恰好为零的长按。只在本次判定期间
        // 把按列位置映射回原始物件，核对完不在回放里常驻一份索引。
        if replay.is_lazer
            || replay
                .mods
                .iter()
                .any(|m| matches!(m["acronym"].as_str(), Some("V2" | "SV2")))
        {
            *indices = Some(vec![Vec::new(); lanes.len()]);
        }
        for (i, n) in map.hit_objects.iter().enumerate() {
            if i.is_multiple_of(1024) {
                ensure!(!cancel.load(Ordering::Acquire), "已取消")
            }
            let (x, length) = match &n.kind {
                HitObjectKind::Circle(c) => (c.pos.x, 0.),
                HitObjectKind::Hold(h) => (h.pos_x, h.duration as f32),
                _ => return Ok(None),
            };
            let lane = order[((x / 512. * lanes.len() as f32) as usize).min(lanes.len() - 1)];
            let from = n.start_time as f32;
            let to = if tap_only { from } else { from + length };
            if !x.is_finite()
                || !from.is_finite()
                || !to.is_finite()
                || length < 0.
                || columns[lane].last().is_some_and(|s| s.to > from)
            {
                return Ok(None);
            }
            columns[lane].push(Held { from, to });
            if let Some(ids) = indices {
                ids[lane].push(i as u32);
            }
        }
        Self::measure(columns, replay, lanes, cancel).map(Some)
    }

    fn measure(
        columns: Vec<Vec<Held>>,
        replay: &Replay,
        lanes: &[Lane],
        cancel: &AtomicBool,
    ) -> Result<Self> {
        let mut holds = 0;
        let mut expected = 0.;
        let mut overlap = 0.;
        let mut largest = None;
        let until = judgement::scoring_end(replay);
        for (i, (notes, lane)) in columns.iter().zip(lanes).enumerate() {
            // 谱面长按与按键区间在同一列内都已排序且互不相交，游标只前进。
            let mut j = 0;
            for (index, note) in notes.iter().enumerate() {
                if index.is_multiple_of(1024) {
                    ensure!(!cancel.load(Ordering::Relaxed), "已取消按键核对");
                }
                if note.from == note.to || note.from < replay.first_ms || note.to > until {
                    continue;
                }
                while j < lane.spans.len() && lane.spans[j].to <= note.from {
                    j += 1
                }
                let mut covered = 0.;
                for press in &lane.spans[j..] {
                    if press.from >= note.to {
                        break;
                    }
                    covered += replay.real_time(press.to.min(note.to) as f64)
                        - replay.real_time(press.from.max(note.from) as f64);
                }
                let len = replay.real_time(note.to.into()) - replay.real_time(note.from.into());
                let gap = (len - covered).max(0.) as f32;
                if gap > 1. && largest.is_none_or(|(_, _, old)| gap > old) {
                    largest = Some((i, note.from, gap));
                }
                expected += len;
                overlap += covered;
                holds += 1;
            }
        }
        let coverage = if expected > 0. {
            Some((100. * overlap / expected).clamp(0., 100.) as f32)
        } else {
            None
        };
        Ok(Self {
            columns,
            holds,
            coverage,
            largest,
        })
    }
}

fn mask(frame: &crate::replay::Frame, mode: u8) -> Result<u32> {
    Ok(match mode {
        0 => u32::from(frame.buttons),
        1 => {
            // 鼓边、鼓面、鼓面、鼓边，顺序从左手外侧到右手外侧。
            let v = u32::from(frame.raw_actions);
            (v & 2) >> 1 | (v & 1) << 1 | (v & 12)
        }
        2 => u32::from(frame.raw_actions == 1),
        3 => {
            if frame.ms <= 0. && frame.x < 0. {
                return Ok(0);
            }
            ensure!(
                (0.0..(1u32 << MAX_COLUMNS) as f32).contains(&frame.x) && frame.x.fract() == 0.,
                "无效的轨道按键掩码"
            );
            frame.x as u32
        }
        _ => bail!("未知模式"),
    })
}

/// 和弦可以同时漏掉多个键。横轴只区分时间，定位一次就能看到这一拍的全部轨道。
pub(crate) struct MissGroup<'a> {
    pub at: f32,
    pub events: &'a [(f32, u8)],
    pub through: usize,
    pub previous: Option<f32>,
    pub next: Option<f32>,
}

impl<'a> MissGroup<'a> {
    fn at(missed: &'a [(f32, u8)], ms: f32) -> Option<Self> {
        let through = missed.partition_point(|&(t, _)| t <= ms);
        let at = missed.get(through.saturating_sub(1))?.0;
        let first = missed.partition_point(|&(t, _)| t < at);
        let end = if through == 0 {
            missed.partition_point(|&(t, _)| t <= at)
        } else {
            through
        };
        let previous = if at < ms {
            Some(at)
        } else {
            first.checked_sub(1).map(|i| missed[i].0)
        };
        Some(Self {
            at,
            events: &missed[first..end],
            through,
            previous,
            next: missed.get(through).map(|&(t, _)| t),
        })
    }
}

impl Inputs {
    pub fn miss_group(&self, ms: f32) -> Option<MissGroup<'_>> {
        MissGroup::at(&self.missed, ms)
    }

    pub fn map_clock(&self) -> bool {
        self.map_clock
    }

    /// MAX、300、200、100、50、Miss。太鼓用 300 / 150 / Miss，
    /// 接水果的水果、水滴、漏接对应 300 / 100 / Miss。旧版 50 和 200
    /// 对应小水滴接到和漏接。只有小水滴全部核对通过时才填充这两档。
    pub fn progress(&self, ms: f32) -> Option<([u32; 6], u32)> {
        (self.checked && ms.is_finite()).then(|| {
            let all = self.times.counts();
            // 最后一帧可能提前命中下一音符，判定已成立但音符的目标时刻还没有到。
            let through = if ms >= self.until {
                all
            } else {
                self.times.through(ms)
            };
            (through, all.iter().sum())
        })
    }

    pub fn tiny_verified(&self) -> bool {
        self.mode == 2 && (!self.times.0[2].is_empty() || !self.times.0[4].is_empty())
    }

    pub fn accuracy(&self, counts: [u32; 6]) -> Option<f64> {
        if !self.checked || !self.accuracy_available {
            return None;
        }
        scoring::native_accuracy(self.mode, counts)
    }

    pub fn verified_combo(&self, ms: f32) -> Option<u32> {
        if self.combo_only.is_empty() || !ms.is_finite() {
            return None;
        }
        let n = self.combo_only.partition_point(|&(at, _)| at <= ms);
        Some(self.combo_only[..n].last().map_or(0, |&(_, combo)| combo))
    }

    pub fn score_at(&self, ms: f32) -> Option<(u32, u32)> {
        self.timeline.as_ref().map(|history| history.at(ms))
    }

    pub fn end_marker(&self) -> Option<f32> {
        (self.checked && self.partial).then_some(self.until)
    }

    /// 返回闭区间内已核对的香蕉落点。累计、A/B 片段和可见区间共用同一份索引。
    pub fn bananas_between(&self, start: f32, last: f32) -> Option<&[(f32, f32)]> {
        let hits = self.bananas.as_deref()?;
        if !self.checked || start.is_nan() || last.is_nan() || start > last {
            return None;
        }
        let start = hits.partition_point(|&(at, _)| at < start);
        let hits = &hits[start..];
        Some(&hits[..hits.partition_point(|&(at, _)| at <= last)])
    }

    pub fn next_banana(&self, ms: f32) -> Option<f32> {
        let hits = self.bananas.as_deref()?;
        if !self.checked || !ms.is_finite() {
            return None;
        }
        let next = hits.partition_point(|&(at, _)| at <= ms);
        hits.get(next).or_else(|| hits.first()).map(|p| p.0)
    }

    pub fn early_releases(&self) -> &[(f32, u8)] {
        self.timeline
            .as_ref()
            .map_or(&[], |t| t.early_releases.as_slice())
    }

    /// 区间端点均计入。没有已核验的计分时间线时，不把空列表解释成零断按。
    fn releases_between(&self, start: f32, last: f32) -> Option<u32> {
        let items = &self.timeline.as_ref()?.early_releases;
        let i = items.partition_point(|p| p.0 < start);
        Some(items[i..].partition_point(|p| p.0 <= last) as u32)
    }

    pub fn next_release(&self, ms: f32) -> Option<f32> {
        let items = self.early_releases();
        let next = items.partition_point(|item| item.0 <= ms);
        items.get(next).or_else(|| items.first()).map(|item| item.0)
    }

    pub fn next_border(&self, ms: f32) -> Option<f32> {
        let next = self.borders.partition_point(|&(at, _)| at <= ms);
        self.borders
            .get(next)
            .or_else(|| self.borders.first())
            .map(|p| p.0)
    }

    pub fn missed_at(&self, column: usize, ms: f32) -> bool {
        let column = if self.mode == 1 {
            column.min(3usize.saturating_sub(column))
        } else {
            column
        };
        self.missed
            .binary_search_by(|&(at, lane)| at.total_cmp(&ms).then(lane.cmp(&(column as u8))))
            .is_ok()
    }
    pub fn title(&self) -> &'static str {
        match self.mode {
            0 => "osu!",
            1 => "taiko",
            2 => "catch",
            _ => "mania",
        }
    }
    pub fn name(&self, lane: usize) -> String {
        match self.mode {
            0 => ["左键", "右键"][lane].into(),
            1 => ["左边", "左面", "右面", "右边"][lane].to_string(),
            2 => "冲刺".into(),
            _ => format!("K{}", lane + 1),
        }
    }
    #[cfg(test)]
    pub(crate) fn new(
        map: &Beatmap,
        raw: &[u8],
        replay: &Replay,
        cancel: &AtomicBool,
    ) -> Result<Self> {
        Self::with_client(map, raw, replay, None, cancel)
    }

    #[cfg(test)]
    fn with_client(
        map: &Beatmap,
        raw: &[u8],
        replay: &Replay,
        client: Option<&Path>,
        cancel: &AtomicBool,
    ) -> Result<Self> {
        Self::scan(map, raw, replay, client, cancel).map(|(data, _)| data)
    }

    /// 仅供无界面回放对照。绕开界面的结算一致性筛选，保留按键推算的原始时间线。
    #[cfg(all(test, windows, lazer_calculator))]
    pub(super) fn blind_mania(
        map: &Beatmap,
        replay: &Replay,
        cancel: &AtomicBool,
    ) -> Result<Option<scoring::Timeline>> {
        ensure!(replay.mode == 3 && map.mode as u8 == 3 && replay.is_lazer);
        let count = map
            .circle_size
            .round_ties_even()
            .clamp(1., MAX_COLUMNS as f32) as usize;
        let mut data = Self::capture(replay, count, cancel)?;
        let mut order = None;
        data.reference = Reference::build(map, replay, &data.lanes, &mut order, cancel)?;
        Ok(
            mania::evaluate(map, replay, &data, order.as_deref(), None, cancel)?
                .and_then(|audit| audit.timeline),
        )
    }

    pub(crate) fn playable(
        map: &Beatmap,
        raw: &[u8],
        replay: &mut Replay,
        client: Option<&Path>,
        cancel: &AtomicBool,
    ) -> Result<Self> {
        let (mut data, feedback) = Self::scan(map, raw, replay, client, cancel)?;
        if replay.mods.iter().any(|m| m["acronym"] == "AS") {
            if feedback.restore(map, replay, &mut data, cancel)? {
                data.estimated_rate = true;
            } else {
                data.map_clock = replay.use_input_clock();
                data.mean = None;
                data.reference = None;
                data.timeline = None;
                data.combo_only = Box::default();
                data.missed = Vec::new();
                data.borders = Box::default();
                data.times = GradeTimes::default();
                data.drums = Default::default();
                data.checked = false;
            }
        }
        Ok(data)
    }

    fn scan(
        map: &Beatmap,
        raw: &[u8],
        replay: &Replay,
        client: Option<&Path>,
        cancel: &AtomicBool,
    ) -> Result<(Self, adaptive::Feedback)> {
        let mode = replay.mode;
        ensure!((1..=3).contains(&mode), "未知模式");
        let converted = map.mode as u8 != mode;
        let generated = if mode == 3 && converted {
            mania::convert(raw, replay, cancel)
        } else {
            None
        };
        let count = if converted {
            generated.as_ref().map_or(1, |g| g.columns.len())
        } else {
            map.circle_size
                .round_ties_even()
                .clamp(1., MAX_COLUMNS as f32) as usize
        };
        let mut data = Self::capture(replay, count, cancel)?;
        data.converted = converted;
        data.partial = data.until < replay.last_ms
            || map
                .hit_objects
                .last()
                .is_some_and(|o| o.start_time > f64::from(data.until) + 500.);
        let mut order = None;
        data.reference =
            if let Some(chart) = generated.filter(|g| g.columns.len() == data.lanes.len()) {
                order = chart.order;
                Some(Reference::measure(
                    chart.columns,
                    replay,
                    &data.lanes,
                    cancel,
                )?)
            } else if mode == 3 {
                Reference::build(map, replay, &data.lanes, &mut order, cancel)?
            } else {
                None
            };
        let mut score_events = None;
        let audit = match mode {
            3 => mania::evaluate(
                map,
                replay,
                &data,
                order.as_deref(),
                client.map(|exe| (raw, exe)),
                cancel,
            )?,
            1 => taiko::evaluate(map, raw, replay, &mut data, cancel)?,
            2 => {
                if let Some(result) = catch::evaluate(map, replay, cancel)? {
                    data.checked = true;
                    data.accuracy_available &= result.tiny_complete;
                    score_events = result.score_events;
                    let [tiny, tiny_missed] = result.tiny;
                    data.times.0[4] = tiny;
                    data.times.0[2] = tiny_missed;
                    for n in &result.targets {
                        let grade = if n.missed {
                            data.missed.push((n.at, 0));
                            5
                        } else if n.droplet {
                            3
                        } else {
                            1
                        };
                        data.times.add(grade, n.at);
                    }
                    data.targets = result.targets;
                    data.bananas = result.bananas;
                }
                None
            }
            _ => None,
        };
        // 结算只用来决定是否展示，绝不在原始输入中增删按键来凑数。
        #[cfg(test)]
        if mode == 3 {
            data.mania_counts = audit.as_ref().map(|v| v.times.counts());
        }
        #[cfg(test)]
        if mode == 3
            && let Some(history) = audit.as_ref().and_then(|a| a.timeline.as_ref())
        {
            data.mania_result = Some((history.max_combo, history.at(replay.last_ms).1));
        }
        let mut feedback = adaptive::Feedback::default();
        if let Some(a) = audit {
            if let Some(limited) = a.rounded_tails {
                data.borders = limited.markers;
                data.combo_only = limited.combo;
            } else if a.matches(replay) {
                feedback = a.feedback;
                score_events = a.score_events;
                data.timeline = a.timeline.filter(|timeline| timeline.matches(replay));
                data.checked = true;
                data.mean = a.mean_error;
                data.missed = a.misses;
                data.times = a.times;
            }
        }
        if let Some(events) = score_events {
            data.timeline = events
                .finish(map, replay, client.map(|exe| (raw, exe)), cancel)?
                .filter(|t| t.matches(replay));
        }
        if mode == 2 && !replay.is_lazer && data.checked && data.timeline.is_none() {
            let changes = data.targets.iter().map(|t| (t.at, !t.missed));
            data.combo_only = scoring::checked_combo(changes, replay.max_combo, cancel)?;
        }
        // 转谱还受客户端版本和生成规则影响。计数不符时不显示推算的谱面框。
        if converted && !data.checked {
            data.reference = None;
            data.drums = Default::default();
        }
        Ok((data, feedback))
    }

    /// 只读原始帧。未配对时 mania 至少显示实际用到的最高一列，不能推断空列。
    fn capture(replay: &Replay, columns: usize, cancel: &AtomicBool) -> Result<Self> {
        let mode = replay.mode;
        let count = match mode {
            0 => 2,
            1 => 4,
            2 => 1,
            _ => {
                let mut used = 0;
                for (i, frame) in replay.frames().iter().enumerate() {
                    if i.is_multiple_of(2048) {
                        ensure!(!cancel.load(Ordering::Relaxed), "已取消按键读取");
                    }
                    used |= mask(frame, mode)?
                }
                let pressed = (32 - used.leading_zeros()) as usize;
                let specified = replay.mods.iter().find_map(|m| {
                    m["acronym"]
                        .as_str()?
                        .strip_suffix('K')?
                        .parse::<usize>()
                        .ok()
                });
                let dual = replay.mods.iter().any(|m| m["acronym"] == "DS");
                let specified =
                    specified.map(|keys| if dual { keys.saturating_mul(2) } else { keys });
                pressed.max(specified.unwrap_or(columns))
            }
        };
        ensure!(
            (1..=MAX_COLUMNS).contains(&count),
            "只支持 1 至 {MAX_COLUMNS} 轨的按键回放"
        );
        let mut lanes = (0..count).map(|_| Lane::default()).collect::<Vec<_>>();
        let mut held = 0;
        let mut total = 0;
        let mut window = activity::RateTracker::new(replay);
        for (i, f) in replay.frames().iter().enumerate() {
            if i.is_multiple_of(2048) {
                ensure!(!cancel.load(Ordering::Acquire), "已取消")
            }
            let now = mask(f, mode)?;
            let mut changed = held ^ now;
            let fresh = (now & !held).count_ones();
            if fresh > 0 {
                total += fresh as usize;
                ensure!(total <= 750_000, "按键记录过多");
                window.add(replay, f.ms, fresh)?;
            }
            while changed != 0 {
                let i = changed.trailing_zeros() as usize;
                let row = &mut lanes[i].spans;
                if now & (1 << i) != 0 {
                    row.push(Held {
                        from: f.ms,
                        to: replay.last_ms,
                    });
                } else if let Some(p) = row.last_mut() {
                    p.to = f.ms;
                }
                changed &= changed - 1;
            }
            held = now;
        }
        Ok(Self {
            timeline: None,
            combo_only: Box::default(),
            estimated_rate: false,
            until: judgement::scoring_end(replay),
            partial: false,
            #[cfg(test)]
            mania_result: None,
            #[cfg(test)]
            mania_counts: None,
            targets: Vec::new(),
            bananas: None,
            drums: Default::default(),
            reference: None,
            mode,
            activity: window.finish(replay, &lanes),
            lanes,
            total,
            missed: vec![],
            borders: Box::default(),
            times: GradeTimes::default(),
            checked: false,
            accuracy_available: scoring::supports_native(replay),
            mean: None,
            converted: false,
            input_only: false,
            map_clock: false,
        })
    }
}

/// 操作回放只用谱面时间、密度和音轨。跳过场地物件与滑条路径的构建，
/// 尤其是提前失败的转谱，无须为没打到的部分保留整张图的几何数据。
pub(super) fn timeline(
    map: &mut Beatmap,
    replay: &mut Replay,
    cancel: &AtomicBool,
) -> Result<Chart> {
    let objects = &mut map.hit_objects;
    ensure!(!objects.is_empty(), "该难度没有可播放的物件");
    ensure!(objects.len() <= 250_000, "谱面物件过多，无法预览");
    ensure!(!cancel.load(Ordering::Relaxed), "已取消");
    let first = objects[0].start_time as f32;
    ensure!(first.is_finite(), "谱面时间异常");
    if replay
        .mods
        .iter()
        .any(|m| matches!(m["acronym"].as_str(), Some("WU" | "WD")))
    {
        let tap_only =
            map.mode as u8 == 3 && mania::hold_rule(replay) == Some(mania::HoldRule::Tap);
        let mut last = first;
        for (i, note) in objects.iter_mut().enumerate() {
            if i.is_multiple_of(2048) {
                ensure!(!cancel.load(Ordering::Relaxed), "已取消");
            }
            // HO 在变速曲线初始化前就把长按变成单点，最后一个长按
            // 消失的尾部不能延长整局加速区间。
            let end = if tap_only {
                note.start_time as f32
            } else {
                note.end_time() as f32
            };
            ensure!(end.is_finite() && end < 86_400_000., "谱面时间异常");
            last = last.max(end);
        }
        replay.configure_ramp(first, last);
    }
    let duration = replay.last_ms;
    let start = (first - 1300.)
        .max(0.)
        .min(replay.first_ms.max(0.))
        .min((duration - 1500.).max(0.));
    Ok(Chart {
        notes: Vec::new(),
        block_ends: Vec::new(),
        mode: replay.mode,
        cs: map.circle_size,
        ar: map.approach_rate,
        duration,
        start,
        density: Chart::density(duration, objects.iter().map(|o| o.start_time as f32)),
    })
}

pub(super) fn recording(
    mut map: Beatmap,
    (raw, source): (Vec<u8>, Resources),
    mut replay: Replay,
    reader: &mut Reader<'_>,
    options: ReplayOptions,
    client: Option<&Path>,
    cancel: &AtomicBool,
) -> Result<Recording> {
    let chart = timeline(&mut map, &mut replay, cancel)?;
    let lanes = Inputs::playable(&map, &raw, &mut replay, client, cancel)?;
    let lanes = Arc::new(lanes);
    let clip_key = super::clips::ChartKey::paired(&raw, &replay);
    drop(raw);
    let mods_label = layout(&replay.mods, &mut map).label;
    let Beatmap {
        title,
        artist,
        version,
        audio_file,
        ..
    } = map;
    drop(map.hit_objects);
    let media = Media::assemble(reader, source, chart, &audio_file, None, cancel)?;
    Ok(assemble(
        media,
        replay,
        lanes,
        clip_key,
        options,
        mods_label,
        [title, artist, version],
    ))
}

/// 用户选择「仅查看操作」后才进入。不打开游戏数据库、媒体、皮肤或规则集。
pub(super) fn unpaired(mut replay: Replay, cancel: &AtomicBool) -> Result<Recording> {
    let map_clock = replay.use_input_clock();
    let mut input = Inputs::capture(&replay, 1, cancel)?;
    input.input_only = true;
    input.map_clock = map_clock;
    let duration = replay.last_ms;
    let chart = Chart {
        notes: Vec::new(),
        block_ends: Vec::new(),
        mode: replay.mode,
        cs: 0.,
        ar: 0.,
        duration,
        start: replay.first_ms.clamp(0., (duration - 1500.).max(0.)),
        density: Chart::density(
            duration,
            input
                .lanes
                .iter()
                .flat_map(|l| l.spans.iter().map(|p| p.from)),
        ),
    };
    let media = Media {
        archive: Resources::Library(Arc::default()),
        chart: Arc::new(chart),
        audio: None,
        background: None,
        preview_difficulty: None,
    };
    let label = super::mod_label(&replay.mods);
    Ok(assemble(
        media,
        replay,
        Arc::new(input),
        None,
        ReplayOptions::default(),
        label,
        ["未配对谱面".into(), String::new(), String::new()],
    ))
}

fn assemble(
    media: Media,
    replay: Replay,
    lanes: Arc<Inputs>,
    clip_key: Option<super::clips::ChartKey>,
    options: ReplayOptions,
    mods_label: String,
    [title, artist, version]: [String; 3],
) -> Recording {
    let mut prev = None;
    let mistakes = lanes
        .missed
        .iter()
        .filter_map(|&(ms, _)| {
            let t = (ms / media.chart.duration).clamp(0., 1.);
            let bucket = (t * 1200.) as u32;
            (prev.replace(bucket) != Some(bucket)).then_some(t)
        })
        .collect();
    let track = ReplayTrack {
        clip_key,
        played_until: lanes.until,
        pp_cache: Default::default(),
        lanes: Some(lanes),
        title,
        artist,
        version,
        data: Arc::new(replay),
        mods_label,
        warning: None,
        judgements: Arc::default(),
        score: Default::default(),
        mistakes,
        tempos: Default::default(),
        breaks: Default::default(),
        skin: None,
        storyboard: None,
        story_warning: None,
        video: None,
        options,
        sounds: Default::default(),
    };
    Recording {
        media,
        track,
        mods: Mods::default(),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn simultaneous_misses_share_one_stop_and_keep_their_lanes() {
        use super::MissGroup;
        let events = [(100., 1), (100., 3), (250., 2), (400., 0), (400., 2)];
        assert!(MissGroup::at(&[], 0.).is_none());
        let first = MissGroup::at(&events, 0.).unwrap();
        assert_eq!(first.events, &events[..2]);
        assert_eq!(
            (first.through, first.previous, first.next),
            (0, None, Some(100.))
        );
        let hit = MissGroup::at(&events, 100.).unwrap();
        assert_eq!((hit.through, hit.previous, hit.next), (2, None, Some(250.)));
        let between = MissGroup::at(&events, 150.).unwrap();
        assert_eq!((between.previous, between.next), (Some(100.), Some(250.)));
        let last = MissGroup::at(&events, 400.).unwrap();
        assert_eq!(last.events, &events[3..]);
        assert_eq!(
            (last.through, last.previous, last.next),
            (5, Some(250.), None)
        );
        assert_eq!(MissGroup::at(&events, 450.).unwrap().previous, Some(400.));
    }

    use super::*;

    #[test]
    fn unpaired_ramps_use_chart_time_but_constant_mods_keep_the_recorded_rate() {
        let cancel = AtomicBool::new(false);
        for (name, expected, unknown) in [
            ("WU", 1., true),
            ("WD", 1., true),
            ("AS", 1., true),
            ("DT", 1.5, false),
            ("HT", 0.75, false),
        ] {
            let mods =
                serde_json::json!({"mods":[{"acronym":name,"settings":{"initial_rate":1.1}}]});
            let bytes = crate::replay::test_modded_osr(&"a".repeat(32), &mods.to_string());
            let rec = Recording::inputs_only(&bytes, &cancel).unwrap();
            let input = rec.track.lanes.as_ref().unwrap();
            assert_eq!(input.map_clock(), unknown);
            assert_eq!(rec.track.data.rate_at(2000.), expected);
            assert!(input.progress(2000.).is_none());
            assert!(rec.track.judgements.events.is_empty());
            assert!(rec.media.audio.is_none() && rec.media.background.is_none());
        }
        cancel.store(true, Ordering::Release);
        let bytes = crate::replay::test_osr(&"a".repeat(32));
        assert!(Recording::inputs_only(&bytes, &cancel).is_err());
    }

    #[test]
    #[ignore = "合成 25 万条 lazer 长按的头尾判定，评估密集时间轴的查询开销"]
    fn local_judgement_seek_cost() {
        let mut times = GradeTimes::default();
        for n in 0..500_000 {
            times.add((n % 6) as u8, n as f32);
        }
        let capacity = times
            .0
            .iter()
            .map(|v| v.capacity() * size_of::<f32>())
            .sum::<usize>();
        assert!(capacity <= 4 * 1024 * 1024);
        let start = std::time::Instant::now();
        for n in 0..100_000u64 {
            let ms = (n * 27449 % 500_000) as u32;
            let result = times.through(std::hint::black_box(ms as f32));
            assert_eq!(result.iter().sum::<u32>(), ms + 1);
        }
        println!(
            "500,000 results, {capacity} bytes allocated, 100,000 seeks in {:?}",
            start.elapsed()
        );
    }

    #[cfg(feature = "ui-tests")]
    #[test]
    #[ignore = "长谱和合成背景的输入回放资源检查"]
    fn local_input_memory() -> Result<()> {
        use std::io::Write;
        let temp = tempfile::tempdir()?;
        let osz = temp.path().join("dense.osz");
        let mut file = zip::ZipWriter::new(std::fs::File::create(&osz)?);
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        let mut map = b"osu file format v14\n[General]\nMode:0\n[Difficulty]\nCircleSize:4\nSliderMultiplier:4\n[Events]\n0,0,\"cover.png\",0,0\n[TimingPoints]\n0,300,4,1,0,100,1,0\n[HitObjects]\n".to_vec();
        for i in 0..6144 {
            writeln!(map, "0,200,{},2,0,L|512:200,1,512", 500 + i * 400)?;
        }
        let osr = crate::replay::test_input_osr(&crate::beatmap::md5_hex(&map), 1, false);
        file.start_file("test.osu", opts)?;
        file.write_all(&map)?;
        file.start_file("cover.png", opts)?;
        // 仅模拟容器内的字节负载。输入回放用不到背景，不交给图片解码器。
        file.write_all(b"\x89PNG\r\n\x1a\n")?;
        for _ in 0..1024 {
            file.write_all(&[0; 8192])?;
        }
        drop(file.finish()?);
        let started = std::time::Instant::now();
        for iteration in 0..4 {
            let rec = Recording::load(
                &osr,
                Location::default(),
                Some(&osz),
                &AtomicBool::new(false),
            )?;
            let input = rec.track.lanes.as_ref().unwrap();
            let chart = &rec.media.chart;
            let bytes: usize = chart
                .notes
                .iter()
                .map(|n| n.path.capacity() * std::mem::size_of::<crate::preview::Point2>())
                .sum();
            let bg = rec.media.background.as_ref().map_or(0, |b| b.data.len());
            let weak = Arc::downgrade(input);
            println!(
                "cycle {iteration} · paths {bytes} bytes · image {bg} bytes · elapsed {:?}",
                started.elapsed()
            );
            assert_eq!(input.total, 4);
            assert!(chart.notes.is_empty() && chart.block_ends.is_empty());
            assert_eq!((bytes, bg), (0, 0));
            assert_eq!(chart.duration, 2000.);
            assert_eq!(chart.density.len(), 160);
            assert!(chart.density.contains(&1.));
            drop(rec);
            assert!(weak.upgrade().is_none());
        }
        Ok(())
    }

    #[test]
    fn hold_coverage_uses_intersections_and_ignores_truncated_tail() -> Result<()> {
        let data = crate::replay::test_osr(&"a".repeat(32));
        let replay = Replay::parse(&data)?;
        let map=Beatmap::from_bytes(b"osu file format v14\n[General]\nMode:3\n[Difficulty]\nCircleSize:4\n[HitObjects]\n64,192,500,128,0,900:0:0:0:0:\n192,192,4500,128,0,6000:0:0:0:0:\n")?;
        let mut lanes: [Lane; 4] = Default::default();
        lanes[0].spans = vec![
            Held {
                from: 300.,
                to: 600.,
            },
            Held {
                from: 700.,
                to: 1300.,
            },
        ];
        let reference =
            Reference::build(&map, &replay, &lanes, &mut None, &AtomicBool::new(false))?.unwrap();
        assert_eq!(reference.holds, 1);
        assert_eq!(reference.coverage, Some(75.));
        assert_eq!(reference.largest, Some((0, 500., 100.)));
        assert!(
            Reference::build(&map, &replay, &lanes, &mut None, &AtomicBool::new(true)).is_err()
        );
        Ok(())
    }
    #[test]
    fn bit_order_and_seek_are_independent_of_standard_buttons() -> Result<()> {
        let r = Replay::parse(&crate::replay::test_osr(&"a".repeat(32)))?;
        let mut f = r.frames()[1];
        f.x = 5.;
        for (raw, expected) in [(1, 2), (2, 1), (4, 4), (8, 8), (15, 15)] {
            f.raw_actions = raw;
            assert_eq!(mask(&f, 1)?, expected);
            assert_eq!(mask(&f, 2)?, u32::from(raw == 1));
            assert_eq!(mask(&f, 3)?, 5);
        }
        let lane = Lane {
            spans: vec![
                Held { from: 0., to: 350. },
                Held {
                    from: 400.,
                    to: 450.,
                },
                Held {
                    from: 450.,
                    to: 700.,
                },
            ],
        };
        assert_eq!(lane.at(451., -549.), (true, 3, 3));
        assert_eq!(lane.at(350., -650.), (false, 1, 1));
        assert_eq!(lane.visible(360., 680.).len(), 2);
        Ok(())
    }
}
