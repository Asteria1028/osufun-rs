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
                            "查看原局"
                        } else {
                            "截至此处"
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
                .child(strong(format!("{points} 分"), size, INK))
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
            .child(strong(format!("{} 分", r.score), size, INK))
            .child(strong(format!("{}×", r.max_combo), 16., MINT)),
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
                    .py(px(5.))
                    .child(text(title, 11., color))
                    .child(strong(value.to_string(), 14., INK))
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
        ms: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let input = t.lanes.as_ref().unwrap();
        let data = &t.data;
        let map_clock = input.map_clock();
        let note = if input.input_only {
            let mut note = String::from(match input.mode {
                0 => "彩条表示按住，曲线显示光标位置。",
                1 => "彩条表示鼓面和鼓边的按住时段。",
                2 => "蓝线是移动路径，彩条表示冲刺。",
                _ => "彩条只显示录像里按过的键。",
            });
            if map_clock {
                note.push_str("\n原局变速未知，按谱面时间回放。");
            } else {
                note.push_str("\n补原谱后可对照谱面回看。");
            }
            note
        } else if map_clock {
            "原局变速未知，按谱面时间回放。仅展示原始操作和结算。".into()
        } else if input.mode == 2 && input.checked {
            let mut info = String::from("绿点表示接住的水果和水滴。");
            if input
                .bananas_between(f32::NEG_INFINITY, f32::INFINITY)
                .is_some_and(|v| !v.is_empty())
            {
                info.push_str("\n金点表示接住的香蕉，只加分，不影响连击和准确率。");
            }
            if !input.missed.is_empty() {
                info.push_str("\n红点为推算的 Miss，J / K 跳转。");
            }
            info
        } else if input.mode == 1 && input.checked && input.reference.is_none() {
            "连打点与大加分已核对。\n黄色是连打，紫色是转盘。".into()
        } else if input.checked {
            let mut info = format!(
                "{}{}吻合  ·  整局按下偏差 {}",
                if input.converted { "转谱" } else { "原谱" },
                if input.mode == 1 { "三档" } else { "六档" },
                input.mean.map_or("—".into(), |v| format!("{v:+.1} ms"))
            );
            if input.mode == 1 {
                if input.drums.has_sections() {
                    info.push_str("\n白线是鼓点，黄色连打，紫色转盘。");
                } else {
                    info.push_str("\n白线标记可用的左右鼓键。");
                }
            }
            if let Some(pct) = input.reference.as_ref().and_then(|r| r.coverage) {
                info.push_str(&format!("\n整局长按覆盖率 {pct:.1}%"));
            }
            if !input.missed.is_empty() {
                info.push_str("\n红色标记为推算的 Miss，J / K 跳转。");
            }
            info
        } else if input.mode == 3 && !input.borders.is_empty() {
            "黄色短线标出临界松键。判定数与原局不同，暂不显示过程分数和准确率。".into()
        } else if let Some(r) = &input.reference
            && let Some(coverage) = r.coverage
        {
            format!(
                "白框为原谱，彩条为操作。{} 个完整长按的按住覆盖率为 {coverage:.1}%，仅用于对照时长。",
                r.holds
            )
        } else if input.mode == 1 && !input.borders.is_empty() {
            "白线为原谱鼓点，黄色短线标出临界击打。\n判定数与原局不同，暂不显示过程分数和准确率。"
                .into()
        } else if input.mode == 1 && input.drums.has_sections() {
            "黄色是连打，紫色是转盘。区间内统计实际按键，未核对逐点判定。".into()
        } else if input.mode == 2 {
            "蓝线表示移动路径，彩条表示冲刺。当前只展示原始操作和结算。".into()
        } else if input.converted {
            "转谱记录 · 仅展示保存的操作和结算，未重建转谱判定。".into()
        } else {
            "横轴为原局时间。仅展示保存的操作和结算，未核对逐物件判定。".into()
        };
        col()
            .w(px(pane))
            .flex_shrink_0()
            .min_h_0()
            .bg(rgb(PANEL))
            .gap(px(if short { 8. } else { 15. }))
            .p(px(if short { 12. } else { 16. }))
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
            .child(text(note, 12., if input.checked { MINT } else { MUTED }))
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
                                format!("K{} 最多未按 {:.0} ms", lane + 1, gap),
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
            .child(space())
            .child(self.replay_rates(data.rate_at(ms), cx))
            .child(self.replay_loop(cx))
    }
}
