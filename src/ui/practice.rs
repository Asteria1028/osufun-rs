//! 本机练习室。筛选行保留当前选择，展开一组条件时不让长列表挤占工作区。
use super::*;
mod clips;
mod growth;
mod lists;
mod records;
mod skills;
mod stats;
use crate::{
    lazer::practice::{
        compare::Attempt,
        query::{self, Entry, Page},
    },
    studio::{ReplayStart, practice::Menu},
};
use std::ops::Range;

const MODES: [&str; 4] = ["osu!", "taiko", "catch", "mania"];

fn number(n: u64) -> String {
    let s = n.to_string();
    let mut output = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            output.push(',');
        }
        output.push(c);
    }
    output
}

fn stat(label: &str, value: impl Into<SharedString>, color: u32) -> Div {
    col()
        .flex_1()
        .min_w_0()
        .child(text(label.to_string(), 11., MUTED))
        .child(strong(value, 16., color).truncate())
}
fn tag(label: impl Into<SharedString>, color: u32) -> Div {
    strong(label, 11.5, color)
        .rounded(px(6.))
        .px(px(7.))
        .py(px(3.))
        .bg(rgb(color).opacity(0.10))
        .truncate()
}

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
            .child(strong(label, 12.5, color).max_w(px(113.)).truncate())
            .child(icon(
                if open {
                    I::ChevronDown
                } else {
                    I::ChevronRight
                },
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

    fn practice_top(&self, narrow: bool, cx: &mut Context<Self>) -> Div {
        let p = &self.practice;
        let tabs = [
            (Page::Near, "差一点 FC"),
            (Page::History, "历史成绩"),
            (Page::Library, "本地曲库"),
            (Page::Lists, "练习清单"),
            (Page::Stats, "曲库统计"),
            (Page::Growth, "成长档案"),
        ];
        let selected = p.account().map_or_else(|| "本机".into(), |a| a.label());
        row()
            .gap(px(if narrow { 6. } else { 11. }))
            .flex_shrink_0()
            .child(icon(I::Crosshair, 21., PINK))
            .child(strong("练习室", if narrow { 18. } else { 21. }, INK))
            .child(divider().mx(px(3.)))
            .children(tabs.into_iter().enumerate().map(|(i, (page, title))| {
                let on = p.filter.page == page;
                button(("practice-page", i))
                    .px(px(if narrow { 6. } else { 10. }))
                    .child(motion::selection(on, SOFT))
                    .child(strong(title, 13., if on { ACCENT } else { MUTED }))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        w.focus(&s.focus, cx);
                        s.practice_section(page, w, cx);
                    }))
                    .test_support()
            }))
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

    fn practice_filters(&self, cx: &mut Context<Self>) -> Div {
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
                    menu[f.result],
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
                tool("practice-reset", I::Eraser, "清空搜索并重置筛选")
                    .size(px(29.))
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

    fn practice_menu(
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
                                    q.similar = None;
                                }
                                Menu::Period => {
                                    q.day = None;
                                    q.period = i;
                                }
                                Menu::Mods => q.mods = i,
                                Menu::Accuracy => q.min_acc = i,
                                Menu::Result => q.result = i,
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

impl Studio {
    fn practice_item(&self, i: usize, wide: bool, cx: &mut Context<Self>) -> AnyElement {
        let p = &self.practice;
        let Some(e) = p.rows.get(i) else {
            return div()
                .h(px(66.))
                .w_full()
                .p(px(3.))
                .child(div().size_full().rounded(px(11.)).bg(rgb(PANEL)))
                .into_any_element();
        };
        let map = &e.map;
        let active = p.selected.as_ref().is_some_and(|v| v.index == i);
        let color = stars(map.stars as f32);
        let title = if map.artist.is_empty() {
            map.title.clone()
        } else {
            format!("{}  ·  {}", map.title, map.artist)
        };
        let subtitle = if e.score_key > 0 {
            format!(
                "{}   ·   {}   ·   {}×   ·   {}",
                map.version, e.mods, e.combo, e.date
            )
        } else {
            format!(
                "{}   ·   {:.0} BPM   ·   {}   ·   {}",
                map.version,
                map.bpm,
                timer(map.seconds),
                map.creator
            )
        };
        let result = if e.score_key > 0 {
            format!("{}  {:.2}%", e.grade, e.acc * 100.)
        } else if e.attempts == 0 {
            "未游玩".to_owned()
        } else {
            format!("{} 次", e.attempts)
        };
        let hint = if p.filter.page == Page::Near && p.filter.sort == 4 && e.gain.is_some() {
            format!("加权 +{:.2}", e.gain.unwrap_or_default())
        } else if p.filter.page == Page::Near
            && p.filter.sort == 3
            && let (Some(pp), Some(fc)) = (e.pp, e.fc)
        {
            format!("单曲 {:+.1} PP", fc - pp)
        } else if p.filter.page == Page::Near && p.filter.sort == 1 {
            format!("{} 次尝试", e.attempts)
        } else if e.full == Some(true) {
            "已 FC".into()
        } else if let Some(n) = e.misses.filter(|n| *n > 0) {
            format!("{n} Miss")
        } else if e.drops.is_some_and(|v| v > 0) {
            "滑条断连".into()
        } else if e.score_key > 0 {
            number(e.points)
        } else {
            e.date.clone()
        };
        let badge = if map.key == 0 {
            "缺图".into()
        } else {
            format!("★ {:.2}", map.stars)
        };
        div()
            .h(px(66.))
            .w_full()
            .py(px(3.))
            .pr(px(10.))
            .child(
                button_base(("practice-item", i))
                    .size_full()
                    .px(px(11.))
                    .gap(px(10.))
                    .justify_start()
                    .bg(rgb(if active { SOFT } else { PANEL }))
                    .hover(|s| s.bg(rgb(if active { SOFT } else { CARD })))
                    .border_1()
                    .border_color(rgb(if active { PINK } else { LINE }))
                    .child(tag(badge, color).w(px(62.)).text_center().flex_shrink_0())
                    .child(
                        col()
                            .min_w_0()
                            .flex_1()
                            .gap(px(3.))
                            .child(strong(title, 14., INK).truncate())
                            .child(text(subtitle, 11.5, MUTED).truncate()),
                    )
                    .when(wide && e.replay, |r| r.child(icon(I::Film, 14., FAINT)))
                    .child(
                        col()
                            .items_end()
                            .flex_shrink_0()
                            .gap(px(3.))
                            .child(strong(
                                result,
                                12.5,
                                if e.grade == "F" { ACCENT } else { MINT },
                            ))
                            .child(text(
                                hint,
                                11.5,
                                if e.full == Some(true) { MINT } else { MUTED },
                            )),
                    )
                    .on_click(cx.listener(move |s, _, w, cx| {
                        if let Some(entry) = s.practice.rows.get(i).cloned() {
                            w.focus(&s.focus, cx);
                            s.practice.choose(entry);
                            s.project_practice(cx);
                            cx.notify();
                        }
                    }))
                    .test_support(),
            )
            .into_any_element()
    }

    fn practice_list(&self, wide: bool, cx: &mut Context<Self>) -> Div {
        let p = &self.practice;
        let n = p.rows.total;
        if let Some(progress) = p.ranking.as_ref() {
            use std::sync::atomic::Ordering::Relaxed;
            let n = progress.done.load(Relaxed);
            let total = progress.total.load(Relaxed);
            return col()
                .items_center()
                .justify_center()
                .flex_1()
                .gap(px(12.))
                .child(strong(
                    if total == 0 {
                        "正在准备成绩…".into()
                    } else if p.completing {
                        format!("正在核对旧成绩连击  {n} / {total}")
                    } else {
                        format!("正在估算满连收益  {n} / {total}")
                    },
                    16.,
                    INK,
                ))
                .child(div().w(px(244.)).child(bar_track(
                    "practice-ranking",
                    n as f32 / total.max(1) as f32,
                    MINT,
                    5.,
                )))
                .child(text("已完成的批次会保留，再次排序可以复用。", 12., MUTED))
                .child(
                    button("practice-stop-ranking")
                        .bg(rgb(CARD))
                        .px(px(12.))
                        .child("取消计算")
                        .on_click(cx.listener(|s, _, _, cx| {
                            if !s.practice.completing {
                                s.practice.filter.sort = 0;
                            }
                            s.query_practice(false, cx);
                        }))
                        .test_support(),
                );
        }
        if p.searching {
            return loading("正在筛选…").flex_1();
        }
        if n == 0 {
            return empty(
                I::Crosshair,
                "没有符合条件的记录",
                "可以更换账号、模式或放宽筛选条件。",
            )
            .flex_1()
            .child(
                action("practice-show-all", I::RotateCcw, "重置筛选", false)
                    .on_click(cx.listener(|s, _, w, cx| s.reset_practice(true, w, cx)))
                    .test_support(),
            );
        }
        let list = uniform_list(
            "practice-rows",
            n,
            cx.processor(move |s, range: Range<usize>, _, cx| {
                s.practice_range(&range, cx);
                range.map(|i| s.practice_item(i, wide, cx)).collect()
            }),
        )
        .track_scroll(&p.list)
        .size_full();
        self.scroll_frame("practice-row-scroll", &p.list, list)
            .flex_1()
            .min_h_0()
    }

    fn practice_comparisons(&self, cx: &mut Context<Self>) -> Option<Div> {
        let choices = self.practice.comparisons;
        let previous = choices.previous;
        let highest = choices.highest;
        previous.or(highest)?;
        let compare =
            |id: &'static str, icon, title: &'static str, hint: &'static str, target: Attempt| {
                action(id, icon, title, false)
                    .px(px(6.))
                    .flex_1()
                    .min_w_0()
                    .tooltip(move |w, cx| {
                        Tooltip::new(format!("{hint} · {} 分", number(target.score))).build(w, cx)
                    })
                    .on_click(cx.listener(move |s, _, w, cx| {
                        w.focus(&s.focus, cx);
                        s.practice_replay(ReplayStart::Compare(target), cx);
                    }))
                    .test_support()
            };
        let mut buttons = row().gap(px(6.)).flex_shrink_0();
        if let Some(item) = previous {
            let hint = if previous == highest {
                "上一局也是其他已通过录像中的最高分"
            } else {
                "与同一玩家上次保存的同图录像对比"
            };
            buttons = buttons.child(compare(
                "practice-previous",
                I::Clock3,
                "对比上局",
                hint,
                item,
            ));
        }
        if let Some(item) = highest.filter(|_| highest != previous) {
            buttons = buttons.child(compare(
                "practice-highest",
                I::Trophy,
                "对比高分",
                "与同一玩家其他已通过录像中的最高分对比",
                item,
            ));
        }
        Some(buttons)
    }

    fn practice_details(&self, e: &Entry, width: f32, cx: &mut Context<Self>) -> Div {
        let m = &e.map;
        let mut head = col()
            .px(px(15.))
            .py(px(14.))
            .flex_shrink_0()
            .gap(px(5.))
            .bg(linear_gradient(
                140.,
                linear_color_stop(rgb(SOFT), 0.),
                linear_color_stop(rgb(0x222538), 1.),
            ))
            .child(
                row()
                    .gap(px(5.))
                    .child(tag(MODES[e.mode as usize], ACCENT))
                    .when(m.key != 0, |r| {
                        r.child(tag(format!("★ {:.2}", m.stars), stars(m.stars as f32)))
                    })
                    .when(e.score_key > 0, |r| {
                        r.child(tag(e.mods.clone(), LILAC).max_w(px(104.)))
                    })
                    .child(space())
                    .when(e.score_key > 0, |r| {
                        r.child(strong(e.grade.clone(), 20., MINT))
                    }),
            )
            .child(strong(m.title.clone(), 17., INK).truncate())
            .child(text(format!("{}  ·  {}", m.artist, m.version), 12., MUTED).truncate());
        if m.key != 0 {
            head = head.child(
                text(
                    format!(
                        "{}  ·  {} BPM  ·  {}",
                        m.creator,
                        m.bpm.round(),
                        timer(m.seconds)
                    ),
                    12.,
                    MUTED,
                )
                .truncate(),
            );
        }
        let mut body = col().gap(px(13.)).px(px(14.)).py(px(13.));
        if e.score_key > 0 {
            let summary = format!(
                "{}  ·  {}  ·  {}",
                e.date,
                if e.legacy { "stable" } else { "lazer" },
                if e.online { "已上传" } else { "本机" }
            );
            body = body
                .child(text(summary, 12., MUTED))
                .child(
                    row()
                        .gap(px(6.))
                        .child(stat("得分", number(e.points), INK))
                        .child(stat("准确率", format!("{:.2}%", e.acc * 100.), MINT)),
                )
                .child(
                    row()
                        .gap(px(6.))
                        .child(stat(
                            "连击",
                            e.possible.map_or_else(
                                || format!("{}×", e.combo),
                                |n| format!("{}/{}", e.combo, n),
                            ),
                            INK,
                        ))
                        .child(stat(
                            "Miss",
                            e.misses.map_or_else(|| "—".into(), |m| m.to_string()),
                            ACCENT,
                        ))
                        .child(stat("尝试", e.attempts.to_string(), INK)),
                )
                .children(self.practice_comparisons(cx));
            if let Some(pp) = e.pp {
                body = body.child(
                    row()
                        .child(stat("预估 PP", format!("{pp:.1}"), ACCENT))
                        .when_some(e.fc, |r, fc| {
                            r.child(stat("FC 预估", format!("{fc:.1}"), MINT))
                        }),
                );
                if let Some(fc) = e.fc {
                    body = body.child(
                        row()
                            .justify_between()
                            .child(strong(format!("单曲 {:+.1} PP", fc - pp), 12., MINT))
                            .when_some(e.place.zip(e.gain), |r, (place, gain)| {
                                r.child(strong(format!("BP {place} · +{gain:.2}"), 12., GOLD))
                            }),
                    );
                }
            } else if self.practice.projecting {
                body = body.child(text("正在估算满连收益…", 12., MUTED));
            } else if let Some(reason) = self.practice.projection_error.clone() {
                body = body.child(
                    text("这局暂时无法估算 PP", 12., FAINT)
                        .id("practice-pp-error")
                        .tooltip(move |w, cx| Tooltip::new(reason.clone()).build(w, cx)),
                );
            }
        }
        if m.key != 0 {
            body = body.child(rule()).child(
                row()
                    .gap(px(4.))
                    .child(stat("CS", format!("{:.1}", m.cs), INK))
                    .child(stat("AR", format!("{:.1}", m.ar), INK))
                    .child(stat("OD", format!("{:.1}", m.od), INK))
                    .child(stat("HP", format!("{:.1}", m.hp), INK)),
            );
            if m.bid > 0 {
                let url = format!("https://osu.ppy.sh/b/{}", m.bid);
                body = body.child(
                    button("practice-website")
                        .justify_start()
                        .px(px(5.))
                        .child(icon(I::ExternalLink, 14., MUTED))
                        .child(
                            text(format!("BID {}  ·  SID {}", m.bid, m.sid), 12., MUTED).truncate(),
                        )
                        .on_click(move |_, _, cx| cx.open_url(&url)),
                );
            }
        } else {
            body = body.child(text("本机缺少这场游玩的原版谱面。", 12., GOLD));
        }
        if m.key > 0 {
            let key = m.key;
            body = body.child(
                row()
                    .gap(px(6.))
                    .child(
                        button("practice-add-list")
                            .flex_1()
                            .gap(px(4.))
                            .bg(rgb(CARD))
                            .child(icon(I::ListPlus, 15., ACCENT))
                            .child(text("加入清单", 12., INK))
                            .on_click(cx.listener(move |s, _, w, cx| {
                                s.add_to_practice_list(vec![key], w, cx)
                            }))
                            .test_support(),
                    )
                    .child(
                        button("practice-similar")
                            .flex_1()
                            .gap(px(4.))
                            .bg(rgb(CARD))
                            .child(icon(I::Layers, 15., BLUE))
                            .child(text("相似谱面", 12., INK))
                            .on_click(cx.listener(|s, _, w, cx| s.practice_similar(w, cx)))
                            .test_support(),
                    ),
            );
            if e.mode == 0 {
                body = body.child(
                    button("practice-skills")
                        .bg(rgb(SOFT))
                        .child(icon(I::ChartSpline, 15., ACCENT))
                        .child(strong("分析配置与推荐练习", 12., ACCENT))
                        .on_click(cx.listener(move |s, _, _, cx| s.analyze_practice(key, cx)))
                        .test_support(),
                );
            }
            if e.score_key == 0 {
                body = body
                    .child(
                        row()
                            .child(stat("游玩次数", e.attempts.to_string(), MINT))
                            .child(stat(
                                "最高得分",
                                if e.attempts == 0 {
                                    "—".into()
                                } else {
                                    number(e.points)
                                },
                                INK,
                            )),
                    )
                    .when(!e.date.is_empty(), |b| {
                        b.child(text(format!("最近游玩  {}", e.date), 12., MUTED))
                    });
            }
        }
        let handle = &self.practice.details;
        let scroll = self.scroll_frame(
            "practice-detail-scroll",
            handle,
            div()
                .id("practice-detail")
                .track_scroll(handle)
                .overflow_y_scroll()
                .size_full()
                .child(body)
                .test_support(),
        );
        let panel = col()
            .w(px(width))
            .min_h_0()
            .flex_shrink_0()
            .rounded(px(14.))
            .bg(rgb(PANEL))
            .overflow_hidden()
            .child(head)
            .child(scroll.flex_1().min_h_0());
        let can_watch = e.replay && m.key > 0;
        let saved = e
            .clip_key
            .map_or(0, |key| self.library.clips.for_chart(key).len());
        panel.when(can_watch, |p| {
            p.child(
                row()
                    .gap(px(6.))
                    .p(px(10.))
                    .flex_shrink_0()
                    .child(
                        action(
                            "practice-replay",
                            I::Film,
                            if e.mode == 0 {
                                "回放"
                            } else {
                                "操作回放"
                            },
                            false,
                        )
                        .flex_1()
                        .px(px(6.))
                        .on_click(cx.listener(|s, _, w, cx| {
                            w.focus(&s.focus, cx);
                            s.practice_replay(ReplayStart::Beginning, cx);
                        }))
                        .test_support(),
                    )
                    .when(e.mode == 0, |r| {
                        r.child(
                            action("practice-mistake", I::Crosshair, "定位失误", true)
                                .flex_1()
                                .px(px(6.))
                                .on_click(cx.listener(|s, _, w, cx| {
                                    w.focus(&s.focus, cx);
                                    s.practice_replay(ReplayStart::FirstMistake, cx);
                                }))
                                .test_support(),
                        )
                    })
                    .when(saved > 0, |r| {
                        r.child(
                            button("practice-clips")
                                .h(px(34.))
                                .px(px(8.))
                                .gap(px(4.))
                                .bg(rgb(SOFT))
                                .child(icon(I::Heart, 15., ACCENT))
                                .child(strong(saved.to_string(), 12., ACCENT))
                                .tooltip(move |w, cx| {
                                    Tooltip::new(if saved == 1 {
                                        "循环回看收藏片段"
                                    } else {
                                        "查看这张谱面的练习片段"
                                    })
                                    .build(w, cx)
                                })
                                .on_click(cx.listener(|s, _, w, cx| {
                                    w.focus(&s.focus, cx);
                                    s.practice_replay(ReplayStart::SavedClips, cx);
                                }))
                                .test_support(),
                        )
                    }),
            )
        })
    }

    pub(super) fn practice_page(&self, width: f32, height: f32, cx: &mut Context<Self>) -> Div {
        let p = &self.practice;
        if let Some(panel) = &p.clips {
            return self.practice_clip_manager(panel, width, cx);
        }
        if p.analyzing {
            return col()
                .flex_1()
                .min_w_0()
                .items_center()
                .justify_center()
                .gap(px(10.))
                .child(loading("正在分析本机谱面配置…"))
                .child(
                    action("cancel-skills", I::X, "取消", false)
                        .on_click(cx.listener(|s, _, _, cx| s.close_practice_skills(cx))),
                );
        }
        if p.skills.is_some() {
            return self.practice_skills(width, height, cx);
        }
        let narrow = width < 1020.;
        let pane = (width * 0.30).clamp(268., 358.);
        let mut content = col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .px(px(if narrow { 15. } else { 22. }))
            .py(px(if height < 700. { 11. } else { 18. }))
            .gap(px(if height < 700. { 8. } else { 13. }))
            .child(self.practice_top(narrow, cx));
        if p.scanning {
            return content.child(
                col()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap(px(14.))
                    .child(
                        row()
                            .gap(px(9.))
                            .child(Spinner::new().color(rgb(PINK).into()))
                            .child(strong("正在核对本机成绩与谱面", 16., INK)),
                    )
                    .child(text(
                        "首次整理需要几秒钟，之后仅更新变动的记录。",
                        13.,
                        MUTED,
                    ))
                    .child(
                        button("practice-cancel")
                            .px(px(14.))
                            .bg(rgb(CARD))
                            .child("取消")
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.practice.cancel();
                                cx.notify();
                            }))
                            .test_support(),
                    ),
            );
        }
        if p.canceled || p.db.is_none() {
            let reason = if p.canceled {
                "已取消，之前的索引保持不变。"
            } else {
                p.error
                    .as_deref()
                    .unwrap_or("请在设置中心确认 osu!lazer 数据目录。")
            };
            return content.child(
                empty(I::Database, "本机练习数据", reason).flex_1().child(
                    row()
                        .gap(px(10.))
                        .child(
                            action("practice-retry", I::RefreshCw, "重新读取", true)
                                .on_click(cx.listener(|s, _, _, cx| s.refresh_practice(false, cx))),
                        )
                        .child(
                            action("practice-settings", I::Settings, "曲库设置", false).on_click(
                                cx.listener(|s, _, _, cx| {
                                    s.settings_page(crate::studio::Section::Lazer, cx)
                                }),
                            ),
                        )
                        .when(!self.library.clips.all().is_empty(), |r| {
                            r.child(self.manage_clips_button(cx))
                        }),
                ),
            );
        }
        if p.filter.page == Page::Lists {
            return content
                .when(!p.missing.is_empty(), |r| {
                    r.child(
                        row()
                            .gap(px(6.))
                            .flex_shrink_0()
                            .child(strong(
                                format!("缺少 {} 套谱面", p.missing.len()),
                                13.,
                                GOLD,
                            ))
                            .child(space())
                            .child(
                                action(
                                    "practice-confirm-missing",
                                    I::Download,
                                    "填入下载队列",
                                    true,
                                )
                                .on_click(cx.listener(|s, _, w, cx| s.fill_missing_batch(w, cx))),
                            )
                            .child(
                                button("practice-dismiss-missing")
                                    .px(px(10.))
                                    .child("取消")
                                    .on_click(cx.listener(|s, _, _, cx| {
                                        s.practice.missing.clear();
                                        cx.notify();
                                    })),
                            ),
                    )
                })
                .child(self.practice_lists_page(width, height, cx));
        }
        if p.filter.page == Page::Growth {
            return content
                .when_some(p.menu, |r, menu| {
                    r.child(self.practice_menu(menu, width, cx))
                })
                .child(self.practice_growth(width, height, cx));
        }
        if p.filter.page == Page::Stats {
            return content
                .when_some(p.menu, |r, menu| {
                    r.child(self.practice_menu(menu, width, cx))
                })
                .child(self.practice_statistics(width, height, cx));
        }
        content = content
            .child(self.practice_filters(cx))
            .when_some(p.menu, |e, menu| {
                e.child(self.practice_menu(menu, width, cx))
            });
        if let Some(err) = &p.error {
            content = content.child(empty(I::CircleAlert, "无法读取记录", err).flex_1());
        } else {
            content = content.child(
                row()
                    .flex_1()
                    .min_h_0()
                    .items_stretch()
                    .gap(px(6.))
                    .child(self.practice_list(width - pane > 660., cx))
                    .when_some(p.selected.as_ref(), |r, e| {
                        r.child(self.practice_details(e, pane, cx))
                    }),
            );
        }
        let total = if p.filter.page == Page::Library {
            "个难度"
        } else {
            "局"
        };
        let mut footer = row()
            .flex_shrink_0()
            .gap(px(9.))
            .child(strong(
                format!("{} {total}", number(p.rows.total as u64)),
                12.,
                ACCENT,
            ))
            .child(divider());
        if let Some(info) = &p.inventory {
            let note = format!(
                "{} 条成绩  ·  {} 个本机难度",
                number(info.scores as u64),
                number(info.maps as u64)
            );
            let hint = format!(
                "本次更新 {} 页成绩，跳过 {} 条异常数据。重建不会修改游戏文件。",
                info.updated, info.skipped
            );
            footer = footer.child(
                div()
                    .id("practice-index")
                    .child(text(note, 12., MUTED))
                    .tooltip(move |w, cx| Tooltip::new(hint.clone()).build(w, cx))
                    .test_support(),
            );
        }
        content.child(
            footer.child(space())
                .when(!self.library.clips.all().is_empty() && p.ranking.is_none(), |r| r.child(self.manage_clips_button(cx)))
                .when(p.filter.mode==0 && !p.filter.actor.is_empty() && !p.searching,|r|
                r.child(button("practice-complete")
                    .h(px(26.)).px(px(7.)).child(icon(I::CircleCheck,13.,MINT))
                    .child(text("核对旧成绩",12.,MUTED))
                    .tooltip(|w,cx|Tooltip::new("只读本机谱面，补全当前账号 0 Miss 旧成绩缺失的最大连击，帮助排除已满连难度").build(w,cx))
                    .on_click(cx.listener(|s,_,_,cx|s.complete_practice_combos(cx))).test_support()))
                .child(
                button("practice-rebuild")
                    .h(px(26.))
                    .px(px(7.))
                    .child(icon(I::Database, 13., FAINT))
                    .child(text("重建索引", 12., MUTED))
                    .on_click(cx.listener(|s, _, _, cx| s.refresh_practice(true, cx)))
                    .test_support(),
            ),
        )
    }
}
