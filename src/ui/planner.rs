//! BP 规划专页。保留原排名和原始 PP 方便核对；不把模拟成绩混进个人数据列表。
use super::*;
use crate::{
    performance::planner::{Choice, LIMIT, Slot},
    profile::Play,
    studio::planner::{Fc, Planner},
};
use std::ops::Range;

fn amount(label: &str, value: f64, sign: bool, color: u32, compact: bool) -> Div {
    let n = if sign {
        format!("+{value:.2}")
    } else {
        format!("{value:.2}")
    };
    col()
        .min_w_0()
        .flex_1()
        .gap(px(4.))
        .child(text(label.to_owned(), 12., MUTED).truncate())
        .child(strong(n, if compact { 19. } else { 24. }, color).truncate())
}

fn heading(choice: Choice, best: &[Play]) -> String {
    match choice {
        Choice::Existing(index) => {
            let play = &best[index];
            if play.beatmapset.title.is_empty() {
                format!("BID {}", play.beatmap.id)
            } else {
                play.beatmapset.title.clone()
            }
        }
        Choice::Extra(n) => format!("模拟成绩 {}", n + 1),
        Choice::New => "模拟新成绩".into(),
    }
}

fn description(slot: &Slot, best: &[Play]) -> String {
    if let Choice::Existing(i) = slot.choice {
        let play = &best[i];
        let source = if slot.fc {
            "满连预估"
        } else if slot.edited {
            "模拟提分"
        } else {
            ""
        };
        let mut line = if source.is_empty() {
            play.mods_text()
        } else {
            format!("{source}   ·   {}", play.mods_text())
        };
        if !play.beatmap.version.is_empty() {
            line.push_str("   ·   ");
            line.push_str(&play.beatmap.version);
        }
        line
    } else if slot.rank.is_none() {
        "未进入前 100 名".into()
    } else {
        "模拟新增成绩".into()
    }
}

impl Studio {
    pub(super) fn planner_page(&self, width: f32, height: f32, cx: &mut Context<Self>) -> Div {
        let (Some(p), Some(profile)) = (&self.planner, &self.dashboard.overview) else {
            return empty(I::CircleAlert, "无法打开目标规划", "请重新加载 BP 100。").flex_1();
        };
        let compact = width < 1020. || height < 675.;
        let plan = &p.plan;
        let gap = if compact { 9. } else { 14. };
        let header = row()
            .gap(px(9.))
            .flex_shrink_0()
            .child(
                button("planner-back")
                    .px(px(9.))
                    .bg(rgb(CARD))
                    .child(icon(I::ChevronLeft, 15., MUTED))
                    .child("返回成绩")
                    .on_click(cx.listener(|s, _, w, cx| s.close_planner(w, cx)))
                    .test_support(),
            )
            .child(divider())
            .child(icon(I::Crosshair, 20., PINK))
            .child(strong("PP 目标规划", if compact { 17. } else { 20. }, INK))
            .child(
                text(
                    format!(
                        "{}  ·  {}",
                        profile.user.username, MODES[plan.mode as usize]
                    ),
                    12.,
                    MUTED,
                )
                .min_w_0()
                .flex_1()
                .truncate(),
            )
            .child(
                action("planner-undo", I::RotateCcw, "撤销", false)
                    .when(!plan.can_undo(), |b| b.opacity(0.4))
                    .when(plan.can_undo(), |b| {
                        b.on_click(cx.listener(|s, _, w, cx| s.reset_plan(true, w, cx)))
                    })
                    .test_support(),
            )
            .child(
                action("planner-clear", I::Eraser, "清空方案", false)
                    .when(plan.count() == 0, |b| b.opacity(0.4))
                    .when(plan.count() > 0, |b| {
                        b.on_click(cx.listener(|s, _, w, cx| s.reset_plan(false, w, cx)))
                    })
                    .test_support(),
            );
        let summary = col()
            .rounded(px(15.))
            .bg(linear_gradient(
                145.,
                linear_color_stop(rgb(SOFT), 0.),
                linear_color_stop(rgb(0x25253e), 0.7),
            ))
            .flex_shrink_0()
            .p(px(if compact { 12. } else { 17. }))
            .gap(px(9.));
        let target = p.target(cx);
        let (gap_text, tint) = match target {
            None => ("请填写有效目标".to_owned(), GOLD),
            Some(t) if t <= plan.projected() => ("预计达标".to_owned(), MINT),
            Some(t) => (format!("还差 {:.2} PP", t - plan.projected()), GOLD),
        };
        let progress = target.map_or(0., |t| {
            if t <= plan.baseline() {
                1.
            } else {
                (plan.gain / (t - plan.baseline())).clamp(0., 1.) as f32
            }
        });
        let account = plan.account.is_some();
        let summary = summary
            .child(
                row()
                    .gap(px(gap))
                    .child(amount(
                        if account {
                            "当前账号 PP"
                        } else {
                            "当前加权 PP"
                        },
                        plan.baseline(),
                        false,
                        INK,
                        compact,
                    ))
                    .child(icon(I::ArrowRight, 18., MUTED))
                    .child(amount(
                        if account {
                            "预计账号 PP"
                        } else {
                            "预计加权 PP"
                        },
                        plan.projected(),
                        false,
                        ACCENT,
                        compact,
                    ))
                    .child(divider())
                    .child(amount("加权变化", plan.gain, true, MINT, compact))
                    .child(
                        col()
                            .w(px(if compact { 173. } else { 205. }))
                            .flex_shrink_0()
                            .gap(px(4.))
                            .child(
                                row()
                                    .gap(px(7.))
                                    .child(text(
                                        if account { "目标 PP" } else { "加权目标" },
                                        12.,
                                        INK,
                                    ))
                                    .child(div().min_w_0().flex_1().child(Input::new(&p.goal))),
                            )
                            .child(strong(gap_text, 12.5, tint).truncate()),
                    ),
            )
            .child(bar_track("planner-progress", progress, MINT, 5.));
        let info = if account {
            "模拟前 100 名的加权变化。方案仅在本次查看时保留，不影响实际成绩。"
        } else {
            "缺少账号总 PP，仅模拟当前列表的加权总和。方案仅在本次查看时保留。"
        };
        col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .gap(px(gap))
            .p(px(if compact { 12. } else { 18. }))
            .child(header)
            .child(motion::enter("plan-summary", summary, 6., 0))
            .child(
                row()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .items_stretch()
                    .gap(px(gap))
                    .child(self.plan_ranking(p, compact, cx))
                    .child(self.plan_editor(p, (width * 0.32).clamp(266., 360.), compact, cx)),
            )
            .child(
                row()
                    .gap(px(6.))
                    .flex_shrink_0()
                    .child(icon(I::Info, 13., FAINT))
                    .child(text(info, 11.5, MUTED).min_w_0().truncate())
                    .id("planner-weights")
                    .tooltip(|w, cx| {
                        Tooltip::new("每后移一名，权重乘以 0.95。未计入奖励 PP 和榜外成绩的变化。")
                            .build(w, cx)
                    }),
            )
    }

