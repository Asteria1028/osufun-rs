//! 侧栏区分录像保存的结算和当前进度，只展示有数据依据的读数。
use super::*;

fn summary(
    input: &Inputs,
    r: &Replay,
    short: bool,
    through: bool,
    ms: f32,
    cx: &mut Context<Playback>,
) -> Div {
    let verified = input.checked && !input.input_only;
    let partial = if through && verified {
        input.progress(ms)
    } else {
        None
    };
    let current = partial.is_some();
    let s = &r.recorded;
    let catch = crate::preview::recording::lanes::catch_statistics(r);
    let only_bonus = input.mode == 1 && verified && input.reference.is_none();
    let drum_bonus = if current {
        input.drums.through(ms)
    } else if r.is_lazer && (s.small_bonus != 0 || s.large_bonus != 0) {
        Some((s.small_bonus, s.large_bonus))
    } else {
        None
    };
    let [perfect, great, good, ok, meh, miss] = partial.map_or(
        [s.perfect, s.great, s.good, s.ok, s.meh, s.miss],
        |(counts, _)| counts,
    );
    let mut catch_marks;
    let marks: &[(&str, u32, u32)] = match input.mode {
        0 => &[
            ("300", great, BLUE),
            ("100", ok, MINT),
            ("50", meh, GOLD),
            ("Miss", miss, CORAL),
        ],
        1 if only_bonus && let Some((ticks, large)) = drum_bonus => {
            &[("连打点", ticks, GOLD), ("大加分", large, LILAC)]
        }
        1 if let Some((ticks, large)) = drum_bonus => &[
            ("300", great, BLUE),
            ("150", ok, MINT),
            ("Miss", miss, CORAL),
            ("连打点", ticks, GOLD),
            ("大加分", large, LILAC),
        ],
        1 => &[
            ("300", great, BLUE),
            ("150", ok, MINT),
            ("Miss", miss, CORAL),
        ],
        2 => {
            let (fruits, droplets, tiny, missed, tiny_missed) = if current {
                (great, ok, meh, miss, good)
            } else {
                (
                    catch.fruits,
                    catch.droplets,
                    catch.tiny,
                    catch.missed,
                    catch.tiny_missed,
                )
            };
            catch_marks = [
                ("水果", fruits, BLUE),
                ("水滴", droplets, MINT),
                ("漏接", missed, CORAL),
                ("小水滴", tiny, GOLD),
                ("小水滴漏接", tiny_missed, MUTED),
                ("", 0, GOLD),
            ];
            let mut len = if !current || input.tiny_verified() {
                5
            } else {
                3
            };
            // 原局可直接读总数。「截至此处」只使用能核对的落点，缺失时不显示零。
            let bananas = if current {
                input
                    .bananas_between(f32::NEG_INFINITY, ms)
                    .map(|v| v.len() as u32)
            } else {
                (r.is_lazer && r.has_statistics && s.large_bonus > 0).then_some(s.large_bonus)
            };
            if let Some(n) = bananas {
                catch_marks[len] = ("香蕉", n, GOLD);
                len += 1;
            }
            &catch_marks[..len]
        }
        _ => &[
            ("MAX", perfect, LILAC),
            ("300", great, BLUE),
            ("200", good, MINT),
            ("100", ok, GOLD),
            ("50", meh, 0xff9a6e),
            ("Miss", miss, CORAL),
        ],
    };
    let live_score = input.score_at(ms);
    let verified_combo = input.verified_combo(ms);
    let hint = match input.mode {
        3 if r.is_lazer && live_score.is_some() => {
            "分数与连击按操作帧更新。长按头尾分别判定，中途断按会清空连击。"
        }
        3 if live_score.is_some() => {
            "按谱面时刻统计判定。分数与连击按操作帧更新，长按刻度会加连击。"
        }
        1 if only_bonus => "这局只有连打或转盘。按击打时刻分别累计连打点和大加分。",
        1 if live_score.is_some() => {
            "分数和连击按击打时刻更新。双手强击、连打和转盘奖励只加分，不增加连击。"
        }
        1 if verified_combo.is_some() => {
            "当前连击已与原局最高连击核对。奖励分数无法确认，可切回原局结算查看总分。"
        }
        1 => "按鼓点时刻统计。奖励不计入判定总数，能核对时另列连打点和大加分。",
        2 if live_score.is_some() => {
            "水果和水滴影响连击。小水滴计入准确率，香蕉只加分，漏接这两种都不会断连。"
        }
        2 if verified_combo.is_some() => {
            "当前连击已核对。只计入水果和水滴，原局总分请切回结算查看。"
        }
        2 if input.tiny_verified() => "按接取时刻统计水果、水滴和小水滴。小水滴漏接不计入 Miss。",
        2 => "只统计当前时刻之前的水果与水滴，含漏接。小水滴仅显示在原局结算中。",
        _ => "按谱面时刻统计。长按只有一个判定时在尾部计入，分开判定时分别计入头尾。",
    };
    let title = row()
        .h(px(23.))
        .justify_between()
        .child(if current && input.partial {
            caption(I::ChartLine, "已游玩部分")
        } else if current {
            caption(I::ChartLine, "截至此处")
        } else {
            caption(I::Trophy, "原局结算")
        })
        .when_some(
            partial.and_then(|(counts, _)| input.accuracy(counts)),
            |row, acc| {
                row.child(
                    strong(format!("{:.2}%", acc * 100.), 13., MINT)
                        .id("input-accuracy")
                        .tooltip(|w, cx| {
                            Tooltip::new("按已到达的物件判定计算的累计准确率").build(w, cx)
                        })
                        .test_support(),
                )
            },
        )
        .when(verified, |row| {
            row.child(
                button("input-progress")
                    .h(px(23.))
                    .px(px(8.))
                    .bg(rgb(CARD))
                    .child(text(
                        if current {
                            "查看整局"
                        } else {
                            "实时判定"
                        },
                        12.,
                        ACCENT,
                    ))
                    .tooltip(move |w, cx| {
                        Tooltip::new(if current {
                            "切回已保存的整局成绩"
                        } else {
                            hint
                        })
                        .build(w, cx)
                    })
                    .on_click(cx.listener(|s, _, w, cx| {
                        w.focus(&s.focus, cx);
                        s.input_progress = !s.input_progress;
                        cx.notify();
                    }))
                    .test_support(),
            )
        });
    let size = if short { 17. } else { 20. };
    let score = row().justify_between();
    let score = match partial {
        Some((counts, total))
            if total > 0
                && let Some((combo, points)) = live_score =>
        {
            score
                .child(strong(format!("{} 分", grouped(points.into())), size, INK))
                .child(strong(format!("{combo}×"), 15., MINT))
                .child(
                    text(
                        format!("{} / {total}", counts.iter().sum::<u32>()),
                        12.,
                        MUTED,
                    )
                    .min_w_0()
                    .truncate(),
                )
        }
        Some((counts, total)) if let Some(combo) = verified_combo => score
            .child(strong(format!("{combo}×"), size, MINT))
            .child(text("当前连击", 12., MUTED))
            .child(
                text(
                    format!("{} / {total}", counts.iter().sum::<u32>()),
                    12.,
                    INK,
                )
                .min_w_0()
                .truncate(),
            ),
        Some(_) if only_bonus && let Some((ticks, large)) = drum_bonus => score
            .child(strong(
                format!(
                    "{} / {}",
                    ticks + large,
                    s.small_bonus.saturating_add(s.large_bonus)
                ),
                size,
                INK,
            ))
            .child(text("累计奖励", 12., MINT)),
        Some((counts, total)) => score
            .child(strong(
                format!("{} / {total}", counts.iter().sum::<u32>()),
                size,
                INK,
            ))
            .child(text(
                if input.mode == 2 && !input.tiny_verified() {
                    "水果与水滴"
                } else {
                    "累计判定"
                },
                12.,
                MINT,
            )),
        None => score
            .child(strong(format!("{} 分", grouped(r.score)), size, INK))
            .child(strong(
                format!("{}×", grouped(r.max_combo.into())),
                16.,
                MINT,
            )),
    };
    let mut content = col().flex_shrink_0().gap(px(6.)).child(title).child(score);
    for chunk in marks.chunks(if input.mode == 0 { 2 } else { 3 }) {
        content = content.child(row().gap(px(5.)).children(chunk.iter().map(
            |&(title, value, color)| {
                col()
                    .flex_1()
                    .min_w_0()
                    .bg(rgb(CARD))
                    .rounded(px(7.))
                    .px(px(8.))
                    .py(px(if short { 3. } else { 5. }))
                    .child(text(title, 11., color))
                    .child(
                        strong(
                            grouped(value.into()),
                            if value >= 100_000 { 12. } else { 14. },
                            INK,
                        )
                        .min_w_0()
                        .truncate(),
                    )
            },
        )))
    }
    content
}

