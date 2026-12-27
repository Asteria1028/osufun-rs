//! lazer mania 的计分和连击。复用同一批头、尾、断按事件。
//! [mania 计分处理](https://github.com/ppy/osu/blob/master/osu.Game.Rulesets.Mania/Scoring/ManiaScoreProcessor.cs)、
//! [mania 计分倍率](https://github.com/ppy/osu/blob/master/osu.Game.Rulesets.Mania/Scoring/ManiaScoreMultiplierCalculator.cs)。
use super::super::scoring::{MANIA_POINTS, MAX_STEPS, Point, weight};
use super::{
    MISS, Replay, Timeline,
    split::{Judged, Mark, Trigger},
};
use anyhow::{Result, ensure};
use std::{
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

#[cfg(lazer_calculator)]
mod official;

const HEAD: u8 = 0;
const BODY: u8 = 1;
const TAIL: u8 = 2;

struct Change {
    at: f32,
    frame: u32,
    object: u32,
    column: u8,
    part: u8,
    grade: u8,
}

pub(super) struct Builder<'a> {
    replay: &'a Replay,
    adaptive: bool,
    changes: Vec<Change>,
    objects: usize,
    possible: usize,
}

impl<'a> Builder<'a> {
    pub(super) fn new(replay: &'a Replay, objects: usize, holds: usize) -> Option<Self> {
        let possible = objects.checked_add(holds)?;
        if !super::super::scoring::supports_native(replay) || !(1..=MAX_STEPS).contains(&possible) {
            return None;
        }
        Some(Self {
            replay,
            adaptive: replay.mods.iter().any(|m| m["acronym"] == "AS"),
            objects,
            possible,
            changes: Vec::with_capacity(objects.min(4096)),
        })
    }

    /// 到期并不一定立刻更新计分，lazer 在实际判定时会留下录帧。
    /// 只在紧接着的正常采样里没有新按键时对齐，防止改变跨列输入的先后顺序。
    /// 失败动画、明显缺帧和仅有预估倍率的情况仍按理论截止点处理。
    fn automatic_at(&self, deadline: f32, until: f32) -> f32 {
        if self.adaptive || self.replay.sparse_judgements {
            return deadline;
        }
        let frames = self.replay.frames();
        let i = frames.partition_point(|f| f.ms < deadline);
        let Some(frame) = frames.get(i) else {
            return deadline;
        };
        if frame.ms == deadline
            || i == 0
            || frame.ms > until
            || frame.x != frames[i - 1].x
            || frame.ms > self.replay.advance(deadline, 20.) + 1.
        {
            return deadline;
        }
        frame.ms
    }

    pub(super) fn add(&mut self, index: u32, key: usize, result: Judged, until: f32) -> Option<()> {
        let mut push = |part: u8, mark: Mark| {
            if self.changes.len() >= MAX_STEPS {
                return None;
            }
            let frame = mark.order(self.replay.frames(), key, part == HEAD)?;
            self.changes.push(Change {
                at: if mark.trigger == Trigger::Automatic && mark.grade == MISS {
                    self.automatic_at(mark.at, until)
                } else {
                    mark.at
                },
                frame,
                object: index,
                column: key as u8,
                part,
                grade: mark.grade,
            });
            Some(())
        };
        push(HEAD, result.head)?;
        if let Some(at) = result.broken {
            push(
                BODY,
                Mark {
                    at,
                    grade: MISS,
                    trigger: Trigger::Input,
                },
            )?;
        }
        if let Some(t) = result.tail {
            push(TAIL, t)?;
        }
        Some(())
    }

    fn order_changes(&mut self) {
        self.changes.sort_unstable_by(|a, b| {
            a.at.total_cmp(&b.at).then_with(|| {
                (a.frame, a.column, a.object, a.part).cmp(&(b.frame, b.column, b.object, b.part))
            })
        });
    }

    pub(super) fn combo_only(&mut self, cancel: &AtomicBool) -> Result<Box<[(f32, u32)]>> {
        ensure!(!cancel.load(Ordering::Relaxed), "已取消连击核对");
        self.order_changes();
        let changes = self
            .changes
            .iter()
            .map(|c| (c.at, c.part != BODY && c.grade != MISS));
        super::super::scoring::collect_combo(changes, self.replay.max_combo, true, cancel)
    }

