//! 按当前模式和玩家展示难度分布。每个色条都能返回对应的本地曲库列表。

use super::*;
use crate::lazer::practice::stats::{Bin, Bucket, Disk, Stats, measure};

fn progress(value: usize, total: usize) -> f32 {
    value as f32 / total.max(1) as f32
}

fn overview(stats: &Stats, compact: bool, cx: &Context<Studio>) -> Div {
    let metrics = [
        (
            Bucket::All,
            stats.total,
            I::Library,
            INK,
            "按入库的难度计数，同一谱面集的不同难度分别统计。",
        ),
        (
            Bucket::Played,
            stats.played,
            I::Play,
            BLUE,
            "当前玩家至少玩过一次的难度，包含未通过成绩。",
        ),
        (
            Bucket::Unplayed,
            stats.total - stats.played,
            I::CircleMinus,
            MUTED,
            "当前玩家还没有本机成绩的难度。",
        ),
        (
            Bucket::Passed,
            stats.passed,
            I::CircleCheck,
            MINT,
            "至少一次通过当前谱面版本的难度。",
        ),
        (
            Bucket::Fc,
            stats.fc,
            I::Star,
            GOLD,
            "只计入可由本机成绩确认满连的难度。",
        ),
    ];
    row()
        .w_full()
        .flex_shrink_0()
        .gap(px(if compact { 7. } else { 12. }))
        .children(metrics.into_iter().enumerate().map(
            |(i, (kind, count, icon_name, tint, hint))| {
                let portion = progress(count, stats.total);
                let label = if i == 1 {
                    format!("已玩 · {:.1}%", portion * 100.)
                } else {
                    kind.caption()
                };
                button(("stats-summary", i))
                    .h(px(if compact { 66. } else { 83. }))
                    .flex_1()
                    .min_w_0()
                    .px(px(if compact { 10. } else { 15. }))
                    .rounded(px(12.))
                    .bg(rgb(PANEL))
                    .child(
                        col()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.))
                            .child(
                                row()
                                    .gap(px(6.))
                                    .child(icon(icon_name, 14., tint))
                                    .child(text(label, 12., MUTED).min_w_0().truncate()),
                            )
                            .child(
                                strong(number(count as u64), if compact { 19. } else { 23. }, tint)
                                    .truncate(),
                            ),
                    )
                    .tooltip(move |w, cx| Tooltip::new(hint).build(w, cx))
                    .on_click(
                        cx.listener(move |s, _, w, cx| s.practice_bucket(kind.clone(), w, cx)),
                    )
                    .test_support()
            },
        ))
}

#[derive(Clone, Copy)]
enum Chart {
    Stars,
    Bpm,
    Creators,
}