impl Playback {
    pub(super) fn input_panel(
        &self,
        t: &ReplayTrack,
        pane: f32,
        short: bool,
        activity: bool,
        ms: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let input = t.lanes.as_ref().unwrap();
        let data = &t.data;
        col()
            .w(px(pane))
            .flex_shrink_0()
            .min_h_0()
            .bg(rgb(PANEL))
            .gap(px(if short { 6. } else { 14. }))
            .px(px(if short { 12. } else { 16. }))
            .py(px(if short { 10. } else { 16. }))
            .child(summary(input, data, short, self.input_progress, ms, cx))
            .when_some(
                input
                    .verified_combo(ms)
                    .filter(|_| !input.checked && !input.borders.is_empty()),
                |side, combo| {
                    side.child(
                        row()
                            .id("input-current-combo")
                            .justify_between()
                            .child(text("当前连击", 12., MUTED))
                            .child(strong(format!("{combo}×"), 15., MINT))
                            .test_support(),
                    )
                },
            )
            .child(legend(input))
            .children(self.input_misses(input, ms, short, cx))
            .when_some(
                input
                    .reference
                    .as_ref()
                    .filter(|_| !input.input_only)
                    .and_then(|r| r.largest),
                |r, (lane, at, gap)| {
                    r.child(
                        button("longest-gap")
                            .h(px(29.))
                            .bg(rgb(CARD))
                            .px(px(8.))
                            .child(icon(I::Repeat, 13., ACCENT))
                            .child(text(
                                format!("回看 K{} 长按 · 漏按 {:.0} ms", lane + 1, gap),
                                12.,
                                INK,
                            ))
                            .tooltip(|w, cx| {
                                Tooltip::new(
                                    "回看该长按的起始位置。此数值为整个长按未按住的总时长。",
                                )
                                .build(w, cx)
                            })
                            .on_click(cx.listener(move |s, _, w, cx| {
                                w.focus(&s.focus, cx);
                                s.player.review_at(at);
                                cx.notify()
                            }))
                            .test_support(),
                    )
                },
            )
            .child(
                col()
                    .flex_1()
                    .min_h_0()
                    .justify_center()
                    .when(activity, |r| {
                        r.child(self.input_activity(input, data.last_ms, ms, cx))
                    }),
            )
            .child(self.replay_rates(data.rate_at(ms), cx))
            .child(self.replay_loop(cx))
    }
}

