//! osu!standard 的标准化分数时间线。依据 ppy/osu 2026.1223.1 的
//! ScoreProcessor、JudgementProcessor.SimulateAutoplay 与 HitResultExtensions。
//! 原局总分和统计只用于事后核验，绝不参与生成时间线。

mod multiplier;
#[cfg(lazer_calculator)]
mod official;
mod spinner;

#[cfg(test)]
mod tests;

use super::judgement::{self, Event, Grade, Judgements, Part};
use crate::{preview::Chart, replay::Replay};
use anyhow::{Result, ensure};
pub(super) use multiplier::Base;
use rosu_map::{Beatmap, section::hit_objects::CurveBuffers};
use std::sync::atomic::{AtomicBool, Ordering};

const MAX_EVENTS: usize = 500_000;
const BONUS_DIFF: &str = "转盘奖励与原局记录有差异，按输入转数估算";

#[derive(Default)]
pub struct ScoreTimeline {
    // 50 万次判定约 4 MiB。同一毫秒只存最后一个分数，回退通过二分查找恢复。
    points: Vec<(f32, u32)>,
    pub note: Option<&'static str>,
    pub multiplier: Option<f64>,
    pub ruleset_version: Option<String>,
}

// 同一毫秒的转盘奖励先于物件结算。两条路径共用事件顺序，不共用算出的分数。
#[derive(Clone, Copy)]
enum Step<'a> {
    Hit(&'a Event),
    Spin(spinner::Turn),
}

fn steps<'a>(
    hits: &'a [Event],
    bonus: &'a spinner::Bonus,
) -> impl Iterator<Item = (f32, Step<'a>)> {
    let mut hits = hits.iter().peekable();
    let mut spins = bonus.points.iter().copied().peekable();
    std::iter::from_fn(move || {
        let next = hits.peek().map_or(f32::INFINITY, |e| e.ms);
        if let Some(turn) = spins.next_if(|t| t.ms <= next) {
            Some((turn.ms, Step::Spin(turn)))
        } else {
            hits.next().map(|e| (e.ms, Step::Hit(e)))
        }
    })
}

impl ScoreTimeline {
    /// 仅在加载时调用一次。整个官方结果验证通过后才写入判定与快照，
    /// 出错仍可从同一份未修改的事件重演。取消加载时不再启动后备计算。
    pub(super) fn select(
        map: &Beatmap,
        chart: &Chart,
        replay: &Replay,
        judgements: &mut Judgements,
        base: Base,
        source: Option<(&[u8], &std::path::Path)>,
        cancel: &AtomicBool,
    ) -> Result<Self> {
        ensure!(!cancel.load(Ordering::Relaxed), "已取消");
        let fallback = if !replay.is_lazer {
            None
        } else if let Some((raw, exe)) = source {
            #[cfg(lazer_calculator)]
            {
                match official::calculate(map, chart, replay, &judgements.events, raw, exe, cancel)
                {
                    Ok((mut score, events)) => {
                        judgements.index(chart, replay, Some(&events), cancel)?;
                        if !judgements.aligned && score.note.is_none() {
                            score.note = Some("重演判定与原局统计有差异，分数仅供参考");
                        }
                        score.log(None);
                        return Ok(score);
                    }
                    Err(error) => Some(crate::diagnostics::category(&error)),
                }
            }
            #[cfg(not(lazer_calculator))]
            {
                let _ = (raw, exe);
                Some("此构建未包含官方规则集适配器")
            }
        } else {
            Some("未配置 osu!lazer 客户端")
        };
        ensure!(!cancel.load(Ordering::Relaxed), "已取消");
        judgements.index(chart, replay, None, cancel)?;
        let score = Self::build(map, chart, replay, judgements, cancel, base)?;
        score.log(fallback);
        Ok(score)
    }

    fn log(&self, fallback: Option<&'static str>) {
        if let Some(v) = &self.ruleset_version {
            crate::diagnostics::calculation("replay", &format!("osu!lazer {v}"), None);
        } else if self.multiplier.is_some() {
            crate::diagnostics::calculation("replay", "Rust", fallback);
        } else {
            crate::diagnostics::calculation("replay", "unavailable", self.note);
        }
    }

    pub(super) fn build(
        map: &Beatmap,
        chart: &Chart,
        replay: &Replay,
        judgements: &Judgements,
        cancel: &AtomicBool,
        base: Base,
    ) -> Result<Self> {
        ensure!(!cancel.load(Ordering::Relaxed), "已取消");
        if !replay.is_lazer {
            return Ok(Self::unavailable(
                "stable 原始计分与 lazer 标准化分数不可直接比较",
            ));
        }
        let Some(multiplier) = multiplier::calculate(replay, base) else {
            return Ok(Self::unavailable("缺少可核实的 Mods 计分倍率"));
        };
        if map.hit_objects.len() != chart.notes.len() || chart.notes.is_empty() {
            return Ok(Self::unavailable("缺少完整的谱面物件"));
        }
        let classic = multiplier::classic(replay);
        let Some(ideal) = Ideal::build(map, chart, classic, cancel)? else {
            return Ok(Self::unavailable("谱面判定数量超出计分上限"));
        };
        let Some(bonus) = spinner::Bonus::build(map, chart, replay, cancel)? else {
            return Ok(Self::unavailable("转盘重叠过多，无法可靠计算奖励"));
        };
        let note = if replay.version < multiplier::V2 {
            Some("旧版录像的计分方式可能与当前版本不同")
        } else if !bonus.matches(replay) {
            Some(BONUS_DIFF)
        } else if classic {
            Some("CL 按滑条总判定及小尾点估算 lazer 标准化分数")
        } else if !judgements.aligned {
            Some("重演判定与原局统计有差异，分数仅供参考")
        } else if !bonus.points.is_empty() {
            Some("转盘奖励时刻由原始输入估算")
        } else {
            None
        };
        let events = &judgements.events;
        let mut score = Running::default();
        let mut out = Self {
            points: Vec::with_capacity(events.len() + bonus.points.len()),
            note,
            multiplier: Some(multiplier),
            ..Default::default()
        };
        // 分数有可能因准确率下降而回落。按时间合并奖励和判定，不能对分数做单调插值。
        for (ms, step) in steps(events, &bonus) {
            ensure!(!cancel.load(Ordering::Relaxed), "已取消");
            match step {
                Step::Spin(turn) => score.bonus += turn.points,
                Step::Hit(hit) => score.apply(hit, classic),
            }
            let value = score.value(&ideal, multiplier);
            out.push(ms, value);
        }
        Ok(out)
    }

