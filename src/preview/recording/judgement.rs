//! osu!standard 回放判定。仅在加载线程顺序重演一次，每次跳转用二分查询快照。
//! 规则参照 ppy/osu 的 OsuHitWindows、StartTimeOrderedHitPolicy、SliderInputManager
//! 和 ScoreProcessor。回放有输入帧和判定总数，没有每一击的判定记录。
mod objects;
pub(crate) mod segment;
mod slider;

pub(super) use objects::{scoring_end, spinner_turns};
pub(super) use slider::{catch_path, nested_count};

#[cfg(test)]
mod tests;

use crate::{
    preview::{Chart, Mods, Point2},
    replay::Replay,
};
use anyhow::{Result, ensure};
use rosu_map::Beatmap;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Circle,
    Head,
    Tick,
    Repeat(u32),
    Tail,
    /// 经典计分在尾部给整个滑条打分。普通 lazer 判定直接在头部给分。
    Slider,
    Spinner,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grade {
    Great,
    Ok,
    Meh,
    Miss,
    Hit,
    Drop,
}

impl Grade {
    fn hit(self) -> bool {
        !matches!(self, Self::Miss | Self::Drop)
    }
}

/// ST 的尾判在丢失跟随时立即生效。新旧两种原生规则都会断连，
/// 但早期算独立主判定，当前按滑条尾分值计算。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Strict {
    #[default]
    Off,
    Tail,
    Graded,
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(test, derive(PartialEq))]
pub struct Event {
    pub ms: f32,
    /// 导出时多个输入可能取整到同一毫秒。保留录帧顺序，同一帧才按判定类型排序。
    pub(crate) frame: u32,
    pub object: usize,
    pub part: Part,
    pub result: Grade,
    pub sound: bool,
    /// stable 的末刻度可能与提前尾判在同一帧到期。只调整该刻度的分值，
    /// 仍按 Tick 处理判定、漏点、采样音和连击，不能把它改成第二个尾判。
    pub(crate) legacy_end_value: bool,
    /// 仅实际命中的圆圈和滑条头有时间偏差，单位为谱面毫秒，负值为早打。
    pub offset_ms: Option<f32>,
    pub pos: Point2,
    /// 对应 .osu 滑条的节点采样下标，头为 0，尾为总段数。
    pub node: usize,
}

impl Event {
    /// 同一毫秒可能录下多次移动或按键。复盘和导出必须使用判定时绑定的那一帧。
    pub(crate) fn recorded_frame<'a>(
        &self,
        replay: &'a Replay,
    ) -> Option<&'a crate::replay::Frame> {
        replay
            .frames()
            .get(self.frame as usize)
            .filter(|f| f.ms == self.ms)
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Snapshot {
    pub combo: u32,
    pub max_combo: u32,
    pub accuracy: f32,
    pub great: u32,
    pub ok: u32,
    pub meh: u32,
    pub miss: u32,
}

/// 来自本机规则集的逐物件结果。只在完整校验后用于建立索引。
pub(super) struct ScoredEvent {
    pub grade: Grade,
    pub combo: u32,
    pub accuracy: f32,
}

#[derive(Default)]
pub struct Judgements {
    classic: bool,
    pub(super) strict: Strict,
    /// Great / Ok / Meh 的单侧判定窗口，单位为谱面毫秒。
    pub windows: [f32; 3],
    pub events: Vec<Event>,
    /// (物件、输入帧) 只用于显示圈外按键。先按偏再补中的情况不能从最终判定反推。
    pub(in crate::preview) off_circle: Vec<(u32, u32)>,
    /// 旧版转盘奖励与普通判定分开。计分结束后即释放，回拖只用分数时间线。
    pub(super) legacy_bonus: Vec<(f32, u32)>,
    pub aligned: bool,
    /// stable 和未附扩展统计的早期 lazer 录像只有基础判定，不能核对滑条明细。
    pub slider_differences: Option<Vec<(&'static str, u32, u32)>>,
    // 只有原生早期录像的判定档位不符时才建立，用于在面板里逐处复查。
    // 只保留录帧时间，不对实际判定、回放分数或 PP 做任何反向修正。
    boundaries: Box<[f32]>,
    /// 主判定索引。提前失败时后续物件没有判定，不应补成 Miss。
    pub objects: Vec<Option<usize>>,
    first: Vec<u32>,
    mistakes: Vec<usize>,
    snapshots: Vec<(Snapshot, Option<f32>)>,
    /// 按物件、时间有序的滑条跟踪区间，左闭右开。
    pub(in crate::preview) tracking: Vec<(usize, f32, f32)>,
}

impl Judgements {
    #[cfg(test)]
    pub fn build(
        map: &Beatmap,
        chart: &Chart,
        mods: Mods,
        replay: &Replay,
        cancel: &AtomicBool,
    ) -> Result<Self> {
        let mut result = Self::trace(map, chart, mods, replay, cancel)?;
        result.index(chart, replay, None, cancel)?;
        Ok(result)
    }

