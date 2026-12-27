use super::{library::mode_icon, speed::line_plot, *};
use crate::{
    performance::Analysis,
    profile::{Overview, Play, Source},
};

fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut s = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i != 0 && (digits.len() - i).is_multiple_of(3) {
            s.push(',')
        }
        s.push(c);
    }
    s
}
fn grade(play: &Play) -> (&str, u32) {
    if !play.passed {
        return ("F", 0xf18083);
    }
    match play.rank.as_str() {
        "XH" => ("SS", 0xe0ecff),
        "SH" => ("S", 0xe0ecff),
        "X" => ("SS", GOLD),
        "S" => ("S", GOLD),
        "A" => ("A", MINT),
        "B" => ("B", BLUE),
        "C" => ("C", LILAC),
        "D" => ("D", ACCENT),
        _ => ("—", MUTED),
    }
}
fn tag(label: impl Into<SharedString>, color: u32) -> Div {
    strong(label, 12., color)
        .rounded(px(7.))
        .bg(rgba(0x10101ac0))
        .px(px(9.))
        .py(px(4.))
        .whitespace_nowrap()
}
fn metric(name: &str, value: impl Into<SharedString>, color: u32, size: f32) -> Div {
    col()
        .gap(px(2.))
        .min_w_0()
        .flex_1()
        .child(text(name.to_string(), 12., MUTED))
        .child(strong(value, size, color).truncate())
}
fn rank(n: Option<u32>) -> String {
    n.map(|n| format!("#{}", grouped(n as u64)))
        .unwrap_or_else(|| "—".into())
}
fn diff_label(v: f64) -> String {
    let value = format!("{v:.1}");
    value.trim_end_matches(".0").to_string()
}

fn source_badge(p: &Play) -> (&'static str, u32) {
    match (&p.local, p.id) {
        (None, _) => ("官网", BLUE),
        (Some(_), 0) => ("本机 · 无线上 ID", LILAC),
        _ => ("本机", MINT),
    }
}

