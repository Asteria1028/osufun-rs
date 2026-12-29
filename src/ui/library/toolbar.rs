//! 发现与收藏的工具栏。顶部切换查询和选择状态，底部显示跨列表选择的实际范围。
use super::*;
use crate::studio::Discovery;

impl Studio {
    pub(super) fn filters(&self, width: f32, cx: &mut Context<Self>) -> Div {
        let discover = self.tab == Tab::Discover;
        let compact = discover && width < 815.;
        // 续页时，加载图标、回顶和多选会同时出现。按列表宽度预留位置，避免按钮跳动。
        let narrow = discover && width < 630.;
        let mode_padding = if narrow {
            5.
        } else if compact {
            7.
        } else {
            10.
        };
        let searching = !self.query.text.is_empty();
        let mut bar = row()
            .h(px(74.))
            .flex_shrink_0()
            .gap(px(if narrow { 4. } else { 6. }))
            .px(px(if narrow { 14. } else { 22. }));
        if self.tab == Tab::Favorites {
            let maps = self.maps();
            let label = if maps.filtered() {
                format!("{} / {} 张", maps.len(), self.library.favorites.len())
            } else {
                format!("{} 张谱面", maps.len())
            };
            bar = bar
                .child(strong("我的收藏", 20., INK))
                .child(text(label, 13., MUTED))
                .when(maps.filtered(), |b| {
                    b.child(
                        tool("clear-favorites", I::X, "清空收藏搜索")
                            .on_click(cx.listener(|s, _, w, cx| s.clear_favorite_search(w, cx)))
                            .test_support(),
                    )
                });
        } else {
            if searching {
                bar = bar.child(strong("搜索结果", 17., INK)).child(
                    tool("clear", I::X, "清空搜索")
                        .on_click(cx.listener(|s, _, w, cx| s.clear_search(w, cx)))
                        .test_support(),
                );
            } else {
                for (id, label, i, newest) in [
                    ("hot", "热门", I::Flame, false),
                    ("new", "最新", I::Clock3, true),
                ] {
                    let active = self.query.newest == newest;
                    bar = bar.child(
                        button(id)
                            .px(px(if compact { 8. } else { 12. }))
                            .gap(px(5.))
                            .text_color(rgb(MUTED))
                            .child(motion::selection(active, SOFT))
                            .when(active, |b| b.text_color(rgb(ACCENT)))
                            .when(!narrow, |b| b.child(Icon::new(i).size(px(16.))))
                            .child(label)
                            .on_click(cx.listener(move |s, _, _, cx| {
                                s.query.newest = newest;
                                s.refresh(cx);
                            })),
                    );
                }
            }
            bar = bar.child(divider().mx(px(if compact { 2. } else { 9. })));
            if api::parse_sid(&self.query.text).is_none() {
                for (idx, mode) in [None, Some(0u8), Some(1), Some(2), Some(3)]
                    .into_iter()
                    .enumerate()
                {
                    let label = mode.map_or("全部", |m| MODES[m as usize]);
                    let on = self.query.mode == mode;
                    bar = bar.child(
                        button(("mode", idx))
                            .px(px(mode_padding))
                            .gap(px(5.))
                            .text_color(rgb(if on { INK } else { MUTED }))
                            .child(motion::selection(on, RAISED))
                            .when_some(mode.filter(|_| !compact), |b, mode| {
                                b.child(Icon::new(mode_icon(mode)).size(px(15.)))
                            })
                            .child(label)
                            .on_click(cx.listener(move |s, _, _, cx| {
                                s.query.mode = mode;
                                s.refresh(cx);
                            })),
                    );
                }
            }
        }
        bar.child(space())
            .when(
                discover && !self.feed.items.is_empty() && width >= 860.,
                |b| {
                    let count = self.feed.items.len();
                    let provider = if self.feed.offline {
                        "离线缓存"
                    } else if self.feed.cursor.source == Some(crate::network::Service::Official) {
                        "osu! 官方"
                    } else {
                        "Sayobot"
                    };
                    let status = format!("{provider} · {count} 张");
                    b.child(text(status, 12., FAINT).min_w_0().truncate().mr(px(5.)))
                },
            )
            .when(
                discover && self.feed.loading() && !self.feed.items.is_empty(),
                |b| b.child(Spinner::new().color(rgb(PINK).into())),
            )
            .when(self.maps().len() > api::PAGE_SIZE, |b| {
                b.child(
                    tool("scroll-top", I::ArrowUp, "回到顶部")
                        .on_click(cx.listener(|s, _, _, cx| {
                            if s.tab == Tab::Favorites {
                                s.favorites_grid.return_to_top = true;
                            } else {
                                s.discover_grid.return_to_top = true;
                            }
                            cx.notify();
                        }))
                        .test_support(),
                )
            })
            .when(!compact && discover, |el| {
                el.child(
                    tool("refresh", I::RefreshCw, "刷新页面")
                        .on_click(cx.listener(|s, _, _, cx| s.refresh(cx))),
                )
            })
            .child(self.selection_toggle(narrow, cx).test_support())
    }

