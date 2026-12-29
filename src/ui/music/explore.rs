//! 探索页把正在听的歌曲、漫游和会自动更新的歌单放在一起。
//! 长列表继续复用曲库的虚拟列表，统计页面最多绘制七根日柱和五行歌手。
use super::*;
use crate::{
    music::{explore::Mix, library::Shelf},
    studio::AfterScan,
};
use chrono::{Days, Local};

fn duration(ms: u64) -> String {
    match ms / 60_000 {
        0 => format!("{} 秒", ms / 1000),
        n @ 1..=59 => format!("{n} 分"),
        n => format!("{} 时 {} 分", n / 60, n % 60),
    }
}
fn card() -> Div {
    col()
        .rounded(px(14.))
        .p(px(14.))
        .bg(rgba(0x10101d85))
        .border_1()
        .border_color(rgba(0xffffff12))
        .gap(px(10.))
        .flex_shrink_0()
}

impl Studio {
    pub(super) fn collapse_button(&self, cx: &mut Context<Self>) -> AnyElement {
        button("music-collapse")
            .px(px(7.))
            .h(px(30.))
            .gap(px(7.))
            .child(text("合并显示", 12., INK))
            .child(motion::toggle(self.library.player.collapse))
            .tooltip(|w, cx| {
                Tooltip::new("只在曲库和智能歌单里合并重复音轨，保留所有谱面和已存歌单")
                    .build(w, cx)
            })
            .on_click(cx.listener(|s, _, _, cx| s.toggle_music_collapse(cx)))
            .test_support()
            .into_any_element()
    }

