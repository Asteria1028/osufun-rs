//! 成长档案只展示当前玩家、当前模式的本机记录。跨年切换才需要查询数据库。
use super::*;
use crate::lazer::practice::growth::{Growth, Summary};
use chrono::{Datelike, Days, NaiveDate};

const WEEK: [&str; 7] = ["一", "二", "三", "四", "五", "六", "日"];

fn monday(date: NaiveDate) -> NaiveDate {
    date - Days::new(u64::from(date.weekday().num_days_from_monday()))
}

fn heat(n: usize) -> Rgba {
    match n {
        0 => rgb(RAISED),
        1..=4 => rgb(MINT).opacity(0.25),
        5..=14 => rgb(MINT).opacity(0.47),
        15..=29 => rgb(MINT).opacity(0.72),
        _ => rgb(MINT),
    }
}

fn length(s: Summary) -> String {
    if s.timed == 0 {
        "—".into()
    } else if s.seconds < 60 {
        format!("{} 秒", s.seconds)
    } else if s.seconds < 3600 {
        format!("{} 分", s.seconds / 60)
    } else {
        format!("{}h {:02}m", s.seconds / 3600, s.seconds / 60 % 60)
    }
}

fn hint(day: NaiveDate, plays: usize, passed: usize, fc: usize) -> String {
    format!(
        "{} 周{}  ·  {} 局  ·  通过 {}  ·  首次 FC {}",
        day.format("%m 月 %d 日"),
        WEEK[day.weekday().num_days_from_monday() as usize],
        number(plays as u64),
        number(passed as u64),
        number(fc as u64)
    )
}

fn year_bar(g: &Growth, selected: NaiveDate, cx: &Context<Studio>) -> Div {
    let today = g.today;
    let arrow = |id: &'static str, icon_name, title, year: Option<i32>| {
        tool(id, icon_name, title)
            .size(px(27.))
            .when(year.is_none(), |el| el.opacity(0.25).cursor_default())
            .when_some(year, |el, year| {
                el.on_click(cx.listener(move |s, _, w, cx| {
                    w.focus(&s.focus, cx);
                    s.practice.growth_year = if year == today.year() { 0 } else { year };
                    s.query_practice(false, cx);
                }))
            })
            .test_support()
    };
    row()
        .w_full()
        .gap(px(6.))
        .child(arrow(
            "growth-prev",
            I::ChevronLeft,
            "上个有记录的年份",
            g.previous,
        ))
        .child(strong(format!("{} 年", g.year), 16., INK))
        .child(arrow(
            "growth-next",
            I::ChevronRight,
            "下个有记录的年份或今年",
            g.next,
        ))
        .child(
            button("growth-today")
                .h(px(25.))
                .px(px(9.))
                .bg(rgb(CARD))
                .child(strong(
                    "今天",
                    12.,
                    if selected == today { ACCENT } else { MUTED },
                ))
                .on_click(cx.listener(move |s, _, w, cx| {
                    w.focus(&s.focus, cx);
                    s.select_growth_day(today, cx);
                }))
                .test_support(),
        )
        .child(
            text(
                format!(
                    "全年 {} 局   ·   活跃 {} 天   ·   最长连续 {} 天",
                    number(g.annual.plays as u64),
                    g.annual.active,
                    g.longest
                ),
                12.,
                MUTED,
            )
            .min_w_0()
            .truncate()
            .ml(px(5.)),
        )
        .child(space())
        .child(
            row()
                .id("growth-legend")
                .flex_shrink_0()
                .gap(px(4.))
                .child(text("少", 11., FAINT))
                .children(
                    [0, 1, 5, 15, 30].map(|n| div().size(px(10.)).rounded(px(2.)).bg(heat(n))),
                )
                .child(text("多", 11., FAINT))
                .tooltip(|w, cx| Tooltip::new("每日游玩 0、1–4、5–14、15–29、30+ 局").build(w, cx)),
        )
}