// 只在悬停时拼接说明，播放期间保留固定高度的一行状态。
fn legend(input: &Arc<Inputs>) -> impl IntoElement + use<> {
    let (status, color) = if input.input_only {
        ("未匹配谱面", GOLD)
    } else if input.map_clock() {
        ("按谱面时间播放", GOLD)
    } else if !input.borders.is_empty() {
        ("部分判定无法核对", GOLD)
    } else if !input.checked {
        ("仅显示操作和结算", MUTED)
    } else if input.mode == 1 && input.reference.is_none() {
        ("奖励次数已核对", MINT)
    } else if input.converted {
        ("转谱判定数吻合", MINT)
    } else {
        ("判定数吻合", MINT)
    };
    let source = Arc::downgrade(input);
    row()
        .id("input-legend")
        .h(px(22.))
        .gap(px(5.))
        .flex_shrink_0()
        .child(icon(I::Info, 14., color))
        .child(text(status, 12., color))
        .child(space())
        .when_some(input.mean.filter(|_| input.checked), |r, mean| {
            let offset = if mean.abs() < 0.05 {
                "0.0".into()
            } else {
                format!("{mean:+.1}")
            };
            r.child(
                text(format!("平均偏差 {offset} ms"), 12., MUTED)
                    .min_w_0()
                    .truncate(),
            )
        })
        .tooltip(move |w, cx| {
            let Some(input) = source.upgrade() else {
                return Tooltip::new(status).build(w, cx);
            };
            Tooltip::new(input_hint(&input)).build(w, cx)
        })
        .test_support()
}

