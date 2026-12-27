//! 虚拟列表只加载可见行附近的一小段成绩，整库计算放在后台。
use super::*;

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
        let (grade, grade_color) = grade_style(&e.grade);
        let result = if e.score_key > 0 {
            format!("{grade}  {:.2}%", e.acc * 100.)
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
            map_rating(map.stars, false)
        };
        div()
            .h(px(66.))
            .w_full()
            .py(px(3.))
            .pr(px(scroll::GUTTER))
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
                    .when(e.replay && map.key > 0, |r| {
                        r.child(icon(
                            I::Film,
                            if wide { 15. } else { 13. },
                            if active { ACCENT } else { FAINT },
                        ))
                    })
                    .child(
                        col()
                            .items_end()
                            .flex_shrink_0()
                            .gap(px(3.))
                            .child(strong(
                                result,
                                12.5,
                                if e.score_key > 0 { grade_color } else { MINT },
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

    pub(super) fn practice_list(&self, wide: bool, cx: &mut Context<Self>) -> Div {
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
                if p.filter.clip_chart.is_some() {
                    "没有匹配这段收藏的回放"
                } else {
                    "没有符合条件的记录"
                },
                if p.filter.clip_chart.is_some() {
                    "试试切换玩家或放宽筛选，回放需要匹配同一谱面版本。"
                } else {
                    "可以更换账号、模式或放宽筛选条件。"
                },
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
}
