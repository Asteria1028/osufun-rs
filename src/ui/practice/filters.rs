//! 本机练习的页签和筛选。菜单只在展开时创建，玩家列表按可见区加载。
use super::*;

impl Studio {
    fn practice_choice<T: Into<SharedString>>(
        &self,
        which: Menu,
        label: T,
        active: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<T> {
        let open = self.practice.menu == Some(which);
        let color = if open || active { ACCENT } else { MUTED };
        button(("practice-choice", which as usize))
            .h(px(30.))
            .px(px(9.))
            .gap(px(5.))
            .bg(rgb(if open || active { SOFT } else { CARD }))
            .when(which == Menu::User, |b| {
                b.when_some(self.practice.account(), |b, account| {
                    let bound = account.id > 1;
                    let hint = if bound {
                        format!("{}  ·  #{}", account.name, account.id)
                    } else {
                        account.label()
                    };
                    b.child(icon(
                        if bound { I::CircleUser } else { I::HardDrive },
                        14.,
                        if bound { MINT } else { MUTED },
                    ))
                    .tooltip(move |w, cx| Tooltip::new(hint.clone()).build(w, cx))
                })
            })
            .child(
                strong(label, 12.5, color)
                    .max_w(px(if which == Menu::User { 76. } else { 113. }))
                    .truncate(),
            )
            .child(icon(
                if open { I::Minus } else { I::ChevronDown },
                13.,
                color,
            ))
            .on_click(cx.listener(move |s, _, w, cx| {
                w.focus(&s.focus, cx);
                s.practice.set_menu((!open).then_some(which));
                if !open && which == Menu::User {
                    s.practice
                        .account_search
                        .update(cx, |input, cx| input.set_value("", w, cx));
                }
                cx.notify();
            }))
            .test_support()
    }

    pub(super) fn practice_top(&self, width: f32, cx: &mut Context<Self>) -> Div {
        let p = &self.practice;
        let narrow = width < 1020.;
        let tabs = [
            (Page::History, "历史成绩", I::Clock3),
            (Page::Near, "冲刺 FC", I::Crosshair),
            (Page::Library, "本机曲库", I::Library),
            (Page::Lists, "练习清单", I::ListChecks),
            (
                Page::Stats,
                if narrow { "统计" } else { "曲库统计" },
                I::ChartColumn,
            ),
            (
                Page::Growth,
                if narrow { "成长" } else { "成长档案" },
                I::ChartLine,
            ),
        ];
        let selected = p.account().map_or_else(|| "本机".into(), |a| a.label());
        row()
            .gap(px(if narrow { 4. } else { 8. }))
            .flex_shrink_0()
            .child(icon(I::Crosshair, 21., PINK))
            .child(strong("练习室", if narrow { 18. } else { 21. }, INK))
            .child(divider().mx(px(3.)))
            .children(tabs.into_iter().map(|(page, title, glyph)| {
                let on = p.filter.page == page;
                button(("practice-page", page as usize))
                    .px(px(if narrow { 7. } else { 10. }))
                    .gap(px(5.))
                    .child(motion::selection(on, SOFT))
                    .when(width >= 1210., |b| {
                        b.child(icon(glyph, 14., if on { ACCENT } else { MUTED }))
                    })
                    .child(strong(title, 13., if on { ACCENT } else { MUTED }))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        w.focus(&s.focus, cx);
                        s.practice_section(page, w, cx);
                    }))
                    .test_support()
            }))
            .when(
                !p.scanning
                    && p.ranking.is_none()
                    && ((p.db.is_some() && !p.canceled) || !self.library.clips.all().is_empty()),
                |r| r.child(self.manage_clips_button(cx)),
            )
            .child(space())
            .when(p.filter.page != Page::Lists && !p.scanning, |r| {
                r.child(self.practice_choice(Menu::User, selected, false, cx))
                    .child(self.practice_choice(
                        Menu::Mode,
                        MODES[p.filter.mode as usize],
                        true,
                        cx,
                    ))
            })
            .when(!p.scanning, |r| {
                r.child(
                    tool(
                        "practice-refresh",
                        I::RefreshCw,
                        if p.has_updates {
                            "本机成绩有更新，点击刷新"
                        } else {
                            "增量刷新本机成绩与谱面"
                        },
                    )
                    .when(p.has_updates, |button| {
                        button
                            .relative()
                            .bg(rgb(SOFT))
                            .text_color(rgb(ACCENT))
                            .child(
                                div()
                                    .id("practice-updated")
                                    .absolute()
                                    .top(px(3.))
                                    .right(px(3.))
                                    .size(px(6.))
                                    .rounded_full()
                                    .bg(rgb(MINT))
                                    .test_support(),
                            )
                    })
                    .on_click(cx.listener(|s, _, _, cx| s.refresh_practice(false, cx)))
                    .test_support(),
                )
            })
    }

    pub(super) fn practice_filters(&self, cx: &mut Context<Self>) -> Div {
        let f = &self.practice.filter;
        let near = f.page == Page::Near;
        let score = f.page != Page::Library;
        let menu: &[&str] = if near { &query::NEAR } else { &query::OUTCOMES };
        let range = [f.min_star, f.max_star, f.min_bpm, f.max_bpm]
            .into_iter()
            .any(|v| v.is_some());
        row()
            .flex_shrink_0()
            .gap(px(6.))
            .when(score, |r| {
                r.child(self.practice_choice(
                    Menu::Result,
                    if f.clip_chart.is_some() {
                        "本谱回放"
                    } else if f.result == 0 && !near {
                        "全部成绩"
                    } else {
                        menu[f.result]
                    },
                    f.result > 0 || near,
                    cx,
                ))
                .child(
                    self.practice_choice(
                        Menu::Period,
                        f.day
                            .map(|d| d.to_string())
                            .unwrap_or_else(|| query::PERIODS[f.period].to_string()),
                        f.period > 0 || f.day.is_some(),
                        cx,
                    ),
                )
                .child(self.practice_choice(
                    Menu::Mods,
                    if f.mods == 0 {
                        "Mods"
                    } else {
                        query::MODS[f.mods]
                    },
                    f.mods > 0,
                    cx,
                ))
                .child(self.practice_choice(
                    Menu::Accuracy,
                    if f.min_acc == 0 {
                        "准确率".into()
                    } else {
                        format!("≥ {}", query::ACCURACIES[f.min_acc])
                    },
                    f.min_acc > 0,
                    cx,
                ))
            })
            .child(self.practice_choice(Menu::Range, "星级 / BPM", range, cx))
            .when(!score, |r| {
                r.child(self.practice_choice(
                    Menu::Attributes,
                    "参数 / 时长",
                    f.bounds.iter().any(Option::is_some),
                    cx,
                ))
                .child(self.practice_choice(
                    Menu::Result,
                    query::PLAYED[f.result],
                    f.result > 0,
                    cx,
                ))
                .when_some(f.bucket.as_ref(), |r, b| {
                    r.child(tag(b.label(), MINT).max_w(px(88.)))
                })
                .when(f.focus.is_some(), |r| r.child(tag("已定位", MINT)))
                .when(f.similar.is_some(), |r| r.child(tag("相似谱面", MINT)))
                .child(
                    action("practice-random", I::Shuffle, "随机抽图", true)
                        .px(px(9.))
                        .h(px(30.))
                        .on_click(cx.listener(|s, _, w, cx| {
                            w.focus(&s.focus, cx);
                            s.practice_random(cx);
                        }))
                        .test_support(),
                )
            })
            .when(near, |r| {
                r.child(
                    button("practice-fc")
                        .h(px(30.))
                        .gap(px(4.))
                        .px(px(6.))
                        .child(icon(
                            if f.include_fc {
                                I::Square
                            } else {
                                I::SquareCheck
                            },
                            14.,
                            if f.include_fc { MUTED } else { MINT },
                        ))
                        .child(text("排除已 FC", 12., MUTED))
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.practice.filter.include_fc = !s.practice.filter.include_fc;
                            s.query_practice(false, cx);
                        }))
                        .test_support(),
                )
            })
            .child(
                button("practice-reset")
                    .h(px(29.))
                    .gap(px(4.))
                    .px(px(6.))
                    .child(icon(I::RotateCcw, 14., MUTED))
                    .child(text("重置", 12., MUTED))
                    .tooltip(|w, cx| Tooltip::new("清空搜索并重置筛选").build(w, cx))
                    .on_click(cx.listener(|s, _, w, cx| s.reset_practice(true, w, cx)))
                    .test_support(),
            )
            .child(space())
            .child(self.practice_choice(
                Menu::Sort,
                if f.similar.is_some() {
                    "相似度"
                } else {
                    f.order_labels()[f.sort]
                },
                f.sort > 0,
                cx,
            ))
    }

    fn account_choice(&self, i: usize, wide: bool, cx: &Context<Self>) -> impl IntoElement + use<> {
        let account = &self.practice.accounts[i];
        let on = account.actor == self.practice.filter.actor;
        let label = account.label();
        let hint = if account.id > 1 {
            format!(
                "{}  ·  #{}  ·  {} 局",
                account.name, account.id, account.plays
            )
        } else {
            format!("本机记录  ·  {} 局", account.plays)
        };
        button(("practice-account", i))
            .min_w_0()
            .when(wide, |el| el.w_full())
            .gap(px(5.))
            .px(px(9.))
            .h(px(28.))
            .when(on, |e| e.bg(rgb(SOFT)))
            .child(
                strong(label, 12., if on { ACCENT } else { INK })
                    .min_w_0()
                    .when(wide, |el| el.flex_1())
                    .when(!wide, |el| el.max_w(px(158.)))
                    .truncate(),
            )
            .child(text(number(account.plays as u64), 11., MUTED))
            .tooltip(move |w, cx| Tooltip::new(hint.clone()).build(w, cx))
            .on_click(cx.listener(move |s, _, w, cx| {
                if s.practice.select_account(i) {
                    w.focus(&s.focus, cx);
                    s.query_practice(false, cx);
                }
            }))
            .test_support()
    }

    fn account_picker(&self, width: f32, cx: &mut Context<Self>) -> Div {
        let p = &self.practice;
        let visible = p
            .account_matches
            .as_ref()
            .map_or(p.accounts.len(), Vec::len);
        let cols = ((width - 126.) / 215.).floor().clamp(1., 6.) as usize;
        let rows = visible.div_ceil(cols);
        let header = row()
            .gap(px(10.))
            .child(
                div()
                    .w(px(215.))
                    .id("practice-find-actor")
                    .child(Input::new(&p.account_search).cleanable(true))
                    .test_support(),
            )
            .child(text(
                format!(
                    "{} / {} 位玩家",
                    number(visible as u64),
                    number(p.accounts.len() as u64)
                ),
                12.,
                MUTED,
            ));
        let panel = col().min_w_0().flex_1().gap(px(5.)).child(header);
        if visible == 0 {
            return panel.child(text("没有匹配的玩家", 13., MUTED));
        }
        // 同一行固定列数。回调只在当前可见行里创建按钮、文字和悬浮提示。
        let list = uniform_list(
            "practice-players",
            rows,
            cx.processor(move |s, range: Range<usize>, _, cx| {
                let p = &s.practice;
                range
                    .map(|row_index| {
                        row()
                            .w_full()
                            .h(px(32.))
                            .pr(px(scroll::GUTTER))
                            .gap(px(5.))
                            .children((0..cols).map(|col| {
                                let n = row_index * cols + col;
                                let index = match p.account_matches.as_ref() {
                                    Some(ids) => ids.get(n).copied(),
                                    None => (n < p.accounts.len()).then_some(n),
                                };
                                div().flex_1().min_w_0().when_some(index, |cell, i| {
                                    cell.child(s.account_choice(i, true, cx))
                                })
                            }))
                    })
                    .collect()
            }),
        )
        .track_scroll(&p.account_scroll)
        .size_full();
        panel.child(
            self.scroll_frame("practice-players-scroll", &p.account_scroll, list)
                .flex_none()
                .h(px(rows.min(3) as f32 * 32.))
                .min_w_0()
                .w_full(),
        )
    }

    pub(super) fn practice_menu(
        &self,
        which: Menu,
        width: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let p = &self.practice;
        let f = &p.filter;
        let area = row().gap(px(6.)).min_w_0().flex_wrap().flex_1();
        let mut area = match which {
            Menu::Range | Menu::Attributes => {
                let mut range = area;
                let indices = if which == Menu::Range { 0..2 } else { 2..6 };
                for i in indices {
                    range = range
                        .child(strong(
                            ["星级", "BPM", "CS", "AR", "OD", "时长 (秒)"][i],
                            12.,
                            MUTED,
                        ))
                        .child(div().w(px(79.)).child(Input::new(&p.ranges[2 * i])))
                        .child(text("–", 12., FAINT))
                        .child(div().w(px(79.)).child(Input::new(&p.ranges[2 * i + 1])));
                }
                range.child(
                    action("practice-apply", I::Check, "应用", true)
                        .on_click(cx.listener(|s, _, w, cx| s.apply_practice_range(w, cx)))
                        .test_support(),
                )
            }
            Menu::User => {
                if p.accounts.is_empty() {
                    area.child(text("本机还没有可用的游玩记录", 13., MUTED))
                } else if p.accounts.len() <= 12 {
                    area.children((0..p.accounts.len()).map(|i| self.account_choice(i, false, cx)))
                } else {
                    area
                }
            }
            _ => {
                let (labels, current): (&[&str], usize) = match which {
                    Menu::Mode => (&MODES, f.mode as usize),
                    Menu::Period => (&query::PERIODS, f.period),
                    Menu::Mods => (&query::MODS, f.mods),
                    Menu::Accuracy => (&query::ACCURACIES, f.min_acc),
                    Menu::Result if f.page == Page::Near => (&query::NEAR, f.result),
                    Menu::Result if f.page == Page::Library => (&query::PLAYED, f.result),
                    Menu::Result => (&query::OUTCOMES, f.result),
                    Menu::Sort => (f.order_labels(), f.sort),
                    _ => unreachable!(),
                };
                area.children(labels.iter().enumerate().map(|(i, &label)| {
                    let active = i == current;
                    button(("practice-option", i))
                        .h(px(28.))
                        .px(px(9.))
                        .when(active, |b| b.bg(rgb(SOFT)))
                        .child(strong(
                            label.to_string(),
                            12.,
                            if active { ACCENT } else { MUTED },
                        ))
                        .on_click(cx.listener(move |s, _, w, cx| {
                            let q = &mut s.practice.filter;
                            match which {
                                Menu::Mode => {
                                    q.mode = i as u8;
                                    q.focus = None;
                                    q.clip_chart = None;
                                    q.similar = None;
                                }
                                Menu::Period => {
                                    q.day = None;
                                    q.period = i;
                                }
                                Menu::Mods => q.mods = i,
                                Menu::Accuracy => q.min_acc = i,
                                Menu::Result => {
                                    q.result = i;
                                    q.clip_chart = None;
                                }
                                Menu::Sort => {
                                    q.sort = i;
                                    q.similar = None;
                                }
                                _ => return,
                            }
                            w.focus(&s.focus, cx);
                            s.query_practice(false, cx);
                        }))
                        .test_support()
                }))
            }
        };
        area = area.gap(px(5.));
        let options = if which == Menu::User && p.accounts.len() > 12 {
            self.account_picker(width, cx).into_any_element()
        } else {
            div()
                .id("practice-choices")
                .flex_1()
                .min_w_0()
                .max_h(px(124.))
                .overflow_y_scroll()
                .child(area)
                .into_any_element()
        };
        row()
            .rounded(px(10.))
            .p(px(8.))
            .bg(rgb(PANEL))
            .gap(px(8.))
            .flex_shrink_0()
            .child(options)
            .child(
                tool("practice-close-menu", I::X, "收起")
                    .size(px(26.))
                    .on_click(cx.listener(|s, _, w, cx| {
                        w.focus(&s.focus, cx);
                        s.practice.set_menu(None);
                        cx.notify();
                    })),
            )
    }
}