    pub(super) fn finish(
        mut self,
        client: Option<(&[u8], &Path)>,
        cancel: &AtomicBool,
    ) -> Result<Timeline> {
        ensure!(!cancel.load(Ordering::Relaxed), "已取消计分");
        self.order_changes();
        let mut history = self.select(client, cancel)?;
        // 只有确实过早松键的事件才用于定位，不能用所有尾 Miss 代替。
        history.early_releases = self
            .changes
            .iter()
            .filter(|e| e.part == BODY)
            .map(|e| (e.at, e.column))
            .collect();
        Ok(history)
    }

    fn select(&self, client: Option<(&[u8], &Path)>, cancel: &AtomicBool) -> Result<Timeline> {
        #[cfg(lazer_calculator)]
        let fallback = if let Some((raw, exe)) = client {
            match official::calculate(self, raw, exe, cancel) {
                Ok((history, version)) => {
                    crate::diagnostics::calculation(
                        "mania-replay",
                        &format!("osu!lazer {version}"),
                        None,
                    );
                    return Ok(history);
                }
                Err(e) => Some(crate::diagnostics::category(&e)),
            }
        } else {
            None
        };
        #[cfg(not(lazer_calculator))]
        let fallback = if client.is_some() {
            Some("此构建未包含官方规则集适配器")
        } else {
            None
        };
        let timeline = self.calculate(cancel)?;
        if client.is_some() {
            crate::diagnostics::calculation("mania-replay", "Rust", fallback);
        }
        Ok(timeline)
    }

    fn calculate(&self, cancel: &AtomicBool) -> Result<Timeline> {
        // 即使失败时只按了第一下，连击和准度两项的满分仍来自整张谱。
        let count = self.possible;
        ensure!(
            count >= self.objects && count <= self.objects * 2 && !self.changes.is_empty(),
            "按键判定数量不符"
        );
        let mut max = 0.;
        for i in 1..=count {
            if i.is_multiple_of(1024) {
                ensure!(!cancel.load(Ordering::Relaxed), "已取消计分");
            }
            max += 300. * weight(i as u32);
        }
        let multiplier = multiplier(self.replay);
        let mut played = 0u32;
        let mut earned = 0u32;
        let mut portion = 0.;
        let mut combo = 0u32;
        let mut max_combo = 0;
        let mut points = Vec::with_capacity(self.changes.len());
        for (i, e) in self.changes.iter().enumerate() {
            if i.is_multiple_of(1024) {
                ensure!(!cancel.load(Ordering::Relaxed), "已取消计分");
            }
            if e.part == BODY || e.grade == MISS {
                combo = 0;
            } else {
                combo += 1;
                max_combo = max_combo.max(combo);
            }
            // 断按只清连击，不改变准度。MAX 在准度里是 305，在连击分里是 300。
            if e.part != BODY {
                played += 1;
                let value = MANIA_POINTS[e.grade as usize];
                earned += value;
                portion += f64::from(value.min(300)) * weight(combo);
            }
            let acc = f64::from(earned) / f64::from(MANIA_POINTS[0] * played);
            let total = 150_000. * (portion / max)
                + 850_000. * acc.powf(2. + 2. * acc) * (f64::from(played) / count as f64);
            let score = (total.round_ties_even() * multiplier).round_ties_even() as u32;
            Timeline::push(
                &mut points,
                Point {
                    at: e.at,
                    combo,
                    score,
                },
            );
        }
        Ok(Timeline::new(points, max_combo))
    }
}

fn multiplier(replay: &Replay) -> f64 {
    let mut factor = 1.;
    for m in &replay.mods {
        factor *= match m["acronym"].as_str() {
            Some("CL") if replay.multiplier_version() < crate::replay::MOD_REBALANCE => 0.96,
            Some("EZ" | "NF" | "DA" | "WU" | "WD" | "AS") => 0.5,
            Some("CS" | "NR" | "HO") => 0.9,
            Some("HT" | "DC") => {
                let speed = m["settings"]["speed_change"]
                    .as_f64()
                    .unwrap_or(f64::from(replay.clock_rate));
                let delta = (speed * 10.).trunc() / 10. - 1.;
                if delta >= 0. {
                    1. + delta / 5.
                } else {
                    0.6 + delta
                }
            }
            _ => 1.,
        };
    }
    factor
}

#[cfg(test)]
mod tests;
