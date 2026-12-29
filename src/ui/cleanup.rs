use super::*;
use crate::{
    lazer::cleanup::{Filter, Protection},
    studio::Confirm,
};
use gpui_kit::component::switch::Switch;
use std::ops::Range;

const MODES_OPTIONS: &[&str] = &["全部", "osu!", "taiko", "catch", "mania"];
const STATUS: &[&str] = &["全部", "排名", "Loved", "其他"];
const PLAYED: &[&str] = &["不限", "未玩过", "30 天前", "90 天前"];
const DURATION: &[&str] = &["不限", "< 1:00", "< 1:30", "< 2:00"];
const SIZES: &[&str] = &["不限", "5", "10", "20", "50"];
const MEDIA: &[&str] = &["不限", "含视频", "无视频", "含 .osb"];
const ADDED: &[&str] = &["不限", "7 天内", "30 天内", "90 天前", "1 年前"];
const COUNTS: &[&str] = &["不限", "1", "2–3", "4–6", "7+"];
const TEMPOS: &[&str] = &["不限", "<120", "120–179", "180–219", "≥220"];
const KEYS: &[&str] = &["不限", "4K", "5K", "6K", "7K"];

fn active_filters(f: &Filter) -> String {
    let filters = [
        ("模式", MODES_OPTIONS, f.mode.map_or(0, |v| v as usize + 1)),
        ("状态", STATUS, f.status),
        ("游玩", PLAYED, f.history),
        ("时长", DURATION, f.length),
        ("占用 (MiB) ≥", SIZES, f.size),
        ("资源", MEDIA, f.media),
        ("入库", ADDED, f.added),
        ("难度数", COUNTS, f.count),
        ("BPM", TEMPOS, f.bpm),
        ("键数", KEYS, f.keys),
    ];
    filters
        .into_iter()
        .filter(|(_, _, i)| *i != 0)
        .map(|(title, labels, i)| format!("{title} {}", labels[i]))
        .collect::<Vec<_>>()
        .join("   ·   ")
}

