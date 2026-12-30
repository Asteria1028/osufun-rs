//! 录像制作入口。素材列表使用虚拟行，只有选中的一局需要读取本机背景图。
use super::*;
use crate::{lazer::practice::query::Entry, studio::footage::Selected};
use std::ops::Range;

fn metric(title: &'static str, value: String, color: u32) -> Div {
    col()
        .flex_1()
        .min_w_0()
        .gap(px(2.))
        .child(text(title, 11.5, MUTED))
        .child(strong(value, 16., color).truncate())
}

fn mods(e: &Entry) -> &str {
    if e.mods.trim().is_empty() {
        "NM"
    } else {
        &e.mods
    }
}

fn badge(label: impl Into<SharedString>, color: u32) -> Div {
    strong(label, 11.5, color)
        .min_w_0()
        .truncate()
        .px(px(8.))
        .py(px(4.))
        .rounded(px(7.))
        .bg(rgba(0x101117d9))
}

impl Studio {
    pub(in crate::ui) fn movie_library(
        &self,
        width: f32,
        height: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let f = &self.footage;
        let small = width < 970.;
        let short = height < 700.;
        let gap = if small { 12. } else { 18. };
        let active = self.movies.active();
        let queue = if active == 0 {
            "导出队列".to_string()
        } else {
            format!("导出队列  {active}")
        };
        let bar = row()
            .gap(px(10.))
            .flex_shrink_0()
            .child(icon(I::Film, 22., PINK))
            .child(strong("录像制作", 21., INK))
            .child(text("osu! 标准模式", 12., MUTED))
            .child(space())
            .when(f.ffmpeg == Some(false), |r| {
                r.child(
                    row()
                        .gap(px(4.))
                        .child(text("缺少 FFmpeg", 12., GOLD))
                        .child(info_tip(
                            "footage-help",
                            "仍可编辑。导出前将 FFmpeg 放到程序目录或加入 PATH。",
                        )),
                )
            })
            .child(
                action("footage-queue", I::ListVideo, queue, false)
                    .on_click(cx.listener(|s, _, w, cx| {
                        w.focus(&s.focus, cx);
                        s.movies.show = true;
                        cx.notify()
                    }))
                    .test_support(),
            )
            .child(
                action("footage-file", I::FolderOpen, "打开 .osr", false)
                    .tooltip(|w, cx| Tooltip::new("打开本机录像文件  Ctrl+O").build(w, cx))
                    .on_click(cx.listener(|s, _, w, cx| {
                        w.focus(&s.focus, cx);
                        s.pick_replay(false, cx)
                    }))
                    .test_support(),
            );
        let preview = col()
            .w(px((width * 0.44).clamp(340., 610.)))
            .flex_shrink_0()
            .min_h_0()
            .gap(px(gap))
            .child(match &f.selected {
                Some(e) => self.footage_preview(e, short, cx),
                None => panel().flex_1().min_h_0().child(
                    empty(
                        I::Film,
                        "从录像开始制作",
                        "选择右侧的本机成绩，或将 .osr 拖到此处。",
                    )
                    .flex_1()
                    .child(
                        action("footage-empty-file", I::FolderOpen, "选择录像", true)
                            .on_click(cx.listener(|s, _, _, cx| s.pick_replay(false, cx)))
                            .test_support(),
                    ),
                ),
            })
            .child(self.movie_activity(short, cx));
        let list = panel()
            .flex_1()
            .min_h_0()
            .gap(px(10.))
            .py(px(13.))
            .pl(px(if small { 10. } else { 14. }))
            .child(self.footage_header(cx))
            .child(self.footage_list(cx));
        col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .p(px(gap))
            .gap(px(gap))
            .child(bar)
            .child(
                row()
                    .items_stretch()
                    .flex_1()
                    .min_h_0()
                    .gap(px(gap))
                    .child(preview)
                    .child(list),
            )
    }