    /// 先按录帧顺序提取物件动作，等计分引擎选定后再建快照和失误索引。
    pub(super) fn trace(
        map: &Beatmap,
        chart: &Chart,
        mods: Mods,
        replay: &Replay,
        cancel: &AtomicBool,
    ) -> Result<Self> {
        ensure!(!cancel.load(Ordering::Relaxed), "已取消");
        let len = chart.notes.len();
        ensure!(map.hit_objects.len() == len, "回放与谱面物件不一致");
        let rules = objects::Rules::new(map, chart, mods, replay);
        let mut result = Self {
            classic: rules.classic,
            strict: rules.strict,
            windows: rules.windows(),
            objects: vec![None; len],
            first: vec![u32::MAX; len],
            events: Vec::with_capacity(len),
            ..Default::default()
        };
        objects::judge(map, chart, replay, &rules, &mut result, cancel)?;
        if !result.legacy_bonus.is_sorted_by(|a, b| a.0 <= b.0) {
            result
                .legacy_bonus
                .sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        }
        result.order_events();
        Ok(result)
    }

    /// 分数、连击和误差条共用此顺序。同一录帧先处理输入，再结算 Update 的滑条节点。
    /// 稳定排序会保留同类事件本身的先后关系。
    pub(super) fn order_events(&mut self) {
        let secondary = |e: &Event| !matches!(e.part, Part::Circle | Part::Head);
        self.events.sort_by(|a, b| {
            a.ms.total_cmp(&b.ms)
                .then_with(|| a.frame.cmp(&b.frame))
                .then_with(|| secondary(a).cmp(&secondary(b)))
        });
    }

    pub fn sliders_aligned(&self) -> Option<bool> {
        self.slider_differences.as_ref().map(Vec::is_empty)
    }

    pub(super) fn index(
        &mut self,
        chart: &Chart,
        replay: &Replay,
        scored: Option<&[ScoredEvent]>,
        cancel: &AtomicBool,
    ) -> Result<()> {
        ensure!(
            scored.is_none_or(|s| s.len() == self.events.len()),
            "计分事件数不一致"
        );
        self.snapshots.reserve(self.events.len());
        let mut totals = Totals::default();
        for (i, event) in self.events.iter_mut().enumerate() {
            ensure!(!cancel.load(Ordering::Relaxed), "已取消");
            let official = scored.map(|s| &s[i]);
            if let Some(result) = official {
                event.result = result.grade;
                if event.result == Grade::Miss {
                    event.offset_ms = None;
                    event.sound = false;
                }
            }
            let first = &mut self.first[event.object];
            // 旧版短滑条可能先出现刻度或尾判，再结算头。绘制头部和瞄准分析
            // 都要取头本身的按键、位置和误差，不能用最早出现的节点代替。
            if *first == u32::MAX || event.part == Part::Head {
                *first = i as u32;
            }
            if !matches!(event.result, Grade::Hit | Grade::Drop) {
                self.objects[event.object] = Some(i);
            }
            if !event.result.hit() {
                self.mistakes.push(i);
            }
            totals.apply(event, self.classic, self.strict, replay.is_lazer, official);
            if event.offset_ms.is_some() {
                // 动态变速期间需分别换算两个时间点，不能用某个瞬时倍率除以误差。
                let ideal = chart.notes[event.object].start;
                totals
                    .timing
                    .add(replay.real_ms(event.ms) - replay.real_ms(ideal));
            }
            self.snapshots.push((totals.state, totals.timing.ur()));
        }
        self.slider_differences =
            (replay.is_lazer && replay.has_statistics).then(|| totals.slider_differences(replay));
        self.aligned = totals.matches_primary(replay) && self.sliders_aligned().unwrap_or(true);
        let end = totals.state;
        let scores = &replay.recorded;
        if replay.is_lazer
            && replay.original_hit_windows
            && [end.great, end.ok, end.meh, end.miss]
                != [scores.great, scores.ok, scores.meh, scores.miss]
        {
            // 旧的连续判定窗口可能穿过录制时间取整后的 ±0.5 ms 区间。
            // 未按下、转盘和只记接住与否的节点没有可归因的击打偏差。
            let mut times = Vec::new();
            for (i, event) in self.events.iter().enumerate() {
                if i.is_multiple_of(2048) {
                    ensure!(!cancel.load(Ordering::Relaxed), "已取消");
                }
                if let Some(offset) = event.offset_ms
                    && matches!(event.result, Grade::Great | Grade::Ok | Grade::Meh)
                    && self.windows.iter().any(|&t| (t - offset.abs()).abs() < 0.5)
                    && times.last() != Some(&event.ms)
                {
                    times.push(event.ms);
                }
            }
            self.boundaries = times.into_boxed_slice();
        }
        Ok(())
    }

