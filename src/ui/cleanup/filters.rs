//! 每个筛选组的文字与选项共用顺序，修改条件后由 Cleanup 重新计算可选项。
use super::*;
use crate::lazer::cleanup::Filter;
use gpui_kit::component::switch::Switch;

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

pub(super) fn active_filters(f: &Filter) -> String {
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

impl Studio {
    pub(super) fn cleanup_filters(&self, pane: f32, cx: &mut Context<Self>) -> Div {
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
}
