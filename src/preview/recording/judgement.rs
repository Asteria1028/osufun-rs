//! osu!standard 回放判定。仅在加载线程顺序重演一次，每次跳转用二分查询快照。
//! 规则参照 ppy/osu 的 OsuHitWindows、StartTimeOrderedHitPolicy、SliderInputManager
//! 和 ScoreProcessor。回放有输入帧和判定总数，没有每一击的判定记录。
mod objects;
mod slider;

pub(super) use objects::{scoring_end, spinner_turns};
pub(super) use slider::nested_count;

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
    /// 仅实际命中的圆圈和滑条头有时间偏差，单位为谱面毫秒，负值为早打。
    pub offset_ms: Option<f32>,
    pub pos: Point2,
    /// 对应 .osu 滑条的节点采样下标，头为 0，尾为总段数。
    pub node: usize,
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
    /// Great / Ok / Meh 的单侧判定窗口，单位为谱面毫秒。
    pub windows: [f32; 3],
    pub events: Vec<Event>,
    pub aligned: bool,
    /// stable 录像只有基础判定总数，没有可以单独核对的滑条明细。
    pub slider_differences: Option<Vec<(&'static str, u32, u32)>>,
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
            windows: rules.windows(),
            objects: vec![None; len],
            first: vec![u32::MAX; len],
            events: Vec::with_capacity(len),
            ..Default::default()
        };
        objects::judge(map, chart, replay, &rules, &mut result, cancel)?;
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
            if *first == u32::MAX {
                *first = i as u32;
            }
            if !matches!(event.result, Grade::Hit | Grade::Drop) {
                self.objects[event.object] = Some(i);
            }
            if !event.result.hit() {
                self.mistakes.push(i);
            }
            totals.apply(event, self.classic, replay.is_lazer, official);
            if event.offset_ms.is_some() {
                // 动态变速期间需分别换算两个时间点，不能用某个瞬时倍率除以误差。
                let ideal = chart.notes[event.object].start;
                totals
                    .timing
                    .add(replay.real_ms(event.ms) - replay.real_ms(ideal));
            }
            self.snapshots.push((totals.state, totals.timing.ur()));
        }
        self.slider_differences = replay.is_lazer.then(|| totals.slider_differences(replay));
        self.aligned = totals.matches_primary(replay) && self.sliders_aligned().unwrap_or(true);
        Ok(())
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

    pub fn mistakes(&self) -> &[usize] {
        &self.mistakes
    }

    pub fn next_mistake(&self, ms: f32, forward: bool) -> Option<&Event> {
        let next = if forward {
            self.mistakes.partition_point(|&i| self.events[i].ms <= ms)
        } else {
            self.mistakes
                .partition_point(|&i| self.events[i].ms < ms)
                .checked_sub(1)?
        };
        self.events.get(*self.mistakes.get(next)?)
    }

    pub fn tracking(&self, object: usize, ms: f32) -> bool {
        let i = self
            .tracking
            .partition_point(|&(o, _, end)| o < object || (o == object && end <= ms));
        self.tracking
            .get(i)
            .is_some_and(|&(o, start, _)| o == object && start <= ms)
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
    small_hit: u32,
    small_miss: u32,
    timing: Timing,
}

impl Totals {
    fn apply(&mut self, event: &Event, classic: bool, lazer: bool, official: Option<&ScoredEvent>) {
        let state = &mut self.state;
        let hit = event.result.hit();
        // Judgement.MinResult 对普通尾返回 IgnoreMiss。掉尾降低准度，
        // 但不打断连击。CL 尾是小 tick，由滑条总判定负责加连击。
        let small = event.part == Part::Tail && classic;
        let lost_tail = event.part == Part::Tail && !hit;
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
        let (points, max) = match event.result {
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
            ("大刻度漏击", r.large_tick_miss, self.large_miss),
            ("滑条尾命中", r.slider_tail_hit, self.tail_hit),
            ("小刻度命中", r.small_tick_hit, self.small_hit),
            ("小刻度漏击", r.small_tick_miss, self.small_miss),
        ]
        .into_iter()
        .filter(|(_, recorded, reconstructed)| recorded != reconstructed)
        .collect()
    }
}
