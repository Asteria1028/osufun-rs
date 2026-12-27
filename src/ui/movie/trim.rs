//! 按原局时间截取片段，可从推荐镜头或 A/B 循环开始。
use super::*;

impl Studio {
    pub(super) fn movie_suggestions(&self, e: &Editor, cx: &Context<Self>) -> Div {
        let rows = e.suggestions.iter().enumerate().map(|(i, h)| {
            let clip = h.clip;
            let focus = h.focus;
            let on = e.clip == clip;
            button(("movie-highlight", i))
                .h_auto()
                .flex_col()
                .items_stretch()
                .p(px(11.))
                .gap(px(5.))
                .bg(rgb(if on { SOFT } else { CARD }))
                .child(
                    row()
                        .child(strong(h.label, 14., if on { ACCENT } else { INK }))
                        .child(space())
                        .child(text(
                            format!("{:.1}s", clip.seconds(&e.input.track.data)),
                            12.,
                            MINT,
                        )),
                )
                .child(text(h.note.clone(), 12., MUTED))
                .child(text(
                    format!("{}  –  {}", time(clip.start), time(clip.end)),
                    11.,
                    FAINT,
                ))
                .on_click(
                    cx.listener(move |s, _, _, cx| s.edit_movie(|e| e.choose(clip, focus), cx)),
                )
                .test_support()
        });
        col()
            .flex_shrink_0()
            .gap(px(9.))
            .child(text(
                "点击推荐片段预览，可在下方调整起点与终点。",
                12.,
                MUTED,
            ))
            .when(e.suggestions.is_empty(), |v| {
                v.child(text(
                    if e.preparing {
                        "正在分析录像…"
                    } else {
                        "这局没有足够的记录来推荐片段，可以手动选取。"
                    },
                    12.,
                    GOLD,
                ))
            })
            .children(rows)
    }

    pub(super) fn movie_region(&self, e: &Editor, w: f32, cx: &Context<Self>) -> Div {
        let duration = e.input.chart.duration;
        let start = e.clip.start / duration;
        let end = e.clip.end / duration;
        let cursor = e.playhead / duration;
        let coord = Rc::new(Cell::new((0., 1.)));
        let source = coord.clone();
        let bar = div()
            .id("movie-scrub")
            .relative()
            .h(px(25.))
            .w_full()
            .cursor_pointer()
            .flex_shrink_0()
            .child(
                canvas(
                    move |b, _, _| {
                        coord.set((f32::from(b.left()), f32::from(b.size.width).max(1.)))
                    },
                    move |b, _, w, _| {
                        let at = |v: f32| b.left() + b.size.width * v;
                        for (x, y, t, h, color) in
                            [(0., 1., 9., 7., RAISED), (start, end, 9., 7., ACCENT)]
                        {
                            w.paint_quad(fill(
                                Bounds::new(
                                    point(at(x), b.top() + px(t)),
                                    size(at(y) - at(x), px(h)),
                                ),
                                rgb(color),
                            ));
                        }
                        w.paint_quad(fill(
                            Bounds::new(
                                point(at(cursor) - px(1.), b.top() + px(2.)),
                                size(px(3.), px(21.)),
                            ),
                            rgb(INK),
                        ));
                    },
                )
                .size_full(),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, event: &MouseDownEvent, _, cx| {
                    let (x, width) = source.get();
                    let ms = (f32::from(event.position.x) - x) * duration / width;
                    s.edit_movie(|e| e.playhead = ms.clamp(e.clip.start, e.clip.end), cx);
                }),
            )
            .test_support();
        let edges = |left: bool| {
            let step =
                |by: f32| {
                    let id = if left { "movie-in" } else { "movie-out" };
                    button((id, usize::from(by > 0.)))
                        .size(px(25.))
                        .bg(rgb(RAISED))
                        .child(if by > 0. { "+" } else { "−" })
                        .tooltip(|w, cx| Tooltip::new("按原局实际时间微调 1 秒").build(w, cx))
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.edit_movie(|e| e.change_edge(left, by), cx)
                        }))
                        .test_support()
                };
            let ms = if left { e.clip.start } else { e.clip.end };
            row()
                .gap(px(5.))
                .child(step(-1000.))
                .child(
                    button(if left { "movie-start" } else { "movie-end" })
                        .h(px(26.))
                        .px(px(5.))
                        .bg(rgb(CARD))
                        .child(text(
                            format!("{}  {}", if left { "A" } else { "B" }, time(ms)),
                            12.,
                            if left { MINT } else { GOLD },
                        ))
                        .tooltip(|w, cx| Tooltip::new("用当前预览时间设置端点").build(w, cx))
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.edit_movie(
                                |e| {
                                    if left {
                                        e.clip.start = e.playhead.min(e.clip.end - 100.).max(0.)
                                    } else {
                                        e.clip.end = (e.clip.start + 100.)
                                            .max(e.playhead)
                                            .min(e.input.chart.duration)
                                    }
                                },
                                cx,
                            )
                        }))
                        .test_support(),
                )
                .child(step(1000.))
        };
        col()
            .w(px(w))
            .flex_shrink_0()
            .gap(px(4.))
            .child(
                row()
                    .gap(px(7.))
                    .child(
                        button("movie-full")
                            .h(px(27.))
                            .px(px(9.))
                            .bg(rgb(if e.clip == e.full() { SOFT } else { CARD }))
                            .child(text("整局", 12., INK))
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.edit_movie(|e| e.choose(e.full(), e.playhead), cx)
                            }))
                            .test_support(),
                    )
                    .when_some(e.ab, |r, clip| {
                        r.child(
                            button("movie-ab")
                                .h(px(27.))
                                .px(px(9.))
                                .bg(rgb(if e.clip == clip { SOFT } else { CARD }))
                                .child(text("A/B 循环", 12., INK))
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    s.edit_movie(|e| e.choose(clip, e.playhead), cx)
                                }))
                                .test_support(),
                        )
                    })
                    .child(text(time(e.playhead), 12., MUTED))
                    .child(space())
                    .child(strong(format!("{:.2} 秒", e.length()), 13., MINT)),
            )
            .child(bar)
            .child(
                row()
                    .justify_between()
                    .child(edges(true))
                    .child(edges(false)),
            )
    }
}
