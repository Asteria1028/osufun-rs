//! 成绩卡的画布和导出共用同一渲染结果。设置区独立滚动，窄窗口也可直接复制或保存。
use super::*;
use crate::{
    scorecard::{Layout, Palette, Template},
    studio::cards::{Backdrop, Editor},
};

fn choice(id: impl Into<ElementId>, label: &'static str, selected: bool) -> Stateful<Div> {
    button(id)
        .h(px(32.))
        .flex_1()
        .min_w_0()
        .text_size(px(12.5))
        .bg(rgb(if selected { SOFT } else { CARD }))
        .text_color(rgb(if selected { ACCENT } else { MUTED }))
        .child(label)
}

fn group(label: &'static str) -> Div {
    col()
        .gap(px(7.))
        .flex_shrink_0()
        .child(strong(label, 13., INK))
}

impl Studio {
    pub(super) fn card_page(
        &self,
        c: &Editor,
        width: f32,
        height: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let opts = &c.options;
        let ready = c.output.is_some() && !c.saving;
        let top = row()
            .flex_shrink_0()
            .gap(px(10.))
            .child(
                tool("leave-cards", I::ArrowLeft, "返回个人数据  Esc")
                    .bg(rgb(CARD))
                    .on_click(cx.listener(|s, _, w, cx| {
                        w.focus(&s.focus, cx);
                        s.close_cards(cx);
                    }))
                    .test_support(),
            )
            .child(strong("成绩卡", 21., INK))
            .when(width >= 850., |r| {
                r.child(text("1600 × 900   PNG", 12., MUTED))
            })
            .child(space())
            .child(
                action("copy-card", I::Copy, "复制图片", false)
                    .opacity(if ready { 1. } else { 0.45 })
                    .when(ready, |b| {
                        b.on_click(cx.listener(|s, _, _, cx| s.copy_card(cx)))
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
                })
                .test_support(),
            );
        let mut templates = group("卡片模板");
        for (i, pair) in Template::ALL.chunks(2).enumerate() {
            let mut line = row().gap(px(7.));
            for (j, &t) in pair.iter().enumerate() {
                let why = c.unavailable(t);
                line = line.child(
                    choice(("card-template", i * 2 + j), t.label(), opts.template == t)
                        .when_some(why, |b, hint| {
                            b.opacity(0.47)
                                .tooltip(move |w, cx| Tooltip::new(hint).build(w, cx))
                        })
                        .on_click(
                            cx.listener(move |s, _, _, cx| s.edit_card(|o| o.template = t, cx)),
                        ),
                );
            }
            templates = templates.child(line);
        }
        if opts.template == Template::Compare
            && let Some(other) = c.other()
        {
            let n = c.choices();
            templates = templates.child(
                col()
                    .gap(px(4.))
                    .p(px(8.))
                    .rounded(px(9.))
                    .bg(rgb(BG))
                    .child(
                        row()
                            .gap(px(5.))
                            .child(tool("previous-score", I::ArrowLeft, "上一局").on_click(
                                cx.listener(move |s, _, _, cx| {
                                    s.edit_card(|o| o.compare = (o.compare + n - 1) % n, cx)
                                }),
                            ))
                            .child(space())
                            .child(text(
                                format!("对比成绩  {} / {n}", opts.compare + 1),
                                12.,
                                MUTED,
                            ))
                            .child(space())
                            .child(tool("next-score", I::ArrowRight, "下一局").on_click(
                                cx.listener(move |s, _, _, cx| {
                                    s.edit_card(|o| o.compare = (o.compare + 1) % n, cx)
                                }),
                            )),
                    )
                    .child(strong(other.beatmapset.title.clone(), 13., INK).truncate())
                    .child(
                        text(
                            format!(
                                "{}  ·  {:.2}%  ·  {}",
                                other.time(),
                                100. * other.accuracy,
                                other.mods_text()
                            ),
                            12.,
                            MUTED,
                        )
                        .truncate(),
                    ),
            );
        }
        if opts.template == Template::Daily {
            templates = templates.child(text(
                format!("仅统计已载入的同日成绩，共 {} 局", c.day_count()),
                12.,
                MINT,
            ));
        }
        let colors =
            Palette::ALL
                .into_iter()
                .zip([ACCENT, 0xff7ca6, 0x56dbef, 0xc7a5ff])
                .enumerate()
                .fold(row().gap(px(5.)), |r, (i, (palette, color))| {
                    r.child(
                        choice(("card-color", i), palette.label(), palette == opts.palette)
                            .text_color(rgb(color))
                            .on_click(cx.listener(move |s, _, _, cx| {
                                s.edit_card(|o| o.palette = palette, cx)
                            })),
                    )
                });
        let layout =
            Layout::ALL
                .into_iter()
                .enumerate()
                .fold(row().gap(px(7.)), |r, (i, layout)| {
                    r.child(
                        choice(("card-layout", i), layout.label(), opts.layout == layout).on_click(
                            cx.listener(move |s, _, _, cx| s.edit_card(|o| o.layout = layout, cx)),
                        ),
                    )
                });
        let photo = matches!(opts.backdrop, Backdrop::Photo(_));
        let background = group("背景")
            .child(
                row()
                    .gap(px(6.))
                    .child(
                        choice("card-map", "谱面", matches!(opts.backdrop, Backdrop::Map))
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.edit_card(|o| o.backdrop = Backdrop::Map, cx)
                            })),
                    )
                    .child(
                        choice(
                            "card-gradient",
                            "渐变",
                            matches!(opts.backdrop, Backdrop::Gradient),
                        )
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.edit_card(|o| o.backdrop = Backdrop::Gradient, cx)
                        })),
                    )
                    .child(
                        choice(
                            "card-photo",
                            if photo {
                                "更换图片"
                            } else {
                                "自选图片"
                            },
                            photo,
                        )
                        .on_click(cx.listener(|s, _, _, cx| s.card_photo(cx)))
                        .test_support(),
                    ),
            )
            .when(
                c.output.as_ref().is_some_and(|v| !v.used_photo)
                    && !matches!(opts.backdrop, Backdrop::Gradient),
                |b| {
                    b.child(text(
                        if photo {
                            "图片无法读取或过大，已显示渐变"
                        } else {
                            "暂无本地背景，已显示渐变"
                        },
                        12.,
                        GOLD,
                    ))
                },
            );
        let privacy = group("隐私").child(
            row()
                .gap(px(7.))
                .child(
                    choice(
                        "card-anon",
                        if opts.anonymous {
                            "已匿名"
                        } else {
                            "匿名展示"
                        },
                        opts.anonymous,
                    )
                    .on_click(
                        cx.listener(|s, _, _, cx| s.edit_card(|o| o.anonymous = !o.anonymous, cx)),
                    )
                    .test_support(),
                )
                .child(
                    choice(
                        "card-avatar",
                        if opts.anonymous || opts.no_avatar {
                            "头像已隐藏"
                        } else {
                            "隐藏头像"
                        },
                        opts.anonymous || opts.no_avatar,
                    )
                    .when(opts.anonymous, |b| b.opacity(0.55))
                    .when(!opts.anonymous, |b| {
                        b.on_click(cx.listener(|s, _, _, cx| {
                            s.edit_card(|o| o.no_avatar = !o.no_avatar, cx)
                        }))
                    }),
                ),
        );
        let edit = col()
            .flex_shrink_0()
            .pr(px(14.))
            .gap(px(16.))
            .child(templates)
            .child(privacy)
            .child(group("主题色").child(colors))
            .child(background)
            .when(
                !matches!(opts.template, Template::Compare | Template::Daily),
                |e| e.child(group("图文布局").child(layout)),
            );
        let panel_width = if width < 960. { 274. } else { 310. };
        let settings = panel()
            .flex_shrink_0()
            .w(px(panel_width))
            .min_h_0()
            .pl(px(14.))
            .py(px(14.))
            .child(
                self.scroll_frame(
                    "card-scroll",
                    &c.scroll,
                    col()
                        .id("card-edit")
                        .size_full()
                        .overflow_y_scroll()
                        .lock_scroll_axis()
                        .track_scroll(&c.scroll)
                        .child(edit),
                ),
            );
        let w = (width - panel_width - 88.)
            .min((height - 238.).max(180.) * 16. / 9.)
            .max(240.);
        let canvas = if let Some(output) = &c.output {
            div()
                .w(px(w))
                .h(px(w * 9. / 16.))
                .rounded(px(12.))
                .overflow_hidden()
                .id("card-preview")
                .child(
                    img(output.image.clone())
                        .size_full()
                        .object_fit(ObjectFit::Contain),
                )
                .test_support()
                .into_any_element()
        } else if let Some(err) = &c.error {
            empty(I::Image, "未能绘制成绩卡", err).into_any_element()
        } else {
            loading("正在绘制成绩卡…").into_any_element()
        };
        let preview = panel()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .p(px(18.))
            .items_center()
            .justify_center()
            .gap(px(12.))
            .child(
                strong(c.play().beatmapset.title.clone(), 16., INK)
                    .max_w_full()
                    .truncate(),
            )
            .child(canvas)
            .child(
                text(
                    format!(
                        "{}   ·   {}   ·   {:.2}%   ·   {}",
                        c.play().time(),
                        c.play().mods_text(),
                        c.play().accuracy * 100.,
                        c.play().rank
                    ),
                    13.,
                    MUTED,
                )
                .max_w_full()
                .truncate(),
            );
        col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .p(px(16.))
            .gap(px(14.))
            .child(top)
            .child(
                row()
                    .items_stretch()
                    .flex_1()
                    .min_h_0()
                    .gap(px(14.))
                    .child(preview)
                    .child(settings),
            )
    }
}