    fn selection_toggle(&self, narrow: bool, cx: &Context<Self>) -> Stateful<Div> {
        let selecting = self.selecting;
        let hint = if selecting {
            "取消批量选择"
        } else {
            "批量选择谱面"
        };
        button("multi")
            .px(px(9.))
            .text_color(rgb(if selecting { ACCENT } else { MUTED }))
            .when(!narrow, |b| {
                b.child(Icon::new(if selecting { I::X } else { I::ListChecks }).size(px(17.)))
            })
            .child(match (narrow, selecting) {
                (true, false) => "多选",
                (true, true) => "取消",
                (false, false) => "批量选择",
                (false, true) => "取消选择",
            })
            .tooltip(move |w, cx| Tooltip::new(hint).build(w, cx))
            .on_click(cx.listener(|s, _, _, cx| {
                s.set_selection_mode(!s.selecting);
                cx.notify();
            }))
    }

    pub(super) fn selection_bar(&self, cx: &mut Context<Self>) -> Div {
        let favorites = self.tab == Tab::Favorites;
        let maps = self.maps();
        let here = self.selected_in_list();
        let all = !maps.is_empty() && here == maps.len();
        let elsewhere = self.selection.len() - here;
        let group = if favorites {
            api::PAGE_SIZE
        } else {
            Discovery::GROUP_SIZE
        };
        let range_busy = self.feed.selecting_range.is_some();
        let all_label = match (favorites, all) {
            (true, true) => "取消全选",
            (true, false) if maps.filtered() => "全选结果",
            (true, false) => "全选收藏",
            (false, true) => "取消已加载",
            (false, false) => "全选已加载",
        };
        let toggle = button("select-all")
            .px(px(8.))
            .child(icon(
                if all { I::SquareCheck } else { I::Square },
                16.,
                ACCENT,
            ))
            .child(all_label)
            .on_click(cx.listener(move |s, _, _, cx| s.toggle_loaded(all, cx)))
            .test_support();
        let mut bar = row()
            .px(px(12.))
            .h(px(54.))
            .gap(px(6.))
            .flex_shrink_0()
            .border_t_1()
            .border_color(rgb(LINE))
            .bg(rgb(PANEL))
            .when(!maps.is_empty(), |b| b.child(toggle));
        if maps.len() > group || (!favorites && self.feed.has_more()) {
            bar = bar.child(
                button("select-range")
                    .px(px(8.))
                    .bg(rgb(CARD))
                    .child(if range_busy {
                        "取消加载".to_owned()
                    } else {
                        format!("连选 {group} 张")
                    })
                    .tooltip(move |w, cx| {
                        Tooltip::new(format!("从当前可见首行起，最多选择 {group} 张谱面"))
                            .build(w, cx)
                    })
                    .on_click(cx.listener(|s, _, _, cx| s.select_group(cx)))
                    .test_support(),
            );
        }
        bar.child(space())
            .when(
                elsewhere > 0 && (favorites || !maps.is_empty() || !self.feed.loading()),
                |bar| {
                    bar.child(
                        button("clear-elsewhere")
                            .px(px(7.))
                            .bg(rgb(CARD))
                            .child(text(format!("列表外 {elsewhere}"), 12., GOLD))
                            .child(icon(I::X, 13., MUTED))
                            .tooltip(|w, cx| {
                                Tooltip::new(
                                    "下载会包含列表外的选择。点此只保留当前列表内勾选的谱面。",
                                )
                                .build(w, cx)
                            })
                            .on_click(cx.listener(|s, _, _, cx| s.keep_list_selection(cx)))
                            .test_support(),
                    )
                },
            )
            .when(!favorites && elsewhere == 0, |r| {
                r.child(
                    text(format!("已加载 {} 张", maps.len()), 12., MUTED)
                        .min_w_0()
                        .truncate(),
                )
            })
            .child(
                action(
                    "download-chosen",
                    I::Download,
                    format!("下载已选 ({})", self.selection.len()),
                    true,
                )
                .when(
                    self.selection.is_empty() || self.feed.selecting_range.is_some(),
                    |b| b.opacity(0.5),
                )
                .on_click(cx.listener(|s, _, w, cx| s.enqueue_selection(w, cx)))
                .test_support(),
            )
    }
}
