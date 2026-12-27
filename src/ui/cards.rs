//! 成绩卡工作区。布局和图片清晰度使用同一套宽高约束，缩放比例按当前窗口取值。
//! 只将导出动作绑定到渲染完成的版本，调整选项不会让过期结果写入剪贴板。
use super::*;
use crate::{
    scorecard::{Layout, Palette, Template},
    studio::cards::{Backdrop, CardView, Editor},
};

mod controls;

fn toolbar(c: &Editor, cx: &mut Context<Studio>) -> Div {
    let ready = c.ready();
    let zoom = c.view == CardView::Preview;
    row()
        .gap(px(10.))
        .flex_shrink_0()
        .child(
            action(
                "leave-cards",
                I::ArrowLeft,
                if zoom { "返回编辑" } else { "返回" },
                false,
            )
            .tooltip(|w, cx| Tooltip::new("返回  Esc").build(w, cx))
            .on_click(cx.listener(|s, _, w, cx| {
                w.focus(&s.focus, cx);
                s.back_from_cards(cx);
            }))
            .test_support(),
        )
        .child(divider())
        .child(icon(I::Image, 20., ACCENT))
        .child(strong("成绩卡", 20., INK))
        .when(c.output.is_none() && c.preview().is_some(), |r| {
            r.child(Spinner::new().color(rgb(PINK).into()))
                .child(text("更新中", 12., MUTED))
        })
        .child(space())
        .child(
            action("copy-card", I::Copy, "复制图片", false)
                .opacity(if ready { 1. } else { 0.45 })
                .when(ready, |b| {
                    b.on_click(cx.listener(|s, _, _, cx| s.copy_card(cx)))
                        .tooltip(|w, cx| Tooltip::new("复制图片  Ctrl+C").build(w, cx))
                })
                .test_support(),
        )
        .child(
            action(
                "save-card",
                I::Download,
                if c.saving {
                    "保存中…"
                } else {
                    "保存 PNG"
                },
                true,
            )
            .opacity(if ready { 1. } else { 0.45 })
            .when(ready, |b| {
                b.on_click(cx.listener(|s, _, _, cx| s.save_card(cx)))
                    .tooltip(|w, cx| Tooltip::new("保存 PNG  Ctrl+S").build(w, cx))
            })
            .test_support(),
        )
}

fn panel_width(width: f32) -> f32 {
    if width < 960. { 278. } else { 312. }
}

fn canvas_width(width: f32, height: f32, zoom: bool) -> f32 {
    // 扣除应用和编辑器标题栏、选项栏与内边距，以较短一边限制 16:9 画布。
    let available_w = width
        - 32.
        - if zoom {
            4.
        } else {
            panel_width(width) + 14. + 30.
        };
    let available_h = height - 138. - if zoom { 4. } else { 68. };
    available_w.min(available_h * 16. / 9.).max(1.)
}

fn preview(c: &Editor, w: f32, cx: &mut Context<Studio>) -> Div {
    let zoom = c.view == CardView::Preview;
    let frame = if let Some(image) = c.preview() {
        div()
            .id("card-preview")
            .relative()
            .w(px(w))
            .h(px(w * 9. / 16.))
            .rounded(px(10.))
            .shadow_lg()
            .flex_shrink_0()
            .cursor_pointer()
            .on_click(cx.listener(move |s, _, w, cx| {
                w.focus(&s.focus, cx);
                s.card_view(
                    if zoom {
                        CardView::Edit
                    } else {
                        CardView::Preview
                    },
                    cx,
                );
            }))
            .child(
                img(image.clone())
                    .size_full()
                    .rounded(px(10.))
                    .object_fit(ObjectFit::Contain),
            )
            .test_support()
            .into_any_element()
    } else if let Some(err) = &c.error {
        empty(I::Image, "未能绘制成绩卡", err).into_any_element()
    } else {
        loading("正在绘制成绩卡…").into_any_element()
    };

    col()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .items_center()
        .justify_center()
        .when(!zoom, |el| {
            el.rounded(px(15.))
                .border_1()
                .border_color(rgb(LINE))
                .bg(linear_gradient(
                    140.,
                    linear_color_stop(rgb(PANEL), 0.),
                    linear_color_stop(rgb(CARD), 1.),
                ))
                .p(px(13.))
                .gap(px(9.))
        })
        .child(frame)
        .when(!zoom, |el| {
            el.child(
                row()
                    .w(px(w))
                    .flex_shrink_0()
                    .gap(px(6.))
                    .child(text("1600 × 900", 12., MUTED))
                    .when(c.options.anonymous, |r| {
                        r.child(divider())
                            .child(icon(I::ShieldCheck, 14., MINT))
                            .child(text("已匿名", 12., MINT))
                    })
                    .child(space())
                    .when(c.preview().is_some(), |r| {
                        r.child(
                            button("card-zoom")
                                .h(px(29.))
                                .px(px(9.))
                                .text_color(rgb(INK))
                                .child(icon(I::ScanLine, 16., ACCENT))
                                .child("放大预览")
                                .on_click(cx.listener(|s, _, w, cx| {
                                    w.focus(&s.focus, cx);
                                    s.card_view(CardView::Preview, cx);
                                }))
                                .test_support(),
                        )
                    }),
            )
        })
}

