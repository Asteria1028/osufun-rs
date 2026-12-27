//! 操作回放的计分时间线。只保留分数或连击有变化的时刻，按时间二分回拖。
//! 计分器不读取原局分数、最高连击或结算统计，这些只供调用方独立核验。
mod legacy_catch;
#[cfg(test)]
mod tests;
use super::Replay;
use anyhow::{Result, ensure};
use std::{
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

pub(super) const MAX_STEPS: usize = 250_000;
// 官方组件在读判定前会展开整张图。本机接水果 10 万个节点峰值约 300 MiB。
// 超过两倍原谱物件预算时直接使用已生成的事件，不再展开第二份谱面。
const RULESET_NODES: usize = 2 * super::pp::MAX_OBJECTS;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(super) enum Kind {
    TaikoGreat = 0,
    TaikoOk = 1,
    TaikoMiss = 2,
    DrumTick = 3,
    StrongTick = 4,
    StrongHit = 5,
    Swell = 6,
    Fruit = 7,
    FruitMiss = 8,
    Droplet = 9,
    DropletMiss = 10,
    Tiny = 11,
    TinyMiss = 12,
    Banana = 13,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Event {
    pub at: f32,
    pub target: f32,
    pub kind: Kind,
}

/// 按原谱的父子顺序流式累计整图满分，包含失败以后的物件。
/// 这份统计不保存物件或位置，也不读取原录像结算。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct CatchTotals {
    pub fruits: u32,
    pub tiny: u32,
    pub main: u32,
    pub max: f64,
}

impl CatchTotals {
    pub fn add(&mut self, kind: Kind) {
        let value = match kind {
            Kind::Fruit | Kind::FruitMiss => {
                self.fruits += 1;
                300.
            }
            Kind::Droplet | Kind::DropletMiss => 100.,
            Kind::Tiny | Kind::TinyMiss => {
                self.tiny += 1;
                return;
            }
            _ => return,
        };
        self.main += 1;
        self.max += value * weight(self.main.min(200));
    }
}

pub(super) struct Trace {
    pub events: Vec<Event>,
    total: usize,
    nodes: usize,
    invalid: bool,
    // 满分按原谱父子顺序累计。果汁流与其他物件重叠时，它和游玩顺序可能不同。
    pub catch_totals: Option<CatchTotals>,
}

/// 30000016 的原生太鼓、接水果和 mania 已使用相同的连击及准度公式。
/// CL 的得分倍率仍须按录像计分版本处理，不提升传给规则集的版本号。
pub(super) fn supports_native(r: &Replay) -> bool {
    r.is_lazer && r.version >= 30_000_016
}

// ManiaScoreProcessor.GetBaseScoreForResult。连击分另行把 MAX 截到 300。
pub(super) const MANIA_POINTS: [u32; 6] = [305, 300, 200, 100, 50, 0];

/// 输入为已经核对的六档物件数，和 GradeTimes 同序。区间内没有判定时
/// 没有可比较的准确率。太鼓的强击、连打和接水果的香蕉不进分母。
pub(super) fn native_accuracy(mode: u8, counts: [u32; 6]) -> Option<f64> {
    let values = counts.map(u64::from);
    let [_, great, good, ok, meh, miss] = values;
    let (earned, possible) = match mode {
        1 => (2 * great + ok, 2 * (great + ok + miss)),
        2 => {
            let caught = great + ok + meh;
            (caught, caught + miss + good)
        }
        3 => {
            let mut earned = 0;
            let mut total = 0;
            for (n, weight) in values.into_iter().zip(MANIA_POINTS) {
                earned += n * u64::from(weight);
                total += n;
            }
            (earned, total * u64::from(MANIA_POINTS[0]))
        }
        _ => return None,
    };
    if possible == 0 {
        None
    } else {
        Some(earned as f64 / possible as f64)
    }
}

impl Trace {
    pub fn new(total: usize) -> Self {
        Self {
            events: Vec::with_capacity(total.min(4096)),
            total,
            nodes: total,
            invalid: total > MAX_STEPS,
            catch_totals: None,
        }
    }

    pub fn with_nodes(mut self, nodes: usize) -> Self {
        self.nodes = nodes;
        self
    }

    fn in_budget(&self) -> bool {
        self.nodes.max(self.events.len()) <= RULESET_NODES
    }

    pub fn add(&mut self, at: f32, target: f32, kind: Kind) {
        if self.invalid {
            return;
        }
        if self.events.len() >= MAX_STEPS || !at.is_finite() || !target.is_finite() {
            self.events = Vec::new();
            self.invalid = true;
            return;
        }
        self.events.push(Event { at, target, kind });
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct Point {
    pub at: f32,
    pub combo: u32,
    pub score: u32,
}

pub(crate) struct Timeline {
    pub(super) points: Vec<Point>,
    pub max_combo: u32,
    pub early_releases: Vec<(f32, u8)>,
}

impl Timeline {
    pub(super) fn new(mut points: Vec<Point>, max_combo: u32) -> Self {
        // 和弦在同一时刻只需一个采样，避免让稠密谱面长期保留空容量。
        if points.len() < points.capacity() / 2 {
            points.shrink_to_fit();
        }
        Self {
            points,
            max_combo,
            early_releases: Vec::new(),
        }
    }

    pub(super) fn push(points: &mut Vec<Point>, point: Point) {
        if let Some(last) = points.last_mut() {
            if last.at == point.at {
                *last = point;
                return;
            }
            // 例如连续漏掉一串小水滴，判定时间另有索引，此处无需重复存储。
            if (last.combo, last.score) == (point.combo, point.score) {
                return;
            }
        }
        points.push(point);
    }

    pub fn at(&self, ms: f32) -> (u32, u32) {
        let end = self.points.partition_point(|p| p.at <= ms);
        let point = self.points[..end].last().copied().unwrap_or_default();
        (point.combo, point.score)
    }
    pub fn matches(&self, r: &Replay) -> bool {
        self.max_combo == r.max_combo && u64::from(self.at(r.last_ms).1) == r.score
    }
}

/// 只消费已经核对判定数的主物件，完全排除奖励。若同一时刻既接到又漏掉，
/// 旧版录像无法区分先后，不能把两者任意排序后展示连击。
pub(super) fn checked_combo(
    changes: impl Iterator<Item = (f32, bool)>,
    expected: u32,
    cancel: &AtomicBool,
) -> Result<Box<[(f32, u32)]>> {
    collect_combo(changes, expected, false, cancel)
}

/// 只有在已确认同毫秒的操作顺序时才能传入 frame_ordered。
/// mania 用原始帧序，太鼓另外检查前一个鼓点是否已超时。
pub(super) fn collect_combo(
    changes: impl Iterator<Item = (f32, bool)>,
    expected: u32,
    frame_ordered: bool,
    cancel: &AtomicBool,
) -> Result<Box<[(f32, u32)]>> {
    let mut points: Vec<(f32, u32)> = Vec::new();
    let mut combo = 0;
    let mut highest = 0;
    let mut previous = None;
    for (i, (at, hit)) in changes.enumerate() {
        if i.is_multiple_of(1024) {
            ensure!(!cancel.load(Ordering::Relaxed), "已取消连击核对");
        }
        if i >= MAX_STEPS
            || !at.is_finite()
            || previous.is_some_and(|(t, h)| t > at || !frame_ordered && t == at && h != hit)
        {
            return Ok(Box::default());
        }
        previous = Some((at, hit));
        let before = combo;
        combo = if hit { combo + 1 } else { 0 };
        if combo == before {
            continue;
        }
        highest = highest.max(combo);
        if let Some(last) = points.last_mut().filter(|p| p.0 == at) {
            last.1 = combo;
        } else {
            points.push((at, combo));
        }
    }
    Ok(if highest == expected {
        points.into_boxed_slice()
    } else {
        Box::default()
    })
}

// 400 连击封顶。ComboBreak 和 Miss 的分值均为零。
pub(super) fn weight(combo: u32) -> f64 {
    // 同一套封顶权重可被所有谱面复用，保留 401 个数即可。
    static WEIGHTS: std::sync::LazyLock<[f64; 401]> =
        std::sync::LazyLock::new(|| std::array::from_fn(|i| (i.max(2) as f64).log(4.)));
    WEIGHTS[combo.min(400) as usize]
}

// https://github.com/ppy/osu/blob/master/osu.Game.Rulesets.Taiko/Scoring/TaikoScoreProcessor.cs
// https://github.com/ppy/osu/blob/master/osu.Game.Rulesets.Catch/Scoring/CatchScoreProcessor.cs
#[cfg(lazer_calculator)]
pub(super) mod official;

impl Kind {
    fn next_combo(self, combo: u32) -> u32 {
        use Kind::*;
        match self {
            TaikoGreat | TaikoOk | Fruit | Droplet => combo + 1,
            TaikoMiss | FruitMiss | DropletMiss => 0,
            _ => combo,
        }
    }
    fn mode(self) -> u8 {
        if (self as u8) <= Self::Swell as u8 {
            1
        } else {
            2
        }
    }
}

#[cfg(lazer_calculator)]
impl official::Step for Event {
    fn write(&self, out: &mut impl std::io::Write) -> std::io::Result<()> {
        out.write_all(&self.target.to_le_bytes())?;
        out.write_all(&[self.kind as u8])
    }
    fn at(&self) -> f32 {
        self.at
    }
    fn next_combo(&self, combo: u32) -> u32 {
        self.kind.next_combo(combo)
    }
}

impl Trace {
    pub(super) fn into_ordered(mut self) -> Option<Vec<Event>> {
        if self.invalid {
            return None;
        }
        self.order();
        Some(self.events)
    }

    fn order(&mut self) {
        // 同毫秒优先处理较早的物件，完全相同时保留按键分发顺序。
        self.events.sort_by(|a, b| {
            a.at.total_cmp(&b.at)
                .then_with(|| a.target.total_cmp(&b.target))
        });
    }

    /// 只在后台生成一次事件表。先核对时间和规则集，最终展示还需原局总分及最高连击相符。
    pub fn finish(
        mut self,
        map: &rosu_map::Beatmap,
        replay: &Replay,
        client: Option<(&[u8], &Path)>,
        cancel: &AtomicBool,
    ) -> Result<Option<Timeline>> {
        ensure!(!cancel.load(Ordering::Relaxed), "已取消计分");
        if self.invalid
            || self.events.is_empty()
            || self
                .events
                .iter()
                .any(|e| e.kind.mode() != replay.mode || e.at > replay.last_ms)
        {
            return Ok(None);
        }
        if !replay.is_lazer && replay.mode == 2 {
            self.order();
            return legacy_catch::calculate(map, replay, &self.events, cancel);
        }
        if !supports_native(replay) || replay.mode != map.mode as u8 {
            return Ok(None);
        }
        self.order();
        let fallback = if client.is_some() && !self.in_budget() {
            Some("整谱展开数量超出规则集预算")
        } else if let Some((_raw, _exe)) = client {
            #[cfg(lazer_calculator)]
            match official::run(
                replay,
                map.hit_objects.len(),
                &self.events,
                _raw,
                _exe,
                cancel,
            ) {
                Ok((timeline, version)) => {
                    crate::diagnostics::calculation(
                        "input-replay",
                        &format!("osu!lazer {version}"),
                        None,
                    );
                    return Ok(Some(timeline));
                }
                Err(e) => Some(crate::diagnostics::category(&e)),
            }
            #[cfg(not(lazer_calculator))]
            Some("此构建未包含官方规则集适配器")
        } else {
            None
        };
        ensure!(!cancel.load(Ordering::Relaxed), "已取消计分");
        let Some(factor) = multiplier(replay) else {
            return Ok(None);
        };
        let result = self.calculate(replay.mode, factor, cancel)?;
        if client.is_some() && result.is_some() {
            crate::diagnostics::calculation("input-replay", "Rust", fallback);
        }
        Ok(result)
    }

    fn calculate(&self, mode: u8, factor: f64, cancel: &AtomicBool) -> Result<Option<Timeline>> {
        let Some(mut game) = Game::new(mode, self, cancel)? else {
            return Ok(None);
        };
        let mut combo = 0;
        let mut max_combo = 0;
        let mut points = Vec::with_capacity(self.events.len());
        for (i, e) in self.events.iter().enumerate() {
            if i.is_multiple_of(1024) {
                ensure!(!cancel.load(Ordering::Relaxed), "已取消计分");
            }
            if e.kind.mode() != mode {
                return Ok(None);
            }
            combo = e.kind.next_combo(combo);
            max_combo = max_combo.max(combo);
            let Some(value) = game.apply(e.kind, combo) else {
                return Ok(None);
            };
            // 与官方 ScoreProcessor 一样，先对原始分数取整，再乘 Mods 取整。
            let score = (value.round_ties_even() * factor).round_ties_even() as u32;
            Timeline::push(
                &mut points,
                Point {
                    at: e.at,
                    combo,
                    score,
                },
            );
        }
        Ok(Some(Timeline::new(points, max_combo)))
    }
}

#[derive(Default)]
struct Game {
    max_combo_portion: f64,
    combo_portion: f64,
    total: u32,
    played: u32,
    earned: u32,
    bonus: u32,
    tiny_total: u32,
    tiny_hits: u32,
    tiny_scale: f64,
}

impl Game {
    fn new(mode: u8, trace: &Trace, cancel: &AtomicBool) -> Result<Option<Self>> {
        let mut game = Self {
            total: trace.total as u32,
            ..Self::default()
        };
        if mode == 1 {
            // 太鼓允许提前失败。准度的进度与最大连击分都以整张图为分母。
            for c in 1..=game.total {
                if c.is_multiple_of(1024) {
                    ensure!(!cancel.load(Ordering::Relaxed), "已取消计分");
                }
                game.max_combo_portion += 300. * weight(c);
            }
        } else if mode == 2 {
            // 水果、水滴、微小水滴分开计量。微小水滴不加连击，且其
            // 总分占比只取决于水果与小水滴数，不能用所有物件总数代替。
            let Some(totals) = trace.catch_totals else {
                return Ok(None);
            };
            if game.total == 0
                || totals.main < game.total
                || totals.fruits > totals.main
                || totals.max <= 0.
                || !totals.max.is_finite()
            {
                return Ok(None);
            }
            game.max_combo_portion = totals.max;
            game.tiny_total = totals.tiny;
            game.tiny_scale = ratio(totals.tiny, totals.tiny + totals.fruits, 0.);
        } else {
            return Ok(None);
        }
        Ok(Some(game))
    }

    fn apply(&mut self, kind: Kind, combo: u32) -> Option<f64> {
        use Kind::*;
        if kind.mode() == 1 {
            match kind {
                TaikoGreat | TaikoOk | TaikoMiss => {
                    self.played += 1;
                    if self.played > self.total {
                        return None;
                    }
                    let value = match kind {
                        TaikoGreat => 300,
                        TaikoOk => 150,
                        _ => 0,
                    };
                    self.earned += value;
                    self.combo_portion += f64::from(value) * weight(combo);
                }
                DrumTick => self.bonus += 10,
                StrongTick => self.bonus += 150,
                StrongHit => self.bonus += 350,
                Swell => self.bonus += 50,
                _ => return None,
            }
            let acc = ratio(self.earned, self.played * 300, 1.);
            let progress = ratio(self.played, self.total, 1.);
            Some(
                250_000. * self.combo_progress()
                    + 750_000. * acc.powf(3.6) * progress
                    + f64::from(self.bonus),
            )
        } else {
            match kind {
                Fruit => self.combo_portion += 300. * weight(combo.min(200)),
                Droplet => self.combo_portion += 100. * weight(combo.min(200)),
                Tiny => self.tiny_hits += 1,
                Banana => self.bonus += 200,
                FruitMiss | DropletMiss | TinyMiss => {}
                _ => return None,
            }
            let tiny = 400_000. * self.tiny_scale;
            let main = 600_000. + 400_000. * (1. - self.tiny_scale);
            Some(
                main * self.combo_progress()
                    + tiny * ratio(self.tiny_hits, self.tiny_total, 0.)
                    + f64::from(self.bonus),
            )
        }
    }

    fn combo_progress(&self) -> f64 {
        if self.max_combo_portion == 0. {
            1.
        } else {
            self.combo_portion / self.max_combo_portion
        }
    }
}

fn ratio(n: u32, d: u32, empty: f64) -> f64 {
    if d == 0 {
        empty
    } else {
        f64::from(n) / f64::from(d)
    }
}

fn multiplier(r: &Replay) -> Option<f64> {
    let mut factor = 1.;
    for m in &r.mods {
        let custom = m["settings"].as_object().is_some_and(|v| !v.is_empty());
        factor *= match m["acronym"].as_str()? {
            "CL" if r.multiplier_version() < crate::replay::MOD_REBALANCE => 0.96,
            "NM" | "SD" | "PF" | "CL" | "MR" => 1.,
            "HR" if !custom => {
                if r.mode == 2 {
                    1.12
                } else {
                    1.06
                }
            }
            "HD" if !custom => 1.06,
            "FL" if !custom => 1.12,
            "EZ" | "NF" | "DA" | "WU" | "WD" | "AS" => 0.5,
            "CS" if r.mode == 1 => 0.9,
            "DT" | "NC" | "HT" | "DC" => {
                let rate = m["settings"]["speed_change"]
                    .as_f64()
                    .unwrap_or(f64::from(r.clock_rate));
                let delta = (rate * 10.).trunc() / 10. - 1.;
                if rate >= 1. {
                    1. + delta / 5.
                } else {
                    0.6 + delta
                }
            }
            _ => return None,
        };
    }
    Some(factor)
}
