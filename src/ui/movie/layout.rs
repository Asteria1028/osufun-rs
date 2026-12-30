//! HUD 布局与左侧预览画面共用坐标系。
use super::*;

impl Studio {
    pub(super) fn movie_hud(&self, e: &Editor, cx: &Context<Self>) -> Div {
        let slot = e.slot();
        let mut rows = group("HUD 布局")
            .child(
                row()
                    .gap(px(5.))
                    .children(Layout::NAMES.iter().enumerate().map(|(i, name)| {
                        option(
                            ("movie-preset", i),
                            *name,
                            e.config.style.overlay == e.layout_preset(i),
                        )
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.edit_movie(
                                |e| {
                                    e.config.style.overlay = e.layout_preset(i);
                                    if !e.slot().enabled {
                                        e.selection = Item::Score;
                                    }
                                },
                                cx,
                            )
                        }))
                        .test_support()
                    })),
            )
            .child(text("拖动预览中的色框，或点击空白处放置组件。", 12., MUTED));
        for group in Item::ALL.chunks(4) {
            rows = rows.child(
                row()
                    .gap(px(4.))
                    .children(group.iter().copied().map(|which| {
                        let selected = e.selection == which;
                        let on = e.config.style.overlay.slots[which as usize].enabled;
                        option(("hud-item", which as usize), which.label(), selected)
                            .opacity(if on || selected { 1. } else { 0.56 })
                            .on_click(cx.listener(move |s, _, _, cx| {
                                if let Some(e) = &mut s.preview.editor {
                                    e.selection = which;
                                    cx.notify()
                                }
                            }))
                            .test_support()
                    })),
            );
        }
        let neutral = if e.config.style.overlay.game {
            0xffffff
        } else {
            0xf5f6ff
        };
        let colors = [neutral, 0xff7da8, 0x6cd4ff, 0x70e6c6, 0xffce78, 0xc8a6ff];
        rows.child(
            row()
                .gap(px(6.))
                .my(px(2.))
                .child(strong(e.selection.label(), 13., INK))
                .child(space())
                .child(
                    button("hud-enable")
                        .h(px(27.))
                        .px(px(10.))
                        .bg(rgb(CARD))
                        .child(text("显示", 12., MUTED))
                        .child(motion::toggle(slot.enabled))
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.edit_movie(|e| e.adjust_slot(|v| v.enabled = !v.enabled), cx)
                        }))
                        .test_support(),
                ),
        )
        .child(
            row()
                .justify_between()
                .children(colors.into_iter().enumerate().map(|(i, color)| {
                    circle_button(("hud-color", i), 23.)
                        .bg(rgb(color))
                        .when(slot.color == color, |b| b.child(icon(I::Check, 14., BG)))
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.edit_movie(|e| e.adjust_slot(|v| v.color = color), cx)
                        }))
                        .test_support()
                })),
        )
        .children([true, false].into_iter().map(|size| {
            let name = if size { "大小" } else { "不透明度" };
            let value = if size { slot.scale } else { slot.opacity };
            let step = |higher: bool| {
                let delta = if higher { 0.1 } else { -0.1 };
                button((
                    if size { "hud-size" } else { "hud-alpha" },
                    usize::from(higher),
                ))
                .size(px(27.))
                .bg(rgb(CARD))
                .child(if higher { "+" } else { "−" })
                .on_click(cx.listener(move |s, _, _, cx| {
                    s.edit_movie(
                        |e| {
                            e.adjust_slot(|v| {
                                if size {
                                    v.scale = (v.scale + delta).clamp(0.5, 1.8)
                                } else {
                                    v.opacity = (v.opacity + delta).clamp(0.1, 1.)
                                }
                            })
                        },
                        cx,
                    )
                }))
                .test_support()
            };
            row()
                .gap(px(8.))
                .child(text(name, 12., MUTED))
                .child(space())
                .child(step(false))
                .child(
                    strong(format!("{:.0}%", 100. * value), 12., INK)
                        .w(px(40.))
                        .text_center(),
                )
                .child(step(true))
        }))
        .child(
            button("hud-default")
                .bg(rgb(SOFT))
                .child(strong("存为默认布局", 12., ACCENT))
                .on_click(cx.listener(|s, _, _, cx| s.save_movie_style(cx)))
                .test_support(),
        )
        .child(row().gap(px(7.)).children([false, true].map(|save| {
            option(
                if save { "hud-export" } else { "hud-import" },
                if save { "导出布局" } else { "导入布局" },
                false,
            )
            .on_click(cx.listener(move |s, _, _, cx| s.pick_movie_layout(save, cx)))
            .test_support()
        })))
    }

    pub(super) fn movie_frame(
        &self,
        e: &Editor,
        w: f32,
        h: f32,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let bounds = Rc::new(Cell::new(Bounds::<Pixels>::default()));
        let locate = {
            let bounds = bounds.clone();
            move |p: Point<Pixels>| {
                let r = bounds.get();
                (
                    (f32::from(p.x - r.left()) / w).clamp(0., 1.),
                    (f32::from(p.y - r.top()) / h).clamp(0., 1.),
                )
            }
        };
        let a = locate.clone();
        let editing = e.page == Page::Hud && !e.loading && !e.playing;
        let slot = e.slot();
        let [left, top, width, height] = e.config.style.overlay.rect(e.selection);
        let end = || {
            cx.listener(|s, _: &MouseUpEvent, _, cx| {
                if s.preview
                    .editor
                    .as_ref()
                    .is_some_and(|e| e.moving.is_some())
                {
                    s.finish_movie_drag(cx);
                }
            })
        };
        div()
            .relative()
            .id("movie-frame")
            .overflow_hidden()
            .rounded(px(9.))
            .w(px(w))
            .h(px(h))
            .flex_shrink_0()
            .bg(rgb(BG))
            .when_some(e.thumbnail.clone(), |r, frame| {
                r.child(
                    img(frame)
                        .size_full()
                        .rounded(px(9.))
                        .object_fit(ObjectFit::Contain),
                )
            })
            .when(e.thumbnail.is_none(), |r| {
                r.child(col().size_full().items_center().justify_center().child(
                    if let Some(error) = &e.error {
                        text(error.clone(), 13., GOLD)
                    } else {
                        loading("正在绘制视频预览…")
                    },
                ))
            })
            .when(editing, |r| {
                r.cursor_pointer()
                    .child(
                        div().absolute().inset_0().child(
                            canvas(move |r, _, _| bounds.set(r), |_, _, _, _| {}).size_full(),
                        ),
                    )
                    .when(slot.enabled, |r| {
                        r.child(
                            div()
                                .absolute()
                                .left(px(left * w))
                                .top(px(top * h))
                                .w(px(width * w))
                                .h(px(height * h))
                                .border_2()
                                .border_color(rgb(MINT))
                                .bg(rgb(MINT).opacity(0.14))
                                .rounded(px(4.)),
                        )
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |s, event: &MouseDownEvent, window, cx| {
                            window.focus(&s.focus, cx);
                            let Some(e) = s.preview.editor.as_mut() else {
                                return;
                            };
                            let (x, y) = a(event.position);
                            let chosen = Item::ALL.into_iter().rev().find(|&item| {
                                let slot = e.config.style.overlay.slots[item as usize];
                                let [left, top, w, h] = e.config.style.overlay.rect(item);
                                slot.enabled
                                    && x >= left
                                    && x <= left + w
                                    && y >= top
                                    && y <= top + h
                            });
                            if let Some(item) = chosen {
                                e.selection = item;
                                let [left, top, _, _] = e.config.style.overlay.rect(item);
                                e.moving = Some((x - left, y - top));
                            } else {
                                let item = e.selection;
                                let [_, _, w, h] = e.config.style.overlay.rect(item);
                                e.moving = Some((w * 0.5, h * 0.5));
                                e.adjust_slot(|slot| slot.enabled = true);
                                e.config.style.overlay.place(item, x - w * 0.5, y - h * 0.5);
                            }
                            cx.notify();
                        }),
                    )
                    .on_mouse_move(cx.listener(move |s, event: &MouseMoveEvent, _, cx| {
                        let Some(e) = s.preview.editor.as_mut() else {
                            return;
                        };
                        let Some((dx, dy)) = e.moving else { return };
                        if !event.dragging() {
                            s.finish_movie_drag(cx);
                            return;
                        }
                        let (x, y) = locate(event.position);
                        let item = e.selection;
                        e.config.style.overlay.place(item, x - dx, y - dy);
                        cx.notify();
                    }))
                    .on_mouse_up(MouseButton::Left, end())
                    .on_mouse_up_out(MouseButton::Left, end())
            })
            .test_support()
    }
}
