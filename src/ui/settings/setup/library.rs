//! 从首次引导、播放器和曲库工具进入设置时，数据目录在首屏用同一个入口处理。
use super::*;

impl Studio {
    pub(super) fn storage_settings(&self, cx: &mut Context<Self>) -> Div {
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
            .gap(px(9.))
            .child(
                row()
                    .gap(px(7.))
                    .child(caption(I::Database, "游戏曲库"))
                    .child(space())
                    .when(!self.bulk.editing_directory, |r| {
                        r.child(
                            button("edit-path")
                                .min_w(px(88.))
                                .px(px(7.))
                                .child(icon(I::Pencil, 13., MUTED))
                                .child("输入路径")
                                .h(px(28.))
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
                                }))
                                .test_support(),
                        )
                    })
                    .child(
                        button("auto-dir")
                            .px(px(7.))
                            .h(px(28.))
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
                            }))
                            .test_support(),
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
                        .child(
                            tool("cancel-dir", I::X, "取消编辑")
                                .test_support()
                                .on_click(cx.listener(|s, _, w, cx| {
                                    s.bulk.editing_directory = false;
                                    w.focus(&s.focus, cx);
                                    cx.notify();
                                })),
                        ),
                )
            })
            .when(!self.bulk.editing_directory, |el| {
                el.child(
                    button("data-path")
                        .w_full()
                        .px(px(10.))
                        .h(px(36.))
                        .bg(rgb(CARD))
                        .child(icon(I::FolderOpen, 16., MUTED))
                        .child(text(path, 13., INK).min_w_0().truncate().flex_1())
                        .child(strong("浏览", 13., ACCENT).flex_shrink_0())
                        .tooltip(move |w, cx| Tooltip::new(hint.clone()).build(w, cx))
                        .on_click(cx.listener(|s, _, _, cx| s.choose_bulk_path(false, cx)))
                        .test_support(),
                )
            })
            .child(if self.bulk.editing_directory {
                text(
                    "选择同时包含 client.realm 和 files 的 osu!lazer 数据目录。",
                    12.,
                    MUTED,
                )
            } else if self.bulk.count().is_some() || self.bulk.indexing() {
                text(
                    self.bulk.library_status(),
                    12.,
                    if self.bulk.indexing() { MUTED } else { MINT },
                )
            } else {
                row()
                    .gap(px(6.))
                    .child(
                        text(
                            "无法读取曲库，请确认目录中包含 client.realm 和 files。",
                            12.,
                            GOLD,
                        )
                        .min_w_0(),
                    )
                    .child(info_tip("library-error", self.bulk.library_status()))
            })
    }
}
