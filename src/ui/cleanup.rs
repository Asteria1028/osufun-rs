//! 曲库清理页。筛选表单和虚拟列表行独立绘制，本页组合筛选结果和操作栏。
mod filters;
mod row;
use super::*;
use crate::{lazer::cleanup::Protection, studio::Confirm};
use filters::active_filters;
use std::ops::Range;

fn kept_by(rules: Protection) -> String {
    let mut labels = Vec::with_capacity(3);
    for (name, count) in [
        ("本机成绩", rules.scored),
        ("lazer 合集", rules.collected),
        ("osu!fun 收藏", rules.favorite),
    ] {
        if count > 0 {
            labels.push(format!("{name} {count} 套"));
        }
    }
    labels.join("  ·  ")
}

impl Studio {
    pub(super) fn cleanup_page(&self, pane: f32, width: f32, cx: &mut Context<Self>) -> Div {
        let c = &self.cleanup;
        let count = c.selected.len();
        let all = count == c.rows.len() && count != 0;
        let mut list = col().flex_1().min_w_0().min_h_0().child(
            row()
                .h(px(71.))
                .flex_shrink_0()
                .gap(px(10.))
                .px(px(20.))
                .child(strong("曲库清理", 21., INK))
                .when_some(c.snapshot.as_ref(), |r, s| {
                    r.child(text(format!("本机 {} 套", s.total), 13., MUTED))
                })
                .child(space())
                .when(c.undo.is_some(), |r| {
                    r.child(
                        action("undo-maps", I::RotateCcw, "撤销上次", false)
                            .when(c.scanning, |b| b.opacity(0.5))
                            .on_click(cx.listener(|s, _, w, cx| {
                                w.focus(&s.focus, cx);
                                if !s.cleanup.scanning {
                                    s.confirm(Confirm::UndoMaps, cx)
                                }
                            }))
                            .test_support(),
                    )
                })
                .child(
                    action("rescan-library", I::RefreshCw, "重新扫描", false)
                        .when(c.scanning, |b| b.opacity(0.5))
                        .on_click(cx.listener(|s, _, w, cx| {
                            w.focus(&s.focus, cx);
                            s.scan_library(cx)
                        }))
                        .test_support(),
                ),
        );
        if let Some(scan) = &c.snapshot {
            let ignored = scan.total.saturating_sub(scan.entries.len());
            list = list.child(
                row()
                    .gap(px(8.))
                    .mx(px(20.))
                    .mb(px(13.))
                    .flex_shrink_0()
                    .child(strong(format!("可选 {} 套", c.rows.len()), 14., ACCENT))
                    .when(c.protected.total > 0, |r| {
                        let reasons = kept_by(c.protected);
                        r.child(
                            button("protected-sets")
                                .h(px(24.))
                                .px(px(6.))
                                .gap(px(4.))
                                .bg(rgb(CARD))
                                .child(icon(I::ShieldCheck, 13., MINT))
                                .child(text(format!("保留 {} 套", c.protected.total), 12., MINT))
                                .tooltip(move |w, cx| {
                                    Tooltip::new(format!("{reasons}\n点击查看自动保留规则"))
                                        .build(w, cx)
                                })
                                .on_click(cx.listener(|s, _, w, cx| {
                                    w.focus(&s.focus, cx);
                                    s.cleanup.form.scroll_to_bottom();
                                    cx.notify();
                                }))
                                .test_support(),
                        )
                    })
                    .when(ignored > 0, |r| {
                        r.child(text(format!("跳过 {ignored} 套"), 12., MUTED))
                    })
                    .child(space())
                    .child(text(
                        if c.filter.size > 0 {
                            "占用 ↓"
                        } else if c.filter.above {
                            "最低星 ↓"
                        } else {
                            "最高星 ↑"
                        },
                        12.,
                        FAINT,
                    )),
            );
        }
        let summary = active_filters(&c.filter);
        if !summary.is_empty() {
            list = list.child(
                row()
                    .mx(px(20.))
                    .gap(px(6.))
                    .mb(px(10.))
                    .flex_shrink_0()
                    .child(icon(I::SlidersHorizontal, 13., FAINT))
                    .child(
                        text(summary.clone(), 12., MUTED)
                            .truncate()
                            .flex_1()
                            .min_w_0()
                            .id("filter-summary")
                            .tooltip(move |w, cx| Tooltip::new(summary.clone()).build(w, cx))
                            .test_support(),
                    ),
            );
        }
        if c.scanning {
            list = list.child(
                loading(if c.measuring {
                    "正在统计每套谱面的资源占用…"
                } else {
                    "正在读取本机曲库副本…"
                })
                .flex_1(),
            );
        } else if let Some(error) = &c.error {
            list = list.child(
                empty(I::CircleAlert, "暂时无法完成操作", error)
                    .flex_1()
                    .child(
                        action("library-path", I::Settings, "检查 lazer 配置", false).on_click(
                            cx.listener(|s, _, _, cx| {
                                s.settings_page(crate::studio::Section::Lazer, cx)
                            }),
                        ),
                    ),
            );
        } else if let Err(e) = c.filter.limit() {
            list = list.child(empty(I::SlidersHorizontal, "调整筛选条件", &e.to_string()).flex_1());
        } else if c.rows.is_empty() && c.protected.total > 0 {
            let overlap = c.protected.scored + c.protected.collected + c.protected.favorite
                > c.protected.total;
            list = list.child(
                empty(
                    I::ShieldCheck,
                    &format!("符合条件的 {} 套谱面均已保留", c.protected.total),
                    &kept_by(c.protected),
                )
                .flex_1()
                .when(overlap, |el| {
                    el.child(text("同一套谱面可能符合多项保留规则。", 12., FAINT))
                })
                .child(
                    action("view-protection", I::ShieldCheck, "查看保留规则", false)
                        .on_click(cx.listener(|s, _, w, cx| {
                            w.focus(&s.focus, cx);
                            s.cleanup.form.scroll_to_bottom();
                            cx.notify();
                        }))
                        .test_support(),
                ),
            );
        } else if c.rows.is_empty() {
            list = list.child(
                empty(
                    I::ShieldCheck,
                    "没有匹配的谱面集",
                    if c.filter.query.is_empty() {
                        "每个难度都需要满足星级条件。试试调整右侧筛选。"
                    } else {
                        "清空关键词后会保留右侧的筛选条件。"
                    },
                )
                .flex_1()
                .when(!c.filter.query.is_empty(), |el| {
                    el.child(
                        action("cleanup-clear-search", I::X, "清空搜索", false)
                            .on_click(cx.listener(|s, _, w, cx| {
                                s.cleanup
                                    .search
                                    .update(cx, |input, cx| input.set_value("", w, cx));
                                s.cleanup.filter.query.clear();
                                s.cleanup.refilter();
                                w.focus(&s.focus, cx);
                                cx.notify();
                            }))
                            .test_support(),
                    )
                }),
            );
        } else {
            let wide = width - pane >= 710.;
            list = list.child(
                self.scroll_frame(
                    "clean-results-bar",
                    &c.list,
                    uniform_list(
                        "clean-results",
                        c.rows.len(),
                        cx.processor(move |s, range: Range<usize>, _, cx| {
                            range
                                .filter_map(|i| {
                                    s.cleanup
                                        .rows
                                        .get(i)
                                        .map(|&index| s.cleanup_row(index, wide, cx))
                                })
                                .collect()
                        }),
                    )
                    .track_scroll(&c.list)
                    .size_full(),
                ),
            );
        }
        let disabled = c.scanning || c.error.is_some() || c.rows.is_empty();
        let footer = col()
            .flex_shrink_0()
            .px(px(20.))
            .py(px(12.))
            .gap(px(8.))
            .bg(rgb(PANEL))
            .border_t_1()
            .border_color(rgb(LINE))
            .child(
                row()
                    .gap(px(9.))
                    .child(
                        button("select-all-maps")
                            .px(px(12.))
                            .bg(rgb(CARD))
                            .when(disabled, |b| b.opacity(0.5))
                            .child(if all {
                                "取消全选"
                            } else {
                                "全选匹配项"
                            })
                            .on_click(cx.listener(move |s, _, w, cx| {
                                w.focus(&s.focus, cx);
                                if !disabled {
                                    s.cleanup.select_all();
                                    cx.notify();
                                }
                            }))
                            .test_support(),
                    )
                    .child(text(format!("已选 {count} 套"), 13., MUTED))
                    .child(space())
                    .child(
                        action("delete-maps", I::Trash, "删除所选", true)
                            .when(disabled || count == 0, |b| b.opacity(0.45))
                            .on_click(cx.listener(move |s, _, w, cx| {
                                w.focus(&s.focus, cx);
                                if !disabled && !s.cleanup.selected.is_empty() {
                                    s.confirm(Confirm::RemoveMaps, cx)
                                }
                            }))
                            .test_support(),
                    ),
            )
            .child(text(
                "操作前请退出游戏。仅本次运行内可撤销最近一批，启动 lazer 后失效。",
                12.,
                MUTED,
            ));
        row()
            .flex_1()
            .min_h_0()
            .items_stretch()
            .child(list.child(footer))
            .child(self.cleanup_filters(pane, cx))
    }
}