fn distribution(chart: Chart, stats: &Stats, compact: bool, cx: &Context<Studio>) -> Div {
    let (id, title, symbol, tint) = match chart {
        Chart::Stars => ("stats-stars", "星级分布", I::Star, ACCENT),
        Chart::Bpm => ("stats-bpm", "BPM 分布", I::Activity, BLUE),
        Chart::Creators => ("stats-creator", "谱师排行", I::UserRound, MINT),
    };
    let bins: Vec<(Bucket, Bin)> = match chart {
        Chart::Stars => stats
            .stars
            .iter()
            .enumerate()
            .map(|(i, &bin)| (Bucket::Stars(i), bin))
            .collect(),
        Chart::Bpm => stats
            .bpm
            .iter()
            .enumerate()
            .map(|(i, &bin)| (Bucket::Bpm(i), bin))
            .collect(),
        Chart::Creators => stats
            .creators
            .iter()
            .map(|(name, bin)| (Bucket::Creator(name.clone()), *bin))
            .collect(),
    };
    let max = bins.iter().map(|(_, b)| b.total).max().unwrap_or_default();
    let name_width = match chart {
        Chart::Creators => {
            if compact {
                76.
            } else {
                110.
            }
        }
        Chart::Bpm => 61.,
        Chart::Stars => 42.,
    };
    // 已玩段按该档自身比例绘制，完整色条则按本列最大值归一化。
    let bars = bins.into_iter().enumerate().map(|(i, (bucket, bin))| {
        let relative_count = progress(bin.total, max);
        let played = progress(bin.played, bin.total);
        let hint = format!(
            "{} · {} 个难度，已玩 {} 个",
            bucket.label(),
            number(bin.total as u64),
            number(bin.played as u64)
        );
        let fill = div()
            .h_full()
            .rounded_full()
            .bg(rgb(tint).opacity(0.34))
            .child(
                div()
                    .rounded_full()
                    .h_full()
                    .w(relative(played))
                    .bg(rgb(tint)),
            );
        let bar = div()
            .rounded_full()
            .bg(rgb(LINE))
            .flex_1()
            .min_w_0()
            .h(px(if compact { 7. } else { 9. }))
            .overflow_hidden()
            .child(motion::spring(
                "stats-width",
                fill,
                relative_count,
                Some(0.),
                |v, t| v.w(relative(t.clamp(0., 1.))),
            ));
        button((id, i))
            .w_full()
            .justify_start()
            .gap(px(if compact { 6. } else { 9. }))
            .h(px(if compact { 25. } else { 32. }))
            .px(px(5.))
            .child(
                text(
                    bucket.caption(),
                    12.,
                    if bin.total == 0 { FAINT } else { INK },
                )
                .w(px(name_width))
                .flex_shrink_0()
                .truncate(),
            )
            .child(bar)
            .child(
                strong(
                    number(bin.total as u64),
                    12.,
                    if bin.total == 0 { FAINT } else { INK },
                )
                .w(px(51.))
                .text_right()
                .truncate(),
            )
            .tooltip(move |w, cx| Tooltip::new(hint.clone()).build(w, cx))
            .on_click(cx.listener(move |s, _, w, cx| s.practice_bucket(bucket.clone(), w, cx)))
            .test_support()
    });
    col()
        .flex_1()
        .min_w_0()
        .rounded(px(13.))
        .bg(rgb(PANEL))
        .p(px(if compact { 9. } else { 14. }))
        .gap(px(6.))
        .child(
            row()
                .px(px(5.))
                .gap(px(7.))
                .child(icon(symbol, 16., tint))
                .child(strong(title, 14., INK))
                .child(space())
                .child(text(
                    if matches!(chart, Chart::Creators) {
                        "前 9 位"
                    } else {
                        "难度数"
                    },
                    11.,
                    FAINT,
                )),
        )
        .child(col().w_full().children(bars))
}

fn storage(stats: &Stats, compact: bool, cx: &Context<Studio>) -> impl IntoElement + use<> {
    let (label, tint, icon_name, action_name) = match &stats.disk {
        Disk::Idle => ("全部模式".to_owned(), MUTED, I::HardDrive, "计算占用"),
        Disk::Running(_) => ("正在统计…".to_owned(), BLUE, I::X, "取消统计"),
        Disk::Ready(size) => {
            let mut s = format!(
                "{}  ·  {} 个文件",
                crate::cache::size(size.bytes),
                number(size.files)
            );
            if size.skipped > 0 {
                s.push_str(&format!("  ·  跳过 {} 项", number(size.skipped)));
            }
            (
                s,
                if size.skipped == 0 { MINT } else { GOLD },
                I::RefreshCw,
                "重新计算",
            )
        }
        Disk::Failed => ("无法访问资源目录".to_owned(), GOLD, I::RefreshCw, "重试"),
    };
    row()
        .id("stats-storage")
        .w_full()
        .flex_shrink_0()
        .gap(px(12.))
        .h(px(if compact { 56. } else { 66. }))
        .px(px(15.))
        .rounded(px(12.))
        .bg(rgb(PANEL))
        .child(icon(I::HardDrive, 20., LILAC))
        .child(
            col()
                .flex_1()
                .min_w_0()
                .gap(px(2.))
                .child(
                    row()
                        .gap(px(10.))
                        .child(strong("本机资源占用", 13., INK).flex_shrink_0())
                        .child(strong(label, 13., tint).min_w_0().truncate()),
                )
                .child(
                    text(
                        "统计整个曲库的文件大小，包含各模式、皮肤和录像。共享资源只计一次。",
                        11.5,
                        MUTED,
                    )
                    .truncate(),
                ),
        )
        .child(
            action("stats-disk", icon_name, action_name, false)
                .h(px(30.))
                .on_click(cx.listener(|s, _, w, cx| {
                    w.focus(&s.focus, cx);
                    s.practice_storage(cx);
                }))
                .test_support(),
        )
        .tooltip(|w, cx| {
            Tooltip::new("按资源文件长度合计。硬盘实际分配空间和删除谱面后可释放的大小可能不同。")
                .build(w, cx)
        })
        .test_support()
}

