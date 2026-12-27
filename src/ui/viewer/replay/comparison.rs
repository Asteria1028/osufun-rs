use super::*;
mod metrics;
mod segment;
use crate::lazer::replays::alternatives::Candidate;
use crate::preview::recording::{compare::Companion, judgement::Grade};

fn label(grade: Grade) -> &'static str {
    match grade {
        Grade::Great => "300",
        Grade::Ok => "100",
        Grade::Meh => "50",
        Grade::Miss => "Miss",
        Grade::Hit => "命中",
        Grade::Drop => "漏击",
    }
}

fn player_label(name: &str) -> String {
    if name.is_empty() {
        "本机玩家".into()
    } else {
        name.into()
    }
}

fn candidate(i: usize, c: &Candidate, cx: &Context<Playback>) -> impl IntoElement + use<> {
    let player = player_label(&c.player);
    let note = if c.best {
        "个人最佳"
    } else if !c.passed {
        "未通过"
    } else if c.same_player {
        "同一玩家"
    } else {
        "其他玩家"
    };
    let detail =
        c.pp.map_or_else(|| format!("{} 分", c.score), |pp| format!("{pp:.1} PP"));
    button(("compare-candidate", i))
        .h_auto()
        .flex_col()
        .items_stretch()
        .gap(px(4.))
        .p(px(9.))
        .bg(rgb(CARD))
        .child(
            row()
                .gap(px(6.))
                .child(strong(player, 13., INK).truncate().min_w_0())
                .child(space())
                .child(text(note, 11., if c.best { GOLD } else { MUTED })),
        )
        .child(
            row()
                .gap(px(5.))
                .child(strong(c.mods.clone(), 12., BLUE).min_w_0().truncate())
                .child(space())
                .child(text(
                    format!("{:.2}%    {}×    {detail}", c.accuracy * 100., c.max_combo),
                    12.,
                    INK,
                )),
        )
        .child(text(c.date.clone(), 11., FAINT))
        .on_click(cx.listener(move |s, _, w, cx| {
            w.focus(&s.focus, cx);
            s.choose_local(i, cx);
        }))
        .test_support()
}

