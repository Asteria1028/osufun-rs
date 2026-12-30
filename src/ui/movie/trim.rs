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
                .relative()
                .items_stretch()
                .p(px(11.))
                .gap(px(5.))
                .bg(rgb(CARD))
                .child(motion::selection(on, SOFT))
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
                    format!("{}  –  {}", timestamp(clip.start), timestamp(clip.end)),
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
            .child(strong("精彩片段", 14., INK))
            .when(e.preparing, |v| v.child(loading("正在分析回放…")))
            .when(!e.preparing, |v| {
                v.child(text(
                    if e.suggestions.is_empty() {
                        "暂无推荐。拖动时间轴两端的色块，选取想要导出的部分。"
                    } else {
                        "选择片段预览，拖动时间轴两端可微调范围。"
                    },
                    12.,
                    MUTED,
                ))
            })
            .children(rows)
    }

    fn movie_timeline(&self, e: &Editor, cx: &Context<Self>) -> impl IntoElement + use<> {
        const PAD: f32 = 7.;
        let chart = e.input.chart.clone();
        let duration = chart.duration.max(1.);
        let start = e.clip.start / duration;
        let end = e.clip.end / duration;
        let cursor = e.playhead / duration;
        let coord = Rc::new(Cell::new((0., 1.)));
        // 绘制和命中测试共用实际布局后的边界，左右各保留半个手柄的宽度。
        let locate = {
            let source = coord.clone();
            move |p: Point<Pixels>| {
                let (x, width) = source.get();
                let scale = duration / width;
                ((f32::from(p.x) - x) * scale, 8. * scale)
            }
        };
        let press = locate.clone();
        let motion = locate.clone();
        let release = || {
            let locate = locate.clone();
            cx.listener(move |s, event: &MouseUpEvent, _, cx| {
                if let Some(editor) = s.preview.editor.as_mut().filter(|e| e.trimming()) {
                    editor.drag_trim(locate(event.position).0);
                    s.finish_movie_drag(cx);
                }
            })
        };
        div()
            .id("movie-scrub")
            .relative()
            .h(px(43.))
            .w_full()
            .rounded(px(8.))
            .bg(rgb(BG))
            .cursor_pointer()
            .flex_shrink_0()
            .child(
                canvas(
                    move |b, _, _| {
                        coord.set((
                            f32::from(b.left()) + PAD,
                            (f32::from(b.size.width) - 2. * PAD).max(1.),
                        ))
                    },
                    move |b, _, win, _| {
                        let width = (f32::from(b.size.width) - 2. * PAD).max(1.);
                        let at = |v: f32| b.left() + px(PAD + width * v);
                        let rect = |x, w, h| {
                            Bounds::new(point(x, b.center().y - px(h / 2.)), size(px(w), px(h)))
                        };
                        let left = at(start);
                        let right = at(end);
                        win.paint_quad(fill(
                            rect(left, f32::from(right - left).max(1.), 35.),
                            rgb(SOFT).opacity(0.7),
                        ));
                        let n = chart.density.len().max(1) as f32;
                        let step = width / n;
                        let bar = (step - 1.2).max(1.);
                        for (i, &level) in chart.density.iter().enumerate() {
                            let pos = (i as f32 + 0.5) / n;
                            let color = if (start..=end).contains(&pos) {
                                ACCENT
                            } else {
                                0x484c61
                            };
                            win.paint_quad(
                                fill(
                                    rect(at(pos) - px(bar / 2.), bar, 4. + level * 24.),
                                    rgb(color),
                                )
                                .corner_radii(px(1.2)),
                            );
                        }
                        for (x, tint) in [(left, MINT), (right, GOLD)] {
                            win.paint_quad(
                                fill(rect(x - px(5.), 10., 35.), rgb(tint)).corner_radii(px(3.)),
                            );
                            win.paint_quad(
                                fill(rect(x - px(1.), 2., 12.), rgb(BG).opacity(0.75))
                                    .corner_radii(px(1.)),
                            );
                        }
                        let x = at(cursor);
                        win.paint_quad(
                            fill(rect(x - px(1.), 2., 40.), rgb(INK)).corner_radii(px(1.)),
                        );
                        win.paint_quad(
                            fill(
                                Bounds::new(
                                    point(x - px(4.), b.top() + px(1.)),
                                    size(px(8.), px(5.)),
                                ),
                                rgb(INK),
                            )
                            .corner_radii(px(2.)),
                        );
                    },
                )
                .size_full(),
            )
            .when(!e.trimming(), |r| {
                r.tooltip(|w, cx| {
                    Tooltip::new("点击定位预览，拖动绿色起点和黄色终点选取片段").build(w, cx)
                })
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, event: &MouseDownEvent, win, cx| {
                    win.focus(&s.focus, cx);
                    if let Some(editor) = s.preview.editor.as_mut() {
                        let (ms, tolerance) = press(event.position);
                        editor.begin_trim(ms, tolerance);
                        cx.notify();
                    }
                }),
            )
            .on_mouse_move(cx.listener(move |s, event: &MouseMoveEvent, _, cx| {
                if let Some(editor) = s.preview.editor.as_mut().filter(|e| e.trimming()) {
                    if event.dragging() {
                        editor.drag_trim(motion(event.position).0);
                        cx.notify();
                    } else {
                        s.finish_movie_drag(cx);
                    }
                }
            }))
            .on_mouse_up(MouseButton::Left, release())
            .on_mouse_up_out(MouseButton::Left, release())
            .test_support()
    }

    pub(super) fn movie_region(&self, e: &Editor, w: f32, cx: &Context<Self>) -> Div {
        let full = e.clip == e.full();
        let ab = e.ab == Some(e.clip);
        let label = e
            .suggestions
            .iter()
            .find(|h| h.clip == e.clip)
            .map_or("自选片段", |h| h.label);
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
                            format!("{}  {}", if left { "起点" } else { "终点" }, timestamp(ms)),
                            12.,
                            if left { MINT } else { GOLD },
                        ))
                        .tooltip(|w, cx| Tooltip::new("用当前预览时间设置端点").build(w, cx))
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.edit_movie(|e| e.set_edge(left, e.playhead), cx);
                        }))
                        .test_support(),
                )
                .child(step(1000.))
        };
        let stepping = w >= 486.;
        let step = |forward: bool| {
            button(if forward {
                "movie-next-frame"
            } else {
                "movie-prev-frame"
            })
            .size(px(24.))
            .flex_shrink_0()
            .child(icon(
                if forward {
                    I::ChevronRight
                } else {
                    I::ChevronLeft
                },
                15.,
                MUTED,
            ))
            .tooltip(move |w, cx| {
                Tooltip::new(if forward {
                    "下一帧  →"
                } else {
                    "上一帧  ←"
                })
                .build(w, cx)
            })
            .on_click(cx.listener(move |s, _, _, cx| s.movie_step(forward, cx)))
            .test_support()
        };
        let playing = e.playing;
        col()
            .w(px(w))
            .flex_shrink_0()
            .gap(px(8.))
            .child(
                row()
                    .gap(px(if stepping { 7. } else { 4. }))
                    .when(stepping, |r| r.child(step(false)))
                    .child(
                        circle_button("movie-play", 27.)
                            .flex_shrink_0()
                            .bg(rgb(ACCENT))
                            .child(icon(if playing { I::Pause } else { I::Play }, 14., BG))
                            .tooltip(move |w, cx| {
                                Tooltip::new(if playing {
                                    "暂停预览  空格"
                                } else {
                                    "静音播放当前片段  空格"
                                })
                                .build(w, cx)
                            })
                            .when(!e.ready(), |b| b.opacity(0.45).cursor_default())
                            .when(e.ready(), |b| {
                                b.on_click(cx.listener(|s, _, w, cx| {
                                    w.focus(&s.focus, cx);
                                    s.toggle_movie_preview(cx)
                                }))
                            })
                            .test_support(),
                    )
                    .when(stepping, |r| r.child(step(true)))
                    .when(!full && !ab && (w >= 410. || e.ab.is_none()), |r| {
                        r.child(strong(label, 12., ACCENT).min_w_0().truncate())
                    })
                    .child(
                        button("movie-full")
                            .h(px(27.))
                            .px(px(9.))
                            .bg(rgb(if full { SOFT } else { CARD }))
                            .when(!full, |btn| btn.child(icon(I::RotateCcw, 13., MUTED)))
                            .child(strong(
                                if full { "整局" } else { "恢复整局" },
                                12.,
                                if full { ACCENT } else { MUTED },
                            ))
                            .when(!full, |btn| {
                                btn.on_click(cx.listener(|s, _, _, cx| {
                                    s.edit_movie(|e| e.choose(e.full(), e.playhead), cx)
                                }))
                            })
                            .when(full, |b| b.cursor_default())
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
                    .when(w >= 420. || full || ab || e.ab.is_none(), |r| {
                        r.child(text(timestamp(e.playhead), 12., MUTED))
                    })
                    .child(space())
                    .child(strong(format!("{:.2} 秒", e.length()), 13., MINT)),
            )
            .child(self.movie_timeline(e, cx))
            .child(
                row()
                    .justify_between()
                    .child(edges(true))
                    .child(edges(false)),
            )
    }
}
