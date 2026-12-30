//! 手速测试。按键和采样在应用层处理，布局只读当前一轮与最近的成绩。
use super::*;

#[cfg(all(test, feature = "ui-tests"))]
mod tests;
use crate::tapping::DURATIONS;

fn diff_bpm(kps: f32) -> String {
    format!("{:.1}", kps * 15.)
        .trim_end_matches(".0")
        .to_string()
}
pub(super) fn key_label(key: &str) -> String {
    match key {
        "up" => "↑".into(),
        "down" => "↓".into(),
        "left" => "←".into(),
        "right" => "→".into(),
        "space" => "空格".into(),
        _ => key.to_ascii_uppercase(),
    }
}

fn percent(value: Option<f32>) -> String {
    value.map_or_else(|| "—".into(), |v| format!("{v:.1}%"))
}

impl Studio {
    fn speed_header(&self, cx: &Context<Self>) -> Div {
        let prefs = &self.library.tapping;
        let active = self.tap.running();
        let finished = self.tap.finished;
        let editing = self.tap.binding.is_some();
        row()
            .gap(px(11.))
            .flex_shrink_0()
            .child(icon(I::Keyboard, 24., PINK))
            .child(strong("手速测试", 22., INK))
            .child(space())
            .child(
                row()
                    .bg(rgb(PANEL))
                    .rounded(px(12.))
                    .gap(px(3.))
                    .p(px(4.))
                    .children(DURATIONS.into_iter().enumerate().map(|(i, sec)| {
                        let selected = sec == prefs.seconds;
                        button(("duration", i))
                            .w(px(65.))
                            .h(px(32.))
                            .child(motion::selection(selected, SOFT))
                            .child(strong(
                                format!("{sec} 秒"),
                                13.,
                                if selected { ACCENT } else { MUTED },
                            ))
                            .when(active, |el| {
                                el.cursor_default().opacity(if selected { 1. } else { 0.5 })
                            })
                            .when(!active, |el| {
                                el.on_click(cx.listener(move |s, _, w, cx| {
                                    w.focus(&s.focus, cx);
                                    if s.library.tapping.seconds != sec && !s.tap.running() {
                                        s.library.tapping.seconds = sec;
                                        s.tap.reset();
                                        s.speed_scroll.set_offset(Default::default());
                                        s.save(cx);
                                        cx.notify();
                                    }
                                }))
                            })
                            .test_support()
                    })),
            )
            .child(
                action(
                    "reset-taps",
                    if editing || active {
                        I::X
                    } else {
                        I::RotateCcw
                    },
                    if finished {
                        "再测一次"
                    } else if active || editing {
                        "取消"
                    } else {
                        "重置"
                    },
                    finished,
                )
                .w(px(106.))
                .h(px(37.))
                .when(!finished && !active && !editing, |v| {
                    v.opacity(0.5).cursor_default()
                })
                .on_click(cx.listener(|s, _, w, cx| {
                    w.focus(&s.focus, cx);
                    s.tap.reset();
                    s.speed_scroll.set_offset(Default::default());
                    cx.notify();
                }))
                .test_support(),
            )
    }

