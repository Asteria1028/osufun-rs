//! 标题栏查玩家，页内工具栏选择模式和成绩来源。
use super::*;

impl Studio {
    pub(in crate::ui) fn profile_search(&self, width: f32, cx: &mut Context<Self>) -> Div {
        row()
            .occlude()
            .gap(px(6.))
            .w(px((width * 0.34).clamp(322., 492.)))
            .child(
                row()
                    .rounded(px(9.))
                    .border_1()
                    .border_color(rgb(LINE))
                    .bg(rgb(CARD))
                    .px(px(10.))
                    .h(px(36.))
                    .flex_1()
                    .min_w_0()
                    .gap(px(5.))
                    .child(icon(I::UserRound, 15., FAINT))
                    .child(
                        div().min_w_0().flex_1().child(
                            Input::new(self.search_field())
                                .appearance(false)
                                .cleanable(true),
                        ),
                    ),
            )
            .child(
                action("load-profile", I::Search, "查询", true)
                    .px(px(10.))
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
    }

    pub(super) fn profile_toolbar(&self, narrow: bool, cx: &mut Context<Self>) -> Div {
        let d = &self.dashboard;
        let can_open = !self.library.settings.shortcuts[..crate::preferences::NAV_KEYS]
            .iter()
            .any(|key| key == "o");
        row()
            .flex_shrink_0()
            .gap(px(if narrow { 5. } else { 8. }))
            .h(px(36.))
            .child(icon(I::CircleUser, 22., ACCENT))
            .child(strong("个人数据", if narrow { 18. } else { 21. }, INK))
            .child(divider().mx(px(5.)))
            .children(MODES.into_iter().enumerate().map(|(i, mode)| {
                let on = d.mode as usize == i;
                button(("profile-mode", i))
                    .px(px(if narrow { 9. } else { 12. }))
                    .text_color(rgb(if on { ACCENT } else { MUTED }))
                    .child(motion::selection(on, SOFT))
                    .child(Icon::new(mode_icon(i as u8)).size(px(15.)))
                    .child(mode)
                    .test_support()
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
            .when(!self.library.profile.name.is_empty(), |r| {
                r.child(
                    row()
                        .gap(px(5.))
                        .child(icon(I::Globe, 14., MINT))
                        .child(text("官网", 12., MINT)),
                )
            })
            .child(self.profile_status(narrow))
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
                    .child(icon(I::FolderOpen, 15., ACCENT))
                    .child(strong("打开回放文件", 13., ACCENT))
                    .tooltip(move |w, cx| {
                        Tooltip::new(if can_open {
                            "打开 .osr 文件  Ctrl+O，也可直接拖入窗口"
                        } else {
                            "打开 .osr 文件，也可直接拖入窗口"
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

    /// 自动刷新不能增减内容区上方的行数，否则正在滚动的谱面会突然移位。
    fn profile_status(&self, narrow: bool) -> Div {
        let d = &self.dashboard;
        let status = row().min_w_0().flex_1().justify_end().gap(px(5.));
        if d.pending && d.overview.is_some() {
            return status
                .child(Spinner::new().color(rgb(ACCENT).into()))
                .when(!narrow, |r| r.child(text("更新中", 12., MUTED)));
        }
        let warning = d.overview.as_ref().and_then(|o| o.warning.as_deref());
        let message = match (d.local_issue.as_deref(), warning) {
            (Some(a), Some(b)) => format!("{a}\n{b}"),
            (Some(v), _) | (_, Some(v)) => v.to_owned(),
            _ => return status,
        };
        status.child(
            row()
                .id("profile-status")
                .min_w_0()
                .gap(px(5.))
                .child(icon(I::CircleAlert, 14., GOLD))
                .child(
                    text(
                        message.lines().next().unwrap_or_default().to_owned(),
                        12.,
                        GOLD,
                    )
                    .min_w_0()
                    .truncate(),
                )
                .tooltip(move |w, cx| Tooltip::new(message.clone()).build(w, cx))
                .test_support(),
        )
    }

    pub(super) fn profile_start(&self, error: Option<&str>, cx: &mut Context<Self>) -> Div {
        let local =
            self.library.profile.name.is_empty() && self.library.profile.source != Source::Web;
        let title = if error.is_some() {
            "未能读取玩家资料"
        } else {
            "查看你的游玩成绩"
        };
        let hint = error.unwrap_or(if local {
            "读取本机 osu!lazer 成绩，或在上方输入玩家名查询官网记录。"
        } else {
            "在上方输入用户名或 ID，查看官网公开成绩。"
        });
        let start = col()
            .flex_1()
            .min_h_0()
            .items_center()
            .justify_center()
            .gap(px(14.))
            .child(
                row()
                    .justify_center()
                    .size(px(64.))
                    .rounded_full()
                    .bg(rgb(SOFT))
                    .child(icon(I::CircleUser, 32., ACCENT)),
            )
            .child(strong(title, 23., INK))
            .child(
                text(hint.to_owned(), 14., MUTED)
                    .max_w(px(560.))
                    .text_center(),
            )
            .child(
                row()
                    .gap(px(10.))
                    .child(
                        action(
                            "retry-profile",
                            if error.is_some() {
                                I::RefreshCw
                            } else {
                                I::UserRound
                            },
                            if error.is_some() {
                                "重试"
                            } else if local {
                                "读取本机成绩"
                            } else {
                                "查询玩家"
                            },
                            true,
                        )
                        .on_click(cx.listener(|s, _, w, cx| {
                            w.focus(&s.focus, cx);
                            s.load_profile(cx);
                        }))
                        .test_support(),
                    )
                    .when(local && error.is_some(), |r| {
                        r.child(
                            action("profile-location", I::FolderOpen, "检查游戏目录", false)
                                .on_click(cx.listener(|s, _, w, cx| {
                                    w.focus(&s.focus, cx);
                                    s.settings_page(crate::studio::Section::Lazer, cx);
                                }))
                                .test_support(),
                        )
                    })
                    .when(local != error.is_some(), |r| {
                        r.child(
                            action("profile-focus-search", I::Search, "查找玩家", false).on_click(
                                cx.listener(|s, _, w, cx| {
                                    s.dashboard.input.update(cx, |input, cx| input.focus(w, cx));
                                }),
                            ),
                        )
                    }),
            );
        col()
            .flex_1()
            .min_h_0()
            .child(motion::enter("profile-start", start, 7., 0))
    }
}