    /// 仅提示可能受毫秒取整影响的位置，不声称这些物件必然是产生差异的物件。
    pub fn next_boundary(&self, ms: f32) -> Option<(f32, usize)> {
        let next = self.boundaries.partition_point(|&t| t <= ms);
        let at = self
            .boundaries
            .get(next)
            .or_else(|| self.boundaries.first())?;
        Some((*at, self.boundaries.len()))
    }

    pub fn first_event(&self, object: usize) -> Option<&Event> {
        self.events.get(*self.first.get(object)? as usize)
    }

    fn lookup(&self, ms: f32) -> Option<&(Snapshot, Option<f32>)> {
        let end = self.events.partition_point(|e| e.ms <= ms);
        self.snapshots.get(end.checked_sub(1)?)
    }

    pub fn at(&self, ms: f32) -> Snapshot {
        self.lookup(ms).map_or(
            Snapshot {
                accuracy: 1.,
                ..Default::default()
            },
            |v| v.0,
        )
    }

    pub fn ur(&self, ms: f32) -> Option<f32> {
        self.lookup(ms)?.1
    }

    /// 最近连击变化的时刻和变化前的数值。拖动进度时不能拿上一帧充当旧连击。
    pub(in crate::preview) fn combo_changes(
        &self,
        ms: f32,
    ) -> impl Iterator<Item = (f32, u32)> + '_ {
        let end = self.events.partition_point(|e| e.ms <= ms);
        (0..end.min(self.snapshots.len()))
            .rev()
            .take(128)
            .filter_map(|i| {
                let before = i.checked_sub(1).map_or(0, |p| self.snapshots[p].0.combo);
                (before != self.snapshots[i].0.combo).then_some((self.events[i].ms, before))
            })
    }

    pub(in crate::preview) fn accuracies(
        &self,
        ms: f32,
    ) -> impl DoubleEndedIterator<Item = (f32, f64)> + '_ {
        let end = self.events.partition_point(|e| e.ms <= ms);
        self.events[..end]
            .iter()
            .zip(&self.snapshots)
            .map(|(event, s)| (event.ms, f64::from(s.0.accuracy)))
    }

    pub fn mistakes(&self) -> &[usize] {
        &self.mistakes
    }

    /// 失误和复盘筛选都保存原判定数组的下标。仅在播放头仍指向该事件时沿用显式选择。
    pub fn selected_at(&self, ms: f32, selected: Option<usize>) -> Option<usize> {
        selected.filter(|&id| self.events.get(id).is_some_and(|event| event.ms == ms))
    }

    /// 返回列表内序号。同一帧可能同时结算前一物件的 Miss 和下一次击打，按事件顺序逐个查看。
    pub fn adjacent_index(
        &self,
        list: &[usize],
        ms: f32,
        selected: Option<usize>,
        forward: bool,
    ) -> Option<usize> {
        let current = self.selected_at(ms, selected);
        let split = if let Some(id) = current {
            list.partition_point(|&i| if forward { i <= id } else { i < id })
        } else {
            list.partition_point(|&i| {
                let at = self.events[i].ms;
                if forward { at <= ms } else { at < ms }
            })
        };
        if forward {
            (split < list.len()).then_some(split)
        } else {
            split.checked_sub(1)
        }
    }

    pub fn next_mistake(&self, ms: f32, forward: bool, selected: Option<usize>) -> Option<usize> {
        let index = self.adjacent_index(&self.mistakes, ms, selected, forward)?;
        Some(self.mistakes[index])
    }

    pub fn tracking(&self, object: usize, ms: f32) -> bool {
        let i = self
            .tracking
            .partition_point(|&(o, _, end)| o < object || (o == object && end <= ms));
        self.tracking
            .get(i)
            .is_some_and(|&(o, start, _)| o == object && start <= ms)
    }

    /// 最近一次开始跟随的区间。动画在失去跟随后仍可能短暂可见，
    /// 但音效和判定依然使用严格的 tracking 边界。
    pub(crate) fn last_tracking(&self, object: usize, ms: f32) -> Option<(f32, f32)> {
        let end = self
            .tracking
            .partition_point(|&(o, start, _)| o < object || o == object && start <= ms);
        let &(o, start, stop) = self.tracking[..end].last()?;
        (o == object).then_some((start, stop))
    }
}

