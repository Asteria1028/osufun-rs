//! PP 规划仅持有这一份 BP 的 PP 数值、顺序和临时操作。
//! 姓名、曲名和满连预测从详情页读取，不复制整份成绩，也不写入账号或持久化配置。
use super::*;
use crate::performance::planner::{Choice, Plan};

pub(crate) struct Planner {
    epoch: u64,
    visible: bool,
    pub plan: Plan,
    pub choice: Choice,
    pub amount: Entity<InputState>,
    pub goal: Entity<InputState>,
    pub required: Option<f64>,
    pub changes_only: bool,
    pub visible_rows: Vec<usize>,
    pub scroll: UniformListScrollHandle,
    pub form: ScrollHandle,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Fc {
    Request,
    Waiting,
    Retry,
    Ready(f64),
    NoGain,
}

fn input_pp(s: &str) -> Option<f64> {
    let s = s.trim();
    if s.len() > 16 || !s.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return None;
    }
    s.parse::<f64>().ok().filter(|&v| v > 0. && v.is_finite())
}

impl Planner {
    fn new(plan: Plan, epoch: u64, w: &mut Window, cx: &mut Context<Studio>) -> Self {
        let amount = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder("单曲 PP")
                .validate(|s, _| s.len() <= 16)
        });
        let goal = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder("目标 PP")
                .validate(|s, _| s.len() <= 16)
        });
        let target = (plan.baseline() / 100.).floor() * 100. + 100.;
        goal.update(cx, |v, cx| v.set_value(format!("{target:.0}"), w, cx));
        cx.subscribe_in(&goal, w, |s, _, event, w, cx| {
            if s.planner_open() {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    w.focus(&s.focus, cx);
                }
                if let Some(p) = s.planner.as_mut() {
                    p.update_target(cx);
                }
                cx.notify();
            }
        })
        .detach();
        cx.subscribe_in(&amount, w, |s, _, event, w, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) && s.planner_open() {
                s.apply_plan_input(w, cx);
            }
        })
        .detach();
        Self {
            epoch,
            visible: true,
            plan,
            choice: Choice::New,
            amount,
            goal,
            required: None,
            changes_only: false,
            visible_rows: Vec::new(),
            scroll: Default::default(),
            form: Default::default(),
        }
    }

    fn matches(&self, d: &Dashboard) -> bool {
        d.best_epoch == self.epoch
            && d.overview.as_ref().is_some_and(|o| {
                d.best
                    .as_ref()
                    .is_some_and(|b| self.plan.valid_for(b, o.user.id, d.mode))
            })
    }

    pub fn target(&self, cx: &App) -> Option<f64> {
        input_pp(&self.goal.read(cx).value()).filter(|v| *v <= 10_000_000.)
    }

    // 只在目标、选中行或模拟结果变化时反算，滚动和动效重绘不触发计算。
    fn update_target(&mut self, cx: &App) {
        self.required = self
            .target(cx)
            .and_then(|t| self.plan.required_pp(self.choice, t));
    }

    /// 改变计划后重建视图下标，不在滚动时重新排序。已有 BP 默认显示当前假设值。
    fn select(&mut self, choice: Choice, w: &mut Window, cx: &mut Context<Studio>) {
        let slot = self.plan.row(choice);
        self.choice = slot.map_or(Choice::New, |s| s.choice);
        self.form = Default::default();
        if self.plan.count() == 0 || slot.is_some_and(|s| !s.edited) {
            self.changes_only = false;
        }
        let value = slot
            .filter(|s| s.edited)
            .map(|s| format!("{:.2}", s.pp))
            .unwrap_or_default();
        self.amount.update(cx, |v, cx| v.set_value(value, w, cx));
        self.visible_rows.clear();
        self.visible_rows.extend(
            self.plan
                .rows
                .iter()
                .enumerate()
                .filter_map(|(i, s)| (!self.changes_only || s.edited).then_some(i)),
        );
        if let Some(row) = self
            .visible_rows
            .iter()
            .position(|&i| self.plan.rows[i].choice == self.choice)
        {
            self.scroll.scroll_to_item(row, ScrollStrategy::Center);
        }
        self.update_target(cx);
    }
}

impl Studio {
    pub(crate) fn planner_open(&self) -> bool {
        self.tab == Tab::Profile
            && self
                .planner
                .as_ref()
                .is_some_and(|p| p.visible && p.matches(&self.dashboard))
    }

    pub(crate) fn open_planner(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.tab != Tab::Profile {
            return;
        }
        let d = &self.dashboard;
        let (Some(info), Some(best)) = (&d.overview, &d.best) else {
            self.message("请先加载 BP 100", cx);
            return;
        };
        let chosen = d.selected.map_or(Choice::New, Choice::Existing);
        if self.planner.as_ref().is_none_or(|p| !p.matches(d)) {
            let account = info.user.statistics.as_ref().and_then(|s| s.pp);
            let plan = match Plan::new(best, info.user.id, d.mode, account) {
                Ok(plan) => plan,
                Err(e) => {
                    self.message(e.to_string(), cx);
                    return;
                }
            };
            self.planner = Some(Planner::new(plan, d.best_epoch, w, cx));
        }
        if let Some(p) = self.planner.as_mut() {
            p.visible = true;
            p.changes_only = false;
            p.select(chosen, w, cx);
        }
        w.focus(&self.focus, cx);
        cx.notify();
    }