    fn plan_ranking(&self, p: &Planner, compact: bool, cx: &mut Context<Self>) -> Div {
        let count = p.plan.count();
        let list = uniform_list(
            "planner-rows",
            p.visible_rows.len(),
            cx.processor(move |s, range: Range<usize>, _, cx| {
                range.map(|i| s.plan_item(i, compact, cx)).collect()
            }),
        )
        .track_scroll(&p.scroll)
        .size_full();
        panel()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .child(
                row()
                    .h(px(45.))
                    .px(px(10.))
                    .gap(px(6.))
                    .flex_shrink_0()
                    .children(
                        [
                            (false, "全部排名".to_owned()),
                            (true, format!("计划项 {count}")),
                        ]
                        .into_iter()
                        .map(|(only, title)| {
                            let on = only == p.changes_only;
                            let enabled = !only || count > 0;
                            button(("planner-view", usize::from(only)))
                                .px(px(9.))
                                .h(px(29.))
                                .child(motion::selection(on, SOFT))
                                .child(strong(title, 12.5, if on { ACCENT } else { MUTED }))
                                .when(!enabled, |b| b.opacity(0.45))
                                .when(enabled, |b| {
                                    b.on_click(cx.listener(move |s, _, w, cx| {
                                        s.switch_plan_rows(only, w, cx)
                                    }))
                                })
                                .test_support()
                        }),
                    )
                    .child(space())
                    .child(text("单曲 PP", 11.5, MUTED))
                    .child(
                        text("加权 PP", 11.5, MUTED)
                            .w(px(if compact { 68. } else { 94. }))
                            .text_right(),
                    ),
            )
            .child(rule())
            .child(
                self.scroll_frame("planner-list-scroll", &p.scroll, list)
                    .flex_1()
                    .min_h_0(),
            )
    }