fn input_hint(input: &Inputs) -> String {
    if input.map_clock() {
        return "录像未保存原局变速，横轴使用谱面时间。仅展示原始操作和结算。".into();
    }
    let mut note = String::from(match input.mode {
        0 => "彩条表示按住，曲线表示光标位置。",
        1 if input.checked && input.reference.is_none() => {
            "黄色表示连打，紫色表示转盘。已核对连打点和大加分。"
        }
        1 if input.input_only => "彩条表示鼓面和鼓边的按住时段。",
        1 if input.drums.has_sections() => "白线表示鼓点，黄色表示连打，紫色表示转盘。",
        1 => "白线表示谱面鼓点，彩条表示实际按键。",
        2 if input.checked => {
            "蓝线表示移动，彩条表示冲刺。绿点表示接住的水果和水滴，金点表示接住的香蕉。"
        }
        2 => "蓝线表示移动路径，彩条表示冲刺。",
        _ if input.reference.is_some() && !input.input_only => {
            "白框表示谱面音符，彩条表示实际按键。"
        }
        _ => "彩条表示录像里的按键时段。",
    });
    if input.input_only {
        note.push_str("\n补充游玩时的原谱后，可对照物件回看。");
    } else if !input.borders.is_empty() {
        note.push_str(if input.mode == 3 {
            "\n黄色短线表示临界松键。"
        } else {
            "\n黄色短线表示临界击打。"
        });
        note.push_str("判定数与原局不同，暂不显示过程分数和准确率。");
    } else if input.checked {
        if !input.missed.is_empty() {
            note.push_str("\n红色标记表示推算的失误位置。");
        }
        if input.mean.is_some() {
            note.push_str("\n平均偏差按整局的有效按键计算，负值为提前，正值为延后。");
        }
    } else {
        note.push_str("\n未能核对逐物件判定，只展示原始操作与结算。");
    }
    if let Some(r) = input.reference.as_ref().filter(|_| !input.input_only)
        && let Some(pct) = r.coverage
    {
        use std::fmt::Write;
        let _ = write!(
            note,
            "\n{} 个完整长按的按住覆盖率为 {pct:.1}%，仅供对照时长。",
            r.holds
        );
    }
    note
}

impl Playback {
    fn input_misses(
        &self,
        input: &Inputs,
        ms: f32,
        short: bool,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if !input.checked || input.input_only {
            return None;
        }
        let group = input.miss_group(ms)?;
        let at = group.at;
        let label = match (input.mode, group.events) {
            (1, [(_, 0)]) => "漏击鼓边".into(),
            (1, [_]) => "漏击鼓面".into(),
            (2, [_]) => "漏接".into(),
            (2, events) => format!("漏接 {} 个", events.len()),
            (3, [(_, key)]) => format!("漏 K{}", u16::from(*key) + 1),
            (3, [(_, a), (_, b)]) if a != b => {
                format!("漏 K{}、K{}", u16::from(*a) + 1, u16::from(*b) + 1)
            }
            (_, events) => format!("{} 次漏击", events.len()),
        };
        let arrow = |forward: bool, target: Option<f32>| {
            let (id, glyph, hint) = if forward {
                (
                    "input-miss-next",
                    I::ChevronRight,
                    if self.replay_key_available("k", cx) {
                        "下一处失误  K"
                    } else {
                        "下一处失误"
                    },
                )
            } else {
                (
                    "input-miss-prev",
                    I::ChevronLeft,
                    if self.replay_key_available("j", cx) {
                        "上一处失误  J"
                    } else {
                        "上一处失误"
                    },
                )
            };
            tool(id, glyph, hint)
                .size(px(29.))
                .bg(rgb(CARD))
                .when(target.is_none(), |b| b.opacity(0.4).cursor_default())
                .when_some(target, |b, t| {
                    b.on_click(cx.listener(move |s, _, w, cx| {
                        w.focus(&s.focus, cx);
                        s.inspect_ms(t, cx);
                    }))
                })
                .test_support()
        };
        let hint = format!(
            "暂停并定位到 {} · {label}。红色标记表示推算的位置。",
            timestamp(at)
        );
        let focus = button("input-miss-locate")
            .h(px(30.))
            .flex_1()
            .min_w_0()
            .gap(px(6.))
            .bg(rgb(if at == ms { SOFT } else { CARD }))
            .child(strong(timestamp(at), 12., INK))
            .child(text(label, 12., CORAL).min_w_0().truncate())
            .tooltip(move |w, cx| Tooltip::new(hint.clone()).build(w, cx))
            .on_click(cx.listener(move |s, _, w, cx| {
                w.focus(&s.focus, cx);
                s.inspect_ms(at, cx);
            }))
            .test_support();
        let repeat = tool(
            "input-miss-loop",
            I::Repeat,
            "从这处失误前 3 秒开始循环回看",
        )
        .size(px(30.))
        .bg(rgb(CARD))
        .text_color(rgb(MINT))
        .on_click(cx.listener(move |s, _, w, cx| {
            w.focus(&s.focus, cx);
            s.scrub = None;
            s.player.review_at(at);
            cx.notify()
        }))
        .test_support();
        Some(
            col()
                .flex_shrink_0()
                .gap(px(7.))
                .when(!short, |col| {
                    col.child(
                        row()
                            .justify_between()
                            .child(caption(I::Crosshair, "失误定位"))
                            .child(text(
                                format!("{} / {}", group.through, input.missed.len()),
                                12.,
                                MUTED,
                            )),
                    )
                })
                .child(
                    row()
                        .gap(px(5.))
                        .child(arrow(false, group.previous))
                        .child(focus)
                        .child(repeat)
                        .child(arrow(true, group.next)),
                ),
        )
    }
}