fn compare_list(s: &Studio, c: &Editor, cx: &mut Context<Studio>) -> Div {
    let list = uniform_list(
        "card-candidates",
        c.choices(),
        cx.processor(|s, range: std::ops::Range<usize>, _, cx| {
            range
                .filter_map(|i| {
                    let c = s.cards.as_ref()?;
                    let p = c.candidate(i)?;
                    let same = p.beatmap.id > 0 && p.beatmap.id == c.play().beatmap.id;
                    let selected = i == c.options.compare;
                    Some(
                        div().pb(px(5.)).pr(px(14.)).child(
                            col()
                                .id(("compare-card", i))
                                .h(px(70.))
                                .p(px(9.))
                                .gap(px(5.))
                                .justify_center()
                                .bg(rgb(if selected { SOFT } else { CARD }))
                                .rounded(px(9.))
                                .cursor_pointer()
                                .hover(|s| s.bg(rgb(HOVER)))
                                .child(
                                    row()
                                        .gap(px(4.))
                                        .when(same, |r| r.child(text("同谱", 11., MINT)))
                                        .child(
                                            strong(p.beatmapset.title.clone(), 13., INK)
                                                .flex_1()
                                                .min_w_0()
                                                .truncate(),
                                        )
                                        .when(selected, |r| r.child(icon(I::Check, 14., ACCENT))),
                                )
                                .child(
                                    row()
                                        .gap(px(5.))
                                        .child(text(p.time(), 11., MUTED))
                                        .child(
                                            text(p.mods_text(), 11., ACCENT).truncate().min_w_0(),
                                        )
                                        .child(space())
                                        .child(
                                            strong(format!("{:.2}%", p.accuracy * 100.), 12., INK)
                                                .flex_shrink_0(),
                                        ),
                                )
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    s.edit_card(|o| o.compare = i, cx);
                                    s.card_view(CardView::Edit, cx);
                                }))
                                .test_support(),
                        ),
                    )
                })
                .collect()
        }),
    )
    .track_scroll(&c.comparisons)
    .size_full();
    col()
        .size_full()
        .gap(px(8.))
        .child(
            row()
                .gap(px(8.))
                .pr(px(14.))
                .child(
                    tool("compare-cancel", I::ArrowLeft, "返回编辑  Esc")
                        .on_click(cx.listener(|s, _, _, cx| s.card_view(CardView::Edit, cx))),
                )
                .child(strong("选择对照成绩", 15., INK))
                .child(space())
                .child(text(format!("{} 局", c.choices()), 12., MUTED)),
        )
        .child(s.scroll_frame("score-pick-scroll", &c.comparisons, list))
}

impl Studio {
    pub(super) fn editor_pixels(&self, window: &Window) -> f32 {
        let viewport = window.viewport_size();
        let width = f32::from(viewport.width);
        canvas_width(
            width - self.nav_width(width),
            f32::from(viewport.height),
            false,
        ) * window.scale_factor()
    }

    pub(super) fn card_page(
        &self,
        c: &Editor,
        width: f32,
        height: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let panel_width = panel_width(width);
        let zoom = c.view == CardView::Preview;
        let stage = preview(c, canvas_width(width, height, zoom), cx);
        col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .p(px(16.))
            .gap(px(14.))
            .child(toolbar(c, cx))
            .child(
                row()
                    .items_stretch()
                    .flex_1()
                    .min_h_0()
                    .gap(px(14.))
                    .child(motion::enter(("card-stage", zoom as usize), stage, 6., 0))
                    .when(!zoom, |r| {
                        let content = if c.view == CardView::Compare {
                            compare_list(self, c, cx)
                        } else {
                            self.scroll_frame(
                                "card-scroll",
                                &c.scroll,
                                col()
                                    .id("card-edit")
                                    .size_full()
                                    .overflow_y_scroll()
                                    .lock_scroll_axis()
                                    .track_scroll(&c.scroll)
                                    .child(controls::options(c, cx)),
                            )
                        };
                        r.child(
                            panel()
                                .flex_shrink_0()
                                .w(px(panel_width))
                                .min_h_0()
                                .pl(px(14.))
                                .py(px(14.))
                                .child(motion::enter(
                                    ("card-settings", c.view as usize),
                                    content,
                                    6.,
                                    20,
                                )),
                        )
                    }),
            )
    }
}
