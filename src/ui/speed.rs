use super::*;
use crate::tapping::DURATIONS;

pub(super) fn line_plot(values: Vec<f32>, samples: usize, max: f32, hex: u32) -> impl IntoElement {
    plot(values.into_iter().map(Some).collect(), samples, max, hex)
}

fn plot(values: Vec<Option<f32>>, samples: usize, max: f32, hex: u32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, win, _| {
            let pos = |x: f32, y: f32| {
                bounds.origin + point(bounds.size.width * x, bounds.size.height * y)
            };
            for i in 0..=4 {
                let mut rule = PathBuilder::stroke(px(1.));
                let y = i as f32 / 4.;
                rule.move_to(pos(0., y));
                rule.line_to(pos(1., y));
                if let Ok(path) = rule.build() {
                    win.paint_path(path, rgba(0xffffff12));
                }
            }
            let mut start = 0;
            for run in values.split(Option::is_none) {
                if run.is_empty() {
                    start += 1;
                    continue;
                }
                let x = |i: usize| i as f32 / samples.saturating_sub(1).max(1) as f32;
                let points =
                    run.iter().flatten().enumerate().map(|(i, &value)| {
                        pos(x(start + i), 1. - (value / max.max(1.)).clamp(0., 1.))
                    });
                let mut fill = PathBuilder::fill();
                let mut stroke = PathBuilder::stroke(px(2.5));
                let mut last = None;
                for pt in points {
                    if last.is_none() {
                        fill.move_to(point(pt.x, bounds.bottom()));
                        stroke.move_to(pt);
                    } else {
                        stroke.line_to(pt);
                    }
                    fill.line_to(pt);
                    last = Some(pt);
                }
                if let Some(p) = last {
                    if run.len() == 1 {
                        stroke.line_to(point(p.x + px(1.), p.y))
                    }
                    fill.line_to(point(p.x, bounds.bottom()));
                    fill.close();
                    if let Ok(path) = fill.build() {
                        win.paint_path(
                            path,
                            linear_gradient(
                                180.,
                                linear_color_stop(rgba((hex << 8) | 0x52), 0.),
                                linear_color_stop(rgba((hex << 8) | 0x06), 1.),
                            ),
                        )
                    }
                    if let Ok(path) = stroke.build() {
                        win.paint_path(path, rgb(hex))
                    }
                }
                start += run.len() + 1;
            }
        },
    )
    .size_full()
}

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

fn measure(label: &str, value: String, unit: &str, color: u32) -> Div {
    col()
        .flex_1()
        .min_w_0()
        .gap(px(2.))
        .child(text(label.to_owned(), 12.5, MUTED))
        .child(
            row()
                .gap(px(5.))
                .items_baseline()
                .child(strong(value, 23., color))
                .child(text(unit.to_owned(), 12., MUTED)),
        )
}

