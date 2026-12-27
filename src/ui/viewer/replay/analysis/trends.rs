//! 当前曲线只有一组采样点，悬停读数直接查询原始索引，避免放大后仍取到舍入的值。
use super::*;
use crate::preview::recording::analysis::MetricGroup;

fn style(metric: Metric) -> (&'static str, u32, &'static str) {
    match metric {
        Metric::Rate => (
            "原局倍率",
            MINT,
            "原局谱面时间相对实际用时的倍率。回放快慢不影响读数，AS 倍率按命中情况估算。",
        ),
        Metric::Bpm => (
            "BPM",
            GOLD,
            "谱面当前 BPM × 原局倍率。包含谱面变拍，AS 只能估算。",
        ),
        Metric::Pp => (
            "预估 PP",
            PINK,
            "按已完成物件分段估算，滑条在结束后更新。仅供复盘参考。",
        ),
        Metric::Accuracy => ("准确率", MINT, "截至当前判定的累计准确率"),
        Metric::Combo => ("连击", BLUE, "当前连击数"),
        Metric::Ur => ("UR", LILAC, "截至当前位置的击打时间偏差标准差 × 10"),
        Metric::Kps => ("KPS", MINT, "原局过去 1 秒内按下的次数"),
        Metric::Stability => (
            "稳定度",
            GOLD,
            "原局过去 1 秒的单键间隔稳定度，至少需要两个有效间隔",
        ),
        Metric::Health => ("血量", ACCENT, "录像中记录的最近一次血量"),
        Metric::Density => ("密度", BLUE, "原局过去 1 秒内开始的谱面物件数"),
        Metric::Stars => ("星级", GOLD, "按原局 Mods 估算从开头到已完成物件的累计星级"),
        Metric::Timing => (
            "早晚偏差",
            BLUE,
            "原局过去 2 秒内实际命中的平均时间偏差。负值为早，正值为晚，至少需要 3 次命中。",
        ),
        Metric::AimPressure => (
            "瞄准峰值",
            LILAC,
            "谱面每 400 ms 的瞄准难度，相对已玩部分的同项峰值归一。仅供参考。",
        ),
        Metric::SpeedPressure => (
            "速度峰值",
            GOLD,
            "谱面每 400 ms 的速度难度，相对已玩部分的同项峰值归一。与实际按键速度分开计算。",
        ),
    }
}

fn reading(metric: Metric, value: Option<f32>) -> String {
    let Some(v) = value else { return "—".into() };
    match metric {
        Metric::Rate => format!("{v:.3}×"),
        Metric::Bpm => format!("{v:.1}"),
        Metric::Pp => format!("{v:.1} PP"),
        Metric::Accuracy => format!("{v:.2}%"),
        Metric::Health | Metric::Stability | Metric::AimPressure | Metric::SpeedPressure => {
            format!("{v:.1}%")
        }
        Metric::Timing => format!("{v:+.1} ms"),
        Metric::Ur => format!("{v:.1}"),
        Metric::Combo => format!("{v:.0}×"),
        Metric::Kps => format!("{v:.0}"),
        Metric::Density => format!("{v:.0} 个/秒"),
        Metric::Stars => format!("{v:.2} ★"),
    }
}

