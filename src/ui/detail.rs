use super::library::mode_icon;
use super::*;
use crate::api::Difficulty;
use crate::download::import::ImportState;
use crate::preview::Mods;

fn metric(i: I, value: String, name: &'static str) -> Div {
    col()
        .flex_1()
        .items_center()
        .gap(px(3.))
        .child(
            row()
                .gap(px(5.))
                .child(icon(i, 14., FAINT))
                .child(text(name, 12., MUTED)),
        )
        .child(strong(value, 17., INK))
}

pub(super) fn stats(diff: &Difficulty, bpm: f32) -> Div {
    let star = stars(diff.star);
    col()
        .gap(px(13.))
        .flex_shrink_0()
        .child(
            row()
                .child(metric(I::Clock, timer(diff.length), "时长"))
                .child(divider())
                .child(metric(I::Activity, format!("{bpm:.0}"), "BPM"))
                .child(divider())
                .child(metric(
                    I::Zap,
                    if diff.maxcombo == 0 {
                        "—".into()
                    } else {
                        format!("{}×", diff.maxcombo)
                    },
                    "连击",
                )),
        )
        .child(
            row().gap(px(13.)).children(
                [
                    ("CS", diff.cs),
                    ("AR", diff.ar),
                    ("OD", diff.od),
                    ("HP", diff.hp),
                ]
                .into_iter()
                .map(|(name, val)| {
                    col()
                        .flex_1()
                        .min_w_0()
                        .gap(px(6.))
                        .child(
                            row()
                                .justify_between()
                                .child(text(name, 12., MUTED))
                                .child(strong(format!("{val:.1}"), 12., INK)),
                        )
                        .child(
                            div()
                                .w_full()
                                .h(px(4.))
                                .rounded_full()
                                .bg(rgb(RAISED))
                                .child(motion::fill_bar(name, val / 10., star)),
                        )
                }),
            ),
        )
}

