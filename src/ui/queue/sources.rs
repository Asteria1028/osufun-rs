//! 曲库位置和批量表单的侧栏。
use super::*;

impl Studio {
    pub(in crate::ui) fn storage_settings(&self, cx: &mut Context<Self>) -> Div {
        let auto = self.library.data_dir.is_none();
        let path = self
            .bulk
            .path
            .as_ref()
            .or(self.library.data_dir.as_ref())
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "选择数据目录".into());
        let hint = path.clone();
        col()
            .gap(px(5.))
            .child(
                row()
                    .gap(px(7.))
                    .child(strong("lazer 数据目录", 13., MUTED))
                    .child(space())
                    .child(
                        tool("edit-path", I::Pencil, "手动输入路径")
                            .size(px(25.))
                            .on_click(cx.listener(|s, _, w, cx| {
                                if s.bulk.scan.is_some() {
                                    return;
                                }
                                let initial = s
                                    .library
                                    .data_dir
                                    .as_ref()
                                    .or(s.bulk.path.as_ref())
                                    .map(|p| p.display().to_string())
                                    .unwrap_or_default();
                                s.bulk.editing_directory = true;
                                s.bulk.directory_input.update(cx, |input, cx| {
                                    input.set_value(initial, w, cx);
                                    input.focus(w, cx);
                                });
                                cx.notify();
                            })),
                    )
                    .child(
                        button("auto-dir")
                            .px(px(7.))
                            .h(px(24.))
                            .text_color(rgb(if auto { MINT } else { ACCENT }))
                            .child(if auto { "自动检测" } else { "恢复自动" })
                            .on_click(cx.listener(|s, _, _, cx| {
                                if s.bulk.scan.is_none() {
                                    s.bulk.editing_directory = false;
                                    s.library.data_dir = None;
                                    s.bulk.summary = None;
                                    s.save(cx);
                                    s.refresh_index(cx);
                                }
                            })),
                    )
                    .child(
                        tool("reindex", I::RefreshCw, "重新读取曲库")
                            .size(px(25.))
                            .on_click(cx.listener(|s, _, _, cx| {
                                if s.bulk.scan.is_none() {
                                    s.refresh_index(cx)
                                }
                            })),
                    ),
            )
            .when(self.bulk.editing_directory, |el| {
                el.child(
                    row()
                        .gap(px(4.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(Input::new(&self.bulk.directory_input)),
                        )
                        .child(
                            tool("apply-dir", I::Check, "保存目录")
                                .text_color(rgb(MINT))
                                .on_click(cx.listener(|s, _, w, cx| s.apply_directory(w, cx))),
                        )
                        .child(tool("cancel-dir", I::X, "取消编辑").on_click(cx.listener(
                            |s, _, w, cx| {
                                s.bulk.editing_directory = false;
                                w.focus(&s.focus, cx);
                                cx.notify();
                            },
                        ))),
                )
            })
            .when(!self.bulk.editing_directory, |el| {
                el.child(
                    button("data-path")
                        .w_full()
                        .px(px(10.))
                        .h(px(36.))
                        .bg(rgb(CARD))
                        .child(text(path, 12.5, INK).truncate().flex_1())
                        .child(icon(I::FolderOpen, 16., MUTED))
                        .tooltip(move |w, cx| Tooltip::new(hint.clone()).build(w, cx))
                        .on_click(cx.listener(|s, _, _, cx| s.choose_bulk_path(false, cx))),
                )
            })
            .child(text(
                self.bulk.library_status(),
                12.,
                if self.bulk.count().is_some() {
                    MINT
                } else {
                    GOLD
                },
            ))
    }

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
