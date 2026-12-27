//! 只模拟当前 BP 列表的加权变化。基线和操作记录分开保存，所有修改都从基线重排，
//! 同一难度只占一个位置。榜外成绩和奖励 PP 的变化无法从 BP 100 推出。
use crate::profile::Play;
use anyhow::{Result, ensure};
use std::{cmp::Ordering, collections::VecDeque};

const SLOTS: usize = 100;
pub(crate) const LIMIT: usize = 32;
const HISTORY: usize = 32;
const DECAY: f64 = 0.95;
const MAX_PP: u32 = 100_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Choice {
    /// 在 BP 原始数组中的下标，和模拟后的排名无关。
    Existing(usize),
    /// 在当前方案中的下标，仅用于尚未绑定谱面 ID 的新增假设。
    Extra(usize),
    New,
}

#[derive(Clone, Copy, Debug)]
struct Original {
    bid: u32,
    pp: f64,
    rank: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Change {
    index: Option<usize>,
    pp: f64,
    fc: bool,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Slot {
    pub choice: Choice,
    pub before: Option<usize>,
    pub rank: Option<usize>,
    pub pp: f64,
    pub weighted: f64,
    pub edited: bool,
    pub fc: bool,
}

pub(crate) struct Plan {
    base: Vec<Original>,
    changes: Vec<Change>,
    history: VecDeque<Vec<Change>>,
    pub rows: Vec<Slot>,
    pub mode: u8,
    pub user: u32,
    pub account: Option<f64>,
    pub initial: f64,
    pub gain: f64,
}

impl Plan {
    pub fn new(best: &[Play], user: u32, mode: u8, account: Option<f64>) -> Result<Self> {
        ensure!(!best.is_empty() && best.len() <= SLOTS, "请先加载 BP 100");
        ensure!(user != 0 && mode < 4, "无法确认 BP 所属账号和模式");
        let mut base = Vec::with_capacity(best.len());
        let mut ids = std::collections::HashSet::with_capacity(best.len());
        for play in best {
            ensure!(
                play.user_id == user && play.ruleset_id == mode && play.passed,
                "请刷新当前玩家的 BP 100"
            );
            let bid = play.beatmap.id;
            ensure!(
                bid > 0 && ids.insert(bid),
                "BP 列表中有重复或缺失的难度 ID，请刷新"
            );
            let pp = play.pp.unwrap_or(f64::NAN);
            ensure!(
                pp.is_finite() && (0. ..=f64::from(MAX_PP)).contains(&pp),
                "BP 列表缺少有效 PP"
            );
            base.push(Original { bid, pp, rank: 0 });
        }
        let mut order: Vec<_> = (0..best.len()).collect();
        order.sort_by(|&a, &b| base[b].pp.total_cmp(&base[a].pp));
        let mut weight = 1.;
        let mut weighted = 0.;
        for (rank, index) in order.into_iter().enumerate() {
            let slot = &mut base[index];
            slot.rank = rank + 1;
            weighted += slot.pp * weight;
            weight *= DECAY;
        }
        let mut plan = Self {
            rows: Vec::with_capacity(best.len() + LIMIT),
            base,
            changes: Vec::new(),
            history: VecDeque::new(),
            mode,
            user,
            account: account.filter(|v| v.is_finite() && *v >= 0.),
            initial: weighted,
            gain: 0.,
        };
        plan.rebuild();
        Ok(plan)
    }

    pub fn valid_for(&self, best: &[Play], user: u32, mode: u8) -> bool {
        user == self.user
            && mode == self.mode
            && self.base.len() == best.len()
            && self.base.iter().zip(best).all(|(old, p)| {
                old.bid == p.beatmap.id
                    && Some(old.pp) == p.pp
                    && p.user_id == user
                    && p.ruleset_id == mode
            })
    }

    pub fn baseline(&self) -> f64 {
        self.account.unwrap_or(self.initial)
    }
    pub fn projected(&self) -> f64 {
        self.baseline() + self.gain
    }
    pub fn count(&self) -> usize {
        self.changes.len()
    }
    pub fn can_undo(&self) -> bool {
        !self.history.is_empty()
    }

    fn changed(&self, choice: Choice) -> Option<usize> {
        match choice {
            Choice::Existing(i) => self.changes.iter().position(|c| c.index == Some(i)),
            Choice::Extra(i) => self.changes.get(i).filter(|c| c.index.is_none()).map(|_| i),
            Choice::New => None,
        }
    }

    pub fn row(&self, choice: Choice) -> Option<&Slot> {
        self.rows.iter().find(|r| r.choice == choice)
    }

    /// 其他计划项不动，求仅提升这一局就能达标的最小单曲 PP。
    /// 在 0.01 PP 的输入精度上二分，直接归并到现有有序列表，不复制计划和撤销记录。
    pub fn required_pp(&self, choice: Choice, target: f64) -> Option<f64> {
        if !target.is_finite() || target <= self.projected() {
            return None;
        }
        let current = if choice == Choice::New {
            0.
        } else {
            self.row(choice)?.pp
        };
        if self.count() >= LIMIT && self.changed(choice).is_none() {
            return None;
        }
        let meets = |cents: u32| {
            let pp = f64::from(cents) / 100.;
            let mut rest = self
                .rows
                .iter()
                .filter(|row| row.choice != choice)
                .peekable();
            let mut inserted = false;
            let mut weight = 1.;
            let mut sum = 0.;
            for _ in 0..SLOTS {
                // 同分时按原有顺序插入，权重只取决于排序后的 PP。
                let value = if !inserted && rest.peek().is_none_or(|row| pp > row.pp) {
                    inserted = true;
                    pp
                } else if let Some(row) = rest.next() {
                    row.pp
                } else {
                    break;
                };
                sum += value * weight;
                weight *= DECAY;
            }
            self.baseline() + (sum - self.initial).max(0.) >= target
        };
        let mut low = (current * 100.).floor() as u32 + 1;
        let mut high = MAX_PP * 100;
        if low > high || !meets(high) {
            return None;
        }
        while low < high {
            let mid = low + (high - low) / 2;
            if meets(mid) {
                high = mid;
            } else {
                low = mid + 1;
            }
        }
        Some(f64::from(low) / 100.)
    }

    fn remember(&mut self) {
        if self.history.len() == HISTORY {
            self.history.pop_front();
        }
        self.history.push_back(self.changes.clone());
    }

    pub fn set(&mut self, choice: Choice, pp: f64, fc: bool) -> Result<Choice> {
        ensure!(
            pp.is_finite() && pp > 0. && pp <= f64::from(MAX_PP),
            "请填写 0 到 100,000 之间的有效单曲 PP"
        );
        let entry = self.changed(choice);
        let index = match choice {
            Choice::Existing(i) => {
                let Some(original) = self.base.get(i) else {
                    anyhow::bail!("请选择一条有效的 BP");
                };
                ensure!(
                    pp > original.pp,
                    "同一难度只取更高的成绩，请超过原始 {:.2} PP",
                    original.pp
                );
                Some(i)
            }
            Choice::Extra(_) => {
                ensure!(entry.is_some(), "该假设成绩已移除");
                None
            }
            Choice::New => None,
        };
        ensure!(!fc || index.is_some(), "请先选择要估算满连的 BP");
        let next = Change { index, pp, fc };
        if let Some(i) = entry {
            ensure!(self.changes[i] != next, "已在计划中");
            self.remember();
            self.changes[i] = next;
        } else {
            ensure!(
                self.count() < LIMIT,
                "本次最多模拟 {LIMIT} 项，可先移除其他假设"
            );
            self.remember();
            self.changes.push(next);
        }
        self.rebuild();
        Ok(if choice == Choice::New {
            Choice::Extra(self.count() - 1)
        } else {
            choice
        })
    }

    pub fn remove(&mut self, choice: Choice) {
        if let Some(i) = self.changed(choice) {
            self.remember();
            self.changes.remove(i);
            self.rebuild();
        }
    }

    pub fn clear(&mut self) {
        if !self.changes.is_empty() {
            self.remember();
            self.changes.clear();
            self.rebuild();
        }
    }

    pub fn undo(&mut self) {
        if let Some(before) = self.history.pop_back() {
            self.changes = before;
            self.rebuild();
        }
    }

    fn rebuild(&mut self) {
        let rows = &mut self.rows;
        rows.clear();
        rows.extend(self.base.iter().enumerate().map(|(i, p)| Slot {
            choice: Choice::Existing(i),
            before: Some(p.rank),
            rank: None,
            pp: p.pp,
            weighted: 0.,
            edited: false,
            fc: false,
        }));
        for (id, change) in self.changes.iter().enumerate() {
            let slot = Slot {
                choice: Choice::Extra(id),
                before: None,
                rank: None,
                pp: change.pp,
                weighted: 0.,
                edited: true,
                fc: change.fc,
            };
            if let Some(i) = change.index {
                rows[i] = Slot {
                    choice: Choice::Existing(i),
                    before: Some(self.base[i].rank),
                    ..slot
                };
            } else {
                rows.push(slot);
            }
        }
        // 同分时保留未改动记录的名次，新增成绩排在已有成绩之后。只有前 100 位参与求和。
        rows.sort_by(|a, b| {
            b.pp.total_cmp(&a.pp)
                .then_with(|| a.edited.cmp(&b.edited))
                .then_with(|| match (a.before, b.before) {
                    (Some(left), Some(right)) => left.cmp(&right),
                    (Some(_), None) => Ordering::Less,
                    (None, Some(_)) => Ordering::Greater,
                    (None, None) => Ordering::Equal,
                })
        });
        let mut weight = 1.;
        let mut total = 0.;
        for (i, row) in rows.iter_mut().take(SLOTS).enumerate() {
            row.rank = Some(i + 1);
            row.weighted = row.pp * weight;
            total += row.weighted;
            weight *= DECAY;
        }
        self.gain = (total - self.initial).max(0.);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::Map;

    fn play(bid: u32, pp: f64) -> Play {
        Play {
            user_id: 77,
            ruleset_id: 0,
            passed: true,
            pp: Some(pp),
            beatmap: Map {
                id: bid,
                ..Default::default()
            },
            ..Default::default()
        }
    }

    #[test]
    fn cumulative_gain_reranks_from_original_and_does_not_stack_duplicate_replacements()
    -> Result<()> {
        let best = [play(5, 300.), play(7, 400.), play(3, 200.)];
        let mut p = Plan::new(&best, 77, 0, Some(1300.))?;
        assert_eq!(p.rows[0].choice, Choice::Existing(1));
        p.set(Choice::Existing(0), 450., true)?;
        p.set(Choice::Existing(0), 500., false)?;
        p.set(Choice::Existing(2), 475., true)?;
        let new = p.set(Choice::New, 425., false)?;
        assert_eq!(p.count(), 3);
        assert_eq!(p.row(new).unwrap().rank, Some(3));
        assert_eq!(p.rows[0].before, Some(2));
        let gain = 500. + 475. * 0.95 + 425. * 0.95_f64.powi(2) + 400. * 0.95_f64.powi(3)
            - (400. + 300. * 0.95 + 200. * 0.95_f64.powi(2));
        assert!((p.projected() - 1300. - gain).abs() < 1e-8);
        assert_eq!(best[0].pp, Some(300.));
        p.remove(Choice::Existing(0));
        assert_eq!(p.row(Choice::Existing(0)).unwrap().pp, 300.);
        p.undo();
        assert_eq!(p.count(), 3);
        p.clear();
        assert_eq!((p.gain, p.projected()), (0., 1300.));
        p.undo();
        assert!((p.gain - gain).abs() < 1e-8);
        Ok(())
    }

    #[test]
    fn target_hint_is_the_first_reachable_cent_and_does_not_edit_the_plan() -> Result<()> {
        for n in [1, 32, 100] {
            let best = (0..n)
                .map(|i| play(i + 1, 405.3 - 2.1 * f64::from(i)))
                .collect::<Vec<_>>();
            for account in [None, Some(9000.)] {
                for gap in [0.01, 0.12, 10., 200.7] {
                    for choice in [
                        Choice::New,
                        Choice::Extra(0),
                        Choice::Existing(0),
                        Choice::Existing(n as usize - 1),
                    ] {
                        let mut plan = Plan::new(&best, 77, 0, account)?;
                        plan.set(Choice::New, 220.3, false)?;
                        plan.set(Choice::Existing(0), 420., true)?;
                        let before = plan.projected();
                        let target = before + gap;
                        let required = plan.required_pp(choice, target).unwrap();
                        assert_eq!(plan.projected(), before);
                        assert_eq!(plan.history.len(), 2);
                        assert!(plan.required_pp(choice, before).is_none());
                        assert!(plan.required_pp(choice, f64::INFINITY).is_none());
                        assert!(plan.required_pp(choice, 10_000_000.).is_none());
                        plan.set(choice, required, false)?;
                        assert!(plan.projected() >= target);
                        plan.undo();
                        let lower = ((required * 100.).round() - 1.) / 100.;
                        if plan.set(choice, lower, false).is_ok() {
                            assert!(plan.projected() < target);
                        }
                    }
                }
            }
        }
        Ok(())
    }

    #[test]
    fn full_board_ties_leave_existing_scores_ahead_and_only_top_100_count() -> Result<()> {
        let plays = (1..=100)
            .map(|i| play(i, 201. - f64::from(i)))
            .collect::<Vec<_>>();
        let mut p = Plan::new(&plays, 77, 0, None)?;
        let weak = p.set(Choice::New, 101., false)?;
        assert_eq!(p.row(weak).unwrap().rank, None);
        assert_eq!(p.gain, 0.);
        let extra = p.set(Choice::New, 200., false)?;
        assert_eq!(p.row(extra).unwrap().rank, Some(2));
        assert_eq!(p.row(Choice::Existing(99)).unwrap().rank, None);
        let expected = crate::performance::practice::Best::new(&plays)
            .unwrap()
            .gain(999, 200.)
            .unwrap();
        assert!((p.gain - expected.1).abs() < 1e-8);
        assert_eq!(p.projected(), p.initial + p.gain);
        assert_eq!(p.rows.iter().filter(|row| row.weighted > 0.).count(), 100);
        Ok(())
    }

    #[test]
    fn refuses_mixed_accounts_modes_and_invalid_scores_and_bounds_undo() -> Result<()> {
        let best = [play(1, 100.)];
        assert!(Plan::new(&best, 2, 0, None).is_err());
        assert!(Plan::new(&best, 77, 3, None).is_err());
        assert!(Plan::new(&[play(1, 1.), play(1, 2.)], 77, 0, None).is_err());
        let mut p = Plan::new(&best, 77, 0, None)?;
        assert!(!p.valid_for(&[play(2, 100.)], 77, 0));
        for pp in [f64::NAN, f64::INFINITY, 0., 99., 100.] {
            assert!(p.set(Choice::Existing(0), pp, false).is_err());
        }
        assert!(!p.can_undo());
        for _ in 0..LIMIT {
            p.set(Choice::New, 120., false)?;
        }
        assert!(p.set(Choice::New, 130., false).is_err());
        p.set(Choice::Existing(0), 130., false).unwrap_err();
        p.set(Choice::Extra(0), 130., false)?;
        assert_eq!(p.history.len(), HISTORY);
        Ok(())
    }
}