fn choices(
    id: &'static str,
    title: &'static str,
    labels: &[&'static str],
    current: usize,
    set: fn(&mut Filter, usize),
    cx: &mut Context<Studio>,
) -> Div {
    col()
        .gap(px(6.))
        .flex_shrink_0()
        .child(strong(title, 12.5, MUTED))
        .child(
            row()
                .p(px(3.))
                .gap(px(2.))
                .bg(rgb(BG))
                .rounded(px(10.))
                .children(labels.iter().enumerate().map(|(i, &label)| {
                    let on = i == current;
                    button((id, i))
                        .flex_1()
                        .min_w_0()
                        .h(px(30.))
                        .text_size(px(12.))
                        .text_color(rgb(if on { ACCENT } else { MUTED }))
                        .child(motion::selection(on, SOFT))
                        .child(label)
                        .on_click(cx.listener(move |s, _, w, cx| {
                            w.focus(&s.focus, cx);
                            if !on {
                                set(&mut s.cleanup.filter, i);
                                s.cleanup.refilter();
                                if s.cleanup.filter.size != 0
                                    && s.cleanup
                                        .snapshot
                                        .as_ref()
                                        .is_some_and(|scan| !scan.measured)
                                {
                                    s.scan_library(cx);
                                }
                                cx.notify();
                            }
                        }))
                        .test_support()
                })),
        )
}

fn protect(
    id: &'static str,
    title: &'static str,
    on: bool,
    set: fn(&mut Filter, bool),
    cx: &mut Context<Studio>,
) -> Div {
    row()
        .h(px(31.))
        .flex_shrink_0()
        .child(text(title, 13., INK))
        .child(space())
        .child(
            Switch::new(id)
                .checked(on)
                .color(rgb(PINK))
                .accessibility_label(title)
                .on_change(cx.listener(move |s, v, w, cx| {
                    w.focus(&s.focus, cx);
                    set(&mut s.cleanup.filter, *v);
                    s.cleanup.refilter();
                    cx.notify();
                })),
        )
}

fn kept_by(rules: Protection) -> String {
    let mut labels = Vec::with_capacity(3);
    for (name, count) in [
        ("本机成绩", rules.scored),
        ("lazer 合集", rules.collected),
        ("osu!fun 收藏", rules.favorite),
    ] {
        if count > 0 {
            labels.push(format!("{name} {count} 套"));
        }
    }
    labels.join("  ·  ")
}

impl Studio {
    fn cleanup_filters(&self, pane: f32, cx: &mut Context<Self>) -> Div {
        let c = &self.cleanup;
        let f = &c.filter;
        let body = col()
            .id("cleanup-form")
            .size_full()
            .overflow_y_scroll()
            .lock_scroll_axis()
            .track_scroll(&c.form)
            .pr(px(18.))
            .pb(px(16.))
            .gap(px(14.))
            .child(
                col()
                    .p(px(13.))
                    .gap(px(9.))
                    .flex_shrink_0()
                    .bg(rgb(CARD))
                    .rounded(px(12.))
                    .child(
                        row()
                            .gap(px(4.))
                            .child(icon(I::Star, 15., GOLD))
                            .child(strong("全部难度", 12., INK))
                            .children(["低于", "高于"].into_iter().enumerate().map(|(i, label)| {
                                let on = f.above == (i == 1);
                                button(("star-direction", i))
                                    .px(px(7.))
                                    .h(px(28.))
                                    .text_size(px(12.))
                                    .text_color(rgb(if on { ACCENT } else { MUTED }))
                                    .child(motion::selection(on, SOFT))
                                    .child(label)
                                    .on_click(cx.listener(move |s, _, w, cx| {
                                        w.focus(&s.focus, cx);
                                        if !on {
                                            s.cleanup.filter.above = i == 1;
                                            s.cleanup.refilter();
                                            cx.notify();
                                        }
                                    }))
                                    .test_support()
                            }))
                            .child(space())
                            .child(div().w(px(66.)).child(Input::new(&c.limit)))
                            .child(strong("★", 14., GOLD)),
                    )
                    .child(
                        row().gap(px(5.)).children(
                            (if f.above {
                                ["5", "6", "7", "8", ""]
                            } else {
                                ["2", "3", "4", "5", ""]
                            })
                            .into_iter()
                            .enumerate()
                            .map(|(i, num)| {
                                let selected = if num.is_empty() {
                                    f.threshold.is_empty()
                                } else {
                                    f.threshold.parse::<f64>().ok() == num.parse::<f64>().ok()
                                };
                                button(("limit", i))
                                    .flex_1()
                                    .h(px(27.))
                                    .bg(rgb(BG))
                                    .text_size(px(12.))
                                    .child(motion::selection(selected, SOFT))
                                    .child(if num.is_empty() {
                                        "不限".into()
                                    } else {
                                        format!("{num}★")
                                    })
                                    .on_click(cx.listener(move |s, _, w, cx| {
                                        w.focus(&s.focus, cx);
                                        s.cleanup.limit.update(cx, |v, cx| v.set_value(num, w, cx));
                                        s.cleanup.filter.threshold = num.into();
                                        s.cleanup.refilter();
                                        cx.notify();
                                    }))
                                    .test_support()
                            }),
                        ),
                    )
                    .child(text(
                        if f.above {
                            "每个难度均须高于阈值，包含隐藏难度。"
                        } else {
                            "每个难度均须低于阈值，包含隐藏难度。"
                        },
                        12.,
                        MUTED,
                    )),
            )
            .when(!c.advanced, |body| {
                body.child(choices(
                    "clean-mode",
                    "模式 · 指定模式时保留混合谱面集",
                    MODES_OPTIONS,
                    f.mode.map_or(0, |m| m as usize + 1),
                    |f, i| {
                        f.mode = i.checked_sub(1).map(|v| v as u8);
                        if f.mode != Some(3) {
                            f.keys = 0;
                        }
                    },
                    cx,
                ))
                .child(choices(
                    "clean-status",
                    "谱面状态",
                    STATUS,
                    f.status,
                    |f, i| f.status = i,
                    cx,
                ))
                .child(choices(
                    "clean-play",
                    "上次游玩",
                    PLAYED,
                    f.history,
                    |f, i| f.history = i,
                    cx,
                ))
                .child(choices(
                    "clean-length",
                    "最长难度时长",
                    DURATION,
                    f.length,
                    |f, i| f.length = i,
                    cx,
                ))
            })
            .when(c.advanced, |body| {
                body.child(choices(
                    "clean-size",
                    "单套占用下限 (MiB)",
                    SIZES,
                    f.size,
                    |f, i| f.size = i,
                    cx,
                ))
                .child(choices(
                    "clean-media",
                    "资源文件 · .osb 为外置故事板",
                    MEDIA,
                    f.media,
                    |f, i| f.media = i,
                    cx,
                ))
                .child(choices(
                    "clean-age",
                    "加入本机曲库",
                    ADDED,
                    f.added,
                    |f, i| f.added = i,
                    cx,
                ))
                .child(choices(
                    "clean-count",
                    "难度数量",
                    COUNTS,
                    f.count,
                    |f, i| f.count = i,
                    cx,
                ))
                .child(choices(
                    "clean-bpm",
                    "整套最高 BPM",
                    TEMPOS,
                    f.bpm,
                    |f, i| f.bpm = i,
                    cx,
                ))
                .child(choices(
                    "clean-keys",
                    "mania · 整套同键数",
                    KEYS,
                    f.keys,
                    |f, i| {
                        f.keys = i;
                        if i > 0 {
                            f.mode = Some(3);
                        }
                    },
                    cx,
                ))
                .child(
                    text(
                        "占用包含共享文件，实际释放量可能更少。缺少资源的谱面不参与大小筛选。",
                        12.,
                        MUTED,
                    )
                    .flex_shrink_0(),
                )
            })
            .child(rule())
            .child(
                caption(I::ShieldCheck, "自动保留")
                    .id("protection-title")
                    .test_support(),
            )
            .child(
                col()
                    .gap(px(4.))
                    .flex_shrink_0()
                    .child(protect(
                        "keep-scores",
                        "有本机成绩",
                        f.keep_scores,
                        |f, on| f.keep_scores = on,
                        cx,
                    ))
                    .child(protect(
                        "keep-collections",
                        "在 lazer 合集中",
                        f.keep_collections,
                        |f, on| f.keep_collections = on,
                        cx,
                    ))
                    .child(protect(
                        "keep-favorites",
                        "已在 osu!fun 收藏",
                        f.keep_favorites,
                        |f, on| f.keep_favorites = on,
                        cx,
                    )),
            )
            .child(
                text(
                    "系统保护、本地编辑、仅本机或星级不完整的谱面集始终跳过。",
                    12.,
                    MUTED,
                )
                .flex_shrink_0(),
            );
        col()
            .w(px(pane))
            .min_h_0()
            .flex_shrink_0()
            .bg(rgb(PANEL))
            .border_l_1()
            .border_color(rgb(LINE))
            .pl(px(18.))
            .pr(px(5.))
            .child(
                row()
                    .h(px(65.))
                    .flex_shrink_0()
                    .pr(px(13.))
                    .child(caption(I::SlidersHorizontal, "筛选条件"))
                    .child(space())
                    .child(
                        button("clean-reset")
                            .px(px(10.))
                            .text_color(rgb(MUTED))
                            .child("重置")
                            .on_click(cx.listener(|s, _, w, cx| {
                                w.focus(&s.focus, cx);
                                s.cleanup.reset(w, cx);
                                cx.notify()
                            }))
                            .test_support(),
                    ),
            )
            .child(
                row()
                    .gap(px(3.))
                    .mr(px(13.))
                    .mb(px(14.))
                    .p(px(3.))
                    .rounded(px(10.))
                    .bg(rgb(BG))
                    .flex_shrink_0()
                    .children(
                        [
                            ("常用", f.standard_count()),
                            ("更多筛选", f.advanced_count()),
                        ]
                        .into_iter()
                        .enumerate()
                        .map(|(i, (title, count))| {
                            let on = c.advanced == (i == 1);
                            button(("filter-group", i))
                                .h(px(32.))
                                .flex_1()
                                .text_color(rgb(if on { ACCENT } else { MUTED }))
                                .child(motion::selection(on, SOFT))
                                .child(title)
                                .when(count > 0, |b| {
                                    b.child(
                                        strong(count.to_string(), 11., ACCENT)
                                            .px(px(4.))
                                            .rounded(px(6.))
                                            .bg(rgb(CARD)),
                                    )
                                })
                                .on_click(cx.listener(move |s, _, w, cx| {
                                    w.focus(&s.focus, cx);
                                    if !on {
                                        s.cleanup.advanced = i == 1;
                                        s.cleanup.form = ScrollHandle::new();
                                        cx.notify();
                                    }
                                }))
                                .test_support()
                        }),
                    ),
            )
            .child(self.scroll_frame("cleanup-options-scroll", &c.form, body))
    }

    fn cleanup_row(&self, index: usize, wide: bool, cx: &mut Context<Self>) -> Div {
        let c = &self.cleanup;
        let e = &c.snapshot.as_ref().unwrap().entries[index];
        let on = c.selected.contains(&index);
        let sr = if c.filter.above { e.lowest } else { e.stars };
        let color = stars(sr as f32);
        let mode = if e.modes.count_ones() == 1 {
            MODES[e.modes.trailing_zeros() as usize]
        } else {
            "混合"
        };
        let status = match e.status {
            1 => "Ranked",
            2 => "Approved",
            3 => "Qualified",
            4 => "Loved",
            -2 => "搁置",
            -1 => "WIP",
            0 => "待定",
            _ => "未知",
        };
        let played = e
            .played
            .and_then(|v| chrono::DateTime::from_timestamp(v, 0))
            .map(|dt| dt.format("%Y-%m-%d").to_string())
            .unwrap_or_else(|| {
                if e.scored {
                    "有成绩".into()
                } else {
                    "未玩过".into()
                }
            });
        let mut flags = Vec::new();
        if e.scored {
            flags.push("成绩")
        }
        if e.collected {
            flags.push("合集")
        }
        if c.favorites.contains(&e.sid) {
            flags.push("收藏")
        }
        let mut facts = Vec::new();
        if let Some(size) = e.bytes {
            facts.push(format!("{:.1} MiB", size as f64 / 1048576.));
        }
        if e.video {
            facts.push("视频".to_string());
        }
        if e.storyboard {
            facts.push("故事板".to_string());
        }
        if let Some(bpm) = e.bpm {
            facts.push(format!("{bpm:.0} BPM"));
        }
        if e.added > 0
            && let Some(d) = chrono::DateTime::from_timestamp(e.added, 0)
        {
            facts.push(format!(
                "入库 {}",
                d.with_timezone(&chrono::Local).format("%Y-%m-%d")
            ));
        }
        let facts = facts.join("  ·  ");
        let tooltip = format!(
            "{} • {}  [{}]\n{} 个难度 · {:.4}–{:.4}★ · {} · {}\n上次游玩  {}\n{}",
            e.artist, e.title, e.mapper, e.count, e.lowest, e.stars, status, mode, played, facts
        );
        let label = if wide {
            format!("{}   ·   {}   ·   #{}", e.artist, e.mapper, e.sid)
        } else {
            format!("{status} · {played} · {} · #{}", e.artist, e.sid)
        };
        let star_text = match c.filter.limit() {
            Ok(Some(limit)) if c.filter.above && (sr * 100.).round() / 100. <= limit => {
                format!(">{limit}")
            }
            Ok(Some(limit)) if !c.filter.above && (sr * 100.).round() / 100. >= limit => {
                format!("<{limit}")
            }
            _ => format!("{sr:.2}"),
        };
        let badge = if e.keys > 0 {
            format!("{}K   ·   {} 个难度", e.keys, e.count)
        } else {
            format!("{}   ·   {} 个难度", mode, e.count)
        };
        let length = timer((e.length / 1000.) as u32);
        let id = e.id.clone();
        div().h(px(84.)).px(px(18.)).child(
            row()
                .id(("cleanup-item", index))
                .cursor_pointer()
                .h(px(76.))
                .px(px(14.))
                .gap(px(12.))
                .rounded(px(12.))
                .border_1()
                .border_color(rgb(if on { PINK } else { LINE }))
                .bg(rgb(if on { SOFT } else { CARD }))
                .when(!on, |b| b.hover(|h| h.bg(rgb(RAISED))))
                .child(
                    div()
                        .size(px(19.))
                        .flex_shrink_0()
                        .rounded(px(5.))
                        .border_1()
                        .border_color(rgb(if on { PINK } else { FAINT }))
                        .when(on, |d| d.bg(rgb(PINK)).child(icon(I::Check, 16., BG))),
                )
                .child(
                    col()
                        .flex_1()
                        .min_w_0()
                        .gap(px(4.))
                        .child(
                            row()
                                .gap(px(6.))
                                .child(strong(e.title.clone(), 15., INK).truncate())
                                .when(!flags.is_empty(), |r| {
                                    r.child(text(flags.join(" · "), 11., GOLD).flex_shrink_0())
                                }),
                        )
                        .child(text(label, 12., MUTED).truncate())
                        .when(!facts.is_empty(), |el| {
                            el.child(
                                text(
                                    facts,
                                    11.5,
                                    if c.filter.advanced_count() > 0 {
                                        MINT
                                    } else {
                                        MUTED
                                    },
                                )
                                .truncate(),
                            )
                        }),
                )
                .when(wide, |r| {
                    r.child(
                        col()
                            .w(px(89.))
                            .gap(px(4.))
                            .child(text(status, 12.5, MINT))
                            .child(text(played, 12., MUTED)),
                    )
                })
                .child(
                    col()
                        .w(px(113.))
                        .gap(px(4.))
                        .items_end()
                        .child(text(badge, 12., INK))
                        .child(text(length, 12., MUTED)),
                )
                .child(
                    col()
                        .w(px(62.))
                        .items_end()
                        .gap(px(3.))
                        .child(
                            row()
                                .gap(px(4.))
                                .child(icon(I::Star, 13., color))
                                .child(strong(star_text, 15., color).truncate()),
                        )
                        .child(text(
                            if c.filter.above {
                                "最低星"
                            } else {
                                "最高星"
                            },
                            11.,
                            FAINT,
                        )),
                )
                .tooltip(move |w, cx| Tooltip::new(tooltip.clone()).build(w, cx))
                .on_click(cx.listener(move |s, _, w, cx| {
                    w.focus(&s.focus, cx);
                    let c = &mut s.cleanup;
                    if c.snapshot
                        .as_ref()
                        .and_then(|v| v.entries.get(index))
                        .is_some_and(|e| e.id == id)
                        && c.rows.contains(&index)
                    {
                        if !c.selected.remove(&index) {
                            c.selected.insert(index);
                        }
                        cx.notify();
                    }
                }))
                .test_support(),
        )
    }
}

impl Studio {
    pub(super) fn cleanup_page(&self, pane: f32, width: f32, cx: &mut Context<Self>) -> Div {
        let c = &self.cleanup;
        let count = c.selected.len();
        let all = count == c.rows.len() && count != 0;
        let mut list = col().flex_1().min_w_0().min_h_0().child(
            row()
                .h(px(71.))
                .flex_shrink_0()
                .gap(px(10.))
                .px(px(20.))
                .child(strong("曲库清理", 21., INK))
                .when_some(c.snapshot.as_ref(), |r, s| {
                    r.child(text(format!("本机 {} 套", s.total), 13., MUTED))
                })
                .child(space())
                .when(c.undo.is_some(), |r| {
                    r.child(
                        action("undo-maps", I::RotateCcw, "撤销上次", false)
                            .when(c.scanning, |b| b.opacity(0.5))
                            .on_click(cx.listener(|s, _, w, cx| {
                                w.focus(&s.focus, cx);
                                if !s.cleanup.scanning {
                                    s.confirm(Confirm::UndoMaps, cx)
                                }
                            }))
                            .test_support(),
                    )
                })
                .child(
                    action("rescan-library", I::RefreshCw, "重新扫描", false)
                        .when(c.scanning, |b| b.opacity(0.5))
                        .on_click(cx.listener(|s, _, w, cx| {
                            w.focus(&s.focus, cx);
                            s.scan_library(cx)
                        }))
                        .test_support(),
                ),
        );
        if let Some(scan) = &c.snapshot {
            let ignored = scan.total.saturating_sub(scan.entries.len());
            list = list.child(
                row()
                    .gap(px(8.))
                    .mx(px(20.))
                    .mb(px(13.))
                    .flex_shrink_0()
                    .child(strong(format!("可选 {} 套", c.rows.len()), 14., ACCENT))
                    .when(c.protected.total > 0, |r| {
                        let reasons = kept_by(c.protected);
                        r.child(
                            button("protected-sets")
                                .h(px(24.))
                                .px(px(6.))
                                .gap(px(4.))
                                .bg(rgb(CARD))
                                .child(icon(I::ShieldCheck, 13., MINT))
                                .child(text(format!("保留 {} 套", c.protected.total), 12., MINT))
                                .tooltip(move |w, cx| {
                                    Tooltip::new(format!("{reasons}\n点击查看自动保留规则"))
                                        .build(w, cx)
                                })
                                .on_click(cx.listener(|s, _, w, cx| {
                                    w.focus(&s.focus, cx);
                                    s.cleanup.form.scroll_to_bottom();
                                    cx.notify();
                                }))
                                .test_support(),
                        )
                    })
                    .when(ignored > 0, |r| {
                        r.child(text(format!("跳过 {ignored} 套"), 12., MUTED))
                    })
                    .child(space())
                    .child(text(
                        if c.filter.size > 0 {
                            "占用 ↓"
                        } else if c.filter.above {
                            "最低星 ↓"
                        } else {
                            "最高星 ↑"
                        },
                        12.,
                        FAINT,
                    )),
            );
        }
        let summary = active_filters(&c.filter);
        if !summary.is_empty() {
            list = list.child(
                row()
                    .mx(px(20.))
                    .gap(px(6.))
                    .mb(px(10.))
                    .flex_shrink_0()
                    .child(icon(I::SlidersHorizontal, 13., FAINT))
                    .child(
                        text(summary.clone(), 12., MUTED)
                            .truncate()
                            .flex_1()
                            .min_w_0()
                            .id("filter-summary")
                            .tooltip(move |w, cx| Tooltip::new(summary.clone()).build(w, cx))
                            .test_support(),
                    ),
            );
        }
        if c.scanning {
            list = list.child(
                loading(if c.measuring {
                    "正在统计每套谱面的资源占用…"
                } else {
                    "正在读取本机曲库副本…"
                })
                .flex_1(),
            );
        } else if let Some(error) = &c.error {
            list = list.child(
                empty(I::CircleAlert, "暂时无法完成操作", error)
                    .flex_1()
                    .child(
                        action("library-path", I::Settings, "检查 lazer 配置", false).on_click(
                            cx.listener(|s, _, _, cx| {
                                s.settings_page(crate::studio::Section::Lazer, cx)
                            }),
                        ),
                    ),
            );
        } else if let Err(e) = c.filter.limit() {
            list = list.child(empty(I::SlidersHorizontal, "调整筛选条件", &e.to_string()).flex_1());
        } else if c.rows.is_empty() && c.protected.total > 0 {
            let overlap = c.protected.scored + c.protected.collected + c.protected.favorite
                > c.protected.total;
            list = list.child(
                empty(
                    I::ShieldCheck,
                    &format!("符合条件的 {} 套谱面均已保留", c.protected.total),
                    &kept_by(c.protected),
                )
                .flex_1()
                .when(overlap, |el| {
                    el.child(text("同一套谱面可能符合多项保留规则。", 12., FAINT))
                })
                .child(
                    action("view-protection", I::ShieldCheck, "查看保留规则", false)
                        .on_click(cx.listener(|s, _, w, cx| {
                            w.focus(&s.focus, cx);
                            s.cleanup.form.scroll_to_bottom();
                            cx.notify();
                        }))
                        .test_support(),
                ),
            );
        } else if c.rows.is_empty() {
            list = list.child(
                empty(
                    I::ShieldCheck,
                    "没有匹配的谱面集",
                    if c.filter.query.is_empty() {
                        "每个难度都需要满足星级条件。试试调整右侧筛选。"
                    } else {
                        "清空关键词后会保留右侧的筛选条件。"
                    },
                )
                .flex_1()
                .when(!c.filter.query.is_empty(), |el| {
                    el.child(
                        action("cleanup-clear-search", I::X, "清空搜索", false)
                            .on_click(cx.listener(|s, _, w, cx| {
                                s.cleanup
                                    .search
                                    .update(cx, |input, cx| input.set_value("", w, cx));
                                s.cleanup.filter.query.clear();
                                s.cleanup.refilter();
                                w.focus(&s.focus, cx);
                                cx.notify();
                            }))
                            .test_support(),
                    )
                }),
            );
        } else {
            let wide = width - pane >= 710.;
            list = list.child(
                self.scroll_frame(
                    "clean-results-bar",
                    &c.list,
                    uniform_list(
                        "clean-results",
                        c.rows.len(),
                        cx.processor(move |s, range: Range<usize>, _, cx| {
                            range
                                .filter_map(|i| {
                                    s.cleanup
                                        .rows
                                        .get(i)
                                        .map(|&index| s.cleanup_row(index, wide, cx))
                                })
                                .collect()
                        }),
                    )
                    .track_scroll(&c.list)
                    .size_full(),
                ),
            );
        }
        let disabled = c.scanning || c.error.is_some() || c.rows.is_empty();
        let footer = col()
            .flex_shrink_0()
            .px(px(20.))
            .py(px(12.))
            .gap(px(8.))
            .bg(rgb(PANEL))
            .border_t_1()
            .border_color(rgb(LINE))
            .child(
                row()
                    .gap(px(9.))
                    .child(
                        button("select-all-maps")
                            .px(px(12.))
                            .bg(rgb(CARD))
                            .when(disabled, |b| b.opacity(0.5))
                            .child(if all {
                                "取消全选"
                            } else {
                                "全选匹配项"
                            })
                            .on_click(cx.listener(move |s, _, w, cx| {
                                w.focus(&s.focus, cx);
                                if !disabled {
                                    s.cleanup.select_all();
                                    cx.notify();
                                }
                            }))
                            .test_support(),
                    )
                    .child(text(format!("已选 {count} 套"), 13., MUTED))
                    .child(space())
                    .child(
                        action("delete-maps", I::Trash, "删除所选", true)
                            .when(disabled || count == 0, |b| b.opacity(0.45))
                            .on_click(cx.listener(move |s, _, w, cx| {
                                w.focus(&s.focus, cx);
                                if !disabled && !s.cleanup.selected.is_empty() {
                                    s.confirm(Confirm::RemoveMaps, cx)
                                }
                            }))
                            .test_support(),
                    ),
            )
            .child(text(
                "操作前请退出游戏。仅本次运行内可撤销最近一批，启动 lazer 后失效。",
                12.,
                MUTED,
            ));
        row()
            .flex_1()
            .min_h_0()
            .items_stretch()
            .child(list.child(footer))
            .child(self.cleanup_filters(pane, cx))
    }
}