impl Studio {
    fn profile_toolbar(&self, narrow: bool, cx: &mut Context<Self>) -> Div {
        let d = &self.dashboard;
        let can_open = !self.library.settings.shortcuts[..crate::preferences::NAV_KEYS]
            .iter()
            .any(|key| key == "o");
        row()
            .flex_shrink_0()
            .gap(px(if narrow { 5. } else { 8. }))
            .h(px(36.))
            .when(!narrow, |r| r.child(icon(I::CircleUser, 22., ACCENT)))
            .child(strong("个人数据", if narrow { 18. } else { 21. }, INK))
            .when(!narrow, |r| r.child(divider().mx(px(5.))))
            .children(MODES.into_iter().enumerate().map(|(i, mode)| {
                let on = d.mode as usize == i;
                button(("profile-mode", i))
                    .px(px(if narrow { 8. } else { 12. }))
                    .text_color(rgb(if on { ACCENT } else { MUTED }))
                    .child(motion::selection(on, SOFT))
                    .when(!narrow, |b| {
                        b.child(Icon::new(mode_icon(i as u8)).size(px(15.)))
                    })
                    .child(mode)
                    .on_click(cx.listener(move |s, _, w, cx| {
                        w.focus(&s.focus, cx);
                        if s.dashboard.mode == i as u8 && s.dashboard.overview.is_some() {
                            return;
                        }
                        s.library.profile.mode = Some(i as u8);
                        s.save(cx);
                        s.load_profile(cx)
                    }))
            }))
            .when(self.library.profile.name.is_empty(), |r| {
                r.child(
                    row()
                        .gap(px(2.))
                        .p(px(3.))
                        .rounded(px(10.))
                        .bg(rgb(PANEL))
                        .children(
                            [
                                (Source::Combined, "合并", "合并本机和官网成绩，自动刷新"),
                                (
                                    Source::Local,
                                    "本机",
                                    "只读本机成绩，自动刷新，可离线计算 PP",
                                ),
                                (Source::Web, "官网", "只查询官网的公开成绩"),
                            ]
                            .into_iter()
                            .enumerate()
                            .map(|(i, (source, label, hint))| {
                                let on = self.library.profile.source == source;
                                button(("score-source", i))
                                    .px(px(if narrow { 6. } else { 10. }))
                                    .h(px(28.))
                                    .text_color(rgb(if on { MINT } else { MUTED }))
                                    .child(motion::selection(on, RAISED))
                                    .child(label)
                                    .tooltip(move |w, cx| Tooltip::new(hint).build(w, cx))
                                    .on_click(cx.listener(move |s, _, w, cx| {
                                        w.focus(&s.focus, cx);
                                        if s.library.profile.source != source {
                                            s.library.profile.source = source;
                                            s.save(cx);
                                            s.load_profile(cx)
                                        }
                                    }))
                            }),
                        ),
                )
            })
            .child(space())
            .child(
                row()
                    .rounded(px(9.))
                    .border_1()
                    .border_color(rgb(LINE))
                    .bg(rgb(CARD))
                    .px(px(10.))
                    .h(px(36.))
                    .w(px(if narrow { 146. } else { 184. }))
                    .gap(px(5.))
                    .child(icon(I::UserRound, 15., FAINT))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .child(Input::new(&d.input).appearance(false).cleanable(true)),
                    ),
            )
            .child(
                action("load-profile", I::Search, "查询", true)
                    .on_click(cx.listener(|s, _, w, cx| s.apply_profile(w, cx)))
                    .test_support(),
            )
            .child(
                button("local-profile")
                    .px(px(9.))
                    .when(self.library.profile.name.is_empty(), |b| {
                        b.bg(rgb(RAISED)).text_color(rgb(MINT))
                    })
                    .child("本机账号")
                    .tooltip(|w, cx| Tooltip::new("使用本机 lazer 记住的用户名和模式").build(w, cx))
                    .on_click(cx.listener(|s, _, w, cx| {
                        s.dashboard
                            .input
                            .update(cx, |input, cx| input.set_value("", w, cx));
                        s.library.profile.mode = None;
                        s.apply_profile(w, cx)
                    }))
                    .test_support(),
            )
            .child(
                tool("refresh-profile", I::RefreshCw, "刷新资料与最近成绩")
                    .on_click(cx.listener(|s, _, w, cx| {
                        w.focus(&s.focus, cx);
                        s.load_profile(cx)
                    }))
                    .test_support(),
            )
            .child(
                button("import-replay")
                    .bg(rgb(CARD))
                    .px(px(if narrow { 8. } else { 10. }))
                    .gap(px(5.))
                    .when(!narrow, |b| b.child(icon(I::FolderOpen, 15., ACCENT)))
                    .child(strong(".osr", 13., ACCENT))
                    .tooltip(move |w, cx| {
                        Tooltip::new(if can_open {
                            "打开回放文件 · Ctrl O，也可直接拖入 .osr"
                        } else {
                            "打开回放文件，也可直接拖入 .osr"
                        })
                        .build(w, cx)
                    })
                    .on_click(cx.listener(|s, _, w, cx| {
                        w.focus(&s.focus, cx);
                        s.pick_replay(false, cx);
                    }))
                    .test_support(),
            )
    }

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
                linear_color_stop(rgb(0x44243f), 0.),
                linear_color_stop(rgb(0x20213a), 1.),
            ))
            .border_1()
            .border_color(rgb(0x553550))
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
                    "排名和总 PP 需有官网资料缓存"
                } else {
                    "此模式暂无排名数据"
                },
                13.,
                MUTED,
            ))
        }
        card
    }

    fn web_cover(&self, p: &Play) -> bool {
        self.dashboard.source != Source::Local && (p.local.is_none() || p.id > 0)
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
        let pp = p.pp.map(|n| format!("{n:.0} PP")).unwrap_or_else(|| {
            if selected {
                self.dashboard
                    .analysis
                    .as_ref()
                    .map_or(p.mods_text(), |a| format!("≈{:.0} PP", a.pp))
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
                .child(motion::selection(selected, 0x332131))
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
                            SizeClass::Thumb,
                            self.web_cover(p),
                            9.,
                            9.,
                        ))
                        .child(div().absolute().inset_0().bg(rgba(0x0a0b1aa0)))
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

    fn history_panel(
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
        let top = row()
            .gap(px(7.))
            .child(
                button("profile-best")
                    .h(px(29.))
                    .px(px(9.))
                    .gap(px(6.))
                    .bg(rgb(if best { SOFT } else { CARD }))
                    .child(icon(
                        if best { I::Clock3 } else { I::TrendingUp },
                        14.,
                        ACCENT,
                    ))
                    .child(strong(
                        if d.best_pending {
                            "取消"
                        } else if best {
                            "最近"
                        } else {
                            "BP 100"
                        },
                        12.,
                        ACCENT,
                    ))
                    .tooltip(move |w, cx| {
                        Tooltip::new(if best {
                            "返回最近游玩"
                        } else {
                            "查看当前模式的官方最佳成绩，最多 100 条"
                        })
                        .build(w, cx)
                    })
                    .on_click(cx.listener(|s, _, _, cx| s.toggle_best(cx)))
                    .test_support(),
            )
            .child(strong(if best { "最佳" } else { "最近" }, 14., INK))
            .child(text(count.to_string(), 12., MUTED))
            .when(
                !best && d.source != Source::Web && self.library.settings.live,
                |r| {
                    let ok = d.local_issue.is_none();
                    let label = if ok { "自动刷新" } else { "重试中" };
                    let color = if ok { MINT } else { GOLD };
                    let hint = format!(
                        "本机已读取 {} 条，每 {} 秒检查新成绩",
                        d.local_count,
                        self.library.settings.refresh_ms as f32 / 1000.
                    );
                    r.child(
                        row()
                            .id("local-monitor")
                            .gap(px(5.))
                            .child(div().size(px(6.)).rounded_full().bg(rgb(color)))
                            .when(width >= 334., |r| r.child(text(label, 11., color)))
                            .tooltip(move |w, cx| Tooltip::new(hint.clone()).build(w, cx)),
                    )
                },
            )
            .child(space())
            .when(best, |r| {
                let min = d.plays().last().and_then(|p| p.pp).unwrap_or_default();
                r.when(width >= 335., |r| {
                    r.child(text(format!("#{count}  {min:.0} PP"), 12., ACCENT))
                })
                .child(
                    button("open-planner")
                        .h(px(28.))
                        .px(px(8.))
                        .bg(rgb(SOFT))
                        .child(text("PP 规划", 12., ACCENT))
                        .tooltip(|w, cx| Tooltip::new("模拟多局 BP 的排名和加权变化").build(w, cx))
                        .on_click(cx.listener(|s, _, w, cx| s.open_planner(w, cx)))
                        .test_support(),
                )
            })
            .when(!best, |r| {
                r.child(
                    button("passed-filter")
                        .px(px(9.))
                        .h(px(28.))
                        .bg(rgb(if d.passed_only { SOFT } else { CARD }))
                        .text_color(rgb(if d.passed_only { ACCENT } else { MUTED }))
                        .child(if d.passed_only {
                            "仅通过"
                        } else {
                            "含未通过"
                        })
                        .on_click(cx.listener(|s, _, _, cx| s.toggle_passed(cx))),
                )
            });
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

impl Studio {
    fn score_hero(
        &self,
        p: &Play,
        a: Option<&Analysis>,
        small: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let b = &p.beatmap;
        let m = &p.beatmapset;
        let (letter, color) = grade(p);
        let url = format!("https://osu.ppy.sh/scores/{}", p.id);
        let sid = b.beatmapset_id;
        let rating = a.map_or(b.difficulty_rating, |a| a.stars);
        let title = m.title.clone();
        let hint = format!(
            "{}  ·  {}\n{}",
            m.artist,
            m.title,
            m.title_unicode.clone().unwrap_or_default()
        );
        let mods = p.mods_text();
        let version = if p.lazer() { "lazer" } else { "stable" };
        let info = col()
            .flex_1()
            .min_w_0()
            .gap(px(3.))
            .child(
                row()
                    .gap(px(7.))
                    .when(rating > 0., |r| {
                        r.child(tag(format!("★ {rating:.2}"), GOLD))
                    })
                    .when(!b.status.is_empty() && b.status != "本机", |r| {
                        r.child(tag(b.status.to_uppercase(), MINT))
                    })
                    .when(p.local.is_some(), |r| {
                        r.child(tag(
                            if p.id == 0 { "无线上 ID" } else { "本机" },
                            source_badge(p).1,
                        ))
                    })
                    .child(tag(version, BLUE))
                    .child(tag(mods, ACCENT).truncate())
                    .when(!small, |row| row.child(text(p.time(), 12., INK))),
            )
            .child(space())
            .child(
                strong(title, if small { 20. } else { 25. }, INK)
                    .line_height(px(if small { 24. } else { 30. }))
                    .line_clamp(2)
                    .text_ellipsis()
                    .id("score-title")
                    .tooltip(move |w, cx| Tooltip::new(hint.clone()).build(w, cx))
                    .test_support(),
            )
            .child(text(format!("{}   ·   [{}]", m.artist, b.version), 14., INK).truncate())
            .child(
                row()
                    .gap(px(7.))
                    .mt(px(4.))
                    .child(icon(I::PenTool, 13., MUTED))
                    .child(text(m.creator.clone(), 12., MUTED).truncate())
                    .when(m.play_count > 0 || m.favourite_count > 0, |r| {
                        r.child(icon(I::Heart, 13., ACCENT))
                            .child(text(count(m.favourite_count), 12., INK))
                            .child(icon(I::Play, 13., MUTED))
                            .child(text(count(m.play_count), 12., INK))
                    })
                    .when(!small && b.id > 0, |r| {
                        r.child(text(format!("  ·  BID {}", b.id), 12., MUTED))
                    }),
            );
        let h = if small { 155. } else { 171. };
        let local = self
            .dashboard
            .background
            .as_deref()
            .and_then(|path| self.images.local_background(path));
        div()
            .id("score-hero")
            .test_support()
            .relative()
            .flex_shrink_0()
            .rounded(px(15.))
            .overflow_hidden()
            .h(px(h))
            .map(|el| match local {
                Some(image) => el.child(cover_image(image, 15., 15.)),
                None => el.child(self.cover(sid, SizeClass::Detail, self.web_cover(p), 15., 15.)),
            })
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(px(15.))
                    .bg(linear_gradient(
                        90.,
                        linear_color_stop(rgba(0x0c0e1ce6), 0.),
                        linear_color_stop(rgba(0x100e1b45), 1.),
                    )),
            )
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(px(15.))
                    .bg(linear_gradient(
                        180.,
                        linear_color_stop(rgba(0x100e1b12), 0.),
                        linear_color_stop(rgba(0x10101bdc), 1.),
                    )),
            )
            .child(
                row()
                    .relative()
                    .size_full()
                    .px(px(18.))
                    .py(px(14.))
                    .items_stretch()
                    .gap(px(13.))
                    .child(info)
                    .child(
                        col()
                            .w(px(if small { 95. } else { 136. }))
                            .flex_shrink_0()
                            .items_center()
                            .justify_center()
                            .child(
                                strong(letter, if small { 65. } else { 80. }, color)
                                    .font_weight(FontWeight::EXTRA_BOLD)
                                    .line_height(px(88.)),
                            )
                            .child(tag(if p.passed { "已通过" } else { "未通过" }, color)),
                    )
                    .child(
                        col()
                            .gap(px(8.))
                            .child(
                                tool("open-card", I::Image, "制作成绩卡")
                                    .bg(rgba(0x10101ac4))
                                    .text_color(rgb(ACCENT))
                                    .on_click(cx.listener(|s, _, w, cx| {
                                        w.focus(&s.focus, cx);
                                        s.open_cards(cx);
                                    }))
                                    .test_support(),
                            )
                            .when(p.id > 0, |c| {
                                c.child(
                                    tool("go-score", I::ExternalLink, "打开官网成绩")
                                        .bg(rgba(0x10101ac4))
                                        .on_click(move |_, _, cx| cx.open_url(&url))
                                        .test_support(),
                                )
                            })
                            .when(sid > 0, |c| {
                                c.child(
                                    tool("go-set", I::Disc3, "查看谱面详情与预览")
                                        .bg(rgba(0x10101ac4))
                                        .on_click(cx.listener(move |s, _, w, cx| {
                                            w.focus(&s.focus, cx);
                                            s.tab = Tab::Discover;
                                            s.query.mode = None;
                                            s.query.text = sid.to_string();
                                            s.search.update(cx, |input, cx| {
                                                input.set_value(sid.to_string(), w, cx)
                                            });
                                            s.refresh(cx);
                                        })),
                                )
                            }),
                    ),
            )
    }

    fn performance_card(
        &self,
        p: &Play,
        a: Option<&Analysis>,
        narrow: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut card = panel().p(px(16.)).gap(px(11.)).flex_1().child(
            row()
                .child(caption(I::TrendingUp, "表现分"))
                .child(space())
                .when_some(p.pp, |r, pp| {
                    r.child(text(format!("官网 {pp:.1} PP"), 12., MINT))
                }),
        );
        let Some(a) = a else {
            if let Some(err) = &self.dashboard.chart_error {
                return card.child(text(err.clone(), 13., GOLD)).child(
                    action("retry-pp", I::RefreshCw, "重新计算", false).on_click(cx.listener(
                        |s, _, _, cx| {
                            if let Some(i) = s.dashboard.selected {
                                s.select_play(i, cx)
                            }
                        },
                    )),
                );
            }
            return card.child(loading("正在计算表现分…").flex_1());
        };
        let note = a.note.clone();
        let title = if p.ruleset_id == 0 && p.passed {
            "FC 预估保留 100、50 和滑条尾失误，将 Miss 改为 300，补齐断连的滑条点并恢复满连。"
        } else {
            "按当局判定分布估算整张谱面满连时的 PP。"
        };
        let percentage = if a.fc > 0. { a.pp / a.fc } else { 0. };
        card = card
            .child(
                row()
                    .items_baseline()
                    .gap(px(6.))
                    .child(motion::enter(
                        "pp-result",
                        strong(
                            format!("{:.0}", a.pp),
                            if narrow { 34. } else { 40. },
                            ACCENT,
                        )
                        .line_height(px(48.)),
                        5.,
                        0,
                    ))
                    .child(strong("PP", 17., ACCENT))
                    .child(space())
                    .when(self.library.settings.fc, |r| {
                        r.child(
                            col()
                                .gap(px(3.))
                                .child(text("FC 预估", 12., MUTED))
                                .child(strong(format!("{:.0}", a.fc), 20., INK))
                                .id("fc-explain")
                                .tooltip(move |w, cx| Tooltip::new(title).build(w, cx)),
                        )
                    })
                    .when(self.library.settings.ss && self.library.settings.fc, |r| {
                        r.child(divider().mx(px(5.)))
                    })
                    .when(self.library.settings.ss, |r| {
                        r.child(
                            col()
                                .gap(px(3.))
                                .child(text("SS", 12., MUTED))
                                .child(strong(format!("{:.0}", a.perfect), 20., INK)),
                        )
                    }),
            )
            .child(
                col()
                    .gap(px(5.))
                    .when(self.library.settings.fc, |c| {
                        c.child(bar_track("performance", percentage as f32, ACCENT, 7.))
                    })
                    .child(
                        row()
                            .child(text(
                                if self.library.settings.fc {
                                    format!("本局 / FC   {:.1}%", percentage * 100.)
                                } else {
                                    "本局表现分".into()
                                },
                                12.,
                                MUTED,
                            ))
                            .child(space())
                            .child(text(format!("{:.2} PP", a.pp), 12., INK)),
                    ),
            );
        if self.library.settings.fc
            && let Some(best) = &self.dashboard.best
            && let Some(selected) = self.dashboard.selected
            && let Some((rank, delta)) = crate::api::player::gain(best, selected, a.fc)
        {
            card=card.child(row().id("weighted-gain").rounded(px(8.)).bg(rgb(SOFT)).gap(px(5.)).px(px(9.)).py(px(6.))
                .child(icon(I::TrendingUp,14.,MINT))
                .child(text(format!("FC 后约 #{}",rank),12.,INK)).child(space())
                .child(strong(format!("+{delta:.1} 加权 PP"),12.,MINT))
                .tooltip(|w,cx|Tooltip::new("将本局替换成预估满连成绩后重新排序，只估算此列表的加权变化，不含奖励分。").build(w,cx)));
        }
        if !a.parts.is_empty() {
            card = card.child(row().gap(px(5.)).children(a.parts.iter().enumerate().map(
                |(i, (name, value))| {
                    metric(
                        name,
                        format!("{value:.1}"),
                        [BLUE, MINT, GOLD, ACCENT, LILAC][i % 5],
                        if narrow { 13. } else { 15. },
                    )
                },
            )))
        }
        card.child(space()).child(
            row()
                .gap(px(6.))
                .child(icon(I::Info, 13., FAINT))
                .child(
                    text(
                        if p.passed {
                            "实际 PP 以官网为准"
                        } else {
                            "本局按已完成部分估算"
                        },
                        12.,
                        MUTED,
                    )
                    .truncate()
                    .flex_1(),
                )
                .id("pp-source")
                .tooltip(move |w, cx| Tooltip::new(note.clone()).build(w, cx)),
        )
    }

    fn judgments(&self, p: &Play) -> Div {
        let j = &p.statistics;
        let stats = match p.ruleset_id {
            1 => vec![
                ("良", j.great, GOLD),
                ("可", j.ok, MINT),
                ("MISS", j.miss, 0xf97d82),
            ],
            2 => vec![
                ("水果", j.great, BLUE),
                ("水滴", j.large_tick_hit, MINT),
                ("小滴", j.small_tick_hit, GOLD),
                ("漏滴", j.small_tick_miss, LILAC),
                ("MISS", j.miss + j.large_tick_miss, 0xf97d82),
            ],
            3 => vec![
                ("MAX", j.perfect, LILAC),
                ("300", j.great, BLUE),
                ("200", j.good, MINT),
                ("100", j.ok, GOLD),
                ("50", j.meh, 0xffab70),
                ("MISS", j.miss, 0xf97d82),
            ],
            _ => vec![
                ("300", j.great, BLUE),
                ("100", j.ok, MINT),
                ("50", j.meh, GOLD),
                ("MISS", j.miss, 0xf97d82),
            ],
        };
        let total = stats.iter().map(|r| r.1).sum::<u32>().max(1);
        let mut section = panel()
            .flex_1()
            .p(px(16.))
            .gap(px(if p.ruleset_id == 3 { 7. } else { 10. }))
            .child(
                row()
                    .child(caption(I::Crosshair, "判定分布"))
                    .child(space())
                    .child(
                        text(format!("{} 次", grouped(total as u64)), 12., FAINT)
                            .id("judgment-total")
                            .test_support(),
                    ),
            )
            .children(stats.into_iter().map(|(name, n, color)| {
                row()
                    .gap(px(7.))
                    .child(strong(name, 12., color).w(px(39.)))
                    .child(div().flex_1().child(bar_track(
                        name,
                        n as f32 / total as f32,
                        color,
                        9.,
                    )))
                    .child(strong(grouped(n as u64), 12., INK).w(px(49.)).text_right())
            }));
        if p.ruleset_id == 0 && p.lazer() {
            let max = &p.maximum_statistics;
            section = section
                .child(rule())
                .child(
                    row()
                        .child(text(
                            format!("Tick  {}/{}", j.large_tick_hit, max.large_tick_hit),
                            12.,
                            MUTED,
                        ))
                        .child(space())
                        .child(text(
                            format!("尾判  {}/{}", j.slider_tail_hit, max.slider_tail_hit),
                            12.,
                            MUTED,
                        )),
                )
                .child(
                    row()
                        .child(text(format!("大加分  {}", j.large_bonus), 12., FAINT))
                        .child(space())
                        .child(text(format!("小加分  {}", j.small_bonus), 12., FAINT)),
                )
        }
        section
    }
}

impl Studio {
    fn chart_card(&self, p: &Play, a: Option<&Analysis>) -> Div {
        let b = &p.beatmap;
        let stats = a.map_or([b.cs, b.ar, b.accuracy, b.drain], |a| a.stats);
        let rate = a.map_or(1., |a| a.rate);
        let values = [
            ("BPM", format!("{:.0}", b.bpm * rate)),
            ("时长", timer((b.hit_length as f64 / rate).round() as u32)),
            ("CS", diff_label(stats[0])),
            ("AR", diff_label(stats[1])),
            ("OD", diff_label(stats[2])),
            ("HP", diff_label(stats[3])),
        ];
        panel()
            .flex_1()
            .p(px(16.))
            .gap(px(11.))
            .child(
                row()
                    .child(caption(I::SlidersHorizontal, "谱面参数"))
                    .child(space())
                    .child(text(format!("{rate:.2}×"), 12., MUTED)),
            )
            .children(values.chunks(3).map(|chunk| {
                row().gap(px(8.)).children(
                    chunk
                        .iter()
                        .map(|(name, val)| metric(name, val.clone(), INK, 17.)),
                )
            }))
            .child(rule())
            .child(text(
                format!(
                    "圆圈 {}   滑条 {}   转盘 {}",
                    b.count_circles, b.count_sliders, b.count_spinners
                ),
                12.,
                MUTED,
            ))
    }
    fn plots_card(&self, p: &Play, a: Option<&Analysis>) -> Div {
        let b = &p.beatmap;
        let ratio = if b.playcount > 0 {
            format!(
                "通过率 {:.1}%",
                100. * b.passcount as f64 / b.playcount as f64
            )
        } else {
            "—".into()
        };
        let mut plots = panel().p(px(16.)).gap(px(9.)).flex_1().child(
            row()
                .child(caption(I::ChartSpline, "物件密度"))
                .child(space())
                .child(text(ratio, 12., MUTED).id("plots-pass-rate").test_support()),
        );
        if let Some(a) = a {
            let mx = a.density.iter().copied().max().unwrap_or(1) as f32;
            plots = plots.child(div().h(px(54.)).child(line_plot(
                a.density.iter().map(|&v| v as f32).collect(),
                a.density.len(),
                mx,
                MINT,
            )));
        }
        if let Some(t) = &self.dashboard.fail_times {
            let data: Vec<_> = t
                .fail
                .iter()
                .zip(&t.exit)
                .map(|(&fail, &exit)| (fail as f32, exit as f32))
                .collect();
            let mx = data.iter().map(|(v, w)| v + w).fold(1.0_f32, f32::max);
            plots = plots
                .child(
                    row()
                        .gap(px(9.))
                        .child(text("全站分布", 12., MUTED))
                        .child(space())
                        .child(text("● 失败", 12., ACCENT))
                        .child(text("● 退出", 12., GOLD)),
                )
                .child(row().h(px(51.)).items_end().children(data.into_iter().map(
                    |(fail, exit)| {
                        col()
                            .flex_1()
                            .min_w_0()
                            .child(div().bg(rgb(GOLD)).h(px(exit / mx * 51.)))
                            .child(div().bg(rgb(ACCENT)).h(px(fail / mx * 51.)))
                    },
                )))
        } else if b.playcount == 0 {
            plots = plots.child(rule()).child(text("暂无全站统计", 12., FAINT));
        } else {
            plots = plots.child(rule()).child(text(
                format!(
                    "通过 {} 次 / 游玩 {} 次",
                    grouped(b.passcount),
                    grouped(b.playcount)
                ),
                12.,
                FAINT,
            ))
        }
        plots
    }
    fn score_details(&self, p: &Play, small: bool, cx: &mut Context<Self>) -> Div {
        let d = &self.dashboard;
        let a = d.analysis.as_ref();
        let size = if small { 19. } else { 22. };
        let combo = match a {
            Some(a) => format!("{} / {}", p.max_combo, a.max_combo),
            None => format!("{}×", p.max_combo),
        };
        let scoreline = panel()
            .px(px(18.))
            .py(px(11.))
            .flex_row()
            .items_center()
            .gap(px(if small { 14. } else { 24. }))
            .child(metric("本局得分", grouped(p.total_score), INK, size))
            .child(divider().h(px(32.)))
            .child(metric(
                "准确率",
                format!("{:.2}%", p.accuracy * 100.),
                MINT,
                size,
            ))
            .child(divider().h(px(32.)))
            .child(metric("连击 / 最大", combo, INK, size))
            .when(
                p.ruleset_id <= 3 && p.local.as_ref().is_some_and(|l| l.has_replay()),
                |r| {
                    r.child(
                        action(
                            "watch-replay",
                            I::Play,
                            if p.ruleset_id == 0 {
                                "观看回放"
                            } else {
                                "操作回放"
                            },
                            true,
                        )
                        .px(px(if small { 9. } else { 14. }))
                        .tooltip(|w, cx| {
                            Tooltip::new("读取本机原始回放和对应版本的谱面").build(w, cx)
                        })
                        .on_click(cx.listener(|s, _, w, cx| {
                            w.focus(&s.focus, cx);
                            s.watch_score(cx);
                        }))
                        .test_support(),
                    )
                },
            );
        let main = col()
            .flex_shrink_0()
            .gap(px(12.))
            .pr(px(16.))
            .pb(px(12.))
            .child(self.score_hero(p, a, small, cx))
            .child(scoreline)
            .child(
                row()
                    .gap(px(12.))
                    .items_stretch()
                    .child(self.performance_card(p, a, small, cx))
                    .child(self.judgments(p)),
            )
            .child(
                row()
                    .gap(px(12.))
                    .items_stretch()
                    .child(self.chart_card(p, a))
                    .child(self.plots_card(p, a)),
            );
        self.scroll_frame(
            "play-detail-bar",
            &d.detail,
            col()
                .id("play-detail")
                .size_full()
                .overflow_y_scroll()
                .lock_scroll_axis()
                .track_scroll(&d.detail)
                .child(motion::enter(
                    ("score", d.selected.unwrap_or(0)),
                    main,
                    7.,
                    0,
                )),
        )
    }

    pub(super) fn dashboard_view(&self, width: f32, height: f32, cx: &mut Context<Self>) -> Div {
        if let Some(cards) = self.cards.as_ref() {
            return self.card_page(cards, width, height, cx);
        }
        if self.planner_open() {
            return self.planner_page(width, height, cx);
        }
        let d = &self.dashboard;
        let small = width < 1140.;
        let pad = if small { 14. } else { 20. };
        // 页面和侧栏共享一行。允许页面收缩到剩余宽度，长曲名才能在成绩卡内部省略。
        let mut page = col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .gap(px(15.))
            .pl(px(pad))
            .pt(px(16.))
            .child(self.profile_toolbar(small, cx).mr(px(pad)));
        if d.pending && d.overview.is_none() {
            return page.child(loading("正在读取 osu! 个人资料与近期成绩…").flex_1());
        }
        if let Some(e) = &d.error {
            return page.child(
                empty(I::UserRound, "未能获取个人资料", e).flex_1().child(
                    action("retry-profile", I::RefreshCw, "重试", false)
                        .on_click(cx.listener(|s, _, _, cx| s.load_profile(cx))),
                ),
            );
        }
        let Some(info) = &d.overview else { return page };
        if let Some(issue) = &d.local_issue {
            page = page.child(text(issue.clone(), 12., GOLD).mr(px(pad)).truncate());
        }
        if d.pending {
            page = page.child(
                row()
                    .gap(px(7.))
                    .child(Spinner::new().color(rgb(PINK).into()))
                    .child(text("正在更新个人资料与成绩…", 12., MUTED)),
            )
        } else if let Some(msg) = &info.warning {
            page = page.child(text(msg.clone(), 12., GOLD))
        }
        let left_width = (width * 0.264).clamp(262., 372.);
        let left = self.history_panel(info, left_width, height < 780. || small, cx);
        let right = if let Some(p) = d.current() {
            self.score_details(p, small, cx)
        } else {
            empty(
                I::ChartColumn,
                "没有可显示的成绩",
                if d.source == Source::Web || !self.library.settings.live {
                    "试试切换模式、显示未通过成绩或点击右上角刷新。"
                } else {
                    "lazer 保存新成绩后会自动刷新。也可以切换模式或显示未通过的成绩。"
                },
            )
            .flex_1()
        };
        page.child(
            row()
                .min_h_0()
                .flex_1()
                .gap(px(pad))
                .items_stretch()
                .child(left)
                .child(right),
        )
    }
}