impl Studio {
    fn hero(&self, map: &Set, height: f32, cx: &mut Context<Self>) -> Div {
        let url = map.link();
        let sid = map.sid;
        let label = self
            .inspector()
            .detail
            .as_ref()
            .map(|d| d.source.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("");
        div()
            .h(px(height))
            .relative()
            .flex_shrink_0()
            .overflow_hidden()
            .child(self.cover(sid, SizeClass::Detail, true, 0., 0.))
            .child(div().absolute().inset_0().bg(linear_gradient(
                180.,
                linear_color_stop(rgba(0x18192118), 0.),
                linear_color_stop(rgb(PANEL), 0.97),
            )))
            .child(
                row()
                    .absolute()
                    .top(px(16.))
                    .left(px(18.))
                    .right(px(18.))
                    .child(status(map))
                    .child(space())
                    .when(!self.selecting, |r| {
                        r.child(self.sample_button(map, false, cx).mr(px(7.)).test_support())
                    })
                    .child(
                        tool("open-in-game", I::Gamepad2, "在游戏中打开谱面集")
                            .size(px(27.))
                            .mr(px(7.))
                            .bg(rgba(0x0a0b14ba))
                            .on_click(move |_, _, cx| cx.open_url(&format!("osu://s/{sid}"))),
                    )
                    .child(
                        button("web")
                            .bg(rgba(0x0a0b14ba))
                            .h(px(27.))
                            .px(px(9.))
                            .gap(px(6.))
                            .child(strong(format!("#{sid}"), 11.5, INK))
                            .child(icon(I::ExternalLink, 12., INK))
                            .tooltip(|w, cx| Tooltip::new("在 osu! 官网打开").build(w, cx))
                            .on_click(move |_, _, cx| cx.open_url(&url)),
                    ),
            )
            .child(
                col()
                    .absolute()
                    .bottom(px(3.))
                    .left(px(20.))
                    .right(px(20.))
                    .gap(px(2.))
                    .child(
                        strong(map.title.clone(), 23., INK)
                            .font_weight(FontWeight::BOLD)
                            .truncate()
                            .id("full-title")
                            .tooltip({
                                let title = map.title.clone();
                                move |w, cx| Tooltip::new(title.clone()).build(w, cx)
                            }),
                    )
                    .child(
                        row()
                            .gap(px(8.))
                            .child(
                                text(map.artist.clone(), 14., INK)
                                    .min_w_0()
                                    .flex_1()
                                    .truncate(),
                            )
                            .when(self.bulk.is_installed(sid), |r| {
                                r.child(installed_badge("detail-installed", sid))
                            }),
                    )
                    .child(
                        row()
                            .gap(px(6.))
                            .mt(px(5.))
                            .child(icon(I::PenTool, 13., MUTED))
                            .child(text(map.creator.clone(), 12.5, MUTED).truncate())
                            .when(!label.is_empty(), |el| {
                                el.child(
                                    text(format!(" · {label}"), 12., FAINT).flex_1().truncate(),
                                )
                            }),
                    ),
            )
    }

    fn main_actions(&self, map: &Set, cx: &mut Context<Self>) -> Div {
        let m = map.clone();
        let favorite = map.clone();
        let fav = self.is_favorite(map.sid);
        let link = map.link();
        let job = self.library.current_job(map.sid);
        let done = job.is_some_and(|j| j.status == Status::Done);
        let installed = self.bulk.is_installed(map.sid);
        let can_preview = self.diff().is_some();
        let primary_preview = can_preview && (installed || done);
        let (label, show_queue) = if job.is_some_and(|j| j.import == ImportState::InLibrary) {
            ("记录", true)
        } else if done {
            ("已下载", true)
        } else if job.is_some_and(|j| j.active()) {
            ("队列中", true)
        } else if installed {
            ("下载包", false)
        } else {
            ("下载", false)
        };
        let foreground = if primary_preview { INK } else { 0x280f1e };
        let hover = if primary_preview { HOVER } else { ACCENT };
        let dl = button_base("download")
            .flex_1()
            .h(px(42.))
            .rounded_r_none()
            .bg(rgb(if primary_preview { RAISED } else { PINK }))
            .text_color(rgb(foreground))
            .hover(move |s| s.bg(rgb(hover)))
            .child(Icon::new(if done { I::Check } else { I::Download }).size(px(16.)))
            .tooltip(move |w, cx| {
                Tooltip::new(if show_queue {
                    "查看下载记录"
                } else if installed {
                    "曲库已有此图，另存一份谱面包到下载目录"
                } else {
                    "下载当前规格的谱面包"
                })
                .build(w, cx)
            })
            .child(label)
            .on_click(cx.listener(move |s, _, w, cx| {
                w.focus(&s.focus, cx);
                if !show_queue {
                    s.enqueue(vec![m.clone()], cx)
                } else {
                    s.navigate(Tab::Downloads, cx)
                }
            }));
        let kind = button_base("kind")
            .h(px(42.))
            .w(px(31.))
            .rounded_l_none()
            .bg(if primary_preview {
                rgb(CARD)
            } else {
                rgb(PINK).opacity(0.91)
            })
            .child(icon(I::ChevronDown, 15., foreground))
            .hover(move |s| s.bg(rgb(hover)))
            .tooltip(|w, cx| Tooltip::new("选择下载版本").build(w, cx))
            .on_click(cx.listener(|s, _, _, cx| {
                s.show_options = !s.show_options;
                cx.notify();
            }));
        col()
            .gap(px(9.))
            .flex_shrink_0()
            .child(
                row()
                    .gap(px(8.))
                    .child(
                        action("preview", I::Play, "预览", primary_preview)
                            .h(px(42.))
                            .flex_1()
                            .px(px(6.))
                            .when(!primary_preview, |b| {
                                b.bg(rgb(SOFT)).text_color(rgb(ACCENT))
                            })
                            .when(!can_preview, |b| b.opacity(0.48).cursor_default())
                            .on_click(cx.listener(|s, _, w, cx| {
                                w.focus(&s.focus, cx);
                                s.open_preview(cx)
                            })),
                    )
                    .child(row().flex_1().min_w(px(104.)).child(dl).child(kind))
                    .child(
                        tool("heart", I::Heart, if fav { "移出收藏" } else { "加入收藏" })
                            .size(px(40.))
                            .bg(rgb(if fav { SOFT } else { RAISED }))
                            .when(fav, |b| b.text_color(rgb(PINK)))
                            .on_click(
                                cx.listener(move |s, _, _, cx| s.favorite(favorite.clone(), cx)),
                            ),
                    )
                    .child(
                        tool("share", I::Share2, "复制谱面集链接")
                            .size(px(40.))
                            .bg(rgb(RAISED))
                            .on_click(cx.listener(move |s, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(link.clone()));
                                s.message("已复制 osu! 谱面集链接", cx);
                            })),
                    ),
            )
            .when(self.music.clip == Some(map.sid), |el| {
                el.child(motion::enter(
                    "sample-controls",
                    self.sample_controls(cx),
                    -4.,
                    0,
                ))
            })
            .when(self.show_options, |el| {
                el.child(motion::enter("package-picker", self.packages(cx), -6., 0))
            })
    }

    pub(super) fn star_badge(&self, index: usize, diff: &Difficulty, compare: bool) -> Div {
        let mut badge = row()
            .gap(px(4.))
            .px(px(7.))
            .h(px(23.))
            .flex_shrink_0()
            .rounded(px(6.))
            .bg(rgba(0x0a0b1580));
        let mut value = diff.star;
        let mut estimated = false;
        if self.preview.is_open() {
            let results = self.preview.ratings(self.preview.mods());
            if let Some(rating) = results.and_then(|v| v.get(index)).copied().flatten() {
                value = rating.value;
                estimated = rating.estimated;
                if compare && self.preview.mods() != Mods::default() {
                    badge = badge
                        .child(text(format!("{:.2}", rating.base), 12., MUTED))
                        .child(icon(I::ArrowRight, 13., MUTED));
                }
            } else {
                let pending = results.is_none()
                    && !matches!(self.preview.state(), crate::studio::PreviewState::Failed(_));
                let label = match (pending, compare) {
                    (true, true) => "计算中…",
                    (false, true) => "星级不可用",
                    (true, false) => "…",
                    (false, false) => "—",
                };
                return badge
                    .child(icon(I::Star, 12., FAINT))
                    .child(text(label, 12., MUTED));
            }
        }
        let hex = stars(value);
        let prefix = if estimated { "≈" } else { "" };
        badge
            .child(icon(I::Star, 12., hex))
            .child(strong(format!("{prefix}{value:.2}"), 12., hex))
    }

    pub(super) fn difficulties(&self, cx: &mut Context<Self>) -> Div {
        let Some(detail) = &self.inspector().detail else {
            return div();
        };
        let passes = &self.inspector().passes;
        let checked = detail
            .bid_data
            .iter()
            .filter(|d| passes.as_ref().is_some_and(|p| p.contains(&d.bid)))
            .count();
        let loading = self.inspector().passes_pending.is_some();
        let entries = detail.bid_data.iter().enumerate().map(|(index, diff)| {
            let on = index == self.inspector().difficulty;
            let tooltip = format!(
                "{} · {}  |  圆圈 {}  滑条 {}  转盘 {}",
                diff.mode_name(),
                diff.version,
                diff.circles,
                diff.sliders,
                diff.spinners
            );
            row()
                .id(("difficulty", index))
                .gap(px(9.))
                .h(px(43.))
                .px(px(10.))
                .flex_shrink_0()
                .border_1()
                .border_color(if on {
                    rgb(PINK).opacity(0.38)
                } else {
                    transparent_black().into()
                })
                .bg(rgb(CARD))
                .child(motion::selection(on, SOFT))
                .rounded(px(9.))
                .cursor_pointer()
                .when(!on, |el| el.hover(|s| s.bg(rgb(RAISED))))
                .child(icon(
                    mode_icon(diff.mode),
                    16.,
                    if on { ACCENT } else { MUTED },
                ))
                .child(
                    strong(diff.version.clone(), 13., if on { INK } else { 0xd0d1df })
                        .flex_1()
                        .truncate(),
                )
                .when(
                    passes.as_ref().is_some_and(|p| p.contains(&diff.bid)),
                    |r| r.child(icon(I::Check, 15., MINT)),
                )
                .child(fade(("stars", index), self.star_badge(index, diff, false)))
                .tooltip(move |w, cx| Tooltip::new(tooltip.clone()).build(w, cx))
                .on_click(cx.listener(move |s, _, w, cx| {
                    w.focus(&s.focus, cx);
                    if s.inspector().difficulty != index {
                        s.inspector_mut(s.tab).difficulty = index;

                        if s.preview.is_open() {
                            s.open_preview(cx)
                        }
                        cx.notify();
                    }
                }))
        });
        col()
            .flex_1()
            .min_h_0()
            .gap(px(11.))
            .child(
                row()
                    .gap(px(9.))
                    .child(strong("难度选择", 15., INK))
                    .child(
                        strong(detail.bid_data.len().to_string(), 12., MUTED)
                            .bg(rgb(RAISED))
                            .rounded(px(6.))
                            .px(px(7.)),
                    )
                    .child(space())
                    .when(!self.preview.is_open(), |r| {
                        let label:String = if loading {
                            "查询中…".into()
                        } else if passes.is_some() {
                            format!("已过 {checked}/{}", detail.bid_data.len())
                        } else {
                            "通过进度".into()
                        };
                        let color = if passes.is_some() { MINT } else { MUTED };
                        let button = button("check-passes")
                            .h(px(27.))
                            .px(px(8.))
                            .gap(px(4.))
                            .bg(rgb(CARD))
                            .child(icon(I::Check, 13., color))
                            .child(text(label, 12., color))
                            .tooltip(|w, cx| {
                                Tooltip::new("查询当前账号的官网通过记录，含减难 Mods，排除转换谱。再次点击可刷新。").build(w,cx)
                            })
                            .on_click(cx.listener(|s, _, _, cx| s.check_passes(cx)))
                            .test_support();
                        r.when(passes.is_some() && checked < detail.bid_data.len(), |r| {
                            r.child(
                                tool("next-unpassed", I::Play, "预览当前模式下星级最低的未通过难度")
                                    .size(px(26.))
                                    .on_click(cx.listener(|s, _, _, cx| s.next_unpassed(cx)))
                                    .test_support(),
                            )
                        })
                        .child(button)
                    })
                    .when(self.preview.is_open(), |r| r.child(text("预览星级", 12., FAINT))),
            )
            .child(
                self.scroll_frame(
                    "difficulty-bar",
                    &self.inspector().scroll,
                    col()
                        .id("diff-list")
                        .gap(px(6.))
                        .pb(px(16.))
                        .pr(px(15.))
                        .size_full()
                        .overflow_y_scroll()
                        .lock_scroll_axis()
                        .track_scroll(&self.inspector().scroll)
                        .children(entries)
                        .test_support(),
                )
                .mr(px(-15.)),
            )
    }

    pub(super) fn detail_pane(&self, width: f32, height: f32, cx: &mut Context<Self>) -> Div {
        let pane = col()
            .w(px(width))
            .flex_shrink_0()
            .bg(rgb(PANEL))
            .border_l_1()
            .border_color(rgb(LINE));
        let Some(map) = self.inspector().selected.as_ref() else {
            return pane.justify_center().child(empty(
                I::Disc3,
                "谱面详情",
                "选择一张谱面以查看难度和预览",
            ));
        };
        let compact = height < 730.;
        let gap = if compact { 11. } else { 18. };
        let mut main = col()
            .flex_1()
            .min_h_0()
            .px(px(19.))
            .gap(px(gap))
            .pt(px(gap))
            .child(self.main_actions(map, cx));
        if let Some(d) = self.diff() {
            main = main
                .child(stats(d, self.inspector().detail.as_ref().unwrap().bpm))
                .child(rule())
                .child(self.difficulties(cx));
        } else if let Some(error) = &self.inspector().detail_error {
            let m = map.clone();
            main = main.child(
                empty(I::CloudOff, "无法获取难度", error).flex_1().child(
                    action("detail-retry", I::RefreshCw, "重试", false)
                        .on_click(cx.listener(move |s, _, _, cx| s.select(m.clone(), cx))),
                ),
            );
        } else {
            main = main.child(loading("读取难度…").flex_1());
        }
        pane.child(fade(
            ("detail", map.sid as usize),
            col()
                .size_full()
                .child(self.hero(map, ((height - 58.) * 0.265).clamp(143., 244.), cx))
                .child(main),
        ))
    }
}
