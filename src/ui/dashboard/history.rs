//! 玩家名片和最近、最佳成绩列表。可见行按过滤前的索引选择成绩。
use super::*;

fn rank(n: Option<u32>) -> String {
    n.map(|n| format!("#{}", grouped(n as u64)))
        .unwrap_or_else(|| "—".into())
}

impl Studio {
    fn player_card(&self, overview: &Overview, compact: bool) -> Div {
        let avatar = self
            .dashboard
            .avatar
            .as_deref()
            .and_then(|p| self.images.avatar(p));
        let missing = avatar.is_none();
        let user = &overview.user;
        let name = user.username.clone();
        let url = format!("https://osu.ppy.sh/users/{}", user.id);
        let size = if compact { 46. } else { 56. };
        let mut card = col()
            .p(px(if compact { 13. } else { 17. }))
            .flex_shrink_0()
            .gap(px(if compact { 9. } else { 13. }))
            .bg(linear_gradient(
                135.,
                linear_color_stop(rgb(SOFT), 0.),
                linear_color_stop(rgb(CARD).blend(rgb(LILAC).opacity(0.06)), 1.),
            ))
            .border_1()
            .border_color(rgb(LINE).blend(rgb(PINK).opacity(0.2)))
            .rounded(px(16.))
            .child(
                row()
                    .gap(px(12.))
                    .child(
                        row()
                            .size(px(size))
                            .flex_shrink_0()
                            .justify_center()
                            .bg(rgb(CARD))
                            .rounded(px(13.))
                            .overflow_hidden()
                            .when_some(avatar, |el, image| {
                                let animate =
                                    image.frame_count() > 1 && self.library.settings.animations;
                                let avatar = img(image)
                                    .size_full()
                                    .object_fit(ObjectFit::Cover)
                                    .rounded(px(13.));
                                // GPUI advances animated image frames only for stateful elements.
                                if animate {
                                    el.child(avatar.id(("player-avatar", user.id as usize)))
                                } else {
                                    el.child(avatar)
                                }
                            })
                            .when(missing, |el| el.child(icon(I::UserRound, 24., MUTED))),
                    )
                    .child(
                        col()
                            .min_w_0()
                            .flex_1()
                            .child(strong(name, 20., INK).truncate())
                            .child(text(
                                if user.id > 1 {
                                    format!("{}  ·  #{}", user.country_code, user.id)
                                } else {
                                    "本机离线记录".into()
                                },
                                12.,
                                MUTED,
                            )),
                    )
                    .when(user.id > 1, |r| {
                        r.child(
                            tool("open-player", I::ArrowUpRight, "在官网查看个人资料")
                                .on_click(move |_, _, cx| cx.open_url(&url)),
                        )
                    }),
            );
        if let Some(st) = &user.statistics {
            card = card
                .child(
                    row()
                        .items_baseline()
                        .gap(px(6.))
                        .child(strong(
                            st.pp.map_or("—".into(), |pp| format!("{pp:.2}")),
                            if compact { 26. } else { 31. },
                            INK,
                        ))
                        .child(strong("PP", 15., ACCENT))
                        .child(space())
                        .child(strong(format!("{:.2}%", st.hit_accuracy), 16., MINT)),
                )
                .child(
                    row()
                        .gap(px(10.))
                        .child(metric("全球排名", rank(st.global_rank), BLUE, 16.))
                        .child(metric("地区排名", rank(st.country_rank), INK, 16.))
                        .child(metric(
                            "游戏时间",
                            st.play_time
                                .map_or("—".into(), |v| format!("{} h", v / 3600)),
                            INK,
                            16.,
                        )),
                )
                .child(
                    col()
                        .gap(px(6.))
                        .child(
                            row()
                                .child(text(
                                    format!("Lv.{}  ·  {}%", st.level.current, st.level.progress),
                                    12.,
                                    INK,
                                ))
                                .child(space())
                                .child(text(
                                    format!("{} 次游玩", grouped(st.play_count)),
                                    12.,
                                    MUTED,
                                )),
                        )
                        .child(bar_track(
                            "level",
                            st.level.progress as f32 / 100.,
                            PINK,
                            5.,
                        )),
                );
            if !compact {
                let grades = &st.grade_counts;
                card = card.child(
                    row().justify_between().children(
                        [
                            ("SSH", "ssh", 0xe6e5ff),
                            ("SS", "ss", GOLD),
                            ("SH", "sh", 0xe6e5ff),
                            ("S", "s", GOLD),
                            ("A", "a", MINT),
                        ]
                        .into_iter()
                        .map(|(label, key, color)| {
                            col()
                                .items_center()
                                .child(strong(label, 12., color))
                                .child(text(
                                    grouped(*grades.get(key).unwrap_or(&0) as u64),
                                    12.,
                                    INK,
                                ))
                        }),
                    ),
                )
            }
        } else {
            card = card.child(text(
                if self.dashboard.source == Source::Local {
                    "切换到「合并」可获取排名和总 PP"
                } else {
                    "此模式暂无排名数据"
                },
                13.,
                MUTED,
            ))
        }
        card
    }
    fn play_item(&self, i: usize, p: &Play, cx: &mut Context<Self>) -> Div {
        let selected = self.dashboard.selected == Some(i);
        let (letter, color) = grade(p);
        let title = if p.beatmap.version.is_empty() {
            p.beatmapset.title.clone()
        } else {
            format!("{}  [{}]", p.beatmapset.title, p.beatmap.version)
        };
        let title = if self.dashboard.best.is_some() {
            format!("#{}  {title}", i + 1)
        } else {
            title
        };
        let (source, source_color) = source_badge(p);
        let hint = if let Some(local) = &p.local {
            let owner = if local.owner.is_empty() {
                "离线玩家"
            } else {
                &local.owner
            };
            format!("{title}\n{owner}  ·  {source}")
        } else {
            title.clone()
        };
        let pp = p
            .recorded_pp()
            .map(|n| format!("{n:.0} PP"))
            .unwrap_or_else(|| {
                if selected {
                    self.dashboard
                        .analysis
                        .as_ref()
                        .map_or_else(|| p.mods_text(), |a| format!("≈{:.0} PP", a.pp))
                } else {
                    p.mods_text()
                }
            });
        div().h(px(78.)).pr(px(15.)).child(
            row()
                .id(("play", i))
                .cursor_pointer()
                .rounded(px(11.))
                .overflow_hidden()
                .px(px(9.))
                .gap(px(10.))
                .h(px(71.))
                .border_1()
                .border_color(rgb(if selected { PINK } else { LINE }))
                .bg(rgb(PANEL))
                .child(motion::selection(selected, SOFT))
                .when(!selected, |b| b.hover(|h| h.bg(rgb(CARD))))
                .child(
                    row()
                        .relative()
                        .size(px(46.))
                        .flex_shrink_0()
                        .justify_center()
                        .rounded(px(9.))
                        .overflow_hidden()
                        .child(self.cover(
                            p.beatmap.beatmapset_id,
                            CoverStyle::Grade,
                            self.web_cover(p),
                        ))
                        .child(
                            div()
                                .absolute()
                                .inset_0()
                                .rounded(px(9.))
                                .bg(rgba(0x0a0b1aa0)),
                        )
                        .child(strong(letter, 20., color).relative()),
                )
                .child(
                    col()
                        .min_w_0()
                        .flex_1()
                        .gap(px(2.))
                        .child(strong(title, 13., INK).truncate())
                        .child(
                            row()
                                .gap(px(5.))
                                .child(text(format!("{:.2}%", p.accuracy * 100.), 12., color))
                                .child(text(format!("{}×", p.max_combo), 12., MUTED))
                                .child(space())
                                .child(strong(pp, 12., ACCENT).truncate()),
                        )
                        .child(
                            row()
                                .child(text(p.time(), 11., FAINT))
                                .child(space())
                                .child(text(source, 11., source_color)),
                        ),
                )
                .tooltip(move |w, cx| Tooltip::new(hint.clone()).build(w, cx))
                .on_click(cx.listener(move |s, _, w, cx| {
                    w.focus(&s.focus, cx);
                    s.select_play(i, cx)
                })),
        )
    }
    fn history_tabs(&self, count: usize, width: f32, cx: &mut Context<Self>) -> Div {
        let d = &self.dashboard;
        let best = d.best.is_some();
        let live = d.source != Source::Web && self.library.settings.live;
        let mut tabs = row()
            .bg(rgb(CARD))
            .rounded(px(10.))
            .p(px(3.))
            .gap(px(2.))
            .flex_shrink_0();
        for (id, is_best) in [("profile-recent", false), ("profile-best", true)] {
            let on = is_best == best;
            let loading = is_best && d.best_pending;
            let label = if loading {
                "取消"
            } else if is_best {
                "最佳 BP"
            } else {
                "最近"
            };
            tabs = tabs.child(
                button(id)
                    .relative()
                    .px(px(8.))
                    .gap(px(4.))
                    .h(px(26.))
                    .child(motion::selection(on, SOFT))
                    .child(strong(label, 12., if on { ACCENT } else { MUTED }))
                    .when(on, |b| b.child(text(count.to_string(), 11., INK)))
                    .tooltip(move |w, cx| {
                        Tooltip::new(if loading {
                            "取消加载最佳成绩"
                        } else if is_best {
                            "查看当前模式的官方最佳成绩，最多 100 条"
                        } else {
                            "查看最近游玩"
                        })
                        .build(w, cx)
                    })
                    .when(!on || d.best_pending, |b| {
                        b.on_click(cx.listener(|s, _, _, cx| s.toggle_best(cx)))
                    })
                    .test_support(),
            );
        }
        row()
            .gap(px(6.))
            .flex_shrink_0()
            .child(tabs)
            .when(!best && live, |r| {
                let ok = d.local_issue.is_none();
                let color = if ok { MINT } else { GOLD };
                let hint = format!(
                    "已读取 {} 条本机成绩，每 {} 秒刷新",
                    d.local_count,
                    self.library.settings.refresh_ms as f32 / 1000.
                );
                r.child(
                    row()
                        .id("local-monitor")
                        .gap(px(4.))
                        .child(div().size(px(6.)).rounded_full().bg(rgb(color)))
                        .when(width >= 331., |r| {
                            r.child(text(if ok { "自动刷新" } else { "重试中" }, 11., color))
                        })
                        .tooltip(move |w, cx| Tooltip::new(hint.clone()).build(w, cx)),
                )
            })
            .child(space())
            .when(best, |r| {
                r.when(width >= 335., |r| {
                    r.when_some(d.plays().last().and_then(|p| p.pp), |r, pp| {
                        r.child(text(format!("#{count}  {pp:.0} PP"), 11., MUTED))
                    })
                })
                .child(
                    button("open-planner")
                        .h(px(29.))
                        .px(px(9.))
                        .bg(rgb(SOFT))
                        .child(strong("PP 规划", 12., ACCENT))
                        .tooltip(|w, cx| {
                            Tooltip::new("模拟多局最佳成绩的排名和加权变化").build(w, cx)
                        })
                        .on_click(cx.listener(|s, _, w, cx| s.open_planner(w, cx)))
                        .test_support(),
                )
            })
            .when(!best, |r| {
                let color = if d.passed_only { ACCENT } else { MUTED };
                r.child(
                    button("passed-filter")
                        .h(px(29.))
                        .px(px(7.))
                        .gap(px(4.))
                        .child(icon(
                            if d.passed_only {
                                I::SquareCheck
                            } else {
                                I::Square
                            },
                            14.,
                            color,
                        ))
                        .child(text("仅通过", 12., color))
                        .on_click(cx.listener(|s, _, _, cx| s.toggle_passed(cx)))
                        .test_support(),
                )
            })
    }

