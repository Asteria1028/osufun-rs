//! 练习清单。分组和条目各自滚动，确认操作时保持来源清单和已勾选项可见。
use super::*;
use crate::studio::practice::lists::Edit;

#[cfg(all(test, feature = "ui-tests"))]
mod tests;

impl Studio {
    pub(super) fn practice_lists_page(
        &self,
        width: f32,
        height: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let lists = &self.practice.lists;
        let compact = width < 1040.;
        let active = lists.active();
        let mut body = panel().flex_1().min_h_0().overflow_hidden();
        if let Some(err) = &lists.error {
            let info = err.clone();
            body =
                body.child(
                    row()
                        .flex_shrink_0()
                        .gap(px(7.))
                        .px(px(12.))
                        .py(px(4.))
                        .bg(rgb(SOFT))
                        .child(icon(I::CircleAlert, 15., GOLD))
                        .child(
                            text(err.clone(), 12., GOLD)
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .id("practice-lists-error")
                                .tooltip(move |w, cx| Tooltip::new(info.clone()).build(w, cx)),
                        )
                        .child(tool("practice-lists-dismiss", I::X, "关闭提示").on_click(
                            cx.listener(|s, _, _, cx| {
                                s.practice.lists.error = None;
                                cx.notify()
                            }),
                        )),
                );
        }
        if lists.busy {
            body = body.child(loading("正在处理清单…").flex_1());
        } else {
            if let Some(g) = active {
                let name = g.name.clone();
                body = body.child(
                    row()
                        .flex_shrink_0()
                        .px(px(14.))
                        .gap(px(8.))
                        .h(px(if height < 680. { 56. } else { 68. }))
                        .rounded_t(px(14.))
                        .bg(linear_gradient(
                            145.,
                            linear_color_stop(rgb(SOFT), 0.),
                            linear_color_stop(rgb(PANEL), 1.),
                        ))
                        .child(
                            col()
                                .flex_1()
                                .min_w_0()
                                .gap(px(3.))
                                .child(
                                    strong(name.clone(), 17., INK)
                                        .truncate()
                                        .id("practice-list-name")
                                        .tooltip(move |w, cx| {
                                            Tooltip::new(name.clone()).build(w, cx)
                                        }),
                                )
                                .child(
                                    text(
                                        format!(
                                            "{} 项   ·   已安装 {}   ·   缺图 {}",
                                            number(g.total as u64),
                                            number(g.total.saturating_sub(g.missing) as u64),
                                            number(g.missing as u64)
                                        ),
                                        12.,
                                        MUTED,
                                    )
                                    .truncate(),
                                ),
                        )
                        .when(lists.browsing(), |r| {
                            r.child(
                                tool("practice-list-rename", I::Pencil, "重命名清单")
                                    .on_click(cx.listener(|s, _, w, cx| {
                                        s.edit_practice_list(Edit::Rename, w, cx)
                                    }))
                                    .test_support(),
                            )
                            .child(
                                tool(
                                    "practice-list-export",
                                    I::Share2,
                                    "导出为新 JSON 文件，仅含谱面标识",
                                )
                                .on_click(
                                    cx.listener(|s, _, _, cx| s.pick_practice_list_file(true, cx)),
                                )
                                .test_support(),
                            )
                            .child(
                                tool("practice-list-delete", I::Trash, "删除这份清单")
                                    .on_click(cx.listener(|s, _, w, cx| {
                                        s.edit_practice_list(Edit::Delete, w, cx)
                                    }))
                                    .test_support(),
                            )
                        }),
                );
            }
            if lists.edit != Edit::None || !lists.pending.is_empty() {
                body = body.child(self.list_confirmation(cx));
            } else if let Some(g) = active {
                body = body.child(self.list_actions(g.total, g.missing, compact, cx));
            }
            if let Some(g) = active.filter(|g| g.total > 0) {
                let entries = uniform_list(
                    "practice-list-entries",
                    g.total,
                    cx.processor(move |s, range: Range<usize>, _, cx| {
                        s.practice_entries_range(&range, cx);
                        range.map(|i| s.list_entry_item(i, compact, cx)).collect()
                    }),
                )
                .track_scroll(&lists.entries_scroll)
                .size_full();
                body = body.child(rule()).child(
                    self.scroll_frame(
                        "practice-list-entries-scroll",
                        &lists.entries_scroll,
                        entries,
                    )
                    .flex_1()
                    .min_h_0(),
                );
            } else {
                let (title, note) = if active.is_some() {
                    ("还没有谱面", "选择一个难度，再点「加入清单」。")
                } else if !lists.pending.is_empty() {
                    ("选择目标清单", "选择已有清单，或新建一份。")
                } else {
                    (
                        "给练习谱面分组",
                        "按热身、速度练习或周末挑战整理想练的谱面。",
                    )
                };
                body = body.child(
                    empty(I::ListChecks, title, note)
                        .flex_1()
                        .min_h_0()
                        .when(active.is_some() && lists.browsing(), |el| {
                            el.child(
                                action("practice-list-browse", I::Library, "去曲库选谱", true)
                                    .on_click(cx.listener(|s, _, w, cx| {
                                        w.focus(&s.focus, cx);
                                        s.practice_section(Page::Library, w, cx);
                                    }))
                                    .test_support(),
                            )
                        })
                        .when(lists.edit == Edit::None && active.is_none(), |e| {
                            e.child(
                                action("practice-list-start", I::Plus, "新建清单", true)
                                    .on_click(cx.listener(|s, _, w, cx| {
                                        s.edit_practice_list(Edit::Create, w, cx)
                                    }))
                                    .test_support(),
                            )
                        }),
                );
            }
        }
        row()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .items_stretch()
            .gap(px(if compact { 10. } else { 15. }))
            .child(self.list_groups((width * 0.25).clamp(208., 295.), cx))
            .child(body)
    }

