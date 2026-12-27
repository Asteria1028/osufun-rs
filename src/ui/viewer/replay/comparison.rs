use super::*;
mod segment;
use crate::lazer::replays::alternatives::Candidate;
use crate::preview::recording::{
    compare::Companion,
    judgement::{Grade, Part},
};

fn describe(part: Part) -> &'static str {
    match part {
        Part::Circle => "圆圈",
        Part::Head => "滑条头",
        Part::Slider => "滑条",
        Part::Tick => "滑条点",
        Part::Repeat(_) => "折返",
        Part::Tail => "滑条尾",
        Part::Spinner => "转盘",
    }
}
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

fn key_line(replay: &Replay, ms: f32, mods: &str, color: u32) -> Div {
    let active = (replay.first_ms..=replay.last_ms).contains(&ms);
    let sample = replay.sample(ms);
    let name = if replay.player.is_empty() {
        "未知玩家"
    } else {
        &replay.player
    };
    let extra = if !active {
        if ms < replay.first_ms {
            "未开始".into()
        } else {
            "已结束".into()
        }
    } else {
        format!("{}  ·  {:.2}×", mods, replay.rate_at(ms))
    };
    let cap = |label: &'static str, down: bool| {
        let on = active && down;
        strong(label, 12., if on { BG } else { color })
            .w(px(28.))
            .h(px(23.))
            .flex_shrink_0()
            .rounded(px(6.))
            .bg(rgb(color).opacity(if on { 1. } else { 0.085 }))
            .flex()
            .items_center()
            .justify_center()
    };
    row()
        .gap(px(5.))
        .flex_shrink_0()
        .child(
            div()
                .size(px(8.))
                .rounded_full()
                .bg(rgb(color))
                .flex_shrink_0(),
        )
        .child(
            strong(name.to_owned(), 13., color)
                .max_w(px(112.))
                .min_w_0()
                .truncate(),
        )
        .child(text(extra, 11., MUTED).flex_1().min_w_0().truncate())
        .child(cap("左", sample.left))
        .child(cap("右", sample.right))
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

struct Delta {
    name: &'static str,
    a: Option<f64>,
    b: Option<f64>,
    decimals: usize,
    unit: &'static str,
}
fn delta_row(value: Delta, a_color: u32, b_color: u32) -> Div {
    let Delta {
        name,
        a,
        b,
        decimals,
        unit,
    } = value;
    let diff = a.zip(b).map(|(x, y)| x - y);
    let format = |v: Option<f64>, signed: bool| {
        v.map_or_else(
            || "—".to_string(),
            |v| {
                if signed {
                    format!("{v:+.decimals$}{unit}")
                } else {
                    format!("{v:.decimals$}{unit}")
                }
            },
        )
    };
    let tint = match diff {
        Some(d) if d > 0.00001 => MINT,
        Some(d) if d < -0.00001 => CORAL,
        _ => MUTED,
    };
    let cell = |v: String, color: u32| {
        strong(v, 12., color)
            .flex_1()
            .min_w_0()
            .text_right()
            .truncate()
    };
    row()
        .gap(px(4.))
        .child(text(name, 11., MUTED).w(px(36.)))
        .child(cell(format(a, false), a_color))
        .child(cell(format(b, false), b_color))
        .child(cell(format(diff, true), tint))
}

impl Playback {
    fn comparison_metrics(
        &self,
        track: &ReplayTrack,
        other: &Companion,
        ms: f32,
        short: bool,
    ) -> Div {
        let c = self.comparison.as_ref().unwrap();
        let a = c.primary;
        let b = c.color;
        let card = col()
            .flex_shrink_0()
            .gap(px(if short { 4. } else { 7. }))
            .p(px(10.))
            .rounded(px(11.))
            .bg(rgb(CARD))
            .child(key_line(&track.data, ms, &track.mods_label, a))
            .child(key_line(&other.data, ms, &other.mods_label, b))
            .child(rule().my(px(2.)));
        if let Some(interval) = c.segment().filter(|_| !c.cumulative) {
            return card.child(segment::metrics(interval, a, b, short));
        }
        let t = ms.min(track.data.last_ms);
        let u = ms.min(other.data.last_ms);
        let left = track.judgements.at(t);
        let right = other.judgements.at(u);
        // 提前结束的一局停在末帧。缺少计分或 PP 样本时保持空值，不以 0 补齐。
        let rows = [
            Delta {
                name: "得分",
                a: track.score.at(t).map(|v| v as f64),
                b: other.score.at(u).map(|v| v as f64),
                decimals: 0,
                unit: "",
            },
            Delta {
                name: "准确率",
                a: Some(left.accuracy as f64 * 100.),
                b: Some(right.accuracy as f64 * 100.),
                decimals: 2,
                unit: "%",
            },
            Delta {
                name: "连击",
                a: Some(left.combo as f64),
                b: Some(right.combo as f64),
                decimals: 0,
                unit: "×",
            },
            Delta {
                name: "PP 估",
                a: other.primary_pp.at(t).map(f64::from),
                b: other.pp.at(u).map(f64::from),
                decimals: 1,
                unit: "",
            },
        ];
        let head = |v: &'static str, tint: u32| text(v, 11., tint).flex_1().text_right();
        card.child(
            row()
                .gap(px(4.))
                .child(div().w(px(36.)))
                .child(head("本局", a))
                .child(head("对照", b))
                .child(head("本局差值", MUTED)),
        )
        .children(rows.into_iter().map(|metric| delta_row(metric, a, b)))
    }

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
                                    describe(d.part),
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
            .when(c.race().is_some(), |r| r.child(info_tip("race-info", "首次 Miss、滑条漏点或提前结束时隐藏对应光标。\n分数、判定和视频导出只保留本局。")))
            .child(space());
        let mut body = col()
            .flex_shrink_0()
            .gap(px(if short { 9. } else { 14. }))
            .pl(px(12.))
            .pr(px(16.))
            .pb(px(8.));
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
                body = body
                    .child(self.dual_metrics(track, pair, ms, short, cx))
                    .child(self.replay_rates(track.data.rate_at(ms), cx))
                    .child(self.replay_loop(cx))
                    .child(text(
                        "两个时间图共用本局横轴。按键速度分别按原局时间换算。",
                        11.5,
                        MUTED,
                    ));
            } else if let Some(other) = c.companion() {
                body=body.child(self.comparison_metrics(track,other,ms,short))
                .child(self.difference_list(other,ms,short,cx))
                .child(self.ghost_controls(cx))
                .child(self.replay_rates(track.data.rate_at(ms),cx))
                .child(self.replay_loop(cx))
                .child(text("按谱面时间对齐。差值为本局减对照局。蓝色标记可循环回看，只比较两边都有判定的节点。",11.5,MUTED));
                if track.data.is_lazer != other.data.is_lazer {
                    body = body.child(text("两局计分规则不同，分数差异仅供参考。", 11.5, GOLD));
                }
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
    }
}