    fn movie_activity(&self, short: bool, cx: &Context<Self>) -> Div {
        let job = self
            .movies
            .jobs
            .iter()
            .find(|j| j.active())
            .or_else(|| self.movies.jobs.last());
        if let Some(job) = job {
            let (label, color, progress) = match &job.status {
                Status::Running if job.progress.cancel.load(Ordering::Acquire) => {
                    ("正在取消".to_owned(), GOLD, None)
                }
                Status::Running => {
                    let (stage, ratio) = job.progress.status();
                    (
                        if ratio > 0. {
                            format!("{stage}  {:.0}%", ratio * 100.)
                        } else {
                            stage.to_owned()
                        },
                        MINT,
                        Some(ratio),
                    )
                }
                Status::Done => ("导出完成".into(), MINT, None),
                Status::Failed(_) => ("导出失败".into(), GOLD, None),
                Status::Cancelled => ("已取消".into(), MUTED, None),
                Status::Waiting => ("等待导出".into(), MUTED, None),
            };
            return panel().flex_shrink_0().child(
                button("footage-latest")
                    .w_full()
                    .h(px(if short { 57. } else { 76. }))
                    .px(px(15.))
                    .gap(px(10.))
                    .child(icon(I::Film, 19., color))
                    .child(
                        col()
                            .flex_1()
                            .min_w_0()
                            .gap(px(4.))
                            .child(
                                row()
                                    .gap(px(8.))
                                    .child(strong(job.name.clone(), 13., INK).min_w_0().truncate())
                                    .child(space())
                                    .child(text(label, 12., color).flex_shrink_0()),
                            )
                            .when_some(progress, |c, v| {
                                c.child(motion::task_bar(
                                    ("movie-home-progress", job.id),
                                    (v > 0.).then_some(v),
                                    MINT,
                                    !self.images.hidden,
                                ))
                            })
                            .when(progress.is_none(), |c| {
                                c.child(text(job.detail.clone(), 11.5, MUTED).truncate())
                            }),
                    )
                    .child(icon(I::ChevronRight, 16., MUTED))
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.movies.show = true;
                        cx.notify()
                    }))
                    .test_support(),
            );
        }
        panel()
            .flex_shrink_0()
            .px(px(15.))
            .py(px(if short { 10. } else { 17. }))
            .child(
                row()
                    .gap(px(11.))
                    .child(icon(I::FolderOpen, 20., ACCENT))
                    .child(
                        col()
                            .flex_1()
                            .min_w_0()
                            .gap(px(3.))
                            .child(strong("也可以直接拖入 .osr", 13., INK))
                            .child(text(
                                "本机缺少原谱时，可一起拖入 .osz 或 .osu。",
                                12.,
                                MUTED,
                            )),
                    ),
            )
    }

    fn footage_preview(&self, selected: &Selected, short: bool, cx: &Context<Self>) -> Div {
        let e = &selected.row;
        let (grade, tint) = grade_style(&e.grade);
        let art = selected
            .background
            .as_deref()
            .and_then(|p| self.images.local_background(p));
        let bg = div()
            .relative()
            .flex_1()
            .min_h(px(110.))
            .min_w_0()
            .rounded_t(px(14.))
            .overflow_hidden()
            .bg(linear_gradient(
                125.,
                linear_color_stop(rgb(0x613952), 0.),
                linear_color_stop(rgb(0x202749), 1.),
            ))
            .when_some(art, |d, img| d.child(cover_image(img, 14., 0.)))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded_t(px(14.))
                    .bg(linear_gradient(
                        180.,
                        linear_color_stop(rgba(0x0c0e1738), 0.),
                        linear_color_stop(rgba(0x0c0e17fa), 1.),
                    )),
            )
            .child(
                col()
                    .absolute()
                    .inset_0()
                    .p(px(if short { 14. } else { 20. }))
                    .gap(px(4.))
                    .child(
                        row()
                            .gap(px(7.))
                            .when(e.map.stars > 0., |r| {
                                r.child(
                                    badge(format!("★ {:.2}", e.map.stars), GOLD).flex_shrink_0(),
                                )
                            })
                            .child(badge(mods(e).to_owned(), ACCENT))
                            .when(e.map.key == 0, |r| {
                                r.child(badge("需补谱", GOLD).flex_shrink_0())
                            })
                            .child(space())
                            .child(badge(e.date.clone(), INK).flex_shrink_0()),
                    )
                    .child(space())
                    .child(
                        strong(e.map.title.clone(), if short { 19. } else { 24. }, INK).truncate(),
                    )
                    .child(
                        text(
                            format!("{}  ·  {}", e.map.artist, e.map.version),
                            13.,
                            0xe0e1ef,
                        )
                        .truncate(),
                    ),
            );
        let playable = selected.local.is_some();
        panel()
            .flex_1()
            .min_h_0()
            .child(motion::enter(("footage-art", e.index), bg, 5., 0))
            .child(
                col()
                    .flex_shrink_0()
                    .p(px(if short { 12. } else { 17. }))
                    .gap(px(if short { 10. } else { 15. }))
                    .child(
                        row()
                            .gap(px(11.))
                            .child(
                                strong(grade, 26., tint)
                                    .w(px(42.))
                                    .text_center()
                                    .rounded(px(10.))
                                    .bg(rgb(tint).opacity(0.11)),
                            )
                            .child(metric("准确率", format!("{:.2}%", e.acc * 100.), MINT))
                            .child(metric("连击", format!("{}×", e.combo), INK))
                            .child(metric("得分", grouped(e.points), INK)),
                    )
                    .when_some(selected.error.clone(), |d, err| {
                        d.child(text(err, 12., GOLD).truncate())
                    })
                    .child(
                        row().gap(px(9.)).children(
                            [
                                (true, I::Film, "制作视频", "footage-edit"),
                                (false, I::Play, "观看回放", "footage-watch"),
                            ]
                            .map(|(edit, i, label, id)| {
                                action(id, i, label, edit)
                                    .flex_1()
                                    .h(px(38.))
                                    .when(!playable, |b| b.opacity(0.5).cursor_default())
                                    .when(playable, |b| {
                                        b.on_click(cx.listener(move |s, _, w, cx| {
                                            w.focus(&s.focus, cx);
                                            s.open_footage(edit, cx)
                                        }))
                                    })
                                    .test_support()
                            }),
                        ),
                    ),
            )
    }

    fn footage_header(&self, cx: &Context<Self>) -> Div {
        let f = &self.footage;
        let account = f.account().map(|a| a.label());
        let multiple = f.accounts.len() > 1;
        let head = row()
            .gap(px(7.))
            .child(strong("本机录像", 16., INK))
            .child(text(grouped(f.rows.total as u64), 12., MUTED))
            .child(space())
            .when_some(account, |r, name| {
                r.child(
                    button("footage-actor")
                        .min_w_0()
                        .max_w(px(184.))
                        .px(px(8.))
                        .gap(px(5.))
                        .child(icon(I::UserRound, 14., MUTED))
                        .child(text(name, 12., INK).truncate())
                        .when(multiple, |b| {
                            b.bg(rgb(CARD))
                                .child(icon(
                                    if f.choosing { I::X } else { I::ChevronDown },
                                    14.,
                                    MUTED,
                                ))
                                .on_click(cx.listener(|s, _, _, cx| {
                                    s.footage.choosing = !s.footage.choosing;
                                    cx.notify()
                                }))
                        })
                        .when(!multiple, |b| b.cursor_default())
                        .test_support(),
                )
            })
            .child(
                tool("footage-reload", I::RefreshCw, "刷新本机录像")
                    .on_click(cx.listener(|s, _, _, cx| s.refresh_footage(cx)))
                    .test_support(),
            );
        col()
            .pr(px(13.))
            .flex_shrink_0()
            .gap(px(9.))
            .child(head)
            .when(!f.choosing && !f.accounts.is_empty(), |c| {
                c.child(
                    row().gap(px(5.)).children(
                        ["最近游玩", "准确率", "得分", "星级"]
                            .into_iter()
                            .enumerate()
                            .map(|(i, label)| {
                                option(("footage-sort", i), label, i == f.filter.sort)
                                    .on_click(cx.listener(move |s, _, _, cx| {
                                        if s.footage.filter.sort != i {
                                            s.footage.filter.sort = i;
                                            s.query_footage(false, cx)
                                        }
                                    }))
                                    .test_support()
                            }),
                    ),
                )
            })
    }

    fn footage_list(&self, cx: &Context<Self>) -> Div {
        let f = &self.footage;
        if f.choosing {
            let accounts = uniform_list(
                "footage-accounts",
                f.accounts.len(),
                cx.processor(|s, range: Range<usize>, _, cx| {
                    range
                        .map(|i| {
                            let Some(a) = s.footage.accounts.get(i) else {
                                return div().h(px(44.)).into_any_element();
                            };
                            let active = a.actor == s.footage.filter.actor;
                            div()
                                .h(px(44.))
                                .py(px(3.))
                                .pr(px(scroll::GUTTER))
                                .child(
                                    button(("footage-account", i))
                                        .size_full()
                                        .px(px(12.))
                                        .when(active, |b| b.bg(rgb(SOFT)))
                                        .child(
                                            strong(
                                                a.label(),
                                                13.,
                                                if active { ACCENT } else { INK },
                                            )
                                            .min_w_0()
                                            .truncate(),
                                        )
                                        .child(space())
                                        .child(text(format!("{} 局", a.plays), 12., MUTED))
                                        .on_click(cx.listener(move |s, _, _, cx| {
                                            if let Some(a) = s.footage.accounts.get(i) {
                                                s.footage.filter.actor.clone_from(&a.actor);
                                                s.query_footage(false, cx)
                                            }
                                        }))
                                        .test_support(),
                                )
                                .into_any_element()
                        })
                        .collect()
                }),
            )
            .track_scroll(&f.account_list)
            .size_full();
            return self
                .scroll_frame("footage-account-bar", &f.account_list, accounts)
                .flex_1()
                .min_h_0();
        }
        if f.loading {
            return loading("正在读取本机录像…").flex_1();
        }
        if let Some(error) = &f.error {
            return empty(I::HardDrive, "暂时无法读取录像", error)
                .flex_1()
                .child(
                    action("footage-settings", I::Settings, "曲库设置", false)
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.settings_page(crate::studio::Section::Lazer, cx)
                        }))
                        .test_support(),
                );
        }
        if f.rows.total == 0 {
            let searching = !f.filter.text.is_empty();
            return empty(
                I::Film,
                if searching {
                    "没有匹配的录像"
                } else {
                    "还没有标准模式录像"
                },
                if searching {
                    "试试其他曲名或谱师。"
                } else {
                    "在 osu!lazer 游玩并保存成绩后，点击右上角刷新。"
                },
            )
            .flex_1()
            .when(searching, |v| {
                v.child(
                    action("footage-reset", I::X, "清除搜索", false)
                        .on_click(cx.listener(|s, _, w, cx| {
                            s.footage.search.update(cx, |i, cx| i.set_value("", w, cx));
                            s.footage.filter.text.clear();
                            s.query_footage(false, cx);
                            w.focus(&s.focus, cx)
                        }))
                        .test_support(),
                )
            });
        }
        let list = uniform_list(
            "footage-list",
            f.rows.total,
            cx.processor(|s, range: Range<usize>, _, cx| {
                s.footage_range(&range, cx);
                range.map(|i| s.footage_row(i, cx)).collect()
            }),
        )
        .track_scroll(&f.list)
        .size_full();
        self.scroll_frame("footage-list-scroll", &f.list, list)
            .flex_1()
            .min_h_0()
    }

    fn footage_row(&self, i: usize, cx: &Context<Self>) -> Div {
        let f = &self.footage;
        let row_box = div().h(px(70.)).py(px(3.)).pr(px(scroll::GUTTER)).w_full();
        let Some(e) = f.rows.get(i) else {
            return row_box.child(div().size_full().rounded(px(10.)).bg(rgb(CARD)));
        };
        let selected = f.selected.as_ref().is_some_and(|v| v.row.index == i);
        let (grade, tint) = grade_style(&e.grade);
        let score = e.score_key;
        let stat = match f.filter.sort {
            2 => grouped(e.points),
            3 if e.map.stars > 0. => format!("★ {:.2}", e.map.stars),
            3 => "—".to_owned(),
            _ => format!("{:.2}%", e.acc * 100.),
        };
        row_box.child(
            button_base(("footage-row", i))
                .size_full()
                .border_1()
                .border_color(rgb(if selected { PINK } else { CARD }))
                .bg(rgb(if selected { SOFT } else { CARD }))
                .px(px(10.))
                .gap(px(11.))
                .child(
                    strong(grade, 18., tint)
                        .w(px(39.))
                        .py(px(6.))
                        .text_center()
                        .rounded(px(9.))
                        .bg(rgb(tint).opacity(0.11)),
                )
                .child(
                    col()
                        .flex_1()
                        .min_w_0()
                        .gap(px(4.))
                        .child(strong(e.map.title.clone(), 14., INK).truncate())
                        .child(
                            text(format!("{}   ·   {}", e.map.version, e.date), 11.5, MUTED)
                                .truncate(),
                        ),
                )
                .child(
                    col()
                        .items_end()
                        .max_w(px(94.))
                        .gap(px(4.))
                        .child(strong(stat, 13., if selected { ACCENT } else { INK }))
                        .child(text(mods(e).to_owned(), 11.5, MUTED).truncate()),
                )
                .on_click(cx.listener(move |s, _, w, cx| {
                    if s.footage.rows.get(i).is_some_and(|e| e.score_key == score) {
                        w.focus(&s.focus, cx);
                        s.select_footage(i, cx)
                    }
                }))
                .test_support(),
        )
    }
}
