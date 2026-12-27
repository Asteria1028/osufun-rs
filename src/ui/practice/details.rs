//! 当前难度、成绩和回放操作。长内容独立滚动，常用操作固定在下方。
use super::*;

fn detail_field(short: bool, label: &'static str, value: String, color: u32) -> Div {
    if !short {
        return stat(label, value, color);
    }
    compact_field(label, value, color)
}

fn compact_field(label: impl Into<SharedString>, value: String, color: u32) -> Div {
    col()
        .flex_1()
        .min_w_0()
        .child(text(label, 11., MUTED).line_height(px(14.)).truncate())
        .child(strong(value, 14., color).line_height(px(19.)).truncate())
}

impl Studio {
    fn practice_comparisons(&self, short: bool, cx: &mut Context<Self>) -> Option<Div> {
        let choices = self.practice.comparisons;
        let previous = choices.previous;
        let highest = choices.highest;
        previous.or(highest)?;
        let compare =
            |id: &'static str, icon, title: &'static str, hint: &'static str, target: Attempt| {
                action(id, icon, title, false)
                    .h(px(if short { 30. } else { 34. }))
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

    pub(super) fn practice_details(
        &self,
        e: &Entry,
        width: f32,
        height: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let short = e.score_key > 0 && height < 744.;
        let mut body = col()
            .gap(px(if short {
                (6. + (height - 600.) / 20.).clamp(6., 10.)
            } else {
                10.
            }))
            .pl(px(14.))
            .pr(px(scroll::GUTTER))
            .py(px(if short { 6. } else { 12. }));
        if e.score_key > 0 {
            body = self.score_breakdown(body, e, short, cx);
        }
        body = self.map_actions(body, e, short, cx);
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
        col()
            .w(px(width))
            .min_h_0()
            .flex_shrink_0()
            .rounded(px(14.))
            .bg(rgb(PANEL))
            .overflow_hidden()
            .child(self.practice_banner(e, short))
            .child(scroll.flex_1().min_h_0())
            .when(e.replay && e.map.key > 0, |p| {
                p.child(self.replay_actions(e, width, cx))
            })
    }

    fn practice_banner(&self, e: &Entry, short: bool) -> Div {
        let m = &e.map;
        let mut head = col()
            .relative()
            .px(px(15.))
            .py(px(if short { 8. } else { 14. }))
            .flex_shrink_0()
            .gap(px(if short { 2. } else { 5. }))
            .child(
                row()
                    .gap(px(5.))
                    .child(tag(MODES[e.mode as usize], ACCENT))
                    .when(m.key != 0, |r| {
                        let modded = e.score_key > 0 && !matches!(e.mods.as_str(), "" | "NM");
                        r.child(
                            tag(map_rating(m.stars, modded), stars(m.stars as f32))
                                .id("practice-base-stars")
                                .flex_shrink_0()
                                .tooltip(|w, cx| {
                                    Tooltip::new("星级、BPM 和时长取自本机原谱，未应用 Mods")
                                        .build(w, cx)
                                })
                                .test_support(),
                        )
                    })
                    .when(e.score_key > 0, |r| {
                        let mods: SharedString = e.mods.clone().into();
                        r.child(
                            tag(mods.clone(), LILAC)
                                .id("practice-mods")
                                .min_w_0()
                                .max_w(px(104.))
                                .tooltip(move |w, cx| Tooltip::new(mods.clone()).build(w, cx))
                                .test_support(),
                        )
                    })
                    .child(space())
                    .when(e.score_key > 0, |r| {
                        let (label, color) = grade_style(&e.grade);
                        r.child(strong(label, if short { 17. } else { 20. }, color).flex_shrink_0())
                    }),
            )
            .child(
                row()
                    .gap(px(5.))
                    .child(
                        strong(m.title.clone(), if short { 16. } else { 17. }, INK)
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .id("practice-song")
                            .tooltip({
                                let name = format!(
                                    "{} · {}\n[{}]  {}",
                                    m.artist, m.title, m.version, m.creator
                                );
                                move |w, cx| Tooltip::new(name.clone()).build(w, cx)
                            }),
                    )
                    .when(m.key != 0 && m.bid > 0, |r| {
                        let bid = m.bid;
                        let sid = m.sid;
                        r.child(
                            button("practice-website")
                                .size(px(24.))
                                .child(icon(I::ExternalLink, 14., INK))
                                .tooltip(move |w, cx| {
                                    Tooltip::new(format!(
                                        "打开官网谱面  ·  BID {bid}  ·  SID {sid}"
                                    ))
                                    .build(w, cx)
                                })
                                .on_click(move |_, _, cx| {
                                    cx.open_url(&format!("https://osu.ppy.sh/b/{bid}"))
                                })
                                .test_support(),
                        )
                    }),
            )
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
        // 练习室始终离线，只取当前选中谱面已缓存的封面，不给列表逐行发请求。
        let cover = self.images.cover(m.sid, SizeClass::Detail, false);
        let tint = stars(m.stars as f32);
        div()
            .relative()
            .flex_shrink_0()
            .rounded_t(px(14.))
            .overflow_hidden()
            .bg(linear_gradient(
                138.,
                linear_color_stop(rgb(SOFT), 0.),
                linear_color_stop(rgb(0x222538), 1.),
            ))
            .map(|el| match cover {
                Some(image) => el
                    .child(fade(
                        ("practice-cover", m.sid as usize),
                        cover_image(image, 14., 0.),
                    ))
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .rounded_t(px(14.))
                            .bg(linear_gradient(
                                140.,
                                linear_color_stop(rgba(0x0b0e1aa0), 0.),
                                linear_color_stop(rgba(0x0a0b16f5), 1.),
                            )),
                    ),
                None => el.child(div().absolute().inset_0().rounded_t(px(14.)).bg(
                    linear_gradient(
                        116.,
                        linear_color_stop(rgb(tint).opacity(0.145), 0.),
                        linear_color_stop(rgb(CARD).opacity(0.), 1.),
                    ),
                )),
            })
            .child(motion::enter(("practice-title", e.index), head, 4., 0))
    }