fn calendar(
    g: &Growth,
    selected: NaiveDate,
    width: f32,
    compact: bool,
    cx: &Context<Studio>,
) -> Div {
    let start = monday(g.first);
    // 一年可能跨 54 个自然周。每列等分实际宽度，最后一周不会被右侧滚动条遮住。
    let weeks = (g.last - start).num_days() as usize / 7 + 1;
    let side = ((width - 119.) / weeks as f32 - 2.)
        .floor()
        .clamp(9., if compact { 12. } else { 18. });
    let months = div()
        .relative()
        .h(px(16.))
        .w_full()
        .children((1..=12).map(|month| {
            let first = g.first.with_month(month).unwrap();
            let col = (first - start).num_days() / 7;
            text(format!("{} 月", month), 10.5, FAINT)
                .absolute()
                .left(relative(col as f32 / weeks as f32))
        }));
    let columns = (0..weeks).map(|week| {
        let cells = (0..7).map(|dow| {
            let index = week * 7 + dow;
            let day = start + Days::new(index as u64);
            let cell = div().rounded(px(2.)).w_full().h(px(side));
            if day < g.first || day > g.last || day > g.today {
                return cell
                    .when(day.year() == g.year, |e| e.bg(rgb(CARD).opacity(0.48)))
                    .into_any_element();
            }
            let Summary {
                plays,
                passed,
                first_fc,
                ..
            } = g.day(day);
            cell.id(("growth-day", day.num_days_from_ce() as usize))
                .bg(heat(plays))
                .cursor_pointer()
                .border_1()
                .border_color(if day == selected {
                    rgb(INK)
                } else if day == g.today {
                    rgb(PINK)
                } else {
                    rgb(PANEL).opacity(0.)
                })
                .hover(|e| e.border_color(rgb(INK)))
                .tooltip(move |w, cx| Tooltip::new(hint(day, plays, passed, first_fc)).build(w, cx))
                .on_click(cx.listener(move |s, _, w, cx| {
                    w.focus(&s.focus, cx);
                    s.select_growth_day(day, cx);
                }))
                .test_support()
                .into_any_element()
        });
        col().flex_1().min_w_0().gap(px(2.)).children(cells)
    });
    let labels = col()
        .w(px(16.))
        .gap(px(2.))
        .children(WEEK.into_iter().enumerate().map(|(i, name)| {
            row().h(px(side)).child(text(
                if i.is_multiple_of(2) { name } else { "" },
                10.,
                FAINT,
            ))
        }));
    col()
        .flex_shrink_0()
        .w_full()
        .rounded(px(13.))
        .bg(rgb(PANEL))
        .p(px(if compact { 10. } else { 15. }))
        .gap(px(5.))
        .child(year_bar(g, selected, cx))
        .child(row().pl(px(19.)).child(months))
        .child(
            row()
                .w_full()
                .gap(px(3.))
                .child(labels)
                .child(row().flex_1().min_w_0().gap(px(2.)).children(columns)),
        )
}

