//! 批量补图和 ID 列表共用同一份下载设置。
use super::*;

impl Studio {
    pub(in crate::ui) fn packages(&self, cx: &mut Context<Self>) -> Div {
        let locked = self.tab == Tab::Downloads && self.bulk.scan.is_some();
        row()
            .gap(px(4.))
            .rounded(px(9.))
            .p(px(4.))
            .bg(rgb(BG))
            .children(
                Package::OPTIONS
                    .into_iter()
                    .enumerate()
                    .map(|(index, kind)| {
                        let on = if self.tab == Tab::Downloads {
                            self.bulk.kind
                        } else {
                            self.library.kind
                        } == kind;
                        button(("package", index))
                            .flex_1()
                            .h(px(30.))
                            .child(motion::selection(on, SOFT))
                            .child(kind.title())
                            .text_color(rgb(if on { ACCENT } else { MUTED }))
                            .when(locked, |b| {
                                b.opacity(0.58).cursor_default().tooltip(|w, cx| {
                                    Tooltip::new("检查期间本批次的下载规格已锁定").build(w, cx)
                                })
                            })
                            .on_click(cx.listener(move |s, _, _, cx| s.select_package(kind, cx)))
                            .test_support()
                    }),
            )
    }

    pub(super) fn manual_settings(&self, cx: &mut Context<Self>) -> Div {
        col()
            .gap(px(12.))
            .child(text("用空格、逗号或换行分隔，自动跳过重复项。", 13., MUTED))
            .child(Textarea::new(&self.batch).h(px(128.)))
            .child(self.packages(cx))
            .child(
                action("batch-add", I::Plus, "加入下载队列", true)
                    .h(px(40.))
                    .on_click(cx.listener(|s, _, w, cx| {
                        if s.library.settings.skip_installed && s.bulk.count().is_none() {
                            s.settings_page(crate::studio::Section::Lazer, cx);
                            s.message("请先核对 lazer 数据目录", cx);
                            return;
                        }
                        let (ids, invalid) = api::parse_batch(&s.batch.read(cx).value());
                        if ids.is_empty() {
                            s.message("请先输入有效的谱面集 ID 或链接", cx);
                            return;
                        }
                        let maps = ids
                            .into_iter()
                            .map(|id| {
                                s.feed
                                    .items
                                    .iter()
                                    .chain(s.library.favorites.iter())
                                    .find(|m| m.sid == id)
                                    .cloned()
                                    .unwrap_or_else(|| Set::from_id(id))
                            })
                            .collect();
                        s.reset_queue_filter(w, cx);
                        s.enqueue_batch(maps, cx);
                        if invalid == 0 {
                            s.batch.update(cx, |b, cx| b.set_value("", w, cx));
                        } else {
                            s.message(format!("已处理有效条目，另有 {invalid} 项无法识别"), cx)
                        }
                    }))
                    .test_support(),
            )
    }