impl Playback {
    fn difference_list(
        &self,
        other: &Companion,
        ms: f32,
        short: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let c = self.comparison.as_ref().unwrap();
        let count = other.differences.len();
        let current = c.latest(ms);
        let target = current.or((count > 0).then_some(0));
        let arrow = |id: &'static str, forward: bool| {
            let eligible = other.adjacent(ms, c.selected_at(ms), forward).is_some();
            let key = if forward { "k" } else { "j" };
            let hint = match (forward, self.replay_key_available(key, cx)) {
                (true, true) => "下一处差异  K",
                (false, true) => "上一处差异  J",
                (true, false) => "下一处差异",
                (false, false) => "上一处差异",
            };
            tool(id, if forward { I::ArrowRight } else { I::ArrowLeft }, hint)
                .size(px(28.))
                .bg(rgb(CARD))
                .opacity(if eligible { 1. } else { 0.4 })
                .when(eligible, |e| {
                    e.on_click(cx.listener(move |s, _, w, cx| {
                        w.focus(&s.focus, cx);
                        s.jump_difference(forward, cx);
                    }))
                })
                .test_support()
        };
        col()
            .flex_shrink_0()
            .gap(px(if short { 5. } else { 9. }))
            .child(
                row()
                    .gap(px(5.))
                    .child(strong("判定差异", 14., INK))
                    .child(info_tip(
                        "compare-differences",
                        "只比较两局都已判定的节点。点击时间轴上的蓝色标记可循环回看。",
                    ))
                    .child(text(
                        format!("{} / {count}", current.map_or(0, |i| i + 1)),
                        12.,
                        BLUE,
                    ))
                    .child(space())
                    .child(arrow("compare-prev", false))
                    .child(arrow("compare-next", true)),
            )
            .when_some(target, |r, i| {
                let d = other.differences[i];
                let ac = c.primary;
                let bc = c.color;
                r.child(
                    button("compare-loop")
                        .w_full()
                        .bg(rgb(CARD))
                        .px(px(9.))
                        .gap(px(5.))
                        .child(icon(I::Repeat, 14., MUTED))
                        .child(
                            text(
                                format!(
                                    "#{} {}  {}",
                                    d.object + 1,
                                    part_name(d.part),
                                    timestamp(d.ms)
                                ),
                                11.5,
                                INK,
                            )
                            .min_w_0()
                            .truncate(),
                        )
                        .child(space())
                        .child(strong(label(d.primary), 12., ac))
                        .child(text("·", 12., FAINT))
                        .child(strong(label(d.secondary), 12., bc))
                        .tooltip(|w, cx| Tooltip::new("循环回看这一处差异").build(w, cx))
                        .on_click(cx.listener(move |s, _, w, cx| {
                            w.focus(&s.focus, cx);
                            s.locate_difference(i, true, cx)
                        }))
                        .test_support(),
                )
            })
            .when_some(
                other.highlight.filter(|(a, b, n)| b - a >= 100. && *n > 1),
                |r, (_, _, n)| {
                    r.child(
                        button("compare-highlight")
                            .w_full()
                            .h(px(30.))
                            .bg(rgb(0x203647))
                            .child(icon(I::ChartSpline, 14., BLUE))
                            .child(text(format!("回看差异最集中的片段  ·  {n} 处"), 12., BLUE))
                            .on_click(cx.listener(|s, _, w, cx| {
                                w.focus(&s.focus, cx);
                                s.loop_differences(cx)
                            }))
                            .test_support(),
                    )
                },
            )
            .when(count == 0, |r| {
                r.child(text("共同游玩部分没有可对照的判定差异", 12., MUTED))
            })
    }

    fn ghost_controls(&self, cx: &mut Context<Self>) -> Div {
        let c = self.comparison.as_ref().unwrap();
        let palette = [0xff75a3, 0x67e4ff, 0x75e9b6, 0xffce68, 0xc7a7ff, 0xffffff];
        let colors = |main: bool| {
            let color = if main { c.primary } else { c.color };
            row()
                .gap(px(8.))
                .child(text(if main { "本局" } else { "对照" }, 12., MUTED).w(px(36.)))
                .children(palette.into_iter().enumerate().map(|(i, tint)| {
                    let selected = tint == color;
                    circle_button((if main { "cursor-a" } else { "cursor-b" }, i), 22.)
                        .bg(rgb(tint))
                        .when(selected, |b| b.child(icon(I::Check, 14., BG)))
                        .on_click(cx.listener(move |s, _, _, cx| {
                            let Some(c) = s.comparison.as_mut() else {
                                return;
                            };
                            let (active, other) = if main {
                                (&mut c.primary, &mut c.color)
                            } else {
                                (&mut c.color, &mut c.primary)
                            };
                            if *other == tint {
                                *other = *active
                            }
                            *active = tint;
                            cx.notify();
                        }))
                        .test_support()
                }))
        };
        let toggle = |id: &'static str, label: &'static str, on: bool, trail: bool| {
            button(id)
                .flex_1()
                .h(px(30.))
                .bg(rgb(if on { 0x203647 } else { CARD }))
                .child(icon(
                    if on { I::CircleCheck } else { I::Circle },
                    14.,
                    if on { BLUE } else { MUTED },
                ))
                .child(text(label, 12., if on { BLUE } else { MUTED }))
                .on_click(cx.listener(move |s, _, _, cx| {
                    if let Some(c) = s.comparison.as_mut() {
                        if trail {
                            c.trail = !c.trail
                        } else {
                            c.visible = !c.visible
                        }
                        cx.notify();
                    }
                }))
                .test_support()
        };
        col()
            .flex_shrink_0()
            .gap(px(7.))
            .child(
                row()
                    .gap(px(7.))
                    .child(toggle("compare-visible", "对照光标", c.visible, false))
                    .child(toggle("compare-trail", "对照拖尾", c.trail, true)),
            )
            .child(colors(true))
            .child(colors(false))
    }

    pub(super) fn comparison_panel(
        &self,
        track: &ReplayTrack,
        width: f32,
        short: bool,
        ms: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let c = self.comparison.as_ref().unwrap();
        let mut top = row()
            .mx(px(12.))
            .gap(px(5.))
            .flex_shrink_0()
            .child(icon(I::Layers, 16., BLUE))
            .child(strong(if c.race().is_some() { "失误淘汰" } else { "同步对比" }, 15., INK))
            .when(c.lanes().is_some(), |r| r.child(info_tip("input-compare-info", "两张时间图共用本局横轴，按键速度按各自的原局时间计算。\n两组数字的颜色对应本局和对照。点击时间可循环回看漏击差异。")))
            .when(c.race().is_some(), |r| r.child(info_tip("race-info", "首次 Miss、滑条漏点或提前结束时隐藏对应光标。\n分数、判定和视频导出只保留本局。")))
            .child(space());
        let mut body = col()
            .flex_shrink_0()
            .gap(px(if short { 9. } else { 14. }))
            .pl(px(12.))
            .pr(px(scroll::GUTTER))
            .pb(px(if c.lanes().is_some() { 0. } else { 8. }));
        if let Some(roster) = c.race() {
            let race = &roster.data;
            let alive = race.group.iter().filter(|p| p.active(ms)).count();
            top = top
                .child(strong(
                    format!("剩余 {alive} / {}", race.group.len()),
                    12.,
                    MINT,
                ))
                .child(
                    button("race-back")
                        .h(px(28.))
                        .px(px(9.))
                        .bg(rgb(CARD))
                        .child(text("重新选择", 12., BLUE))
                        .on_click(cx.listener(|s, _, _, cx| s.choose_again(cx)))
                        .test_support(),
                );
            body = body
                .when(race.skipped > 0, |r| {
                    r.child(text(
                        format!("已跳过 {} 局重复、不匹配或无法读取的录像", race.skipped),
                        12.,
                        GOLD,
                    ))
                })
                .children(race.group.iter().zip(&roster.rows).enumerate().map(
                    |(i, (runner, row_info))| {
                        let on = runner.active(ms);
                        let name = row_info.player.clone();
                        let result = row_info.result.clone();
                        button(("race-runner", i))
                            .h_auto()
                            .flex_col()
                            .items_stretch()
                            .bg(rgb(CARD))
                            .p(px(8.))
                            .gap(px(3.))
                            .child(
                                row()
                                    .gap(px(7.))
                                    .child(
                                        div()
                                            .size(px(9.))
                                            .rounded_full()
                                            .bg(rgb(runner.color))
                                            .flex_shrink_0(),
                                    )
                                    .child(
                                        strong(name.clone(), 13., runner.color)
                                            .flex_1()
                                            .min_w_0()
                                            .truncate(),
                                    )
                                    .child(
                                        text(
                                            if on { "在场" } else { "已离场" },
                                            12.,
                                            if on { MINT } else { FAINT },
                                        )
                                        .flex_shrink_0(),
                                    ),
                            )
                            .child(
                                row()
                                    .gap(px(5.))
                                    .child(
                                        text(result.clone(), 11.5, MUTED)
                                            .flex_1()
                                            .min_w_0()
                                            .truncate(),
                                    )
                                    .when(row_info.marker.is_some(), |r| {
                                        r.child(icon(I::Repeat, 12., BLUE))
                                    })
                                    .child(
                                        text(row_info.departure.clone(), 11.5, MUTED)
                                            .flex_shrink_0(),
                                    ),
                            )
                            .tooltip(move |w, cx| {
                                Tooltip::new(format!("{name}  ·  {result}")).build(w, cx)
                            })
                            .when(row_info.marker.is_none(), |b| b.cursor_default())
                            .when_some(row_info.marker, |b, i| {
                                b.on_click(cx.listener(move |s, _, w, cx| {
                                    w.focus(&s.focus, cx);
                                    s.locate_difference(i, true, cx);
                                }))
                            })
                            .test_support()
                    },
                ))
                .when(!race.moments.is_empty(), |b| {
                    b.child(text("点击带循环标记的玩家，回看离场片段", 11.5, MUTED))
                })
                .child(self.replay_rates(track.data.rate_at(ms), cx))
                .child(self.replay_loop(cx));
        } else if c.companion().is_some() || c.lanes().is_some() {
            if c.selected_range().is_some() {
                top = top.child(
                    button("compare-scope")
                        .h(px(28.))
                        .px(px(8.))
                        .bg(rgb(if c.cumulative { CARD } else { SOFT }))
                        .child(icon(I::Repeat, 14., ACCENT))
                        .child(strong(
                            if c.cumulative {
                                "看片段"
                            } else {
                                "看累计"
                            },
                            12.,
                            ACCENT,
                        ))
                        .tooltip(|w, cx| {
                            Tooltip::new("切换 A/B 片段和截至播放位置的累计数据").build(w, cx)
                        })
                        .on_click(cx.listener(|s, _, w, cx| {
                            w.focus(&s.focus, cx);
                            if let Some(c) = s.comparison.as_mut() {
                                c.cumulative = !c.cumulative;
                                cx.notify();
                            }
                        }))
                        .test_support(),
                );
            }
            top = top.child(
                button("compare-change")
                    .px(px(9.))
                    .h(px(28.))
                    .bg(rgb(CARD))
                    .child(strong("换一局", 12., BLUE))
                    .on_click(cx.listener(|s, _, w, cx| {
                        w.focus(&s.focus, cx);
                        s.choose_again(cx)
                    }))
                    .test_support(),
            );
            if let Some(pair) = c.lanes() {
                body = body.child(self.dual_metrics(track, pair, ms, short));
            } else if let Some(other) = c.companion() {
                body = body
                    .child(self.comparison_metrics(track, other, ms, short))
                    .when(track.data.is_lazer != other.data.is_lazer, |b| {
                        b.child(text("两局计分规则不同，分差仅供参考", 11.5, GOLD))
                    })
                    .child(self.difference_list(other, ms, short, cx))
                    .child(self.ghost_controls(cx))
                    .child(self.replay_rates(track.data.rate_at(ms), cx))
                    .child(self.replay_loop(cx));
            }
        } else {
            top = top.child(
                tool("compare-refresh", I::RefreshCw, "重新查找本机同图录像")
                    .on_click(cx.listener(|s, _, _, cx| s.load_candidates(cx)))
                    .test_support(),
            );
            body = body
                .child(
                    action("compare-file", I::FolderOpen, "选择另一局 .osr", true)
                        .on_click(cx.listener(|s, _, w, cx| {
                            w.focus(&s.focus, cx);
                            s.pick_companion(false, cx)
                        }))
                        .test_support(),
                )
                .when(track.lanes.is_none(), |b| {
                    b.child(
                        row()
                            .gap(px(7.))
                            .child(
                                button("race-files")
                                    .flex_1()
                                    .bg(rgb(CARD))
                                    .child(strong("多人观赏", 12., BLUE))
                                    .tooltip(|w, cx| {
                                        Tooltip::new("最多六局，失误淘汰").build(w, cx)
                                    })
                                    .on_click(cx.listener(|s, _, _, cx| s.pick_companion(true, cx)))
                                    .test_support(),
                            )
                            .when(!c.candidates.is_empty(), |r| {
                                r.child(
                                    button("race-local")
                                        .flex_1()
                                        .bg(rgb(CARD))
                                        .child(strong("本机淘汰赛", 12., MINT))
                                        .on_click(
                                            cx.listener(|s, _, _, cx| s.choose_local_group(cx)),
                                        )
                                        .test_support(),
                                )
                            }),
                    )
                })
                .child(text(
                    if track.lanes.is_none() {
                        "可拖入同版回放，最多六局。"
                    } else {
                        "拖入同玩法、同版谱面的 lazer 回放即可对照。"
                    },
                    12.,
                    MUTED,
                ));
            if let Some(message) = c.busy {
                body = body.child(loading(message).h(px(100.))).child(
                    button("compare-cancel")
                        .child("取消")
                        .bg(rgb(CARD))
                        .on_click(cx.listener(|s, _, _, cx| s.choose_again(cx)))
                        .test_support(),
                );
            } else {
                body = body
                    .when_some(c.error.clone(), |b, e| b.child(text(e, 12., GOLD)))
                    .child(rule())
                    .child(strong(
                        format!("本机同图回放  ·  {}", c.candidates.len()),
                        13.,
                        INK,
                    ))
                    .when(c.candidates.is_empty() && c.error.is_none(), |r| {
                        r.child(text("还没有找到这一版本的其他录像。", 12., MUTED))
                    })
                    .children(
                        c.candidates
                            .iter()
                            .enumerate()
                            .map(|(i, row)| candidate(i, row, cx)),
                    );
            }
        }
        col()
            .w(px(width))
            .flex_shrink_0()
            .min_h_0()
            .bg(rgb(PANEL))
            .py(px(9.))
            .gap(px(7.))
            .child(top)
            .child(
                self.scroll_frame(
                    "compare-bar",
                    &c.scroll,
                    col()
                        .id("compare-scroll")
                        .size_full()
                        .track_scroll(&c.scroll)
                        .overflow_y_scroll()
                        .lock_scroll_axis()
                        .child(body)
                        .test_support(),
                    cx,
                ),
            )
            .when_some(c.lanes(), |side, pair| {
                side.child(
                    col()
                        .id("input-compare-controls")
                        .flex_shrink_0()
                        .px(px(12.))
                        .gap(px(if short { 6. } else { 12. }))
                        .children(self.dual_navigation(pair.inputs.mode, pair, ms, short, cx))
                        .child(self.replay_rates(track.data.rate_at(ms), cx))
                        .child(self.replay_loop(cx))
                        .test_support(),
                )
            })
    }
}