    fn keycap(&self, i: usize, small: bool, cx: &Context<Self>) -> impl IntoElement + use<> {
        let tap = &self.tap;
        let color = [ROSE, BLUE][i];
        let binding = tap.binding == Some(i);
        let on = tap.held[i] || binding;
        let key = key_label(&self.library.tapping.keys[i]);
        let side = if small { 43. } else { 54. };
        let has_taps = tap.total() != 0;
        let cap = row()
            .relative()
            .min_w(px(side))
            .h(px(side))
            .px(px(7.))
            .flex_shrink_0()
            .justify_center()
            .rounded(px(11.))
            .border_1()
            .border_color(rgb(color).opacity(0.53))
            .when(
                motion::enabled() && tap.running() && tap.counts[i] > 0 && !self.images.hidden,
                |el| el.child(motion::strike(tap.counts[i], color)),
            )
            .bg(if on {
                rgb(color)
            } else {
                rgb(color).opacity(0.11)
            })
            .child(strong(
                if binding { "…".into() } else { key },
                if small { 22. } else { 26. },
                if on { BG } else { color },
            ));
        row()
            .id(("bind-key", i))
            .flex_1()
            .min_w_0()
            .h(px(side + 24.))
            .px(px(12.))
            .gap(px(13.))
            .rounded(px(13.))
            .border_1()
            .border_color(if on { rgb(color) } else { rgb(LINE) })
            .bg(if on {
                rgb(color).opacity(0.16)
            } else {
                rgba(0x12131f87)
            })
            .child(motion::spring(
                "press",
                cap,
                if on { 1. } else { 0. },
                None,
                |el, t| el.top(px(3. * t)),
            ))
            .when(!has_taps, |r| {
                r.child(strong(
                    if binding {
                        "按下新键"
                    } else if i == 0 {
                        "按键 1"
                    } else {
                        "按键 2"
                    },
                    13.,
                    if binding { GOLD } else { MUTED },
                ))
                .child(space())
            })
            .when(has_taps, |r| {
                r.child(
                    col()
                        .gap(px(6.))
                        .min_w_0()
                        .flex_1()
                        .child(strong(
                            format!("{} 次", tap.counts[i]),
                            if small { 17. } else { 20. },
                            INK,
                        ))
                        .child(bar_track(
                            ("key-share", i),
                            tap.counts[i] as f32 / tap.total() as f32,
                            color,
                            4.,
                        )),
                )
            })
            .when(!tap.running(), |el| {
                el.cursor_pointer()
                    .hover(|s| s.border_color(rgb(color)))
                    .when(!binding, |el| el.child(icon(I::Pencil, 13., MUTED)))
                    .tooltip(|w, cx| Tooltip::new("更改测试按键").build(w, cx))
            })
            .on_click(cx.listener(move |s, _, w, cx| {
                w.focus(&s.focus, cx);
                if !s.tap.running() {
                    let bind = s.tap.binding != Some(i);
                    s.tap.reset();
                    s.tap.binding = bind.then_some(i);
                    cx.notify();
                }
            }))
            .test_support()
    }