    fn plan_item(&self, index: usize, compact: bool, cx: &mut Context<Self>) -> Div {
        let row_box = div()
            .h(px(61.))
            .w_full()
            .py(px(3.))
            .pl(px(5.))
            .pr(px(scroll::GUTTER));
        let (Some(p), Some(best)) = (&self.planner, &self.dashboard.best) else {
            return row_box;
        };
        let Some(slot) = p.visible_rows.get(index).and_then(|&i| p.plan.rows.get(i)) else {
            return row_box;
        };
        let choice = slot.choice;
        let active = p.choice == choice;
        let tint = if slot.rank.is_none() {
            FAINT
        } else if slot.edited {
            MINT
        } else if active {
            ACCENT
        } else {
            INK
        };
        let rank = slot.rank.map_or_else(|| "榜外".into(), |n| format!("#{n}"));
        let old = match (slot.before, slot.rank) {
            (None, _) => "新增".into(),
            (Some(n), Some(now)) if n == now => String::new(),
            (Some(n), _) => format!("原 #{n}"),
        };
        let name = heading(choice, best);
        let subtitle = description(slot, best);
        let tip = format!("{name}\n{subtitle}");
        let before = match choice {
            Choice::Existing(i) if slot.edited => best[i].pp.map(|pp| format!("原 {pp:.2}")),
            _ => None,
        };
        row_box.child(
            button(("planner-row", index))
                .h(px(55.))
                .w_full()
                .px(px(9.))
                .gap(px(if compact { 6. } else { 11. }))
                .justify_start()
                .child(motion::selection(active, SOFT))
                .child(
                    col()
                        .w(px(50.))
                        .flex_shrink_0()
                        .child(strong(rank, 14., tint))
                        .when(!old.is_empty(), |c| c.child(text(old, 11., MUTED))),
                )
                .child(
                    col()
                        .flex_1()
                        .min_w_0()
                        .gap(px(3.))
                        .child(strong(name, 13., tint).truncate())
                        .child(
                            text(subtitle, 11.5, if slot.edited { ACCENT } else { MUTED })
                                .truncate(),
                        ),
                )
                .child(
                    col()
                        .items_end()
                        .w(px(82.))
                        .flex_shrink_0()
                        .child(strong(format!("{:.2}", slot.pp), 13., tint).truncate())
                        .when_some(before, |v, old| v.child(text(old, 11., FAINT).truncate())),
                )
                .child(
                    strong(
                        format!("{:.2}", slot.weighted),
                        12.5,
                        if slot.rank.is_some() { BLUE } else { FAINT },
                    )
                    .w(px(if compact { 68. } else { 94. }))
                    .flex_shrink_0()
                    .text_right()
                    .truncate(),
                )
                .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                .on_click(cx.listener(move |s, _, w, cx| s.choose_plan_row(choice, w, cx)))
                .test_support(),
        )
    }

