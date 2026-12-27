//! 当前难度、成绩和回放操作。长内容独立滚动，常用操作固定在下方。
use super::*;

impl Studio {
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

    pub(super) fn practice_details(&self, e: &Entry, width: f32, cx: &mut Context<Self>) -> Div {
        let m = &e.map;
        let mut head = col()
            .relative()
            .px(px(15.))
            .py(px(14.))
            .flex_shrink_0()
            .gap(px(5.))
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
        // 练习室始终离线，只取当前选中谱面已缓存的封面，不给列表逐行发请求。
        let cover = self.images.cover(m.sid, SizeClass::Detail, false);
        let tint = stars(m.stars as f32);
        let banner = div()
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
            .child(motion::enter(("practice-title", e.index), head, 4., 0));
        let mut body = col().gap(px(11.)).px(px(14.)).py(px(12.));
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
                            e.possible.filter(|n| *n >= e.combo && *n > 0).map_or_else(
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
                if let Some(fc) = e.fc.filter(|&v| v - pp >= 0.05 || e.place.is_some()) {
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
                        .child(text("官网谱面", 12., MUTED))
                        .tooltip({
                            let id = format!("谱面 {} · 谱面集 {}", m.bid, m.sid);
                            move |w, cx| Tooltip::new(id.clone()).build(w, cx)
                        })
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
                        .child(strong("谱面分析与推荐", 12., ACCENT))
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
            .child(banner)
            .child(scroll.flex_1().min_h_0());
        let can_watch = e.replay && m.key > 0;
        let saved = e
            .clip_key
            .map_or(0, |key| self.library.clips.for_chart(key).len());
        let clips_first = saved > 0 && self.practice.filter.with_clips();
        let compact = saved > 0 && width < 300.;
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
                    }),
            )
        })
    }
}