    pub(super) fn explore_music(&self, width: f32, cx: &mut Context<Self>) -> Div {
        let m = &self.music;
        let ex = &m.explore;
        let mut body = col()
            .p(px(if width < 465. { 12. } else { 18. }))
            .gap(px(13.));
        let Some(library) = m.collection.as_ref() else {
            return empty(
                I::Library,
                if m.scanning {
                    "正在读取曲库"
                } else {
                    "曲库暂不可用"
                },
                "读取本机歌曲后就可以探索。",
            )
            .flex_1();
        };
        if ex.show_stats {
            // 切歌、写书签只标记旧统计失效。进入统计页后按需汇总一次。
            let stats = ex.stats.get_or_init(|| self.library.player.stats(library));
            body = body.child(self.music_stats(stats, cx));
        } else {
            let loading = ex.pending == Some(AfterScan::Roam);
            let roam = button_base("music-roam")
                .w_full()
                .h(px(80.))
                .rounded(px(15.))
                .justify_start()
                .px(px(17.))
                .gap(px(13.))
                .bg(linear_gradient(
                    115.,
                    linear_color_stop(rgb(0x72365e), 0.),
                    linear_color_stop(rgb(0x343463), 1.),
                ))
                .child(
                    row()
                        .size(px(44.))
                        .rounded_full()
                        .bg(rgb(ACCENT))
                        .justify_center()
                        .child(icon(I::Shuffle, 21., 0x280d1d)),
                )
                .child(
                    col()
                        .gap(px(4.))
                        .child(strong(
                            if loading {
                                "正在挑选歌曲"
                            } else {
                                "随机漫游"
                            },
                            18.,
                            INK,
                        ))
                        .child(text("随机选 30 首，优先近 7 天没听过的歌", 12., 0xecdbe9)),
                )
                .child(space())
                .child(icon(I::Play, 18., INK))
                .on_click(cx.listener(|s, _, _, cx| s.find_copies(AfterScan::Roam, cx)))
                .test_support();
            body = body.child(roam);
            if let Some(index) = m.shown() {
                let song = &m.tracks()[index];
                let link = |id: &'static str, glyph, label: &'static str| {
                    button(id)
                        .flex_1()
                        .min_w_0()
                        .h(px(31.))
                        .gap(px(4.))
                        .bg(rgba(0xffffff0d))
                        .child(icon(glyph, 14., MINT))
                        .child(strong(label, 12., INK))
                };
                let mut links = row().gap(px(6.)).w_full();
                if song.sid > 0 {
                    links = links.child(
                        link("music-map", I::Disc3, "谱面详情")
                            .on_click(cx.listener(|s, _, _, cx| s.music_map_details(cx)))
                            .test_support(),
                    );
                }
                links = links
                    .child(
                        link("music-results", I::ChartColumn, "本机成绩")
                            .on_click(cx.listener(|s, _, w, cx| s.music_practice(true, w, cx)))
                            .test_support(),
                    )
                    .child(
                        link("music-practice", I::Crosshair, "练习室")
                            .on_click(cx.listener(|s, _, w, cx| s.music_practice(false, w, cx)))
                            .test_support(),
                    );
                body = body.child(
                    card()
                        .child(
                            row()
                                .gap(px(7.))
                                .child(icon(I::Music2, 15., MINT))
                                .child(strong(song.title.clone(), 14., INK).min_w_0().truncate())
                                .child(space())
                                .when(ex.chart_pending, |r| r.child(text("读取中", 12., MINT)))
                                .when(song.sid > 0, |r| {
                                    r.child(
                                        text(format!("#{}", song.sid), 12., MUTED).flex_shrink_0(),
                                    )
                                }),
                        )
                        .child(links),
                );
            }
            body = body.child(
                row()
                    .child(strong("智能歌单", 15., INK))
                    .child(space())
                    .child(text("随曲库和听歌记录更新", 12., MUTED)),
            );
            let mut grid = col().gap(px(8.)).flex_shrink_0();
            for (pair, items) in Mix::ALL.as_chunks::<2>().0.iter().enumerate() {
                let mut line = row().gap(px(8.));
                for (pos, mix) in items.iter().copied().enumerate() {
                    let i = pair * 2 + pos;
                    let (glyph, color) = [
                        (I::Flame, ACCENT),
                        (I::Timer, GOLD),
                        (I::ListMusic, MINT),
                        (I::Headphones, BLUE),
                        (I::Clock3, LILAC),
                        (I::Heart, ACCENT),
                    ][i];
                    line =
                        line.child(
                            button_base(("music-mix", i))
                                .flex_1()
                                .min_w_0()
                                .justify_start()
                                .h(px(64.))
                                .px(px(11.))
                                .gap(px(9.))
                                .rounded(px(12.))
                                .bg(rgb(color).opacity(0.09))
                                .hover(move |b| b.bg(rgb(color).opacity(0.16)))
                                .child(icon(glyph, 18., color))
                                .child(
                                    col()
                                        .gap(px(3.))
                                        .min_w_0()
                                        .child(strong(mix.label(), 14., INK))
                                        .child(text(mix.hint(), 11.5, MUTED).truncate()),
                                )
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    s.music_shelf(Shelf::Smart(mix), cx)
                                }))
                                .test_support(),
                        );
                }
                grid = grid.child(line);
            }
            body = body.child(grid);
            let tip = if ex.pending.is_some() {
                "正在核对本机音频…".to_owned()
            } else if let Some(d) = &ex.copies {
                let mut info = format!("{} 组 · {} 首重复", d.groups.len(), d.extra());
                if !d.unresolved.is_empty() {
                    info.push_str(&format!(" · {} 首未匹配", d.unresolved.len()));
                }
                info
            } else {
                "按同一份音频分组，不删除谱面".to_string()
            };
            body = body.child(
                row()
                    .gap(px(6.))
                    .p(px(9.))
                    .rounded(px(14.))
                    .bg(rgba(0xffffff09))
                    .child(
                        button("inspect-copies")
                            .flex_1()
                            .min_w_0()
                            .justify_start()
                            .h(px(48.))
                            .px(px(7.))
                            .child(icon(I::Layers, 18., BLUE))
                            .child(
                                col()
                                    .gap(px(3.))
                                    .min_w_0()
                                    .child(strong("重复音轨", 14., INK))
                                    .child(text(tip, 11.5, MUTED).truncate()),
                            )
                            .child(space())
                            .child(icon(I::ChevronRight, 14., MUTED))
                            .on_click(
                                cx.listener(|s, _, _, cx| s.find_copies(AfterScan::Inspect, cx)),
                            )
                            .test_support(),
                    )
                    .when(ex.copies.is_some(), |r| r.child(self.collapse_button(cx))),
            );
            if let Some(error) = &ex.error {
                body = body.child(text(error.clone(), 12., GOLD));
            }
        }
        self.scroll_frame(
            "music-explore-scroll",
            &ex.scroll,
            div()
                .id("music-explore")
                .track_scroll(&ex.scroll)
                .overflow_y_scroll()
                .size_full()
                .child(body)
                .test_support(),
        )
    }

    fn music_stats(&self, stats: &crate::music::explore::Stats, cx: &mut Context<Self>) -> Div {
        let data = &self.library.player;
        let now = Local::now().date_naive();
        let mut week = data.week(now);
        let pending = self.music.pending_millis();
        week[6].millis = week[6].millis.saturating_add(pending);
        let peak = week
            .iter()
            .map(|d| d.millis)
            .max()
            .unwrap_or_default()
            .max(1);
        let total = week.iter().fold(0u64, |s, d| s.saturating_add(d.millis));
        let mut chart = row().gap(px(6.)).w_full().items_end();
        for (i, day) in week.iter().enumerate() {
            let color = if i == 6 { ACCENT } else { MINT };
            let date = now
                .checked_sub_days(Days::new((6 - i) as u64))
                .unwrap_or(now);
            let height = if day.millis == 0 {
                2.
            } else {
                (day.millis as f32 / peak as f32 * 74.).max(5.)
            };
            let desc = format!("{date}  ·  {} 次  ·  {}", day.starts, duration(day.millis));
            chart =
                chart.child(
                    col()
                        .id(("listen-day", i))
                        .items_center()
                        .flex_1()
                        .gap(px(7.))
                        .child(text(
                            if day.millis < 60000 {
                                format!("{}s", day.millis / 1000)
                            } else {
                                format!("{}m", day.millis / 60000)
                            },
                            11.,
                            MUTED,
                        ))
                        .child(div().h(px(height)).w(px(19.)).rounded(px(5.)).bg(
                            if day.millis == 0 {
                                rgb(HOVER)
                            } else {
                                rgb(color)
                            },
                        ))
                        .child(text(
                            if i == 6 {
                                "今天".into()
                            } else {
                                date.format("%m/%d").to_string()
                            },
                            11.,
                            if i == 6 { ACCENT } else { MUTED },
                        ))
                        .tooltip(move |w, cx| Tooltip::new(desc.clone()).build(w, cx))
                        .test_support(),
                );
        }
        let mut artists = card().child(strong("常听歌手", 15., INK));
        let max = stats.artists.first().map_or(1, |(_, d)| d.millis.max(1));
        for (i, (artist, listen)) in stats.artists.iter().enumerate() {
            let name = artist.clone();
            artists = artists.child(
                button(("listen-artist", i))
                    .justify_start()
                    .w_full()
                    .h(px(37.))
                    .px(px(4.))
                    .gap(px(10.))
                    .child(strong(format!("{:02}", i + 1), 12., MINT))
                    .child(
                        col()
                            .gap(px(5.))
                            .flex_1()
                            .min_w_0()
                            .child(strong(artist.clone(), 13., INK).truncate())
                            .child(
                                div()
                                    .w_full()
                                    .h(px(3.))
                                    .rounded_full()
                                    .bg(rgb(RAISED))
                                    .child(
                                        div()
                                            .rounded_full()
                                            .h_full()
                                            .bg(rgb(MINT))
                                            .w(relative(listen.millis as f32 / max as f32)),
                                    ),
                            ),
                    )
                    .child(text(duration(listen.millis), 12., MUTED))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        s.show_music_library(w, cx);
                        s.music
                            .search
                            .update(cx, |input, cx| input.set_value(name.clone(), w, cx));
                        s.filter_music(cx);
                    }))
                    .test_support(),
            );
        }
        if stats.artists.is_empty() {
            artists = artists.child(text("播放本机歌曲后，常听歌手会出现在这里。", 13., MUTED));
        }
        let stat = |value: String, title| {
            col()
                .flex_1()
                .gap(px(4.))
                .child(strong(value, 18., INK))
                .child(text(title, 12., MUTED))
        };
        col()
            .gap(px(13.))
            .child(
                card().child(strong("累计听歌", 15., INK)).child(
                    row()
                        .child(stat(
                            duration(stats.totals.millis.saturating_add(pending)),
                            "听歌时长",
                        ))
                        .child(stat(stats.totals.starts.to_string(), "播放次数"))
                        .child(stat(data.history.len().to_string(), "听过的歌")),
                ),
            )
            .child(
                card()
                    .child(
                        row()
                            .child(strong("近 7 天", 15., INK))
                            .child(space())
                            .child(strong(duration(total), 14., ACCENT)),
                    )
                    .child(chart),
            )
            .child(artists)
            .child(text(
                format!(
                    "本机曲库已听 {} / {} 首",
                    stats.available,
                    self.music.tracks().len()
                ),
                12.,
                MUTED,
            ))
    }
}