    fn plan_editor(&self, p: &Planner, width: f32, compact: bool, cx: &mut Context<Self>) -> Div {
        let best = self.dashboard.best.as_deref().unwrap_or_default();
        let slot = p.plan.row(p.choice);
        let edited = slot.is_some_and(|s| s.edited);
        let previous = match p.choice {
            Choice::Existing(i) => Some((i, &best[i])),
            _ => None,
        };
        let capacity = edited || p.plan.count() < LIMIT;
        let name = heading(p.choice, best);
        let label = if edited {
            "更新模拟"
        } else if previous.is_some() {
            "模拟提分"
        } else {
            "加入模拟"
        };
        let subtitle = if let Some((_, play)) = previous {
            format!(
                "原 {:.2} PP   ·   {}   ·   {}",
                play.pp.unwrap_or_default(),
                play.mods_text(),
                play.beatmap.version
            )
        } else {
            "按尚未上榜的新难度计算".into()
        };
        let mut body =
            col()
                .gap(px(if compact { 8. } else { 12. }))
                .p(px(if compact { 12. } else { 16. }))
                .min_w_0()
                .child(
                    row()
                        .gap(px(7.))
                        .child(strong(format!("计划 {}/{LIMIT}", p.plan.count()), 13., INK))
                        .child(space())
                        .child(
                            action("planner-new", I::Plus, "模拟新成绩", false)
                                .px(px(9.))
                                .h(px(29.))
                                .when(p.plan.count() >= LIMIT, |b| b.opacity(0.4))
                                .when(p.plan.count() < LIMIT, |b| {
                                    b.on_click(cx.listener(|s, _, w, cx| {
                                        s.choose_plan_row(Choice::New, w, cx)
                                    }))
                                })
                                .test_support(),
                        ),
                )
                .child(rule())
                .child(
                    col()
                        .min_w_0()
                        .gap(px(3.))
                        .child(strong(name, 14., INK).truncate())
                        .child(text(subtitle, 11.5, MUTED).truncate()),
                )
                .child(
                    row()
                        .gap(px(7.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(Input::new(&p.amount).cleanable(true)),
                        )
                        .child(
                            action("planner-apply", I::Check, label, true)
                                .px(px(9.))
                                .when(!capacity, |b| b.opacity(0.4))
                                .when(capacity, |b| {
                                    b.on_click(cx.listener(|s, _, w, cx| s.apply_plan_input(w, cx)))
                                })
                                .test_support(),
                        ),
                );
        if let Some((i, _)) = previous {
            let (label, available) = match self.plan_fc(i) {
                Fc::Request => ("计算这局满连 PP".into(), true),
                Fc::Waiting => ("正在估算满连…".into(), false),
                Fc::Retry => ("重试估算满连 PP".into(), true),
                Fc::Ready(value) if slot.is_some_and(|s| s.fc && s.pp == value) => {
                    (format!("已采用满连预估  {value:.2} PP"), false)
                }
                Fc::Ready(value) => (format!("采用满连预估  {value:.2} PP"), true),
                Fc::NoGain => ("满连预估未超过原成绩".into(), false),
            };
            body = body.child(
                action("planner-fc", I::TrendingUp, label, false)
                    .px(px(6.))
                    .w_full()
                    .when(!available || !capacity, |b| b.opacity(0.48))
                    .when(available && capacity, |b| {
                        b.on_click(cx.listener(|s, _, w, cx| s.apply_plan_fc(w, cx)))
                    })
                    .test_support(),
            );
        }
        if edited {
            body = body.child(
                button("planner-remove")
                    .w_full()
                    .gap(px(5.))
                    .child(icon(I::Minus, 14., ACCENT))
                    .child(strong(
                        if previous.is_some() {
                            "撤回这项模拟"
                        } else {
                            "移除模拟成绩"
                        },
                        12.5,
                        ACCENT,
                    ))
                    .on_click(cx.listener(|s, _, w, cx| s.remove_plan_row(w, cx)))
                    .test_support(),
            );
        }
        if let Some(required) = p.required {
            let prompt = col()
                .gap(px(6.))
                .p(px(10.))
                .bg(rgb(CARD))
                .rounded(px(10.))
                .child(
                    row()
                        .gap(px(5.))
                        .child(icon(I::Crosshair, 14., MINT))
                        .child(text(
                            if previous.is_some() {
                                "本局达标所需 PP"
                            } else {
                                "新成绩达标所需 PP"
                            },
                            12.,
                            MUTED,
                        )),
                )
                .child(
                    row()
                        .gap(px(5.))
                        .child(
                            strong(format!("{required:.2}"), 20., MINT)
                                .min_w_0()
                                .truncate(),
                        )
                        .child(strong("PP", 12., MINT))
                        .child(space())
                        .child(
                            button("planner-fill")
                                .bg(rgb(RAISED))
                                .px(px(11.))
                                .h(px(28.))
                                .child("填入")
                                .tooltip(|w, cx| {
                                    Tooltip::new("只填入单曲 PP，确认模拟后才会加入方案")
                                        .build(w, cx)
                                })
                                .on_click(cx.listener(|s, _, w, cx| s.fill_required_pp(w, cx)))
                                .test_support(),
                        ),
                );
            body = body.child(motion::enter("target-score", prompt, 4., 0));
        } else if !capacity {
            body = body.child(text("方案已满，移除一项后可继续。", 12., GOLD));
        }
        panel()
            .w(px(width))
            .flex_shrink_0()
            .min_h_0()
            .overflow_hidden()
            .child(
                self.scroll_frame(
                    "planner-editor-scroll",
                    &p.form,
                    div()
                        .id("planner-editor")
                        .size_full()
                        .overflow_y_scroll()
                        .lock_scroll_axis()
                        .track_scroll(&p.form)
                        .child(body),
                )
                .flex_1()
                .min_h_0(),
            )
    }
}

#[cfg(all(test, feature = "ui-tests"))]
mod tests {
    use crate::{
        download::Library,
        performance::{Analysis, planner::Choice},
        profile::{self, Map, Play, Song, Source, Stats},
        studio::{Studio, Tab},
    };
    use gpui_kit::{AppContext, TestAppContext, base::Root, px, size, test::TestWindowExt};