impl Playback {
    pub(in crate::ui::viewer::replay) fn trends(
        &self,
        track: &ReplayTrack,
        position: f32,
        short: bool,
        narrow: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let state = &self.review;
        let chart = &self.player.media.chart;
        let duration = chart.duration;
        let metric = state.metric;
        let (name, color, _) = style(metric);
        let variable = track.data.is_variable();
        let group = metric.group();
        let categories = row()
            .bg(rgb(BG))
            .rounded(px(10.))
            .p(px(2.))
            .gap(px(1.))
            .flex_shrink_0()
            .children(MetricGroup::ALL.into_iter().enumerate().map(|(index, g)| {
                let (label, glyph, hint) = match g {
                    MetricGroup::Score => (
                        "表现",
                        I::TrendingUp,
                        if variable {
                            "倍率、准确率、连击和血量"
                        } else {
                            "预估 PP、准确率、连击和血量"
                        },
                    ),
                    MetricGroup::Input => ("击打", I::Keyboard, "UR、按键速度、稳定度和早晚偏差"),
                    MetricGroup::Difficulty => (
                        "难度",
                        I::ChartSpline,
                        if variable {
                            "密度、BPM、瞄准和速度峰值"
                        } else {
                            "密度、星级、瞄准和速度峰值"
                        },
                    ),
                };
                let tint = if group == g { INK } else { MUTED };
                button(("trend-category", index))
                    .relative()
                    .gap(px(4.))
                    .h(px(24.))
                    .px(px(if narrow { 7. } else { 10. }))
                    .child(motion::selection(group == g, RAISED))
                    .when(!narrow, |b| {
                        b.child(icon(glyph, 13., if group == g { ACCENT } else { MUTED }))
                    })
                    .child(strong(label, 12., tint))
                    .tooltip(move |w, cx| Tooltip::new(hint).build(w, cx))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        w.focus(&s.focus, cx);
                        s.show_metric_group(g, cx);
                    }))
                    .test_support()
            }));
        let chips = Metric::visible(variable)
            .into_iter()
            .enumerate()
            .filter(|(_, m)| m.group() == group)
            .map(|(i, m)| {
                let (label, hex, hint) = style(m);
                let hint = if m.axis().is_some() && variable {
                    "按原局每 400 ms 的实际用时估算相对难度，滑条内部使用平均速度。峰值可跳转。"
                } else {
                    hint
                };
                let active = m == metric;
                button(("trend-metric", i))
                    .h(px(25.))
                    .px(px(if narrow { 7. } else { 10. }))
                    .rounded(px(7.))
                    .when(active, |e| e.bg(rgb(hex).opacity(0.16)))
                    .child(strong(label, 12., if active { hex } else { MUTED }))
                    .tooltip(move |w, cx| Tooltip::new(hint).build(w, cx))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        w.focus(&s.focus, cx);
                        s.choose_metric(m, cx);
                    }))
                    .test_support()
            });
        let zoom = |direction: i8| {
            let (id, glyph, hint) = if direction > 0 {
                ("trend-plus", I::Plus, "以播放头为中心放大")
            } else {
                ("trend-minus", I::Minus, "缩小显示范围")
            };
            tool(id, glyph, hint)
                .size(px(25.))
                .rounded(px(7.))
                .when(
                    (state.zoom == 0 && direction < 0) || (state.zoom == 4 && direction > 0),
                    |e| e.opacity(0.4),
                )
                .on_click(cx.listener(move |s, _, w, cx| {
                    w.focus(&s.focus, cx);
                    s.review.zoom_at(duration, 0.5, direction);
                    s.review.center(s.player.position(), duration);
                    cx.notify();
                }))
                .test_support()
        };
        let header = row()
            .gap(px(2.))
            .flex_shrink_0()
            .child(categories)
            .child(divider().mx(px(if narrow { 4. } else { 8. })))
            .children(chips)
            .child(space())
            .child(zoom(-1))
            .child(
                button("trend-reset")
                    .w(px(34.))
                    .h(px(25.))
                    .child(strong(format!("{}×", 1u32 << state.zoom), 12., INK))
                    .tooltip(|w, cx| Tooltip::new("恢复全局视图，滚轮可在鼠标处缩放").build(w, cx))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        w.focus(&s.focus, cx);
                        s.review.zoom_at(duration, 0., 0);
                        cx.notify();
                    }))
                    .test_support(),
            )
            .child(zoom(1));
        let mut panel = col()
            .h(px(if short { 122. } else { 166. }))
            .w_full()
            .flex_shrink_0()
            .bg(rgb(PANEL))
            .border_t_1()
            .border_color(rgb(LINE))
            .px(px(12.))
            .py(px(if short { 6. } else { 10. }))
            .gap(px(if short { 5. } else { 8. }))
            .child(header);
        if let (Some(data), Some(trace)) = (&state.data, &state.trace) {
            let ms = state
                .hover
                .unwrap_or(position)
                .clamp(trace.start, trace.end);
            let value = metric.at(data, track, chart, ms);
            let playing_value = if state.hover.is_some() {
                metric.at(data, track, chart, position)
            } else {
                value
            };
            let message = match metric {
                Metric::Pp | Metric::Stars if data.pp.as_ref().and_then(|p| p.peak()).is_none() => {
                    Some(if state.pending {
                        "正在估算 PP 与累计星级…"
                    } else {
                        "本局暂无法可靠估算 PP 与累计星级"
                    })
                }
                Metric::Health if track.data.health().is_empty() => Some("录像没有记录血量"),
                Metric::AimPressure | Metric::SpeedPressure
                    if data
                        .pressure
                        .as_ref()
                        .and_then(|p| p.peak(metric))
                        .is_none() =>
                {
                    Some(if data.pressure.is_none() {
                        "正在计算分段难度…"
                    } else {
                        "本局暂无法可靠估算该项难度"
                    })
                }
                _ if !trace.has_samples => Some("这段时间没有足够的样本"),
                _ => None,
            };
            let scale_label = |v: f32| {
                if metric == Metric::Rate {
                    format!("{v:.2}")
                } else {
                    format!("{v:.0}")
                }
            };
            let scale = col()
                .justify_between()
                .h_full()
                .w(px(36.))
                .flex_shrink_0()
                .child(text(scale_label(trace.high), 10., FAINT).truncate())
                .child(text(scale_label(trace.low), 10., FAINT).truncate());
            let graph = row()
                .relative()
                .flex_1()
                .min_h_0()
                .child(scale)
                .child(plot(
                    trace,
                    state.hover,
                    position,
                    duration,
                    color,
                    [playing_value, value],
                    cx,
                ))
                .when_some(message, |e, txt| {
                    e.child(
                        row()
                            .absolute()
                            .inset_0()
                            .justify_center()
                            .child(text(txt, 12., MUTED).bg(rgb(PANEL)).px(px(8.))),
                    )
                });
            let footer = row()
                .justify_between()
                .flex_shrink_0()
                .pl(px(36.))
                .child(text(timestamp(trace.start), 11., FAINT))
                .child(
                    row()
                        .gap(px(7.))
                        .child(text(
                            timestamp(ms),
                            12.,
                            if state.hover.is_some() { INK } else { MUTED },
                        ))
                        .child(div().size(px(6.)).rounded_full().bg(rgb(color)))
                        .child(strong(
                            if metric == Metric::Rate && data.estimated_tempo() {
                                "原局倍率估算"
                            } else if metric == Metric::Bpm && data.estimated_tempo() {
                                "BPM 估算"
                            } else if variable && metric.axis().is_some() {
                                if metric == Metric::AimPressure {
                                    "瞄准峰估算"
                                } else {
                                    "速度峰估算"
                                }
                            } else {
                                name
                            },
                            12.,
                            MUTED,
                        ))
                        .child(strong(reading(metric, value), 12., color))
                        .when_some(
                            data.tempo_range(metric)
                                .filter(|[lo, hi]| lo.value != hi.value),
                            |row, marks| {
                                row.children(marks.into_iter().enumerate().map(|(i, mark)| {
                                    let label = if i == 0 { "最低" } else { "最高" };
                                    let at = mark.ms;
                                    button(("review-tempo", i))
                                        .h(px(18.))
                                        .gap(px(3.))
                                        .px(px(5.))
                                        .bg(rgb(CARD))
                                        .child(icon(I::Crosshair, 12., color))
                                        .child(strong(
                                            format!(
                                                "{label} {}",
                                                reading(metric, Some(mark.value))
                                            ),
                                            11.,
                                            color,
                                        ))
                                        .tooltip(move |w, cx| {
                                            Tooltip::new(format!("暂停并定位到 {}", timestamp(at)))
                                                .build(w, cx)
                                        })
                                        .on_click(cx.listener(move |s, _, w, cx| {
                                            w.focus(&s.focus, cx);
                                            s.inspect_ms(at, cx);
                                        }))
                                        .test_support()
                                }))
                            },
                        )
                        .when_some(
                            data.pressure.as_ref().and_then(|p| p.peak(metric)),
                            |row, peak| {
                                row.child(
                                    button("review-pressure-peak")
                                        .h(px(18.))
                                        .gap(px(4.))
                                        .px(px(5.))
                                        .bg(rgb(CARD))
                                        .child(icon(I::Crosshair, 12., color))
                                        .child(strong(
                                            format!("峰值 {}", timestamp(peak)),
                                            11.,
                                            color,
                                        ))
                                        .tooltip(|w, cx| {
                                            Tooltip::new(
                                                "暂停并定位到已玩部分难度最高的 400 ms 区间",
                                            )
                                            .build(w, cx)
                                        })
                                        .on_click(cx.listener(move |s, _, w, cx| {
                                            w.focus(&s.focus, cx);
                                            s.inspect_ms(peak, cx);
                                        }))
                                        .test_support(),
                                )
                            },
                        ),
                )
                .child(text(timestamp(trace.end), 11., FAINT));
            panel = panel.child(graph).child(footer);
        } else {
            panel = panel.child(row().flex_1().justify_center().child(text(
                if state.failed {
                    "无法读取曲线"
                } else {
                    "正在整理时间轴…"
                },
                12.,
                MUTED,
            )));
        }
        panel.id("review-trends").test_support()
    }
}