    fn score_breakdown(
        &self,
        mut body: Div,
        e: &Entry,
        short: bool,
        cx: &mut Context<Self>,
    ) -> Div {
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
                    .child(detail_field(short, "得分", number(e.points), INK))
                    .child(detail_field(
                        short,
                        "准确率",
                        format!("{:.2}%", e.acc * 100.),
                        MINT,
                    )),
            )
            .child(
                row()
                    .gap(px(6.))
                    .child(detail_field(
                        short,
                        "连击",
                        e.possible.filter(|n| *n >= e.combo && *n > 0).map_or_else(
                            || format!("{}×", e.combo),
                            |n| format!("{}/{}", e.combo, n),
                        ),
                        INK,
                    ))
                    .child(detail_field(
                        short,
                        "Miss",
                        e.misses.map_or_else(|| "—".into(), |m| m.to_string()),
                        if e.misses.is_some_and(|n| n > 0) {
                            CORAL
                        } else {
                            INK
                        },
                    ))
                    .child(detail_field(short, "尝试", e.attempts.to_string(), INK)),
            )
            .children(self.practice_comparisons(short, cx));
        if let Some(pp) = e.pp {
            let estimates = row()
                .gap(px(4.))
                .child(detail_field(short, "预估 PP", format!("{pp:.1}"), ACCENT))
                .when_some(e.fc, |r, fc| {
                    r.child(detail_field(short, "FC 预估", format!("{fc:.1}"), MINT))
                });
            let delta =
                e.fc.filter(|&v| v - pp >= 0.05 || e.place.is_some())
                    .map(|fc| fc - pp);
            let weighted = e.place.zip(e.gain);
            // 后台补齐收益后不要把小窗的操作按钮挤出首屏。
            if short {
                return body.child(
                    estimates
                        .when_some(delta, |r, change| {
                            r.child(compact_field("单曲提升", format!("{change:+.1}"), MINT))
                        })
                        .when_some(weighted, |r, (place, gain)| {
                            r.child(
                                compact_field(format!("BP {place}"), format!("{gain:+.2}"), GOLD)
                                    .id("practice-weighted-gain")
                                    .tooltip(|w, cx| {
                                        Tooltip::new("预计满连后的 BP 顺位与加权 PP 增益")
                                            .build(w, cx)
                                    })
                                    .test_support(),
                            )
                        }),
                );
            }
            body = body.child(estimates);
            if let Some(change) = delta {
                body = body.child(
                    row()
                        .justify_between()
                        .child(strong(format!("单曲 {change:+.1} PP"), 12., MINT))
                        .when_some(weighted, |r, (place, gain)| {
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
        body
    }

    fn map_actions(&self, mut body: Div, e: &Entry, short: bool, cx: &mut Context<Self>) -> Div {
        let m = &e.map;
        let action_height = px(if short { 30. } else { 34. });
        if m.key != 0 {
            let mut attributes = row().gap(px(4.));
            for (name, value) in [("CS", m.cs), ("AR", m.ar), ("OD", m.od), ("HP", m.hp)] {
                attributes = if short {
                    attributes.child(
                        row()
                            .flex_1()
                            .min_w_0()
                            .gap(px(3.))
                            .child(text(name, 11., MUTED))
                            .child(strong(format!("{value:.1}"), 12., INK)),
                    )
                } else {
                    attributes.child(stat(name, format!("{value:.1}"), INK))
                };
            }
            body = body.child(rule()).child(
                attributes
                    .id("practice-attributes")
                    .tooltip(|w, cx| Tooltip::new("原谱参数，未应用 Mods").build(w, cx))
                    .test_support(),
            );
        } else {
            body = body.child(text("本机缺少这场游玩的原版谱面。", 12., GOLD));
        }
        if m.key > 0 {
            let key = m.key;
            let actions =
                row()
                    .gap(px(6.))
                    .child(
                        button("practice-add-list")
                            .h(action_height)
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
                            .h(action_height)
                            .flex_1()
                            .gap(px(4.))
                            .bg(rgb(CARD))
                            .child(icon(I::Layers, 15., BLUE))
                            .child(text("相似谱面", 12., INK))
                            .on_click(cx.listener(|s, _, w, cx| s.practice_similar(w, cx)))
                            .test_support(),
                    );
            if e.mode == 0 {
                let skills = button("practice-skills")
                    .h(action_height)
                    .gap(px(4.))
                    .bg(rgb(SOFT))
                    .child(icon(I::ChartSpline, 15., ACCENT))
                    .child(strong(
                        if short {
                            "分析推荐"
                        } else {
                            "谱面分析与推荐"
                        },
                        12.,
                        ACCENT,
                    ))
                    .tooltip(|w, cx| {
                        Tooltip::new("分析谱面中的跳跃和连打，推荐相近的练习谱面").build(w, cx)
                    })
                    .on_click(cx.listener(move |s, _, _, cx| s.analyze_practice(key, cx)))
                    .test_support();
                body = if short {
                    body.child(actions.child(skills.flex_1()))
                } else {
                    body.child(actions).child(skills)
                };
            } else {
                body = body.child(actions);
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
        body
    }

    fn replay_actions(&self, e: &Entry, width: f32, cx: &mut Context<Self>) -> Div {
        let saved = e
            .clip_key
            .map_or(0, |key| self.library.clips.for_chart(key).len());
        let clips_first = saved > 0 && self.practice.filter.with_clips();
        let compact = saved > 0 && width < 300.;
        row()
            .gap(px(6.))
            .p(px(10.))
            .flex_shrink_0()
            .child(
                action(
                    "practice-replay",
                    I::Film,
                    if compact { "回放" } else { "观看回放" },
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
                    action(
                        "practice-mistake",
                        I::Crosshair,
                        if compact { "失误" } else { "定位失误" },
                        !clips_first,
                    )
                    .tooltip(|w, cx| Tooltip::new("跳转到首次失误").build(w, cx))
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
                    action(
                        "practice-clips",
                        if saved == 1 { I::Repeat } else { I::Heart },
                        if saved == 1 {
                            "回看片段".to_owned()
                        } else {
                            format!("片段 {saved}")
                        },
                        clips_first,
                    )
                    .px(px(8.))
                    .gap(px(4.))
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
            })
    }
}