    fn list_groups(&self, width: f32, cx: &mut Context<Self>) -> Div {
        let l = &self.practice.lists;
        let available = l.edit == Edit::None && !l.busy;
        let mut left = panel()
            .w(px(width))
            .flex_shrink_0()
            .min_h_0()
            .overflow_hidden()
            .child(
                row()
                    .h(px(50.))
                    .flex_shrink_0()
                    .gap(px(7.))
                    .pl(px(14.))
                    .pr(px(8.))
                    .child(caption(I::Layers, "我的清单"))
                    .child(text(l.groups.len().to_string(), 12., FAINT))
                    .child(space())
                    .when(available, |r| {
                        r.child(
                            tool("practice-list-new", I::Plus, "新建清单")
                                .on_click(cx.listener(|s, _, w, cx| {
                                    s.edit_practice_list(Edit::Create, w, cx)
                                }))
                                .test_support(),
                        )
                    }),
            )
            .child(rule());
        if l.groups.is_empty() {
            left = left.child(col().flex_1().justify_center().items_center().child(text(
                if l.busy {
                    "读取中…"
                } else {
                    "暂无清单"
                },
                13.,
                MUTED,
            )));
        } else {
            let groups = uniform_list(
                "practice-list-groups",
                l.groups.len(),
                cx.processor(|s, range: Range<usize>, _, cx| {
                    range.map(|i| s.list_group_item(i, cx)).collect()
                }),
            )
            .track_scroll(&l.groups_scroll)
            .size_full();
            left = left.child(
                self.scroll_frame("practice-list-groups-scroll", &l.groups_scroll, groups)
                    .flex_1()
                    .min_h_0(),
            );
        }
        left.child(rule()).child(
            row().p(px(9.)).flex_shrink_0().child(
                action("practice-list-import", I::FolderOpen, "导入清单", false)
                    .w_full()
                    .when(!l.browsing(), |v| v.opacity(0.4))
                    .when(l.browsing(), |v| {
                        v.on_click(cx.listener(|s, _, _, cx| s.pick_practice_list_file(false, cx)))
                    })
                    .tooltip(|w, cx| Tooltip::new("选择 JSON 文件，导入为一份新清单").build(w, cx))
                    .test_support(),
            ),
        )
    }

    fn list_group_item(&self, i: usize, cx: &mut Context<Self>) -> Div {
        let l = &self.practice.lists;
        let row_el = div().h(px(62.)).w_full().p(px(4.)).pr(px(scroll::GUTTER));
        let Some(g) = l.groups.get(i) else {
            return row_el;
        };
        let id = g.id;
        let active = Some(id) == l.current;
        let target = l.edit == Edit::Move(Some(id));
        let choosing = matches!(l.edit, Edit::Move(_));
        let enabled = !l.busy && (l.edit == Edit::None || (choosing && !active));
        let title = g.name.clone();
        let sub = if choosing && active {
            "来源清单".into()
        } else if target {
            "移至此清单".into()
        } else if g.missing > 0 {
            format!("{} 项  ·  {} 缺图", g.total, g.missing)
        } else {
            format!("{} 项", g.total)
        };
        let color = if target {
            MINT
        } else if active {
            ACCENT
        } else {
            INK
        };
        row_el.child(
            button(("practice-group", i))
                .w_full()
                .h(px(54.))
                .px(px(10.))
                .gap(px(8.))
                .justify_start()
                .child(motion::selection(
                    active || target,
                    if target { RAISED } else { SOFT },
                ))
                .child(icon(
                    if target {
                        I::CircleCheck
                    } else {
                        I::ListChecks
                    },
                    17.,
                    color,
                ))
                .child(
                    col()
                        .flex_1()
                        .min_w_0()
                        .gap(px(3.))
                        .child(strong(title.clone(), 13., color).truncate())
                        .child(text(sub, 11.5, if target { MINT } else { MUTED }).truncate()),
                )
                .when(!enabled && !active, |b| b.opacity(0.55))
                .when(enabled, |b| {
                    b.on_click(cx.listener(move |s, _, w, cx| s.choose_practice_list(id, w, cx)))
                })
                .tooltip(move |w, cx| Tooltip::new(title.clone()).build(w, cx))
                .test_support(),
        )
    }

