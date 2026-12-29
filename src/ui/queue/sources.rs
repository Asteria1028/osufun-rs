//! 下载队列右侧的批量表单与设置入口。
use super::*;

impl Studio {
    pub(super) fn queue_settings(&self, pane: f32, cx: &mut Context<Self>) -> Div {
        let settings = col()
            .gap(px(13.))
            .px(px(20.))
            .py(px(20.))
            .child(
                row()
                    .gap(px(9.))
                    .child(icon(I::ListPlus, 20., PINK))
                    .child(strong("批量下载", 18., INK))
                    .child(space())
                    .child(text(
                        if self.library.settings.skip_installed {
                            "自动跳过已有谱面"
                        } else {
                            "未启用曲库查重"
                        },
                        12.,
                        MUTED,
                    )),
            )
            .child(
                row()
                    .gap(px(4.))
                    .rounded(px(10.))
                    .bg(rgb(BG))
                    .p(px(4.))
                    .children(
                        [(false, "按上架日期"), (true, "ID / 链接")]
                            .into_iter()
                            .map(|(manual, label)| {
                                button(("source", manual as usize))
                                    .flex_1()
                                    .h(px(31.))
                                    .child(motion::selection(manual == self.bulk.manual, RAISED))
                                    .child(label)
                                    .when(manual != self.bulk.manual, |b| b.text_color(rgb(FAINT)))
                                    .on_click(cx.listener(move |s, _, _, cx| {
                                        if s.bulk.scan.is_none() {
                                            s.bulk.manual = manual;
                                            s.settings_scroll.set_offset(Default::default());
                                            cx.notify();
                                        }
                                    }))
                                    .test_support()
                            }),
                    ),
            )
            .child(motion::enter(
                ("batch-form", self.bulk.manual as usize),
                if self.bulk.manual {
                    self.manual_settings(cx)
                } else {
                    self.date_settings(cx)
                },
                6.,
                0,
            ))
            .child(rule())
            .child(
                button("queue-library")
                    .tooltip({
                        let hint = self.bulk.library_status();
                        move |w, cx| Tooltip::new(hint.clone()).build(w, cx)
                    })
                    .bg(rgb(CARD))
                    .w_full()
                    .h(px(42.))
                    .px(px(11.))
                    .child(icon(
                        I::Database,
                        16.,
                        if self.bulk.count().is_some() {
                            MINT
                        } else {
                            GOLD
                        },
                    ))
                    .child(
                        text(
                            if self.bulk.indexing() || self.bulk.count().is_some() {
                                self.bulk.library_status()
                            } else {
                                "检查曲库路径".into()
                            },
                            12.,
                            MUTED,
                        )
                        .flex_1()
                        .truncate(),
                    )
                    .child(icon(I::ChevronRight, 15., FAINT))
                    .on_click(cx.listener(|s, _, w, cx| {
                        w.focus(&s.focus, cx);
                        s.settings_page(crate::studio::Section::Lazer, cx)
                    })),
            )
            .child(
                button("queue-settings-link")
                    .bg(rgb(CARD))
                    .w_full()
                    .h(px(46.))
                    .px(px(11.))
                    .child(icon(I::Settings, 16., ACCENT))
                    .child(strong("下载设置", 13., INK))
                    .child(space())
                    .child(text(
                        format!(
                            "{} 并行 · {}",
                            self.library.concurrency,
                            if self.library.auto_import {
                                "自动导入"
                            } else {
                                "手动导入"
                            }
                        ),
                        12.,
                        MUTED,
                    ))
                    .child(icon(I::ChevronRight, 15., FAINT))
                    .on_click(cx.listener(|s, _, w, cx| {
                        w.focus(&s.focus, cx);
                        s.settings_page(crate::studio::Section::Downloads, cx)
                    }))
                    .test_support(),
            );
        col()
            .w(px(pane))
            .flex_shrink_0()
            .bg(rgb(PANEL))
            .border_l_1()
            .border_color(rgb(LINE))
            .child(
                self.scroll_frame(
                    "settings-bar",
                    &self.settings_scroll,
                    col()
                        .id("queue-settings")
                        .size_full()
                        .overflow_y_scroll()
                        .lock_scroll_axis()
                        .track_scroll(&self.settings_scroll)
                        .child(settings.flex_shrink_0()),
                ),
            )
    }
}