fn trend(g: &Growth, day: NaiveDate, compact: bool, cx: &Context<Studio>) -> Div {
    let start = day - Days::new(6);
    let recent = g.range(start, day);
    let dates = std::array::from_fn::<_, 7, _>(|i| start + Days::new(i as u64));
    let peak = dates
        .iter()
        .map(|&d| g.day(d).plays)
        .max()
        .unwrap_or_default()
        .max(1);
    let height = if compact { 30. } else { 56. };
    let bars = dates.into_iter().enumerate().map(|(i, d)| {
        let Summary {
            plays,
            passed,
            first_fc,
            ..
        } = g.day(d);
        let h = if plays == 0 {
            1.
        } else {
            (plays as f32 / peak as f32 * height).max(3.)
        };
        col()
            .id(("growth-trend", i))
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(2.))
            .rounded(px(7.))
            .cursor_pointer()
            .hover(|s| s.bg(rgb(HOVER)))
            .child(
                strong(
                    number(plays as u64),
                    11.5,
                    if plays > 0 { INK } else { FAINT },
                )
                .truncate(),
            )
            .child(
                col()
                    .justify_end()
                    .h(px(height))
                    .w(relative(0.69))
                    .max_w(px(91.))
                    .child(
                        col()
                            .justify_end()
                            .w_full()
                            .rounded(px(3.))
                            .overflow_hidden()
                            .h(px(h))
                            .bg(rgb(if plays == 0 { LINE } else { LILAC }).opacity(0.65))
                            .child(
                                div()
                                    .w_full()
                                    .h(relative(passed as f32 / plays.max(1) as f32))
                                    .bg(rgb(MINT)),
                            ),
                    ),
            )
            .child(text(
                d.format("%m/%d").to_string(),
                11.,
                if d == day { ACCENT } else { MUTED },
            ))
            .tooltip(move |w, cx| Tooltip::new(hint(d, plays, passed, first_fc)).build(w, cx))
            .on_click(cx.listener(move |s, _, w, cx| {
                w.focus(&s.focus, cx);
                s.select_growth_day(d, cx);
            }))
            .test_support()
    });
    col()
        .flex_shrink_0()
        .w_full()
        .rounded(px(13.))
        .bg(rgb(PANEL))
        .p(px(if compact { 10. } else { 15. }))
        .gap(px(5.))
        .child(
            row()
                .gap(px(7.))
                .child(icon(I::TrendingUp, 16., MINT))
                .child(strong("近七日游玩", 13., INK))
                .child(text(
                    format!(
                        "截至 {}  ·  {} 局",
                        day.format("%m/%d"),
                        number(recent.plays as u64)
                    ),
                    12.,
                    MUTED,
                ))
                .child(space())
                .child(tag(format!("通过 {}", number(recent.passed as u64)), MINT))
                .child(tag(
                    format!("未通过 {}", number((recent.plays - recent.passed) as u64)),
                    LILAC,
                )),
        )
        .child(row().w_full().children(bars))
}

