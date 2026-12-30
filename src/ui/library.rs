//! 发现和收藏共用卡片网格。这里把行号映射成谱面，查询状态由 `studio/discovery.rs` 管理。

use super::*;
#[cfg(all(test, feature = "ui-tests"))]
mod tests;
mod toolbar;

pub(super) fn mode_icon(mode: u8) -> I {
    match mode {
        0 => I::CircleDot,
        1 => I::Drum,
        2 => I::Cherry,
        3 => I::Piano,
        _ => I::LayoutGrid,
    }
}

/// 卡片每次滚动都会重建。三个回调只捕获位置与 ID，点击时才复制需要的谱面。
/// index 为 None 时来自详情面板，它也可能显示一张不在当前网格中的谱面。
#[derive(Clone, Copy)]
pub(super) struct MapTarget {
    tab: Tab,
    pub(super) sid: u32,
    pub(super) index: Option<usize>,
}

impl MapTarget {
    pub(super) fn resolve(self, studio: &Studio) -> Option<&Set> {
        if self.tab != studio.tab {
            return None;
        }
        let map = match self.index {
            Some(i) => studio.maps().get(i),
            None => studio.inspector().selected.as_ref(),
        }?;
        // 视图生成到回调执行之间可能刷新了列表，不能只信任数组下标。
        (map.sid == self.sid).then_some(map)
    }
}

impl Studio {
    pub(super) fn map_target(&self, sid: u32, index: Option<usize>) -> MapTarget {
        MapTarget {
            tab: self.tab,
            sid,
            index,
        }
    }