    fn push(&mut self, ms: f32, value: u32) {
        if let Some(last) = self.points.last_mut()
            && last.0 == ms
        {
            last.1 = value;
        } else {
            self.points.push((ms, value));
        }
    }

    fn unavailable(reason: &'static str) -> Self {
        Self {
            note: Some(reason),
            ..Default::default()
        }
    }

    pub fn at(&self, ms: f32) -> Option<u64> {
        self.multiplier?;
        let end = self.points.partition_point(|&(t, _)| t <= ms);
        Some(self.points[..end].last().map_or(0, |p| u64::from(p.1)))
    }

    pub fn agrees(&self, replay: &Replay) -> Option<bool> {
        self.at(replay.last_ms).map(|score| score == replay.score)
    }
}

/// 满连分母必须用整张图，包括失败或退出时尚未到达的判定。
/// 模拟顺序按物件嵌套关系，不把重叠滑条和圆圈合并后重新按时间排序。
#[derive(Default)]
struct Ideal {
    count: usize,
    combo: u32,
    portion: f64,
}

impl Ideal {
    fn build(
        map: &Beatmap,
        chart: &Chart,
        classic: bool,
        cancel: &AtomicBool,
    ) -> Result<Option<Self>> {
        let mut scratch = CurveBuffers::default();
        let mut ideal = Self::default();
        for (index, n) in chart.notes.iter().enumerate() {
            ensure!(!cancel.load(Ordering::Relaxed), "已取消");
            if n.path.is_empty() {
                ideal.add(300, true);
            } else {
                let Ok(nested) = judgement::nested_count(map, index, &mut scratch) else {
                    return Ok(None);
                };
                if ideal.count + nested + if classic { 3 } else { 2 } > MAX_EVENTS {
                    return Ok(None);
                }
                ideal.add(if classic { 30 } else { 300 }, true);
                for _ in 0..nested {
                    ideal.add(30, true);
                }
                if classic {
                    ideal.add(10, false);
                    ideal.add(300, true);
                } else {
                    ideal.add(150, true);
                }
            }
        }
        Ok((ideal.count <= MAX_EVENTS).then_some(ideal))
    }

    fn add(&mut self, weight: u32, increases: bool) {
        self.count += 1;
        self.combo += u32::from(increases);
        self.portion += f64::from(weight) * f64::from(self.combo).sqrt();
    }
}

#[derive(Default)]
struct Running {
    count: u32,
    earned: u32,
    possible: u32,
    combo: u32,
    portion: f64,
    bonus: u32,
}

impl Running {
    fn apply(&mut self, event: &Event, classic: bool) {
        let tail = event.part == Part::Tail;
        let weight = match event.part {
            Part::Circle | Part::Slider | Part::Spinner => 300,
            Part::Head if !classic => 300,
            Part::Tail if !classic => 150,
            Part::Tail => 10,
            Part::Head | Part::Tick | Part::Repeat(_) => 30,
        };
        let earned = match event.result {
            Grade::Great => 300,
            Grade::Ok => 100,
            Grade::Meh => 50,
            Grade::Hit => weight,
            Grade::Miss | Grade::Drop => 0,
        };
        self.count += 1;
        self.earned += earned;
        self.possible += weight;
        // 现代掉尾是 IgnoreMiss，只损失准度和该尾的连击分，不清空已有连击。
        // CL 尾是 SmallTick，命中或漏掉都不改变连击。滑条总判定随后结算。
        if tail && !classic && earned == 0 {
            return;
        }
        if !(tail && classic) {
            self.combo = if earned == 0 { 0 } else { self.combo + 1 };
        }
        // 100 和 50 在连击项中仍按该物件的满分权重计算，扣分体现在准确率。
        self.portion += f64::from(weight) * f64::from(self.combo).sqrt();
    }

    fn value(&self, max: &Ideal, multiplier: f64) -> u32 {
        let acc = if self.possible > 0 {
            f64::from(self.earned) / f64::from(self.possible)
        } else {
            1.
        };
        let combo_progress = self.portion / max.portion;
        let accuracy_progress = f64::from(self.count) / max.count as f64;
        let total = 500_000. * acc * combo_progress
            + 500_000. * acc.powf(5.) * accuracy_progress
            + f64::from(self.bonus);
        // 与 .NET Math.Round 一致，先取未乘 Mods 的整数，再乘倍率并进行第二次偶数舍入。
        (total.round_ties_even() * multiplier).round_ties_even() as u32
    }
}