    pub(crate) fn close_planner(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = self.planner.as_mut() {
            p.visible = false;
        }
        w.focus(&self.focus, cx);
        cx.notify();
    }

    pub(crate) fn choose_plan_row(
        &mut self,
        choice: Choice,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(p) = self.planner.as_mut() {
            p.select(choice, w, cx);
            p.amount.update(cx, |input, cx| input.focus(w, cx));
        }
        cx.notify();
    }

    pub(crate) fn switch_plan_rows(&mut self, only: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.planner.as_mut() else {
            return;
        };
        if p.changes_only == only {
            return;
        }
        p.changes_only = only;
        let choice = if only {
            p.plan
                .rows
                .iter()
                .find(|s| s.edited)
                .map_or(Choice::New, |s| s.choice)
        } else {
            p.choice
        };
        p.scroll = Default::default();
        p.select(choice, w, cx);
        w.focus(&self.focus, cx);
        cx.notify();
    }

    fn apply_plan(&mut self, pp: f64, fc: bool, w: &mut Window, cx: &mut Context<Self>) {
        if !self.planner_open() {
            return;
        }
        let Some(p) = self.planner.as_mut() else {
            return;
        };
        match p.plan.set(p.choice, pp, fc) {
            Ok(choice) => {
                p.select(choice, w, cx);
                w.focus(&self.focus, cx);
                cx.notify();
            }
            Err(e) => self.message(e.to_string(), cx),
        }
    }

    pub(crate) fn apply_plan_input(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = &self.planner else {
            return;
        };
        let Some(pp) = input_pp(&p.amount.read(cx).value()) else {
            return self.message("请填写有效的单曲 PP，例如 325.5", cx);
        };
        self.apply_plan(pp, false, w, cx);
    }

    pub(crate) fn fill_required_pp(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.planner.as_ref() else {
            return;
        };
        if let Some(pp) = p.required {
            p.amount.update(cx, |input, cx| {
                input.set_value(format!("{pp:.2}"), w, cx);
                input.focus(w, cx);
            });
            cx.notify();
        }
    }

    pub(crate) fn plan_fc(&self, index: usize) -> Fc {
        let d = &self.dashboard;
        if d.selected != Some(index) {
            return Fc::Request;
        }
        if let Some(a) = &d.analysis {
            let old = d
                .best
                .as_ref()
                .and_then(|v| v.get(index))
                .and_then(|p| p.pp);
            if a.fc.is_finite() && old.is_some_and(|pp| a.fc > pp) {
                Fc::Ready(a.fc)
            } else {
                Fc::NoGain
            }
        } else if d.chart_error.is_some() {
            Fc::Retry
        } else {
            Fc::Waiting
        }
    }

    /// 复用详情页已有的单局分析。若用户改选了其他 BP，只有主动点计算才会加载谱面；
    /// 计算完成后仍要再次点击导入，晚到的结果不能自动改写计划。
    pub(crate) fn apply_plan_fc(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.planner_open() {
            return;
        }
        let Some(Choice::Existing(index)) = self.planner.as_ref().map(|p| p.choice) else {
            return;
        };
        match self.plan_fc(index) {
            Fc::Ready(pp) => self.apply_plan(pp, true, w, cx),
            Fc::Request | Fc::Retry => {
                w.focus(&self.focus, cx);
                self.select_play(index, cx);
            }
            Fc::Waiting | Fc::NoGain => {}
        }
    }

    pub(crate) fn remove_plan_row(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.planner.as_mut() else {
            return;
        };
        let selected = p.choice;
        p.plan.remove(selected);
        let next = if p.changes_only {
            p.plan
                .rows
                .iter()
                .find(|r| r.edited)
                .map_or(Choice::New, |r| r.choice)
        } else if matches!(selected, Choice::Existing(_)) {
            selected
        } else {
            Choice::New
        };
        p.select(next, w, cx);
        w.focus(&self.focus, cx);
        cx.notify();
    }

    pub(crate) fn reset_plan(&mut self, undo: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.planner.as_mut() else {
            return;
        };
        if undo {
            p.plan.undo();
        } else {
            p.plan.clear();
        }
        let next = p
            .plan
            .rows
            .iter()
            .find(|r| r.edited)
            .map_or(Choice::New, |r| r.choice);
        p.select(next, w, cx);
        w.focus(&self.focus, cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn parses_positive_finite_pp_only() {
        assert_eq!(super::input_pp(" 350.25 "), Some(350.25));
        for bad in ["", "-5", "7E4", "NaN", "Infinity", "1..2", "0"] {
            assert!(super::input_pp(bad).is_none());
        }
    }
}