    pub(super) fn history_panel(
        &self,
        info: &Overview,
        width: f32,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let d = &self.dashboard;
        let best = d.best.is_some();
        let visible = (!best && d.passed_only).then(|| {
            d.plays()
                .iter()
                .enumerate()
                .filter_map(|(i, p)| p.passed.then_some(i))
                .collect::<Vec<_>>()
        });
        let count = visible.as_ref().map_or_else(|| d.plays().len(), Vec::len);
        let top = self.history_tabs(count, width, cx);
        let left = col()
            .w(px(width))
            .flex_shrink_0()
            .min_h_0()
            .gap(px(if compact { 10. } else { 14. }))
            .child(self.player_card(info, compact))
            .child(top);
        if count == 0 {
            return left.child(text("暂无匹配的游玩记录", 13., FAINT));
        }
        let list = uniform_list(
            "scores",
            count,
            cx.processor(move |s, range: std::ops::Range<usize>, _, cx| {
                range
                    .filter_map(|row| {
                        let i = match &visible {
                            Some(indices) => *indices.get(row)?,
                            None => row,
                        };
                        let p = s.dashboard.plays().get(i)?;
                        Some(s.play_item(i, p, cx))
                    })
                    .collect()
            }),
        )
        .track_scroll(&d.list)
        .size_full();
        left.child(self.scroll_frame("play-scroll", &d.list, list).mr(px(-12.)))
    }
}