    fn speed_gauge(
        &self,
        small: bool,
        window: &Window,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let tap = &self.tap;
        let prefs = &self.library.tapping;
        let active = tap.running();
        let (hint, accent, extra) = if tap.binding.is_some() {
            ("按下新的测试键".to_owned(), GOLD, "Esc 取消")
        } else if tap.finished {
            ("测试完成".into(), MINT, "Enter 再测")
        } else if active {
            ("正在测试".into(), ACCENT, "Esc 取消本轮")
        } else if !self.focus.is_focused(window) {
            ("点击此处恢复输入".into(), GOLD, "")
        } else {
            (
                format!(
                    "按 {} 或 {} 开始",
                    key_label(&prefs.keys[0]),
                    key_label(&prefs.keys[1])
                ),
                MINT,
                "点击键帽改键",
            )
        };
        let remaining = (prefs.seconds as f32 - tap.elapsed).max(0.);
        let rate = tap.rate();
        let dial = if small { 81. } else { 105. };
        let figure = |value: String, label: &str, color| {
            let font = if small { 36. } else { 47. };
            col()
                .flex_1()
                .min_w_0()
                .items_center()
                .child(strong(value, font, color).line_height(px(font * 1.18)))
                .child(text(label.to_owned(), 12., MUTED))
        };
        let countdown = col()
            .relative()
            .flex_shrink_0()
            .size(px(dial))
            .items_center()
            .justify_center()
            .rounded_full()
            .bg(rgba(0x10111b99))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded_full()
                    .border(px(3.))
                    .border_color(rgba(0xffffff18)),
            )
            .child(div().absolute().inset_0().child(charts::arc(
                if tap.finished {
                    1.
                } else {
                    remaining / prefs.seconds as f32
                },
                accent,
                f32::from(tap.running() && motion::enabled()),
            )))
            .when(tap.finished, |v| {
                v.child(motion::enter(
                    "round-finished",
                    div().child(icon(I::Check, 28., MINT)),
                    5.,
                    0,
                ))
                .child(text(format!("{} 秒", prefs.seconds), 11., MINT))
            })
            .when(!tap.finished, |v| {
                v.child(strong(
                    if active {
                        format!("{remaining:.1}")
                    } else {
                        prefs.seconds.to_string()
                    },
                    if small { 22. } else { 28. },
                    INK,
                ))
                .child(text(if active { "剩余秒数" } else { "秒" }, 11., MUTED))
            });
        panel()
            .id("tap-focus")
            .flex_1()
            .p(px(if small { 15. } else { 21. }))
            .justify_between()
            .bg(linear_gradient(
                128.,
                linear_color_stop(rgb(PANEL).blend(rgb(SOFT).opacity(0.69)), 0.),
                linear_color_stop(rgb(PANEL).blend(rgb(BLUE).opacity(0.06)), 0.86),
            ))
            .child(
                row()
                    .gap(px(8.))
                    .child(div().size(px(8.)).rounded_full().bg(rgb(accent)))
                    .child(strong(hint, 14., accent))
                    .child(space())
                    .child(text(extra, 12., MUTED)),
            )
            .child(
                row()
                    .gap(px(10.))
                    .child(figure(
                        format!("{rate:.2}"),
                        if tap.finished {
                            "平均 KPS"
                        } else {
                            "实时 KPS"
                        },
                        INK,
                    ))
                    .child(divider().h(px(50.)))
                    .child(figure(diff_bpm(rate), "BPM · 16 分音符", BLUE))
                    .child(countdown),
            )
            .child(
                row()
                    .gap(px(12.))
                    .child(self.keycap(0, small, cx))
                    .child(self.keycap(1, small, cx)),
            )
            .on_click(cx.listener(|s, _, w, cx| {
                w.focus(&s.focus, cx);
                cx.notify()
            }))
            .test_support()
    }

    fn speed_metrics(&self, small: bool) -> Div {
        let tap = &self.tap;
        let ratio =
            (tap.total() > 1).then(|| 100. * tap.switches as f32 / (tap.total() - 1) as f32);
        let metrics = [
            ("敲击次数", tap.total().to_string(), INK),
            ("峰值 KPS", tap.peak.to_string(), MINT),
            (
                "平均间隔 ms",
                tap.interval
                    .map_or_else(|| "—".into(), |x| format!("{x:.0}")),
                BLUE,
            ),
        ];
        let hint = "稳定度反映按键间隔有多均匀，敲击三次后开始计算。\n交替率是相邻两次使用不同按键的比例。";
        let values = metrics.into_iter().map(|(name, value, color)| {
            col()
                .flex_1()
                .gap(px(2.))
                .child(text(name, 12., MUTED))
                .child(strong(value, if small { 21. } else { 25. }, color))
        });
        let bars = [("稳定度", tap.stability, LILAC), ("交替率", ratio, BLUE)]
            .into_iter()
            .map(|(name, value, color)| {
                col()
                    .gap(px(5.))
                    .child(
                        row()
                            .child(text(name, 13., MUTED))
                            .child(space())
                            .child(strong(percent(value), 16., color)),
                    )
                    .child(bar_track(name, value.unwrap_or_default() / 100., color, 5.))
            });
        panel()
            .flex_1()
            .p(px(if small { 14. } else { 20. }))
            .justify_between()
            .child(
                row()
                    .child(caption(I::Activity, "本轮表现"))
                    .child(space())
                    .child(info_tip("speed-analysis-tip", hint)),
            )
            .child(row().gap(px(5.)).children(values))
            .child(rule())
            .children(bars)
    }

    fn speed_chart(&self, stability: bool, small: bool) -> impl IntoElement + use<> {
        let tap = &self.tap;
        let seconds = self.library.tapping.seconds;
        // 第一次采样发生在 100 ms。补齐起点坐标，最后一个样本才会落在准确的时间刻度上。
        let samples = seconds as usize * 10 + 1;
        let (id, label, color, summary, axis, chart) = if stability {
            let current = tap.stability_series.last().copied().flatten();
            (
                "stability-plot",
                "稳定度趋势",
                LILAC,
                format!("近 1 秒  {}", percent(current)),
                ["100%".to_owned(), "50%".into(), "0%".into()],
                charts::line_plot(
                    std::iter::once(None)
                        .chain(tap.stability_series.iter().copied())
                        .collect(),
                    samples,
                    100.,
                    LILAC,
                )
                .into_any_element(),
            )
        } else {
            let peak = tap.peak.max(10).next_multiple_of(2);
            (
                "speed-plot",
                "按键速度",
                MINT,
                format!("平均  {:.2} KPS", tap.average()),
                [peak.to_string(), (peak / 2).to_string(), "0".into()],
                charts::line_plot(
                    std::iter::once(0.)
                        .chain(tap.series.iter().copied())
                        .collect(),
                    samples,
                    peak as f32,
                    MINT,
                )
                .into_any_element(),
            )
        };
        panel()
            .id(id)
            .flex_1()
            .p(px(if small { 14. } else { 18. }))
            .gap(px(if small { 8. } else { 12. }))
            .child(
                row()
                    .h(px(22.))
                    .child(caption(
                        if stability { I::Activity } else { I::ChartLine },
                        label,
                    ))
                    .when(stability, |r| {
                        r.child(info_tip(
                            "speed-interval-tip",
                            "曲线按最近 1 秒的敲击计算。少于 3 次时保留空白。",
                        ))
                    })
                    .child(space())
                    .child(strong(summary, 12., color)),
            )
            .child(
                row()
                    .flex_1()
                    .min_h_0()
                    .gap(px(9.))
                    .child(
                        col().h_full().justify_between().w(px(32.)).children(
                            axis.into_iter()
                                .map(|label| text(label, 11., FAINT).text_right()),
                        ),
                    )
                    .child(div().flex_1().h_full().relative().child(chart).when(
                        tap.running(),
                        |el| {
                            el.child(
                                div()
                                    .absolute()
                                    .top_0()
                                    .bottom_0()
                                    .w(px(1.))
                                    .left(relative((tap.elapsed / seconds as f32).clamp(0., 1.)))
                                    .bg(rgb(color).opacity(0.54)),
                            )
                        },
                    )),
            )
            .child(row().pl(px(41.)).justify_between().children(
                (0..=4).map(|i| text(format!("{} s", seconds as f32 * i as f32 / 4.), 11., FAINT)),
            ))
            .test_support()
    }

    fn speed_history(&self, small: bool) -> Div {
        let prefs = &self.library.tapping;
        let records = prefs.history.iter().filter(|r| r.seconds == prefs.seconds);
        let best = records.clone().map(|r| r.kps()).reduce(f32::max);
        let head = row()
            .gap(px(10.))
            .child(caption(I::Trophy, "近期记录"))
            .child(text(format!("{} 秒", prefs.seconds), 12., MUTED))
            .child(space())
            .when_some(best, |r, best| {
                r.child(text("同档最佳", 12., MUTED))
                    .child(strong(format!("{best:.2} KPS"), 14., GOLD))
                    .child(info_tip(
                        "speed-history-tip",
                        "从最近 20 轮测试中选取相同时长的最高平均速度。",
                    ))
            });
        panel()
            .p(px(if small { 14. } else { 18. }))
            .gap(px(10.))
            .child(head)
            .when(best.is_none(), |v| {
                v.child(text("完成测试后，这里会显示同一时长的成绩。", 13., MUTED))
            })
            .when(best.is_some(), |v| {
                let cards = records
                    .take(if small { 4 } else { 6 })
                    .enumerate()
                    .map(|(i, r)| {
                        let latest = i == 0 && self.tap.finished;
                        col()
                            .flex_1()
                            .min_w_0()
                            .max_w(px(246.))
                            .px(px(13.))
                            .py(px(10.))
                            .rounded(px(10.))
                            .bg(rgb(if latest { SOFT } else { CARD }))
                            .gap(px(2.))
                            .child(text(r.date.clone(), 12., MUTED))
                            .child(strong(
                                format!("{:.2} KPS", r.kps()),
                                17.,
                                if latest { ACCENT } else { INK },
                            ))
                            .child(text(
                                format!("{} BPM  ·  {}", diff_bpm(r.kps()), percent(r.stability)),
                                12.,
                                MUTED,
                            ))
                    });
                v.child(row().gap(px(9.)).children(cards))
            })
    }

    pub(super) fn speed_view(
        &self,
        width: f32,
        height: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let small = width < 1100. || height < 815.;
        let inset = if small { 16. } else { 23. };
        let gap = if small { 12. } else { 17. };
        let scale = ((height - 702.) / 226.).clamp(0., 1.);
        let content = col()
            .gap(px(gap))
            .px(px(inset))
            .pb(px(inset))
            .flex_shrink_0()
            .child(
                row()
                    .items_stretch()
                    .gap(px(gap))
                    .h(px(231. + scale * 73.))
                    .child(
                        div()
                            .w(relative(0.58))
                            .flex_shrink_0()
                            .flex()
                            .child(self.speed_gauge(small, window, cx)),
                    )
                    .child(self.speed_metrics(small)),
            )
            .child(
                row()
                    .items_stretch()
                    .gap(px(gap))
                    .h(px(170. + scale * 54.))
                    .child(self.speed_chart(false, small))
                    .child(self.speed_chart(true, small)),
            )
            .child(self.speed_history(small));
        col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .child(
                div()
                    .flex_shrink_0()
                    .px(px(inset))
                    .pt(px(inset))
                    .pb(px(gap))
                    .child(self.speed_header(cx)),
            )
            .child(
                self.scroll_frame(
                    "speed-bar",
                    &self.speed_scroll,
                    col()
                        .id("speed-scroll")
                        .size_full()
                        .overflow_y_scroll()
                        .lock_scroll_axis()
                        .track_scroll(&self.speed_scroll)
                        .child(content),
                ),
            )
    }
}