fn plot(
    trace: &Trace,
    hover: Option<f32>,
    position: f32,
    duration: f32,
    color: u32,
    readings: [Option<f32>; 2],
    cx: &mut Context<Playback>,
) -> impl IntoElement + use<> {
    let (start, end, low, high) = (trace.start, trace.end, trace.low, trace.high);
    let span = (end - start).max(0.001);
    let samples = trace.samples.clone();
    let area = Rc::new(Cell::new((0f32, 1f32)));
    let coords = area.clone();
    let fraction = move |x: Pixels| {
        let (left, width) = coords.get();
        ((f32::from(x) - left) / width).clamp(0., 1.)
    };
    // 与下方总时间轴分开处理拖动，松手时才提交一次音视频定位。
    let finish = || {
        let frac = fraction.clone();
        cx.listener(move |s, e: &MouseUpEvent, _, cx| {
            if s.review.dragging {
                s.review.dragging = false;
                s.scrub = None;
                s.review.hover = None;
                s.player.seek(start + span * frac(e.position.x));
                cx.notify();
            }
        })
    };
    div()
        .id("review-plot")
        .flex_1()
        .h_full()
        .relative()
        .cursor_pointer()
        .child(
            canvas(
                move |b, _, _| area.set((b.left().into(), f32::from(b.size.width).max(1.))),
                move |b, _, w, _| {
                    let lines = if low < 0. { 4 } else { 3 };
                    for i in 0..=lines {
                        let y = b.top() + (b.size.height - px(1.)) * (i as f32 / lines as f32);
                        w.paint_quad(fill(
                            Bounds::new(point(b.left(), y), size(b.size.width, px(1.))),
                            rgb(if low < 0. && i == 2 { FAINT } else { LINE }),
                        ));
                    }
                    let pos = |i: usize, v: f32| {
                        point(
                            b.left() + b.size.width * (i as f32 / (samples.len() - 1) as f32),
                            b.bottom()
                                - px(1.)
                                - (b.size.height - px(2.))
                                    * ((v - low) / (high - low).max(0.01)).clamp(0., 1.),
                        )
                    };
                    let baseline = if low < 0. { pos(0, 0.).y } else { b.bottom() };
                    let mut index = 0usize;
                    // 无数据段留白，避免跨过休息段把两次稳定度读数连成连续的线。
                    for run in samples.split(Option::is_none) {
                        if !run.is_empty() {
                            let first = pos(index, run[0].unwrap());
                            let mut stroke = PathBuilder::stroke(px(1.8));
                            let mut area = PathBuilder::fill();
                            stroke.move_to(first);
                            area.move_to(point(first.x, baseline));
                            area.line_to(first);
                            let mut last = first;
                            for (i, v) in run.iter().enumerate().skip(1) {
                                last = pos(index + i, v.unwrap());
                                stroke.line_to(last);
                                area.line_to(last);
                            }
                            if run.len() == 1 {
                                stroke.line_to(first + point(px(1.), px(0.)));
                            } else {
                                area.line_to(point(last.x, baseline));
                                area.close();
                                if let Ok(path) = area.build() {
                                    w.paint_path(
                                        path,
                                        linear_gradient(
                                            180.,
                                            linear_color_stop(rgb(color).opacity(0.29), 0.),
                                            linear_color_stop(rgb(color).opacity(0.015), 1.),
                                        ),
                                    );
                                }
                            }
                            if let Ok(path) = stroke.build() {
                                w.paint_path(path, rgb(color));
                            }
                        }
                        index += run.len() + 1;
                    }
                    for ((t, hex, width), value) in [(Some(position), INK, 1.7), (hover, color, 1.)]
                        .into_iter()
                        .zip(readings)
                    {
                        let Some(t) = t.filter(|t| (start..=end).contains(t)) else {
                            continue;
                        };
                        let f = (t - start) / span;
                        let x = b.left() + b.size.width * f;
                        w.paint_quad(fill(
                            Bounds::new(point(x, b.top()), size(px(width), b.size.height)),
                            rgb(hex).opacity(0.88),
                        ));
                        let i = ((samples.len() - 1) as f32 * f).round() as usize;
                        if let Some(value) = value {
                            let dot = Bounds::new(
                                point(x, pos(i, value).y) - point(px(3.5), px(3.5)),
                                size(px(7.), px(7.)),
                            );
                            w.paint_quad(quad(
                                dot,
                                px(3.5),
                                rgb(hex),
                                px(1.2),
                                rgb(PANEL),
                                BorderStyle::default(),
                            ));
                        }
                    }
                },
            )
            .size_full(),
        )
        .on_hover(cx.listener(|s, on: &bool, _, cx| {
            if !*on && s.review.hover.take().is_some() {
                cx.notify();
            }
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener({
                let frac = fraction.clone();
                move |s, e: &MouseDownEvent, w, cx| {
                    w.focus(&s.focus, cx);
                    s.review.dragging = true;
                    s.scrub = Some(start + frac(e.position.x) * span);
                    s.review.hover = s.scrub;
                    cx.notify();
                }
            }),
        )
        .on_mouse_move(cx.listener({
            let frac = fraction.clone();
            move |s, e: &MouseMoveEvent, _, cx| {
                let ms = start + frac(e.position.x) * span;
                if s.review.dragging {
                    s.review.dragging = e.dragging();
                    s.scrub = s.review.dragging.then_some(ms);
                }
                if s.review.hover != Some(ms) {
                    s.review.hover = Some(ms);
                    cx.notify();
                }
            }
        }))
        .on_scroll(cx.listener({
            let frac = fraction.clone();
            move |s, e: &ScrollEvent, _, cx| {
                let y = f32::from(e.delta.pixel_delta(px(20.)).y);
                if !s.review.dragging && y.abs() >= 1. {
                    s.review
                        .zoom_at(duration, frac(e.position.x), if y > 0. { 1 } else { -1 });
                    cx.stop_propagation();
                    cx.notify();
                }
            }
        }))
        .on_mouse_up(MouseButton::Left, finish())
        .on_mouse_up_out(MouseButton::Left, finish())
        .test_support()
}