impl Studio {
    fn keycap(&self, i: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let tap = &self.tap;
        let color = [PINK, BLUE][i];
        let on = tap.held[i] || tap.binding == Some(i);
        let key = key_label(&self.library.tapping.keys[i]);
        col()
            .id(("bind-key", i))
            .flex_1()
            .h(px(96.))
            .relative()
            .rounded(px(15.))
            .border_1()
            .border_color(if on { rgb(color) } else { rgb(LINE) })
            .bg(if on {
                rgba((color << 8) | 0x42)
            } else {
                rgb(CARD)
            })
            .overflow_hidden()
            .when(!tap.running(), |el| {
                el.cursor_pointer().hover(|s| s.border_color(rgb(color)))
            })
            .child(
                row()
                    .px(px(16.))
                    .py(px(10.))
                    .flex_1()
                    .gap(px(12.))
                    .child(motion::spring(
                        "press",
                        row()
                            .min_w(px(52.))
                            .px(px(8.))
                            .h(px(52.))
                            .justify_center()
                            .rounded(px(12.))
                            .border_1()
                            .border_color(rgba((color << 8) | 0x77))
                            .bg(if on {
                                rgb(color)
                            } else {
                                rgba((color << 8) | 0x19)
                            })
                            .child(strong(
                                if tap.binding == Some(i) {
                                    "…".into()
                                } else {
                                    key
                                },
                                27.,
                                if on { BG } else { color },
                            )),
                        if on { 1. } else { 0. },
                        None,
                        |el, t| el.top(px(3. * t)),
                    ))
                    .child(
                        col()
                            .gap(px(1.))
                            .child(text(
                                if tap.binding == Some(i) {
                                    "按下新键"
                                } else if tap.running() {
                                    "敲击次数"
                                } else {
                                    "点击改键"
                                },
                                12.,
                                MUTED,
                            ))
                            .child(strong(format!("{} 次", tap.counts[i]), 19., INK)),
                    ),
            )
            .child(bar_track(
                ("key-share", i),
                tap.counts[i] as f32 / tap.total().max(1) as f32,
                color,
                4.,
            ))
            .on_click(cx.listener(move |s, _, w, cx| {
                w.focus(&s.focus, cx);
                if !s.tap.running() {
                    let bind = s.tap.binding != Some(i);
                    s.tap.reset();
                    s.tap.binding = bind.then_some(i);
                    cx.notify();
                }
            }))
    }