fn summary(g: &Growth, day: NaiveDate, compact: bool, cx: &Context<Studio>) -> Div {
    let from = monday(day);
    let to = from + Days::new(6);
    let month = day.with_day(1).unwrap();
    let end = month.checked_add_months(chrono::Months::new(1)).unwrap() - Days::new(1);
    let selected = g.day(day);
    let periods = [
        ("当天".into(), selected),
        (
            format!("{}–{}", from.format("%m/%d"), to.format("%m/%d")),
            g.range(from, to),
        ),
        (format!("{} 月", day.month()), g.range(month, end)),
        (format!("{} 年", g.year), g.annual),
    ];
    let table_row = || {
        row()
            .w_full()
            .px(px(6.))
            .gap(px(4.))
            .h(px(if compact { 24. } else { 31. }))
    };
    let title = |label: String, color| {
        strong(label, 11.5, color)
            .w(px(89.))
            .flex_shrink_0()
            .truncate()
    };
    let cell = |value: Div, index: usize| {
        let cell = value.min_w_0().text_right().truncate();
        if index == 0 {
            cell.w(px(115.)).flex_shrink_0()
        } else {
            cell.flex_1()
        }
    };
    let header = table_row().child(title("本地日期".into(), FAINT)).children(
        [
            "游玩 / 通过",
            "通过谱长",
            "平均准确率",
            "平均星级",
            "首次 FC",
            "刷新最佳",
            "最高 PP",
        ]
        .into_iter()
        .enumerate()
        .map(|(index, s)| cell(text(s, 11.5, MUTED), index)),
    );
    let rows = periods.into_iter().enumerate().map(|(i, (label, s))| {
        let values = [
            (
                format!("{} / {}", number(s.plays as u64), number(s.passed as u64)),
                INK,
            ),
            (length(s), BLUE),
            (
                s.accuracy()
                    .map_or_else(|| "—".into(), |n| format!("{n:.2}%")),
                MINT,
            ),
            (
                s.stars()
                    .map_or_else(|| "—".into(), |n| format!("{n:.2} ★")),
                GOLD,
            ),
            (number(s.first_fc as u64), MINT),
            (number(s.improved as u64), LILAC),
            (
                s.peak_pp.map_or_else(|| "—".into(), |n| format!("{n:.2}")),
                ACCENT,
            ),
        ];
        table_row()
            .id(("growth-period", i))
            .rounded(px(6.))
            .when(i == 0, |e| e.bg(rgb(CARD)))
            .child(title(label, if i == 0 { ACCENT } else { MUTED }))
            .children(values.into_iter().enumerate().map(|(index, (v, c))| {
                cell(strong(v, 12.5, if s.plays > 0 { c } else { FAINT }), index)
            }))
            .tooltip(move |w, cx| {
                Tooltip::new(format!(
                    "活跃 {} 天  ·  {} 局有通过谱长  ·  {} 局有原谱星级  ·  {} 局有 PP",
                    s.active, s.timed, s.rated, s.with_pp
                ))
                .build(w, cx)
            })
    });
    let metrics =
        "通过时长按原速整谱累计，准确率按局平均。星级只计同模式原谱，PP 取通过局的本机记录。";
    let progress = "每个难度版本只计首次确认的 FC。刷新最佳指通过后超越该版本之前的最高通过分。";
    let note = if g.annual.plays == 0 {
        "本年暂无本机成绩"
    } else if selected.plays == 0 {
        "当天暂无成绩"
    } else {
        ""
    };
    let weekday = WEEK[day.weekday().num_days_from_monday() as usize];
    let date = format!("{}  周{weekday}", day.format("%Y 年 %m 月 %d 日"));
    let heading = row()
        .gap(px(6.))
        .h(px(26.))
        .child(icon(I::Activity, 16., ACCENT))
        .child(strong(date, 14., INK))
        .child(info_tip("growth-info", format!("{metrics}\n{progress}")))
        .when(!note.is_empty(), |r| r.child(text(note, 11.5, FAINT)))
        .child(space())
        .when(selected.plays > 0, |r| {
            r.child(
                button("growth-history")
                    .h(px(26.))
                    .px(px(8.))
                    .gap(px(3.))
                    .child(strong("当天成绩", 12., ACCENT))
                    .child(icon(I::ChevronRight, 13., ACCENT))
                    .on_click(cx.listener(move |s, _, w, cx| s.practice_growth_history(day, w, cx)))
                    .test_support(),
            )
        });
    col()
        .flex_shrink_0()
        .w_full()
        .rounded(px(13.))
        .bg(rgb(PANEL))
        .p(px(if compact { 10. } else { 15. }))
        .gap(px(2.))
        .child(heading)
        .child(header)
        .children(rows)
}

impl Studio {
    fn select_growth_day(&mut self, day: NaiveDate, cx: &mut Context<Self>) {
        if let Some(g) = self.practice.growth.as_ref()
            && g.year != day.year()
        {
            self.practice.growth_year = if day == g.today { 0 } else { day.year() };
            self.query_practice(false, cx);
        }
        self.practice.growth_day = Some(day);
        cx.notify();
    }

    pub(super) fn practice_growth(&self, width: f32, height: f32, cx: &mut Context<Self>) -> Div {
        let p = &self.practice;
        if let Some(error) = &p.error {
            return empty(I::CircleAlert, "无法读取成长档案", error).flex_1();
        }
        let Some(g) = p.growth.as_deref() else {
            return row()
                .flex_1()
                .justify_center()
                .gap(px(10.))
                .child(Spinner::new().color(rgb(PINK).into()))
                .child(text("正在汇总本机历史成绩…", 13., MUTED));
        };
        let day = g.selected(p.growth_day);
        let compact = width < 1020. || height < 760.;
        let handle = &p.growth_scroll;
        let body = col()
            .w_full()
            .flex_shrink_0()
            .pr(px(scroll::GUTTER))
            .gap(px(if compact { 8. } else { 12. }))
            .child(calendar(g, day, width, compact, cx))
            .child(trend(g, day, compact, cx))
            .child(summary(g, day, compact, cx))
            .child(self.growth_records(cx));
        self.scroll_frame(
            "growth-scroll",
            handle,
            div()
                .id("practice-growth")
                .track_scroll(handle)
                .overflow_y_scroll()
                .size_full()
                .child(body)
                .test_support(),
        )
    }
}
