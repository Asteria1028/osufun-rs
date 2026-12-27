//! 操作对照只增加一条轨迹。共用谱面位置和横轴，速度与 KPS 按两局各自的时钟计算。
use super::*;
use crate::preview::recording::lanes::compare::{Pair, Stats};

struct Stream<'a> {
    input: &'a Arc<Inputs>,
    data: &'a Arc<Replay>,
    mods: &'a str,
    primary: bool,
    tint: u32,
}

impl Stream<'_> {
    fn chart(&self, axis: &Arc<Replay>, ms: f32, short: bool) -> Div {
        let data = self.data;
        let input = self.input;
        let started = ms >= data.first_ms;
        let active = started && ms <= data.last_ms;
        let second = data.advance(ms, -1000.);
        let mut held = 0u32;
        let mut kps = 0;
        for (i, lane) in input.lanes.iter().enumerate() {
            let (on, _, k) = lane.at(ms, second);
            if on && active {
                held |= 1 << i;
            }
            kps += k;
        }
        let stat = if !started {
            "未开始".into()
        } else if !active {
            "已结束".into()
        } else if input.mode == 2 {
            let end = data.frames().partition_point(|f| f.ms <= ms);
            let x = position(data.frames(), end, ms, false, max_gap(input, data));
            let label = if held > 0 { "冲刺" } else { "移动" };
            x.map_or_else(
                || "X —".to_string(),
                |(v, _)| format!("{label}  ·  X {v:.0}"),
            )
        } else if input.map_clock() {
            format!("按住 {}", held.count_ones())
        } else {
            format!("{kps} KPS  ·  按住 {}", held.count_ones())
        };
        let speed = if input.map_clock() {
            "谱面时钟".into()
        } else if input.estimated_rate {
            format!("约 {:.2}×", data.rate_at(ms))
        } else {
            format!("{:.2}×", data.rate_at(ms))
        };
        let title = if data.player.is_empty() {
            "本机玩家"
        } else {
            data.player.as_str()
        };
        let tag = if self.primary { "本局" } else { "对照" };
        let mut labels = col().w(px(44.)).flex_shrink_0();
        if input.mode == 2 {
            labels = labels
                .child(
                    strong("冲刺", 12., if held != 0 { MINT } else { MUTED })
                        .h(relative(lane_height(input)))
                        .flex()
                        .items_center(),
                )
                .child(
                    col()
                        .flex_1()
                        .min_h_0()
                        .justify_between()
                        .child(text("左", 11., BLUE))
                        .child(text("右", 11., BLUE)),
                );
        } else {
            // 双局各占半屏。轨道高度不足时左右交错排列编号，仍能看清每一列。
            let stagger = input.lanes.len() > if short { 9 } else { 12 };
            let label = if self.primary {
                "lane-num-a"
            } else {
                "lane-num-b"
            };
            labels = labels.children((0..input.lanes.len()).map(|i| {
                let on = held & (1 << i) != 0;
                let c = tone(input.mode, i, input.lanes.len());
                let number = if stagger {
                    strong((i + 1).to_string(), 10., if on { c } else { MUTED })
                        .line_height(px(11.))
                        .ml(px(if i % 2 == 0 { 0. } else { 17. }))
                } else {
                    strong(input.name(i), 11., if on { c } else { MUTED })
                };
                row()
                    .flex_1()
                    .min_h_0()
                    .justify_between()
                    .child(number.flex_shrink_0().id((label, i)).test_support())
                    .child(space())
                    .child(
                        div()
                            .w(px(5.))
                            .h(relative(0.75))
                            .rounded(px(2.))
                            .bg(rgb(c).opacity(if on { 1. } else { 0.17 })),
                    )
            }));
        }
        let id = if self.primary {
            "compare-input-a"
        } else {
            "compare-input-b"
        };
        let header = row()
            .gap(px(8.))
            .flex_shrink_0()
            .child(
                strong(tag, 12., self.tint)
                    .px(px(7.))
                    .py(px(3.))
                    .rounded(px(6.))
                    .bg(rgb(self.tint).opacity(0.13)),
            )
            .child(strong(title.to_owned(), 13., INK).min_w_0().truncate())
            .child(
                text(self.mods.to_owned(), 12., self.tint)
                    .max_w(px(98.))
                    .truncate(),
            )
            .child(text(speed, 12., MUTED).flex_shrink_0())
            .child(space())
            .child(strong(stat, 12., if active { MINT } else { FAINT }).flex_shrink_0());
        col().min_h_0().flex_1().gap(px(5.)).child(header).child(
            row()
                .gap(px(7.))
                .items_stretch()
                .min_h_0()
                .flex_1()
                .child(labels)
                .child(
                    div()
                        .id(id)
                        .flex_1()
                        .min_w_0()
                        .rounded(px(8.))
                        .overflow_hidden()
                        .child(intervals(
                            input.clone(),
                            data.clone(),
                            ms,
                            held,
                            Some(axis.clone()),
                        ))
                        .test_support(),
                ),
        )
    }
}