    pub(super) fn speed_view(&self, width: f32, window: &Window, cx: &mut Context<Self>) -> Div {
        let prefs = &self.library.tapping;
        let tap = &self.tap;
        let narrow = width < 1100.;
        let gap = if narrow { 14. } else { 20. };
        let remaining = (prefs.seconds as f32 - tap.elapsed).max(0.);
        let blue = BLUE;
        let top = row()
            .gap(px(10.))
            .child(icon(I::Keyboard, 24., PINK))
            .child(strong("手速测试", 23., INK))
            .when(!narrow, |r| r.child(text("键盘 · 双键与单键", 13., MUTED)))
            .child(space())
            .child(
                row()
                    .bg(rgb(PANEL))
                    .rounded(px(12.))
                    .gap(px(3.))
                    .p(px(4.))
                    .children(DURATIONS.into_iter().enumerate().map(|(i, sec)| {
                        button(("duration", i))
                            .px(px(17.))
                            .h(px(32.))
                            .child(motion::selection(sec == prefs.seconds, SOFT))
                            .when(sec == prefs.seconds, |b| b.text_color(rgb(ACCENT)))
                            .when(sec != prefs.seconds, |b| b.text_color(rgb(MUTED)))
                            .child(format!("{sec} 秒"))
                            .on_click(cx.listener(move |s, _, w, cx| {
                                w.focus(&s.focus, cx);
                                if s.tap.running() {
                                    s.message("按 Esc 结束本轮后可更改时长", cx);
                                    return;
                                }
                                s.library.tapping.seconds = sec;
                                s.tap.reset();
                                s.save(cx);
                                cx.notify()
                            }))
                    })),
            )
            .child(
                action(
                    "reset-taps",
                    I::RotateCcw,
                    if tap.finished {
                        "再测一次"
                    } else {
                        "重置"
                    },
                    tap.finished,
                )
                .h(px(38.))
                .on_click(cx.listener(|s, _, w, cx| {
                    w.focus(&s.focus, cx);
                    s.tap.reset();
                    cx.notify()
                })),
            );
        let rate = tap.rate();
        let active = tap.running();
        let (hint, accent) = if tap.binding.is_some() {
            ("等待新按键", GOLD)
        } else if tap.finished {
            ("测试完成", MINT)
        } else if active {
            ("正在测试", ACCENT)
        } else {
            ("准备就绪", MINT)
        };
        let suggestion = if tap.finished {
            "按 Enter 再测一次".to_string()
        } else if tap.binding.is_some() {
            "按下要使用的键，Esc 取消".into()
        } else if active {
            "保持节奏，Esc 取消本轮".into()
        } else if !self.focus.is_focused(window) {
            "点击测试区，恢复键盘输入".into()
        } else {
            format!(
                "按 {} 或 {} 开始计时",
                key_label(&prefs.keys[0]),
                key_label(&prefs.keys[1])
            )
        };
        let main = panel()
            .relative()
            .overflow_hidden()
            .p(px(21.))
            .gap(px(16.))
            .bg(linear_gradient(
                130.,
                linear_color_stop(rgb(0x281c30), 0.),
                linear_color_stop(rgb(0x1b1c29), 0.58),
            ))
            .child(
                row()
                    .gap(px(8.))
                    .child(div().size(px(8.)).rounded_full().bg(rgb(accent)))
                    .child(strong(hint, 13., accent))
                    .child(space())
                    .child(icon(I::Timer, 17., MUTED))
                    .child(strong(format!("{remaining:.1} s"), 17., INK)),
            )
            .child(bar_track(
                "test-time",
                tap.elapsed / prefs.seconds as f32,
                ACCENT,
                4.,
            ))
            .child(
                row()
                    .h(px(104.))
                    .justify_center()
                    .gap(px(if narrow { 25. } else { 46. }))
                    .child(
                        col()
                            .items_center()
                            .child(strong(format!("{rate:.2}"), 48., INK).line_height(px(58.)))
                            .child(text(
                                if tap.finished {
                                    "平均 KPS"
                                } else {
                                    "实时 KPS"
                                },
                                13.,
                                ACCENT,
                            )),
                    )
                    .child(divider().h(px(56.)))
                    .child(
                        col()
                            .items_center()
                            .child(strong(diff_bpm(rate), 48., blue).line_height(px(58.)))
                            .child(text("BPM · 16 分音符", 13., MUTED)),
                    ),
            )
            .child(text(suggestion, 14., INK).text_center())
            .child(
                row()
                    .gap(px(14.))
                    .child(self.keycap(0, cx))
                    .child(self.keycap(1, cx)),
            )
            .id("tap-focus")
            .on_click(cx.listener(|s, _, w, cx| {
                w.focus(&s.focus, cx);
                cx.notify()
            }));
        let peak = tap.peak.max(10);
        let graph = panel()
            .p(px(20.))
            .gap(px(14.))
            .child(
                row()
                    .child(caption(I::ChartLine, "按键速度"))
                    .child(space())
                    .child(text(format!("峰值  {} KPS", tap.peak), 13., MINT)),
            )
            .child(
                row()
                    .h(px(136.))
                    .gap(px(10.))
                    .child(
                        col()
                            .h_full()
                            .justify_between()
                            .child(text(format!("{peak}"), 11., FAINT))
                            .child(text(format!("{:.0}", peak as f32 / 2.), 11., FAINT))
                            .child(text("0", 11., FAINT)),
                    )
                    .child(div().flex_1().h_full().child(line_plot(
                        tap.series.clone(),
                        prefs.seconds as usize * 10,
                        peak as f32,
                        MINT,
                    ))),
            )
            .child(
                row()
                    .pl(px(24.))
                    .justify_between()
                    .children((0..=4).map(|i| {
                        text(
                            format!("{} s", prefs.seconds as f32 * i as f32 / 4.),
                            11.,
                            FAINT,
                        )
                    })),
            )
            .child(rule())
            .child(
                row()
                    .gap(px(10.))
                    .child(measure("敲击总数", tap.total().to_string(), "次", INK))
                    .child(measure(
                        "平均速度",
                        format!("{:.2}", tap.average()),
                        "KPS",
                        ACCENT,
                    ))
                    .child(measure(
                        "平均间隔",
                        tap.interval.map_or("—".into(), |x| format!("{x:.0}")),
                        "ms",
                        BLUE,
                    )),
            );
        let ratio = if tap.total() < 2 {
            None
        } else {
            Some(100. * tap.switches as f32 / (tap.total() - 1) as f32)
        };
        let current_stability = tap.stability_series.last().copied().flatten();
        let metrics = panel()
            .p(px(19.))
            .gap(px(12.))
            .child(caption(I::Activity, "节奏分析"))
            .child(row()
                .child(text("稳定度趋势",13.,INK))
                .child(space())
                .child(text(current_stability.map_or("近 1 秒  —".to_owned(), |s|format!("近 1 秒  {s:.1}%")),12.,LILAC)))
            .child(row()
                .h(px(104.))
                .gap(px(8.))
                .child(col().h_full().justify_between().w(px(29.))
                    .children(["100%","50%","0%"].into_iter().map(|v|text(v,11.,FAINT).text_right())))
                .child(div().flex_1().h_full().child(plot(
                    tap.stability_series.clone(),prefs.seconds as usize*10,100.,LILAC,
                ))))
            .child(row().pl(px(37.)).justify_between()
                .children((0..=2).map(|i|text(format!("{} s",prefs.seconds as f32*i as f32/2.),11.,FAINT))))
            .child(rule())
            .children(
                [("整轮稳定度", tap.stability, LILAC), ("交替率", ratio, BLUE)]
                    .into_iter()
                    .map(|(name, val, hex)| {
                        col()
                            .gap(px(7.))
                            .child(row().child(text(name, 13., MUTED)).child(space()).child(
                                strong(val.map_or("—".into(), |v| format!("{v:.1}%")), 17., hex),
                            ))
                            .child(bar_track(name, val.unwrap_or(0.) / 100., hex, 6.))
                    }),
            )
            .child(text(
                "间隔越均匀，稳定度越高。近一秒不足三次按键时曲线留空。交替率是相邻两次使用不同按键的比例。",
                12.,
                FAINT,
            ));
        let best = prefs
            .history
            .iter()
            .filter(|r| r.seconds == prefs.seconds)
            .map(|r| r.kps())
            .reduce(f32::max);
        let history = panel()
            .p(px(19.))
            .gap(px(13.))
            .flex_1()
            .child(
                row()
                    .child(caption(I::Trophy, "近期记录"))
                    .child(space())
                    .child(text(format!("{} 秒", prefs.seconds), 12., MUTED)),
            )
            .child(
                col()
                    .px(px(14.))
                    .py(px(11.))
                    .rounded(px(11.))
                    .bg(rgb(CARD))
                    .gap(px(3.))
                    .child(text("近 20 次同档最佳", 12., MUTED))
                    .child(strong(
                        best.map_or("— KPS".into(), |v| {
                            format!("{v:.2} KPS   ·   {} BPM", diff_bpm(v))
                        }),
                        if narrow { 16. } else { 19. },
                        GOLD,
                    )),
            )
            .when(best.is_none(), |el| {
                el.child(text("完成一次测试后，这里会保留你的成绩。", 13., MUTED))
            })
            .children(
                prefs
                    .history
                    .iter()
                    .filter(|r| r.seconds == prefs.seconds)
                    .take(6)
                    .map(|r| {
                        row()
                            .gap(px(8.))
                            .child(text(r.date.clone(), 12., FAINT))
                            .child(space())
                            .child(strong(format!("{:.2} KPS", r.kps()), 13., INK))
                            .when(!narrow, |r0| {
                                r0.child(text(format!("{} BPM", diff_bpm(r.kps())), 12., MUTED))
                            })
                    }),
            );
        let content = col()
            .gap(px(gap))
            .p(px(gap + 5.))
            .flex_shrink_0()
            .child(top)
            .child(
                row()
                    .items_stretch()
                    .gap(px(gap))
                    .child(
                        col()
                            .flex_1()
                            .min_w_0()
                            .gap(px(gap))
                            .child(main)
                            .child(graph),
                    )
                    .child(
                        col()
                            .w(px((width * 0.3).clamp(266., 420.)))
                            .gap(px(gap))
                            .child(metrics)
                            .child(history),
                    ),
            );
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
        )
    }
}