    #[gpui_kit::test]
    fn planner_import_edit_and_undo_do_not_mutate_best_scores(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let tmp = tempfile::tempdir().unwrap();
        for (width, height) in [(930., 600.), (1420., 900.)] {
            let mut view = None;
            let handle = cx.open_window(size(px(width), px(height)), |w, cx| {
                let content = cx.new(|cx| {
                    let mut library = Library {
                        data_dir: Some(tmp.path().join("no-game")),
                        ..Default::default()
                    };
                    library.catalog.ignore_config = true;
                    library.settings.live = false;
                    library.settings.animations = false;
                    let mut s = Studio::from_library(w, cx, Ok(library), false);
                    s.library.settings.onboarded = true;
                    s.tab = Tab::Profile;
                    let best: Vec<Play> = [400., 300., 200.]
                        .into_iter()
                        .enumerate()
                        .map(|(i, pp)| Play {
                            user_id: 42,
                            id: i as u64 + 1,
                            passed: true,
                            pp: Some(pp),
                            beatmap: Map {
                                id: i as u32 + 1,
                                version: "Expert".repeat(30),
                                ..Default::default()
                            },
                            beatmapset: Song {
                                title: "Example".repeat(30),
                                ..Default::default()
                            },
                            ..Default::default()
                        })
                        .collect();
                    let mut overview = profile::compose("Test", Source::Local, None, &best);
                    overview.user.statistics = Some(Stats {
                        pp: Some(1300.),
                        ..Default::default()
                    });
                    s.dashboard.overview = Some(overview);
                    s.dashboard.best = Some(best);
                    s.dashboard.selected = Some(1);
                    s.dashboard.analysis = Some(Analysis {
                        pp: 300.,
                        fc: 500.,
                        ..Default::default()
                    });
                    s.open_planner(w, cx);
                    s
                });
                view = Some(content.clone());
                Root::new(content, w, cx)
            });
            let view = view.unwrap();
            cx.run_until_parked();
            cx.update_window(handle.into(), |_, w, cx| {
                w.render_frame(cx);
                for id in [
                    "planner-back",
                    "planner-clear",
                    "planner-apply",
                    "planner-new",
                    "planner-fc",
                    "planner-fill",
                ] {
                    let tile = w.find(id);
                    let bounds = tile.bounds();
                    assert!(
                        tile.visible()
                            && bounds.left() >= px(0.)
                            && bounds.right() <= px(width)
                            && bounds.bottom() <= px(height),
                        "{id} {width} {bounds:?}"
                    );
                }
                w.click("planner-fill", cx);
                let active = view.read(cx).planner.as_ref().unwrap();
                assert_eq!(active.plan.count(), 0);
                assert_eq!(
                    active.amount.read(cx).value().as_ref(),
                    format!("{:.2}", active.required.unwrap())
                );
                w.click("planner-fc", cx);
                let active = view.read(cx).planner.as_ref().unwrap();
                assert_eq!(active.plan.rows[0].choice, Choice::Existing(1));
                assert!(active.plan.rows[0].fc);
                assert_eq!(active.plan.count(), 1);
                w.click("planner-new", cx);
                let active = view.read(cx).planner.as_ref().unwrap();
                let field = active.amount.clone();
                let goal = active.goal.clone();
                field.update(cx, |input, cx| input.set_value("450", w, cx));
                goal.update(cx, |input, cx| input.set_value("2200", w, cx));
                w.click("planner-apply", cx);
                let active = view.read(cx).planner.as_ref().unwrap();
                assert_eq!(active.plan.rows[1].pp, 450.);
                assert_eq!(active.plan.count(), 2);
                assert_eq!(active.target(cx), Some(2200.));
                assert!(active.plan.projected() > 1300.);
                w.click(("planner-view", 1usize), cx);
                assert_eq!(
                    view.read(cx).planner.as_ref().unwrap().visible_rows.len(),
                    2
                );
                w.click("planner-clear", cx);
                assert_eq!(view.read(cx).planner.as_ref().unwrap().plan.gain, 0.);
                w.click("planner-undo", cx);
                assert_eq!(view.read(cx).planner.as_ref().unwrap().plan.count(), 2);
                let scores = view.read(cx).dashboard.best.as_ref().unwrap();
                assert_eq!(scores.len(), 3);
                assert_eq!(scores[1].pp, Some(300.));
                w.click("planner-back", cx);
                assert!(!view.read(cx).planner_open());
                view.update(cx, |s, cx| s.open_planner(w, cx));
                assert_eq!(view.read(cx).planner.as_ref().unwrap().plan.count(), 2);
                view.update(cx, |s, _| s.dashboard.mode = 2);
                assert!(!view.read(cx).planner_open());
                w.remove_window();
            })
            .unwrap();
        }
    }
}
