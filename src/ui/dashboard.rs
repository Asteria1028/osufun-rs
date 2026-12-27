//! 个人数据页仅负责页面状态和两栏布局。网络请求和选中成绩的生命周期由 studio::dashboard 管理。
mod header;
mod hero;
mod history;
mod metrics;
mod performance;

use super::{charts::line_plot, library::mode_icon, *};
use crate::{
    performance::Analysis,
    profile::{Overview, Play, Source},
};

fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut s = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i != 0 && (digits.len() - i).is_multiple_of(3) {
            s.push(',')
        }
        s.push(c);
    }
    s
}
fn grade(play: &Play) -> (&'static str, u32) {
    if !play.passed {
        return ("F", 0xf18083);
    }
    match play.rank.as_str() {
        "XH" | "SSH" => ("SS", 0xe0ecff),
        "SH" => ("S", 0xe0ecff),
        "X" | "SS" => ("SS", GOLD),
        "S" => ("S", GOLD),
        "A" => ("A", MINT),
        "B" => ("B", BLUE),
        "C" => ("C", LILAC),
        "D" => ("D", ACCENT),
        _ => ("—", MUTED),
    }
}
fn metric(name: &str, value: impl Into<SharedString>, color: u32, size: f32) -> Div {
    col()
        .gap(px(2.))
        .min_w_0()
        .flex_1()
        .child(text(name.to_string(), 12., MUTED))
        .child(strong(value, size, color).truncate())
}
fn source_badge(p: &Play) -> (&'static str, u32) {
    match (&p.local, p.id) {
        (None, _) => ("官网", BLUE),
        (Some(_), 0) => ("本机", LILAC),
        _ => ("本机", MINT),
    }
}

impl Studio {
    fn web_cover(&self, p: &Play) -> bool {
        self.dashboard.source != Source::Local && (p.local.is_none() || p.id > 0)
    }
    fn score_details(&self, p: &Play, small: bool, cx: &mut Context<Self>) -> Div {
        let d = &self.dashboard;
        let a = d.analysis.as_ref();
        let size = if small { 19. } else { 22. };
        let combo = match a {
            Some(a) if a.max_combo > 0 => format!("{} / {}", p.max_combo, a.max_combo),
            _ => format!("{}×", p.max_combo),
        };
        let scoreline = panel()
            .px(px(18.))
            .py(px(11.))
            .flex_row()
            .items_center()
            .gap(px(if small { 14. } else { 24. }))
            .child(metric("本局得分", grouped(p.total_score), INK, size))
            .child(divider().h(px(32.)))
            .child(metric(
                "准确率",
                format!("{:.2}%", p.accuracy * 100.),
                MINT,
                size,
            ))
            .child(divider().h(px(32.)))
            .child(metric(
                if a.is_some_and(|a| a.max_combo > 0) {
                    "连击 / 最大"
                } else {
                    "最高连击"
                },
                combo,
                INK,
                size,
            ))
            .when(
                p.ruleset_id <= 3 && p.local.as_ref().is_some_and(|l| l.has_replay()),
                |r| {
                    r.child(
                        action("watch-replay", I::Play, "观看回放", true)
                            .px(px(if small { 9. } else { 14. }))
                            .tooltip(|w, cx| {
                                Tooltip::new("读取本机原始回放和对应版本的谱面").build(w, cx)
                            })
                            .on_click(cx.listener(|s, _, w, cx| {
                                w.focus(&s.focus, cx);
                                s.watch_score(cx);
                            }))
                            .test_support(),
                    )
                },
            );
        let main = col()
            .flex_shrink_0()
            .gap(px(12.))
            .pr(px(16.))
            .pb(px(12.))
            .child(self.score_hero(p, a, small, cx))
            .child(scoreline)
            .child(
                row()
                    .gap(px(12.))
                    .items_stretch()
                    .child(self.performance_card(p, a, small, cx))
                    .child(self.judgments(p)),
            )
            .child(
                row()
                    .gap(px(12.))
                    .items_stretch()
                    .child(self.chart_card(p, a))
                    .child(self.plots_card(p, a)),
            );
        self.scroll_frame(
            "play-detail-bar",
            &d.detail,
            col()
                .id("play-detail")
                .size_full()
                .overflow_y_scroll()
                .lock_scroll_axis()
                .track_scroll(&d.detail)
                .child(motion::enter(
                    ("score", d.selected.unwrap_or(0)),
                    main,
                    7.,
                    0,
                )),
        )
    }

    pub(super) fn dashboard_view(&self, width: f32, height: f32, cx: &mut Context<Self>) -> Div {
        if let Some(cards) = self.cards.as_ref() {
            return self.card_page(cards, width, height, cx);
        }
        if self.planner_open() {
            return self.planner_page(width, height, cx);
        }
        let d = &self.dashboard;
        let small = width < 1140.;
        let pad = if small { 14. } else { 20. };
        // 页面和侧栏共享一行。允许页面收缩到剩余宽度，长曲名才能在成绩卡内部省略。
        let page = col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .gap(px(15.))
            .pl(px(pad))
            .pt(px(16.))
            .child(self.profile_toolbar(small, cx).mr(px(pad)));
        if d.pending && d.overview.is_none() {
            return page.child(loading("正在读取 osu! 个人资料与近期成绩…").flex_1());
        }
        if let Some(e) = &d.error {
            return page.child(self.profile_start(Some(e.as_str()), cx).mr(px(pad)));
        }
        let Some(info) = &d.overview else {
            return page.child(self.profile_start(None, cx).mr(px(pad)));
        };
        let left_width = (width * 0.264).clamp(262., 372.);
        let left = self.history_panel(info, left_width, height < 780. || small, cx);
        let right = if let Some(p) = d.current() {
            self.score_details(p, small, cx)
        } else {
            empty(
                I::ChartColumn,
                if d.passed_only {
                    "暂无通过的成绩"
                } else {
                    "还没有游玩记录"
                },
                if d.passed_only {
                    "取消「仅通过」可查看全部尝试。"
                } else if d.source == Source::Web || !self.library.settings.live {
                    "试试其他模式，或打开本机的回放文件。"
                } else {
                    "osu!lazer 保存新成绩后会自动更新。"
                },
            )
            .flex_1()
        };
        page.child(
            row()
                .min_h_0()
                .flex_1()
                .gap(px(pad))
                .items_stretch()
                .child(left)
                .child(right),
        )
    }
}