impl Studio {
    fn practice_storage(&mut self, cx: &mut Context<Self>) {
        let Some(stats) = self.practice.stats.as_mut() else {
            return;
        };
        let request = stats.toggle_scan();
        cx.notify();
        let Some((root, token)) = request else { return };
        cx.spawn(async move |view, cx| {
            let cancel = token.clone();
            let result = cx
                .background_executor()
                .spawn(async move { measure(&root, &cancel) })
                .await;
            let _ = view.update(cx, |s, cx| {
                if let Some(stats) = s.practice.stats.as_mut()
                    && stats.finish_scan(&token, result)
                {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn practice_statistics(
        &self,
        width: f32,
        height: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = &self.practice;
        if let Some(error) = &p.error {
            return empty(I::CircleAlert, "无法统计本机曲库", error).flex_1();
        }
        let Some(stats) = p.stats.as_deref() else {
            return row()
                .flex_1()
                .justify_center()
                .gap(px(10.))
                .child(Spinner::new().color(rgb(PINK).into()))
                .child(text("正在汇总本机难度和游玩记录…", 13., MUTED));
        };
        let compact = width < 1020. || height < 685.;
        let handle = &p.stats_scroll;
        let gap = if compact { 8. } else { 12. };
        let mut body = col()
            .w_full()
            .flex_shrink_0()
            .pr(px(scroll::GUTTER))
            .gap(px(gap));
        if stats.total == 0 {
            body = body.child(
                empty(
                    I::Library,
                    "这个模式还没有本机谱面",
                    "可以切换游戏模式，或向 osu!lazer 导入谱面后刷新。",
                )
                .h(px(210.)),
            );
        } else {
            body = body
                .child(overview(stats, compact, cx))
                .child(
                    row()
                        .w_full()
                        .gap(px(7.))
                        .child(
                            div()
                                .rounded_full()
                                .w(px(20.))
                                .h(px(7.))
                                .bg(rgb(BLUE).opacity(0.34))
                                .child(div().rounded_full().h_full().w(px(8.)).bg(rgb(BLUE))),
                        )
                        .child(text("亮色为已玩难度", 11.5, MUTED))
                        .child(info_tip(
                            "stats-legend",
                            "色条全长表示该组的难度数。每组包含下限，不含上限。",
                        ))
                        .child(space())
                        .child(text("点选分组查看谱面", 11.5, MUTED))
                        .child(icon(I::ChevronRight, 13., ACCENT)),
                )
                .child(
                    row()
                        .w_full()
                        .flex_shrink_0()
                        .items_stretch()
                        .gap(px(gap))
                        .children(
                            [Chart::Stars, Chart::Bpm, Chart::Creators]
                                .into_iter()
                                .map(|chart| distribution(chart, stats, compact, cx)),
                        ),
                );
        }
        body = body.child(storage(stats, compact, cx));
        self.scroll_frame(
            "practice-stats-scroll",
            handle,
            div()
                .id("practice-stats")
                .track_scroll(handle)
                .overflow_y_scroll()
                .size_full()
                .child(body)
                .test_support(),
        )
    }
}