    fn card(&self, index: usize, map: &Set, height: f32, cx: &mut Context<Self>) -> Stateful<Div> {
        let sid = map.sid;
        let target = self.map_target(sid, Some(index));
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
            .child(self.cover(sid, CoverStyle::Feed, true))
            .child(div().absolute().inset_0().bg(linear_gradient(
                180.,
                linear_color_stop(rgba(0x08091700), 0.37),
                linear_color_stop(rgba(0x0b0c19d9), 1.),
            )))
            .when_some(self.sample_wave(sid, false), |el, wave| el.child(wave))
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
            art = art.child(self.sample_button(target, cx).test_support());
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
        let fav = self.is_favorite(sid);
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
                                move |s, _, w, cx| {
                                    cx.stop_propagation();
                                    let Some(map) = target.resolve(s) else {
                                        return;
                                    };
                                    if done {
                                        s.show_map_jobs(sid, w, cx);
                                    } else {
                                        s.enqueue(vec![map.clone()], cx);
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
            .bg(if selected {
                rgb(CARD).blend(rgb(SOFT).opacity(0.65))
            } else {
                rgb(CARD)
            })
            .when(!selected, |b| {
                b.hover(|h| {
                    h.bg(rgb(RAISED))
                        .border_color(rgb(LINE).blend(rgb(ACCENT).opacity(0.25)))
                })
            })
            .child(art)
            .child(info)
            .on_click(cx.listener(move |s, _, w, cx| {
                let Some(map) = target.resolve(s).cloned() else {
                    return;
                };
                w.focus(&s.focus, cx);
                if s.selecting {
                    s.toggle_selection(map);
                    cx.notify();
                } else {
                    s.select(map, cx);
                }
            }))
    }

    fn grid(&mut self, width: f32, cx: &mut Context<Self>) -> Div {
        let discover = self.tab == Tab::Discover;
        let count = self.maps().len();
        if count == 0 {
            if self.maps().filtered() {
                return empty(
                    I::Search,
                    "收藏中没有匹配的谱面",
                    "可以换个关键词，或查看全部收藏。",
                )
                .flex_1()
                .child(
                    action("reset-favorites", I::RotateCcw, "查看全部收藏", false)
                        .on_click(cx.listener(|s, _, w, cx| s.clear_favorite_search(w, cx)))
                        .test_support(),
                );
            }
            if !discover {
                return empty(
                    I::Heart,
                    "还没有收藏",
                    "在谱面详情中点击爱心，就能把喜欢的谱面留在这里。",
                )
                .flex_1()
                .child(
                    action("favorites-discover", I::Compass, "发现谱面", true)
                        .mt(px(6.))
                        .on_click(cx.listener(|s, _, w, cx| {
                            w.focus(&s.focus, cx);
                            s.navigate(Tab::Discover, cx)
                        }))
                        .test_support(),
                );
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
            return empty(I::Search, "没有找到谱面", "试试其他关键词或游戏模式。")
                .flex_1()
                .when(
                    !self.query.text.is_empty() || self.query.mode.is_some(),
                    |r| {
                        r.child(
                            action("reset-query", I::RotateCcw, "清除筛选", false)
                                .on_click(cx.listener(|s, _, w, cx| {
                                    s.query.mode = None;
                                    s.clear_search(w, cx);
                                }))
                                .test_support(),
                        )
                    },
                );
        }
        let cols = (((width - 28.) / 255.).floor() as usize).clamp(2, 6);
        let height = (((width - 44. - (cols as f32 - 1.) * 16.) / cols as f32) * 0.397)
            .round()
            .clamp(94., 156.);
        let row_height = height + 93. + 4. + 16.; // 封面、文字区、边框、行距。
        let rows = count.div_ceil(cols);
        let (grid, id, bar) = if discover {
            (&mut self.discover_grid, "discovery", "discovery-bar")
        } else {
            (&mut self.favorites_grid, "favorites", "favorites-bar")
        };
        grid.resize(cols, row_height);
        // uniform_list 的单位是等高的行。回调只为 GPUI 要求的行构造元素，
        // 第 ix 行对应的谱面下标从 ix * cols 开始，最后一行可能不满。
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
                        let chunk = maps.iter().skip(ix * cols).take(cols);
                        let filled = chunk.len();
                        row()
                            .w_full()
                            .h(px(row_height))
                            .px(px(22.))
                            .pb(px(16.))
                            .items_stretch()
                            .gap(px(16.))
                            .children(chunk.enumerate().map(|(column, m)| {
                                let card = s.card(ix * cols + column, m, height, cx).test_support();
                                motion::enter(
                                    ("grid-item", m.sid as usize),
                                    card,
                                    5.,
                                    column as u64 * 23,
                                )
                            }))
                            .children((filled..cols).map(|_| {
                                div().flex_1().border_2().border_color(transparent_black())
                            }))
                    })
                    .collect();
                // 先让可见卡片申请加载封面，再预取上下各两行。单行测量时跳过预取。
                if visible.len() > 1 {
                    for row in (visible.end..(visible.end + 2).min(rows))
                        .chain((visible.start.saturating_sub(2)..visible.start).rev())
                    {
                        for m in maps.iter().skip(row * cols).take(cols) {
                            s.images.prefetch(m.sid);
                        }
                    }
                }
                result
            }),
        )
        // 列表还会额外测量一行。选用当前滚动位置附近的行，
        // 避免每次测量都访问第一行，让它的封面始终被当成刚用过的图片。
        .with_width_from_item(Some((grid.first_item() / cols).min(rows - 1)))
        .size_full()
        .track_scroll(&grid.handle);
        let viewport = scroll::frame(
            bar,
            &grid.handle,
            list,
            self.library.settings.scroll,
            std::mem::take(&mut grid.return_to_top).then_some(px(0.)),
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
        let empty = self.maps().is_empty();
        // 多选时点卡片只切换勾选，旧的单张详情会误导用户。把空间还给列表，
        // 交给 GridScroll 按可见首项换算列数，退出时仍保留原先的难度。
        let show_pane = !self.selecting && (!empty || self.inspector().selected.is_some());
        let width = if show_pane { width } else { width + pane };
        let filters = self.tab != Tab::Favorites || !empty || self.maps().filtered();
        row()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .items_stretch()
            .child(
                col()
                    .flex_1()
                    .min_w_0()
                    .when(filters, |r| r.child(self.filters(width, cx)))
                    .child(self.grid(width, cx))
                    .when(self.selecting, |el| {
                        el.child(motion::enter(
                            "selection-bar",
                            self.selection_bar(cx),
                            10.,
                            0,
                        ))
                    }),
            )
            .when(show_pane, |r| r.child(self.detail_pane(pane, height, cx)))
    }
}