    fn list_entry_item(&self, i: usize, compact: bool, cx: &mut Context<Self>) -> Div {
        let l = &self.practice.lists;
        let el = row()
            .h(px(62.))
            .w_full()
            .pl(px(8.))
            .pr(px(scroll::GUTTER))
            .gap(px(3.));
        let Some(e) = l.entry(i) else {
            return el.child(div().flex_1().h(px(54.)).bg(rgb(CARD)).rounded(px(9.)));
        };
        let picked = l.picked.contains(&e.id);
        let id = e.id;
        let (badge, color) = if e.key.is_none() {
            ("缺图", GOLD)
        } else if e.changed {
            ("其他版本", LILAC)
        } else {
            ("已安装", MINT)
        };
        let title = if e.artist.is_empty() {
            e.title.clone()
        } else {
            format!("{}  ·  {}", e.title, e.artist)
        };
        let subtitle = if e.set_only {
            format!("整套谱面  ·  SID {}", e.sid)
        } else {
            let mode = e
                .mode
                .and_then(|v| MODES.get(v as usize))
                .copied()
                .unwrap_or("单个难度");
            let mut parts = vec![mode.to_owned()];
            if !e.version.is_empty() {
                parts.push(e.version.clone());
            }
            if e.bid > 0 {
                parts.push(format!("BID {}", e.bid));
            }
            if e.sid > 0 && (!compact || e.bid == 0) {
                parts.push(format!("SID {}", e.sid));
            }
            parts.join("  ·  ")
        };
        let tip = format!("{title}\n{subtitle}");
        el.child(
            button(("practice-list-entry", i))
                .h(px(54.))
                .min_w_0()
                .flex_1()
                .justify_start()
                .gap(px(9.))
                .px(px(11.))
                .child(motion::selection(picked, SOFT))
                .when(l.browsing() || picked, |r| {
                    r.child(icon(
                        if picked { I::SquareCheck } else { I::Square },
                        16.,
                        if picked { MINT } else { FAINT },
                    ))
                })
                .child(
                    col()
                        .flex_1()
                        .min_w_0()
                        .gap(px(2.))
                        .child(strong(title, 13., INK).truncate())
                        .child(text(subtitle, 11.5, MUTED).truncate()),
                )
                .child(tag(badge, color).flex_shrink_0())
                .when(l.browsing(), |b| {
                    b.on_click(cx.listener(move |s, _, w, cx| {
                        w.focus(&s.focus, cx);
                        s.toggle_practice_list_entry(id, cx);
                    }))
                })
                .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                .test_support(),
        )
        .when(l.browsing(), |r| {
            if let Some(key) = e.key {
                r.child(
                    tool(
                        ("practice-list-locate", i),
                        I::LocateFixed,
                        if e.set_only {
                            "在曲库查看这套谱面中的一个已安装难度"
                        } else {
                            "在本地曲库中定位"
                        },
                    )
                    .on_click(cx.listener(move |s, _, w, cx| s.practice_locate_map(key, w, cx)))
                    .test_support(),
                )
            } else {
                r.child(div().w(px(34.)).flex_shrink_0())
            }
        })
    }