impl Playback {
    pub(super) fn dual_stage(&self, track: &ReplayTrack, pair: &Pair, ms: f32, short: bool) -> Div {
        let c = self.comparison.as_ref().unwrap();
        let first = Stream {
            input: track.lanes.as_ref().unwrap(),
            data: &track.data,
            mods: &track.mods_label,
            primary: true,
            tint: c.primary,
        };
        let second = Stream {
            input: &pair.inputs,
            data: &pair.data,
            mods: &pair.mods_label,
            primary: false,
            tint: c.color,
        };
        col()
            .min_h_0()
            .min_w_0()
            .flex_1()
            .p(px(if short { 10. } else { 15. }))
            .gap(px(if short { 7. } else { 12. }))
            .child(first.chart(&track.data, ms, short))
            .child(rule())
            .child(second.chart(&track.data, ms, short))
            .child(
                row()
                    .pl(px(51.))
                    .flex_shrink_0()
                    .justify_between()
                    .child(text("−2 秒", 12., FAINT))
                    .child(strong(timestamp(ms), 12., INK))
                    .child(text("+2 秒", 12., FAINT)),
            )
    }

    pub(in crate::ui::viewer::replay) fn dual_metrics(
        &self,
        track: &ReplayTrack,
        pair: &Pair,
        ms: f32,
        short: bool,
    ) -> Div {
        let c = self.comparison.as_ref().unwrap();
        let main = track.lanes.as_ref().unwrap();
        let segment = c.input_segment().filter(|_| !c.cumulative);
        let range = segment.map(|s| s.range);
        let scope = if range.is_some() { "片段" } else { "累计" };
        let read = match segment {
            Some(s) => s.stats,
            None => pair.progress(main, ms),
        };
        let limit = if let Some((a, b)) = range {
            if a < pair.start || b > pair.end {
                "仅共同区间"
            } else {
                ""
            }
        } else if ms > pair.end {
            "已到共同终点"
        } else {
            ""
        };
        let (left, right) = match range {
            Some((a, b)) if read.is_some() => (a.max(pair.start), b.min(pair.end)),
            None if read.is_some() => (pair.start, ms.min(pair.end)),
            _ => (pair.start, pair.end),
        };
        let summary = row()
            .gap(px(6.))
            .child(strong(scope, 13., MINT))
            .child(text(limit, 11., GOLD))
            .child(space())
            .child(
                text(
                    format!("{} – {}", timestamp(left), timestamp(right)),
                    11.,
                    MUTED,
                )
                .truncate(),
            );
        let cell = |value: String, color| {
            strong(value, 12., color)
                .flex_1()
                .min_w_0()
                .text_right()
                .truncate()
        };
        let line = |name: &'static str, a: String, b: String| {
            row()
                .gap(px(6.))
                .child(text(name, 12., MUTED).w(px(73.)))
                .child(cell(a, c.primary))
                .child(cell(b, c.color))
        };
        let mut body = col()
            .flex_shrink_0()
            .gap(px(if short { 2. } else { 6. }))
            .px(px(10.))
            .py(px(if short { 6. } else { 10. }))
            .rounded(px(10.))
            .bg(rgb(CARD))
            .child(summary);
        if let Some([a, b]) = read {
            let keys = if main.mode == 2 {
                "冲刺次数"
            } else {
                "按键次数"
            };
            body = body
                .child(line("共同区间", "本局".into(), "对照".into()))
                .child(rule())
                .child(line(keys, a.presses.to_string(), b.presses.to_string()));
            let [main_acc, other_acc] = pair.accuracies(main, [a, b]);
            if main_acc.is_some() || other_acc.is_some() {
                let percent =
                    |v: Option<f64>| v.map_or_else(|| "—".into(), |n| format!("{:.2}%", n * 100.));
                body = body.child(
                    line("准确率", percent(main_acc), percent(other_acc))
                        .id("compare-accuracy")
                        .test_support(),
                );
            }
            let number = |v: Option<u32>| v.map_or_else(|| "—".into(), |n| n.to_string());
            if a.drum_bonus.is_some() || b.drum_bonus.is_some() {
                for (i, label) in ["连打点", "大加分"].into_iter().enumerate() {
                    body = body.child(line(
                        label,
                        number(a.drum_bonus.map(|v| v[i])),
                        number(b.drum_bonus.map(|v| v[i])),
                    ));
                }
            }
            if a.bananas.is_some() || b.bananas.is_some() {
                body = body.child(
                    line("接住香蕉", number(a.bananas), number(b.bananas))
                        .id("compare-bananas")
                        .test_support(),
                );
            }
            if a.releases.is_some() || b.releases.is_some() {
                body = body.child(
                    line("长按断按", number(a.releases), number(b.releases))
                        .id("compare-releases")
                        .test_support(),
                );
            }
            let labels: &[(&str, usize)] = match main.mode {
                1 => &[("300", 1), ("150", 3), ("Miss", 5)],
                2 if pair.tiny => &[
                    ("水果", 1),
                    ("水滴", 3),
                    ("漏接", 5),
                    ("小水滴", 4),
                    ("漏小水滴", 2),
                ],
                2 => &[("水果", 1), ("水滴", 3), ("漏接", 5)],
                _ => &[
                    ("MAX", 0),
                    ("300", 1),
                    ("200", 2),
                    ("100", 3),
                    ("50", 4),
                    ("Miss", 5),
                ],
            };
            if a.counts.is_some() || b.counts.is_some() {
                let number = |s: Stats, i: usize| {
                    s.counts
                        .map_or_else(|| "—".to_string(), |counts| counts[i].to_string())
                };
                if short {
                    // 两列判定共用本局、对照色。固定列数避免播放期间计数变化引起按钮位移。
                    body = body.child(rule());
                    for chunk in labels.chunks(2) {
                        let mut cells = row().gap(px(7.));
                        for (column, &(name, i)) in chunk.iter().enumerate() {
                            if column == 1 {
                                cells = cells.child(divider().h(px(14.)));
                            }
                            cells = cells.child(
                                row()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(2.))
                                    .child(text(name, 11., MUTED).min_w(px(34.)))
                                    .child(cell(number(a, i), c.primary))
                                    .child(cell(number(b, i), c.color)),
                            );
                        }
                        if chunk.len() == 1 {
                            cells = cells.child(divider().h(px(14.))).child(space());
                        }
                        body = body.child(cells);
                    }
                } else {
                    body = body.children(
                        labels
                            .iter()
                            .map(|&(name, i)| line(name, number(a, i), number(b, i))),
                    );
                }
            }
            if range.is_some() && !limit.is_empty() {
                body = body.child(text("超出两局共同时间的部分未计入", 11., GOLD));
            }
            // 过程分数含累计准度，不能相减充当片段分。只在累计视图展示核对通过的读数。
            if range.is_none() {
                let [a, b] = [main.as_ref(), pair.inputs.as_ref()].map(|s| {
                    if let Some((combo, score)) = s.score_at(right) {
                        (Some(combo), Some(score))
                    } else {
                        (s.verified_combo(right), None)
                    }
                });
                if a.0.is_some() || b.0.is_some() {
                    body = body.child(rule()).child(
                        line("当前连击", number(a.0), number(b.0))
                            .id("compare-live-combo")
                            .test_support(),
                    );
                }
                if a.1.is_some() || b.1.is_some() {
                    body = body.child(
                        line(
                            "当前分数",
                            a.1.map_or_else(|| "—".into(), |n| grouped(n.into())),
                            b.1.map_or_else(|| "—".into(), |n| grouped(n.into())),
                        )
                        .id("compare-live-score")
                        .test_support(),
                    );
                }
            }
        } else {
            body = body.child(text(
                if range.is_some() {
                    "所选片段与两局共同时间没有交集"
                } else {
                    "尚未进入两局共同时间"
                },
                12.,
                MUTED,
            ));
        }
        let content = col()
            .gap(px(8.))
            .flex_shrink_0()
            .child(body.id("input-compare-stats").test_support());
        content.when(!pair.comparable, |r| {
            r.child(text(
                "两局判定或布局不同，只对比操作和可核对的统计。",
                12.,
                MUTED,
            ))
        })
    }

    /// 双局统计的高度随玩法、音符和可用计分信息变化。导航和循环不随统计滚出视口。
    pub(in crate::ui::viewer::replay) fn dual_navigation(
        &self,
        mode: u8,
        pair: &Pair,
        ms: f32,
        short: bool,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if !pair.comparable {
            return None;
        }
        let count = pair.differences.len();
        if count == 0 {
            return Some(
                row()
                    .gap(px(6.))
                    .child(icon(I::CircleCheck, 14., MINT))
                    .child(text("共同区间内没有漏击差异", 12., MUTED)),
            );
        }
        let c = self.comparison.as_ref()?;
        let jump = |forward: bool| {
            let (id, glyph, hint) = if forward {
                ("compare-next", I::ArrowRight, "下一处漏击差异")
            } else {
                ("compare-prev", I::ArrowLeft, "上一处漏击差异")
            };
            let enabled = pair.adjacent(ms, c.selected_at(ms), forward).is_some();
            tool(id, glyph, hint)
                .size(px(28.))
                .bg(rgb(CARD))
                .when(!enabled, |b| b.opacity(0.45).cursor_default())
                .when(enabled, |b| {
                    b.on_click(cx.listener(move |s, _, w, cx| {
                        w.focus(&s.focus, cx);
                        s.jump_difference(forward, cx)
                    }))
                })
                .test_support()
        };
        let which = c.latest(ms);
        let progress = which.map_or(0, |i| i + 1);
        let i = which.unwrap_or(0);
        let d = pair.differences[i];
        let who = if d.primary_missed { "本局" } else { "对照" };
        let label = match mode {
            1 if d.lane == 0 => format!("{who}  ·  鼓边"),
            1 => format!("{who}  ·  鼓面"),
            2 => format!("{who}  ·  漏接"),
            _ if d.lane != d.other_lane && d.primary_missed => {
                format!("本局漏 K{}  ·  对照 K{}", d.lane + 1, d.other_lane + 1)
            }
            _ if d.lane != d.other_lane => {
                format!("本局 K{}  ·  对照漏 K{}", d.lane + 1, d.other_lane + 1)
            }
            _ => format!("{who}  ·  K{}", d.lane + 1),
        };
        let hint = format!("循环回看漏击差异 {}/{}  ·  {label}", i + 1, count);
        let review = button("compare-loop")
            .h(px(33.))
            .min_w_0()
            .gap(px(5.))
            .px(px(8.))
            .bg(rgb(CARD))
            .when(short, |b| b.flex_1())
            .child(icon(I::Repeat, 14., BLUE))
            .child(strong(timestamp(d.ms), 12., INK).flex_shrink_0())
            .child(space())
            .child(
                text(
                    label,
                    12.,
                    if d.primary_missed { c.primary } else { c.color },
                )
                .min_w_0()
                .truncate(),
            )
            .tooltip(move |w, cx| Tooltip::new(hint.clone()).build(w, cx))
            .on_click(cx.listener(move |s, _, w, cx| {
                w.focus(&s.focus, cx);
                s.locate_difference(i, true, cx)
            }))
            .test_support();
        if short {
            return Some(
                row()
                    .gap(px(6.))
                    .child(jump(false))
                    .child(review)
                    .child(jump(true)),
            );
        }
        Some(
            col()
                .gap(px(7.))
                .child(
                    row()
                        .gap(px(7.))
                        .child(strong("漏击差异", 13., INK))
                        .child(text(format!("{progress} / {count}"), 12., BLUE))
                        .child(space())
                        .child(jump(false))
                        .child(jump(true)),
                )
                .child(review),
        )
    }
}