    pub(super) fn date_settings(&self, cx: &mut Context<Self>) -> Div {
        let options = &self.library.catalog;
        let busy = self.bulk.scan.is_some();
        let configured = options.configured();
        let mut form = col()
            .gap(px(11.))
            .child(
                row()
                    .gap(px(5.))
                    .children(MODES.into_iter().enumerate().map(|(i, mode)| {
                        let selected = i == options.mode as usize;
                        button(("batch-mode", i))
                            .flex_1()
                            .h(px(31.))
                            .bg(rgb(CARD))
                            .child(motion::selection(selected, SOFT))
                            .text_color(rgb(if selected { ACCENT } else { MUTED }))
                            .child(mode)
                            .when(!busy, |el| {
                                el.on_click(cx.listener(move |s, _, _, cx| {
                                    s.library.catalog.mode = i as u8;
                                    s.checkpoint_status(cx);
                                    s.bulk.summary = None;
                                    s.save(cx);
                                    cx.notify();
                                }))
                            })
                    })),
            )
            .child(
                row()
                    .gap(px(10.))
                    .child(text("起始日期", 13., MUTED))
                    .child(
                        div()
                            .flex_1()
                            .child(DatePicker::new(&self.bulk.date).w_full().disabled(busy)),
                    )
                    .child(text("至今 · UTC", 12., FAINT)),
            )
            .child(
                row().gap(px(6.)).children(
                    [(false, "全部上架"), (true, "Ranked / Approved")]
                        .into_iter()
                        .map(|(strict, label)| {
                            let selected = options.ranked_only == strict;
                            button(("scope", strict as usize))
                                .flex_1()
                                .h(px(31.))
                                .bg(rgb(CARD))
                                .child(motion::selection(selected, RAISED))
                                .child(label)
                                .text_color(rgb(if selected { INK } else { FAINT }))
                                .tooltip(move |w, cx| {
                                    Tooltip::new(if strict {
                                        "仅 Ranked 和 Approved"
                                    } else {
                                        "包括 Ranked、Approved、Qualified 和 Loved"
                                    })
                                    .build(w, cx)
                                })
                                .when(!busy, |el| {
                                    el.on_click(cx.listener(move |s, _, _, cx| {
                                        s.library.catalog.ranked_only = strict;
                                        s.checkpoint_status(cx);
                                        s.bulk.summary = None;
                                        s.save(cx);
                                        cx.notify();
                                    }))
                                })
                        }),
                ),
            )
            .child(self.packages(cx));
        if !busy && !configured {
            let label = if options.config_error.is_some() {
                "检查官网连接"
            } else {
                "连接 osu! 官网"
            };
            return form.child(
                col()
                    .p(px(12.))
                    .gap(px(9.))
                    .rounded(px(12.))
                    .bg(rgb(CARD))
                    .child(text(
                        "按日期补图需要官网上架记录。也可以切换到「ID / 链接」，直接添加。",
                        12.,
                        MUTED,
                    ))
                    .child(
                        action("config-path", I::KeyRound, label, true)
                            .h(px(36.))
                            .on_click(cx.listener(|s, _, w, cx| {
                                w.focus(&s.focus, cx);
                                s.official_settings_page(cx);
                            }))
                            .test_support(),
                    ),
            );
        }
        if !busy {
            form = form.child(
                button("config-path")
                    .px(px(10.))
                    .bg(rgb(CARD))
                    .child(icon(I::KeyRound, 15., MINT))
                    .child(text("官网连接 · 已配置", 12.5, INK))
                    .child(space())
                    .child(icon(I::ChevronRight, 15., MUTED))
                    .on_click(cx.listener(|s, _, w, cx| {
                        w.focus(&s.focus, cx);
                        s.official_settings_page(cx);
                    }))
                    .test_support(),
            );
        }
        if let Some(label) = self.bulk.checkpoint.clone() {
            form = form.child(
                row()
                    .gap(px(5.))
                    .child(text(label, 12., MUTED).flex_1())
                    .when(!busy, |r| {
                        r.child(
                            tool("rescan-all", I::RefreshCw, "重新全量检查，不添加下载任务")
                                .on_click(cx.listener(|s, _, _, cx| s.start_scan(false, true, cx))),
                        )
                    }),
            );
        }
        if busy {
            form = form.child(
                action("scan-cancel", I::X, "停止检查", false)
                    .h(px(39.))
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.bulk.stop();
                        s.save(cx);
                        s.checkpoint_status(cx);
                        cx.notify();
                    })),
            );
        } else {
            form = form.child(
                row()
                    .gap(px(8.))
                    .child(
                        action("scan-only", I::Search, "仅检查", false)
                            .flex_1()
                            .h(px(39.))
                            .on_click(cx.listener(|s, _, _, cx| s.start_scan(false, false, cx))),
                    )
                    .child(
                        action("auto-download", I::Download, "开始下载", true)
                            .flex_1()
                            .h(px(39.))
                            .on_click(cx.listener(|s, _, _, cx| s.start_scan(true, false, cx))),
                    ),
            );
        }
        form.when_some(self.bulk.summary.clone(), |el, summary| {
            el.child(
                row()
                    .gap(px(7.))
                    .when(busy, |r| r.child(Spinner::new().color(rgb(PINK).into())))
                    .child(text(summary, 12.5, MUTED).flex_1()),
            )
        })
    }
}