/// 在线方差只保留三个量，不为每一帧重复遍历所有历史按键。
#[derive(Default)]
struct Timing {
    count: u32,
    mean: f64,
    m2: f64,
}

impl Timing {
    fn add(&mut self, offset: f32) {
        self.count += 1;
        let delta = f64::from(offset) - self.mean;
        self.mean += delta / f64::from(self.count);
        self.m2 += delta * (f64::from(offset) - self.mean);
    }

    fn ur(&self) -> Option<f32> {
        (self.count >= 2).then(|| (self.m2 / f64::from(self.count)).sqrt() as f32 * 10.)
    }
}

#[derive(Default)]
struct Totals {
    state: Snapshot,
    points: u32,
    possible: u32,
    large_hit: u32,
    large_miss: u32,
    tail_hit: u32,
    strict_miss: u32,
    small_hit: u32,
    small_miss: u32,
    timing: Timing,
}

impl Totals {
    fn apply(
        &mut self,
        event: &Event,
        classic: bool,
        strict: Strict,
        lazer: bool,
        official: Option<&ScoredEvent>,
    ) {
        let state = &mut self.state;
        let hit = event.result.hit();
        // Judgement.MinResult 对普通尾返回 IgnoreMiss。掉尾降低准度，
        // 但不打断连击。CL 尾是小 tick，由滑条总判定负责加连击。
        let small = event.part == Part::Tail && classic;
        let tail = event.part == Part::Tail;
        let lost_tail = tail && !hit && strict == Strict::Off;
        let combo_part = if lazer {
            !small
        } else {
            event.part != Part::Slider
        };
        if let Some(result) = official {
            state.combo = result.combo;
            state.max_combo = state.max_combo.max(result.combo);
        } else if combo_part && !lost_tail {
            state.combo = if hit { state.combo + 1 } else { 0 };
            state.max_combo = state.max_combo.max(state.combo);
        }
        // 主物件索引仍指向滑条头。只有计数和准确率需要把早期 ST 尾算作 300 / Miss。
        let grade = if tail && strict == Strict::Graded {
            if hit { Grade::Great } else { Grade::Miss }
        } else {
            event.result
        };
        let (points, max) = match grade {
            Grade::Great => {
                state.great += 1;
                (300, 300)
            }
            Grade::Ok => {
                state.ok += 1;
                (100, 300)
            }
            Grade::Meh => {
                state.meh += 1;
                (50, 300)
            }
            Grade::Miss => {
                state.miss += 1;
                (0, 300)
            }
            Grade::Hit | Grade::Drop => {
                // stable 只用物件最终判定算准度，lazer 还计入滑条各部分的基础分。
                let weight = if small {
                    self.small_hit += u32::from(hit);
                    self.small_miss += u32::from(!hit);
                    10
                } else if event.part == Part::Tail {
                    self.tail_hit += u32::from(hit);
                    self.strict_miss += u32::from(!hit && strict == Strict::Tail);
                    150
                } else {
                    self.large_hit += u32::from(hit);
                    self.large_miss += u32::from(!hit);
                    30
                };
                if lazer {
                    (if hit { weight } else { 0 }, weight)
                } else {
                    (0, 0)
                }
            }
        };
        if let Some(result) = official {
            state.accuracy = result.accuracy;
            return;
        }
        self.points += points;
        self.possible += max;
        state.accuracy = if self.possible == 0 {
            1.
        } else {
            self.points as f32 / self.possible as f32
        };
    }

    fn matches_primary(&self, replay: &Replay) -> bool {
        let s = &self.state;
        let r = &replay.recorded;
        s.great + s.ok + s.meh + s.miss > 0
            && (s.great, s.ok, s.meh, s.miss) == (r.great, r.ok, r.meh, r.miss)
            && s.max_combo == replay.max_combo
    }

    fn slider_differences(&self, replay: &Replay) -> Vec<(&'static str, u32, u32)> {
        // lazer 省略值为零的字段，不能用全零作为跳过核对的依据，
        // 否则所有滑条点都没打到时会误报一致。
        let r = &replay.recorded;
        [
            ("大刻度命中", r.large_tick_hit, self.large_hit),
            (
                "大刻度漏击",
                r.large_tick_miss,
                self.large_miss + self.strict_miss,
            ),
            ("滑条尾命中", r.slider_tail_hit, self.tail_hit),
            ("小刻度命中", r.small_tick_hit, self.small_hit),
            ("小刻度漏击", r.small_tick_miss, self.small_miss),
        ]
        .into_iter()
        .filter(|(_, recorded, reconstructed)| recorded != reconstructed)
        .collect()
    }
}