    fn list_actions(
        &self,
        total: usize,
        missing: usize,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let l = &self.practice.lists;
        let n = l.picked.len();
        let check = total > 0 && n == total;
        let actions = row()
            .h(px(48.))
            .px(px(10.))
            .gap(px(7.))
            .flex_shrink_0()
            .when(total > 0, |r| {
                r.child(
                    button("practice-list-all")
                        .gap(px(5.))
                        .px(px(6.))
                        .child(icon(
                            if check { I::SquareCheck } else { I::Square },
                            15.,
                            if check { MINT } else { MUTED },
                        ))
                        .child(text(if check { "取消全选" } else { "全选" }, 12.5, MUTED))
                        .on_click(cx.listener(|s, _, _, cx| s.select_practice_list_entries(cx)))
                        .test_support(),
                )
            });
        if n > 0 {
            return actions
                .child(strong(format!("已选 {n} 项"), 12.5, ACCENT).truncate())
                .when(!check, |r| {
                    r.child(
                        tool("practice-list-clear", I::X, "取消选择")
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.practice.lists.picked.clear();
                                cx.notify();
                            }))
                            .test_support(),
                    )
                })
                .child(space())
                .when(l.groups.len() > 1, |r| {
                    r.child(
                        action("practice-list-move", I::ArrowRight, "移动到", false)
                            .on_click(cx.listener(|s, _, w, cx| {
                                s.edit_practice_list(Edit::Move(None), w, cx)
                            }))
                            .test_support(),
                    )
                })
                .child(
                    action("practice-list-remove", I::Minus, "移除", false)
                        .on_click(
                            cx.listener(|s, _, w, cx| s.edit_practice_list(Edit::Remove, w, cx)),
                        )
                        .test_support(),
                );
        }
        actions
            .when(!compact && total > 0, |r| {
                r.child(text("勾选条目可批量整理", 12., FAINT))
            })
            .child(space())
            .child(
                action("practice-list-favorites", I::Heart, "从收藏加入", false)
                    .on_click(cx.listener(|s, _, w, cx| {
                        if s.library.favorites.is_empty() {
                            s.message("还没有收藏的谱面", cx);
                        } else {
                            s.edit_practice_list(Edit::Favorites, w, cx);
                        }
                    }))
                    .test_support(),
            )
            .when(missing > 0, |r| {
                r.child(
                    action("practice-list-missing", I::Download, "补图", true)
                        .tooltip(|w, cx| {
                            Tooltip::new("把缺少的谱面集填入下载页，确认后再下载").build(w, cx)
                        })
                        .on_click(cx.listener(|s, _, _, cx| s.queue_practice_list_missing(cx)))
                        .test_support(),
                )
            })
    }

    fn list_confirmation(&self, cx: &mut Context<Self>) -> Div {
        let l = &self.practice.lists;
        let n = l.picked.len();
        let active = l.active().map_or("", |g| g.name.as_str());
        let (message, confirm, enabled) = match l.edit {
            Edit::Create => ("新建清单".to_owned(), "创建", true),
            Edit::Rename => ("重命名".to_owned(), "保存", true),
            Edit::Delete => (
                format!(
                    "删除这份清单及其中 {} 项？保留本机谱面。",
                    l.active().map_or(0, |g| g.total)
                ),
                "删除清单",
                true,
            ),
            Edit::Remove => (
                format!("从清单移除 {n} 项？本机谱面会保留。"),
                "确认移除",
                n > 0,
            ),
            Edit::Favorites => (
                format!(
                    "加入收藏中的 {} 套谱面，按整套保存，跳过重复项。",
                    self.library.favorites.len()
                ),
                "确认加入",
                true,
            ),
            Edit::Move(to) => {
                if let Some(group) = to.and_then(|id| l.group(id)) {
                    (
                        format!("将 {n} 项移至「{}」，重复项将合并。", group.name),
                        "确认移动",
                        true,
                    )
                } else {
                    (
                        format!("在左侧选择目标清单，将移动 {n} 项。"),
                        "确认移动",
                        false,
                    )
                }
            }
            Edit::None => (
                format!("加入 {} 个难度到「{active}」", l.pending.len()),
                "确认加入",
                l.current.is_some(),
            ),
        };
        let message = if l.current.is_none() && l.edit == Edit::None {
            format!("等待加入 {} 个难度，请先选择目标清单。", l.pending.len())
        } else {
            message
        };
        let naming = matches!(l.edit, Edit::Create | Edit::Rename);
        let warning = matches!(l.edit, Edit::Delete | Edit::Remove);
        let tip = message.clone();
        row()
            .px(px(12.))
            .py(px(10.))
            .gap(px(8.))
            .bg(rgb(CARD))
            .flex_shrink_0()
            .when(warning, |r| r.child(icon(I::TriangleAlert, 16., GOLD)))
            .child(
                strong(message, 12.5, if warning { GOLD } else { INK })
                    .truncate()
                    .when(!naming, |m| m.flex_1().min_w_0())
                    .id("practice-list-hint")
                    .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx)),
            )
            .when(naming, |r| {
                r.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(Input::new(&l.name).cleanable(true)),
                )
            })
            .child(
                button("practice-list-cancel")
                    .px(px(10.))
                    .child("取消")
                    .on_click(cx.listener(|s, _, w, cx| s.edit_practice_list(Edit::None, w, cx)))
                    .test_support(),
            )
            .child(
                action(
                    "practice-list-confirm",
                    if warning { I::Trash } else { I::Check },
                    confirm,
                    true,
                )
                .px(px(10.))
                .when(!enabled, |b| b.opacity(0.4))
                .when(enabled, |b| {
                    b.on_click(cx.listener(|s, _, w, cx| s.confirm_practice_list(w, cx)))
                })
                .test_support(),
            )
    }
}
