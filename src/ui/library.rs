use super::*;
use crate::studio::Discovery;

pub(super) fn mode_icon(mode: u8) -> I {
    match mode {
        0 => I::CircleDot,
        1 => I::Drum,
        2 => I::Cherry,
        3 => I::Piano,
        _ => I::LayoutGrid,
    }
}

impl Studio {
    fn filters(&self, width: f32, cx: &mut Context<Self>) -> Div {
        let compact = width < 815.;
        let searching = !self.query.text.is_empty();
        let mut bar = row().h(px(74.)).flex_shrink_0().gap(px(6.)).px(px(22.));
        if self.tab == Tab::Favorites {
            bar = bar.child(strong("我的收藏", 20., INK)).child(text(
                format!("  {} 张谱面", self.library.favorites.len()),
                13.,
                MUTED,
            ));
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
                            .child(Icon::new(i).size(px(16.)))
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
                            .px(px(if compact { 7. } else { 10. }))
                            .gap(px(5.))
                            .text_color(rgb(if on { INK } else { MUTED }))
                            .child(motion::selection(on, RAISED))
                            .when(!compact && mode.is_some(), |b| {
                                b.child(Icon::new(mode_icon(mode.unwrap())).size(px(15.)))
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
        let discover = self.tab == Tab::Discover;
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
                    b.child(text(status, 12., FAINT).mr(px(5.)))
                },
            )
            .when(
                discover && self.feed.loading() && !self.feed.items.is_empty(),
                |b| b.child(Spinner::new().color(rgb(PINK).into())),
            )
            .when(discover && self.feed.items.len() > api::PAGE_SIZE, |b| {
                b.child(
                    tool("scroll-top", I::ArrowUp, "回到顶部")
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.discover_grid.return_to_top = true;
                            cx.notify();
                        }))
                        .test_support(),
                )
            })
            .when(!compact && self.tab == Tab::Discover, |el| {
                el.child(
                    tool("refresh", I::RefreshCw, "刷新页面")
                        .on_click(cx.listener(|s, _, _, cx| s.refresh(cx))),
                )
            })
            .child(
                button("multi")
                    .px(px(9.))
                    .text_color(rgb(if self.selecting { ACCENT } else { MUTED }))
                    .child(
                        Icon::new(if self.selecting { I::X } else { I::ListChecks }).size(px(17.)),
                    )
                    .when(!compact, |b| {
                        b.child(if self.selecting {
                            "取消选择"
                        } else {
                            "批量选择"
                        })
                    })
                    .tooltip(|w, cx| Tooltip::new("批量选择谱面").build(w, cx))
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.selecting = !s.selecting;
                        if s.selecting && s.music.clip.is_some() {
                            s.music.stop();
                        }
                        if !s.selecting {
                            s.feed.selecting_range = None;
                            s.selection.clear();
                        }
                        cx.notify();
                    })),
            )
    }

    fn selection_bar(&self, cx: &mut Context<Self>) -> Div {
        let favorites = self.tab == Tab::Favorites;
        let n = self.fav_page;
        let next = (n + 1) * api::PAGE_SIZE < self.library.favorites.len();
        let prev = n > 0;
        let all = !self.maps().is_empty()
            && self
                .maps()
                .iter()
                .all(|m| self.selection.contains_key(&m.sid));
        let mut bar = row()
            .px(px(22.))
            .h(px(54.))
            .gap(px(10.))
            .flex_shrink_0()
            .border_t_1()
            .border_color(rgb(LINE))
            .bg(rgb(PANEL));
        if self.selecting {
            bar = bar
                .child(
                    button("select-all")
                        .px(px(8.))
                        .text_color(rgb(INK))
                        .child(icon(
                            if all { I::SquareCheck } else { I::Square },
                            16.,
                            ACCENT,
                        ))
                        .child(match (favorites, all) {
                            (true, true) => "取消本页",
                            (true, false) => "全选本页",
                            (false, true) => "取消已加载",
                            (false, false) => "全选已加载",
                        })
                        .on_click(cx.listener(move |s, _, _, cx| {
                            for map in s.maps().to_vec() {
                                if all {
                                    s.selection.remove(&map.sid);
                                } else {
                                    s.selection.insert(map.sid, map);
                                }
                            }
                            cx.notify();
                        })),
                )
                .when(
                    favorites
                        || self.feed.has_more()
                        || self.feed.items.len() > Discovery::GROUP_SIZE,
                    |bar| {
                        bar.child(
                            button("select-range")
                                .px(px(8.))
                                .bg(rgb(CARD))
                                .child(if favorites {
                                    "全选收藏".to_owned()
                                } else if self.feed.selecting_range.is_some() {
                                    "取消加载".to_owned()
                                } else {
                                    format!("连选 {} 张", Discovery::GROUP_SIZE)
                                })
                                .tooltip(move |w, cx| {
                                    Tooltip::new(if favorites {
                                        "选中收藏的全部谱面".to_owned()
                                    } else {
                                        format!(
                                            "从当前可见首行起，最多选择 {} 张谱面",
                                            Discovery::GROUP_SIZE
                                        )
                                    })
                                    .build(w, cx)
                                })
                                .on_click(cx.listener(|s, _, _, cx| s.select_group(cx))),
                        )
                    },
                )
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
                    .on_click(cx.listener(|s, _, _, cx| {
                        if s.feed.selecting_range.is_some() {
                            s.message("正在加载后续谱面", cx);
                            return;
                        }
                        if s.selection.is_empty() {
                            s.message("请先选择谱面", cx);
                            return;
                        }
                        if s.library.settings.skip_installed && s.bulk.count().is_none() {
                            s.settings_page(crate::studio::Section::Lazer, cx);
                            s.message("请先核对 lazer 数据目录，已保留所选谱面", cx);
                            return;
                        }
                        let selection = std::mem::take(&mut s.selection);
                        s.selecting = false;
                        s.enqueue_batch(selection.into_values().collect(), cx);
                        s.navigate(Tab::Downloads, cx);
                    })),
                );
        } else {
            bar = bar.child(icon(I::Layers, 15., FAINT)).child(text(
                format!("本页 {} 张谱面", self.maps().len()),
                12.,
                MUTED,
            ));
        }
        if !favorites {
            return bar.child(space()).child(text(
                format!("已加载 {} 张", self.feed.items.len()),
                12.,
                MUTED,
            ));
        }
        bar.child(space())
            .child(
                tool("prev", I::ChevronLeft, "上一页")
                    .size(px(30.))
                    .bg(rgb(CARD))
                    .when(!prev, |b| b.opacity(0.35))
                    .when(prev, |b| {
                        b.on_click(cx.listener(|s, _, _, cx| s.turn_favorites(false, cx)))
                    }),
            )
            .child(strong(format!("第 {} 页", n + 1), 13., INK))
            .child(
                tool("next", I::ChevronRight, "下一页")
                    .size(px(30.))
                    .bg(rgb(CARD))
                    .when(!next, |b| b.opacity(0.35))
                    .when(next, |b| {
                        b.on_click(cx.listener(|s, _, _, cx| s.turn_favorites(true, cx)))
                    }),
            )
    }

    fn card(&self, map: &Set, height: f32, cx: &mut Context<Self>) -> Stateful<Div> {
        let sid = map.sid;
        let installed = self.bulk.is_installed(sid);
        let selected = if self.selecting {
            self.selection.contains_key(&sid)
        } else {
            self.inspector()
                .selected
                .as_ref()
                .is_some_and(|s| s.sid == sid)
        };
        let mut art = div()
            .group("beatmap-art")
            .relative()
            .h(px(height))
            .flex_shrink_0()
            .overflow_hidden()
            .child(self.cover(sid, SizeClass::Thumb, true, 12., 0.))
            .child(div().absolute().inset_0().bg(linear_gradient(
                180.,
                linear_color_stop(rgba(0x08091700), 0.37),
                linear_color_stop(rgba(0x0b0c19d9), 1.),
            )))
            .child(
                row()
                    .absolute()
                    .top(px(10.))
                    .left(px(11.))
                    .gap(px(5.))
                    .child(status(map))
                    .when(installed, |r| {
                        r.child(installed_badge("card-installed", sid))
                    }),
            )
            .child(
                row()
                    .absolute()
                    .bottom(px(9.))
                    .left(px(12.))
                    .right(px(12.))
                    .gap(px(5.))
                    .child(icon(I::Play, 12., INK))
                    .child(strong(count(map.play_count), 11.5, INK))
                    .child(div().w(px(5.)))
                    .child(icon(I::Heart, 12., INK))
                    .child(strong(count(map.favourite_count), 11.5, INK))
                    .child(space())
                    .children(
                        (0..4)
                            .filter(|m| map.modes & (1 << m) != 0)
                            .map(|m| icon(mode_icon(m), 15., INK)),
                    ),
            );
        if !self.selecting {
            art = art.child(self.sample_button(map, true, cx).test_support());
        } else {
            art = art.child(
                row()
                    .absolute()
                    .top(px(10.))
                    .right(px(10.))
                    .size(px(24.))
                    .rounded(px(6.))
                    .justify_center()
                    .bg(if selected {
                        rgb(PINK)
                    } else {
                        rgba(0x0b0c19be)
                    })
                    .border_1()
                    .border_color(rgb(if selected { PINK } else { INK }))
                    .when(selected, |el| {
                        el.child(motion::enter(
                            "marked",
                            div().child(icon(I::Check, 16., INK)),
                            3.,
                            0,
                        ))
                    }),
            );
        }
        let m = map.clone();
        let dl = map.clone();
        let fav = self.library.favorites.iter().any(|m| m.sid == sid);
        let done = self
            .library
            .current_job(sid)
            .is_some_and(|j| j.status == Status::Done);
        let info = col()
            .h(px(93.))
            .px(px(13.))
            .py(px(9.))
            .gap(px(1.))
            .flex_shrink_0()
            .child(strong(map.title.clone(), 16., INK).truncate())
            .child(text(map.artist.clone(), 13., MUTED).truncate())
            .child(space())
            .child(
                row()
                    .gap(px(6.))
                    .h(px(24.))
                    .child(icon(I::PenTool, 12., FAINT))
                    .child(text(map.creator.clone(), 12., MUTED).flex_1().truncate())
                    .when(fav, |el| {
                        el.child(motion::enter(
                            "saved",
                            div().child(icon(I::Heart, 14., PINK)),
                            4.,
                            0,
                        ))
                    })
                    .when(!self.selecting, |el| {
                        el.child(
                            tool(
                                ("quick", sid as usize),
                                if done { I::Check } else { I::Download },
                                if done {
                                    "查看下载记录"
                                } else if installed {
                                    "已在曲库中，另存一份谱面包"
                                } else {
                                    "快速下载"
                                },
                            )
                            .size(px(27.))
                            .text_color(rgb(if done { MINT } else { MUTED }))
                            .on_click(cx.listener(
                                move |s, _, _, cx| {
                                    cx.stop_propagation();
                                    if done {
                                        s.navigate(Tab::Downloads, cx);
                                    } else {
                                        s.enqueue(vec![dl.clone()], cx);
                                    }
                                },
                            )),
                        )
                    }),
            );
        col()
            .id(("map", sid as usize))
            .cursor_pointer()
            .min_w_0()
            .flex_1()
            .rounded(px(14.))
            .overflow_hidden()
            .border_2()
            .border_color(rgb(if self.music.clip == Some(sid) {
                MINT
            } else if selected {
                PINK
            } else {
                CARD
            }))
            .bg(rgb(if selected { 0x2e202e } else { CARD }))
            .when(!selected, |b| {
                b.hover(|h| h.bg(rgb(0x282a38)).border_color(rgb(0x5f526c)))
            })
            .child(art)
            .child(info)
            .on_click(cx.listener(move |s, _, w, cx| {
                w.focus(&s.focus, cx);
                if s.selecting {
                    s.toggle_selection(m.clone());
                    cx.notify();
                } else {
                    s.select(m.clone(), cx);
                }
            }))
    }

    fn grid(&mut self, width: f32, cx: &mut Context<Self>) -> Div {
        let discover = self.tab == Tab::Discover;
        let count = self.maps().len();
        if count == 0 {
            if !discover {
                return empty(
                    I::Heart,
                    "还没有收藏",
                    "在谱面详情中点击爱心，将喜欢的谱面留在这里。",
                )
                .flex_1();
            }
            if let Some(error) = &self.feed.error {
                return empty(I::CloudOff, "无法获取谱面", error).flex_1().child(
                    action("retry", I::RefreshCw, "重试", false)
                        .on_click(cx.listener(|s, _, _, cx| s.retry_list(cx))),
                );
            }
            if self.feed.loading() {
                return loading("正在获取谱面…").flex_1();
            }
            return empty(I::Search, "没有找到谱面", "试试别的关键词或游戏模式。").flex_1();
        }
        let cols = (((width - 28.) / 255.).floor() as usize).clamp(2, 6);
        let height = (((width - 44. - (cols as f32 - 1.) * 16.) / cols as f32) * 0.397)
            .round()
            .clamp(94., 156.);
        let row_height = height + 93. + 4. + 16.; // Cover, labels, border and row gap.
        let rows = count.div_ceil(cols);
        let (grid, id, bar) = if discover {
            (&mut self.discover_grid, "discovery", "discovery-bar")
        } else {
            (&mut self.favorites_grid, "favorites", "favorites-bar")
        };
        grid.resize(cols, row_height);
        let list = uniform_list(
            id,
            rows,
            cx.processor(move |s, visible: std::ops::Range<usize>, window, cx| {
                if discover {
                    s.prefetch(visible.end, rows, window, cx);
                }
                let maps = s.maps();
                let result = visible
                    .clone()
                    .map(|ix| {
                        let chunk = &maps[ix * cols..((ix + 1) * cols).min(maps.len())];
                        row()
                            .w_full()
                            .h(px(row_height))
                            .px(px(22.))
                            .pb(px(16.))
                            .items_stretch()
                            .gap(px(16.))
                            .children(chunk.iter().enumerate().map(|(column, m)| {
                                let card = s.card(m, height, cx);
                                motion::enter(
                                    ("grid-item", m.sid as usize),
                                    card,
                                    5.,
                                    column as u64 * 23,
                                )
                            }))
                            .children((chunk.len()..cols).map(|_| {
                                div().flex_1().border_2().border_color(transparent_black())
                            }))
                    })
                    .collect();
                // Give every visible card a chance to claim a worker first.
                // Skip the single-row measurement pass used by uniform_list.
                if visible.len() > 1 {
                    for row in (visible.end..(visible.end + 2).min(rows))
                        .chain((visible.start.saturating_sub(2)..visible.start).rev())
                    {
                        for m in &maps[row * cols..((row + 1) * cols).min(maps.len())] {
                            s.images.prefetch(m.sid);
                        }
                    }
                }
                result
            }),
        )
        // GPUI measures one row even when it is offscreen. Use the scroll
        // anchor so the first row doesn't stay permanently hot in the LRU.
        .with_width_from_item(Some(grid.first_item() / cols))
        .size_full()
        .track_scroll(&grid.handle);
        let viewport = scroll::frame(
            bar,
            &grid.handle,
            list,
            self.library.settings.scroll,
            std::mem::take(&mut grid.return_to_top),
        );
        if discover && let Some(error) = &self.feed.error {
            let hint = error.clone();
            return col().flex_1().min_h_0().child(viewport).child(
                row()
                    .flex_shrink_0()
                    .px(px(22.))
                    .h(px(48.))
                    .gap(px(10.))
                    .bg(rgb(PANEL))
                    .child(icon(I::CloudOff, 16., GOLD))
                    .child(text("后续谱面加载失败", 13., MUTED))
                    .child(
                        text(error.clone(), 12., FAINT)
                            .flex_1()
                            .truncate()
                            .id("more-error")
                            .tooltip(move |w, cx| Tooltip::new(hint.clone()).build(w, cx)),
                    )
                    .child(
                        action("retry-more", I::RefreshCw, "重试", false)
                            .on_click(cx.listener(|s, _, _, cx| s.retry_list(cx))),
                    ),
            );
        }
        viewport
    }

    pub(super) fn library_view(
        &mut self,
        width: f32,
        pane: f32,
        height: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        row()
            .flex_1()
            .min_h_0()
            .items_stretch()
            .child(
                col()
                    .flex_1()
                    .min_w_0()
                    .child(self.filters(width, cx))
                    .child(self.grid(width, cx))
                    .when(self.selecting || self.tab == Tab::Favorites, |el| {
                        el.child(motion::enter(
                            "selection-bar",
                            self.selection_bar(cx),
                            10.,
                            0,
                        ))
                    }),
            )
            .child(self.detail_pane(pane, height, cx))
    }
}
