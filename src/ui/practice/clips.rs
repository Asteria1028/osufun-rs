//! 仅为可见片段建立行和点击回调。确认按完整片段标识匹配，不以显示时取整的毫秒为准。
use super::*;
use crate::{lazer::practice::clips::Row, studio::practice::clips::Manager};

fn stamp(ms: f32) -> String {
    let ms = ms.round() as u32;
    format!("{}.{:03}", timer(ms / 1000), ms % 1000)
}

impl Studio {
    pub(super) fn manage_clips_button(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        button("practice-manage-clips")
            .h(px(28.))
            .px(px(9.))
            .bg(rgb(CARD))
            .child(icon(I::Heart, 14., ACCENT))
            .child(strong("练习片段", 12., INK))
            .tooltip(|w, cx| Tooltip::new("管理所有模式的收藏片段").build(w, cx))
            .on_click(cx.listener(|s, _, w, cx| {
                w.focus(&s.focus, cx);
                s.open_practice_clips(cx);
            }))
            .test_support()
    }

    pub(super) fn practice_clip_manager(
        &self,
        panel: &Manager,
        width: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let first_missing = panel.rows.partition_point(|r| r.chart.is_some());
        let missing = panel.rows.len() - first_missing;
        let header = row()
            .gap(px(10.))
            .flex_shrink_0()
            .child(
                action("practice-clips-back", I::ArrowLeft, "返回练习室", false)
                    .on_click(cx.listener(|s, _, _, cx| s.close_practice_clips(cx)))
                    .test_support(),
            )
            .child(divider())
            .child(icon(I::Heart, 21., PINK))
            .child(strong("练习片段", 19., INK))
            .child(tag(
                format!("共 {} 段", self.library.clips.all().len()),
                MINT,
            ))
            .child(space())
            .when(missing > 0 && !panel.offline, |r| {
                r.child(
                    button("practice-clips-unmatched")
                        .px(px(10.))
                        .h(px(30.))
                        .child(strong(format!("本库未匹配 {missing} 段"), 12., GOLD))
                        .child(icon(I::ChevronDown, 14., GOLD))
                        .on_click(cx.listener(|s, _, _, cx| {
                            if let Some(p) = &s.practice.clips {
                                let index = p.rows.partition_point(|row| row.chart.is_some());
                                if index < p.rows.len() {
                                    p.scroll.scroll_to_item(index, ScrollStrategy::Top);
                                    cx.notify();
                                }
                            }
                        }))
                        .test_support(),
                )
            });
        let page = col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .px(px(if width < 1020. { 15. } else { 22. }))
            .py(px(15.))
            .gap(px(10.))
            .child(header)
            .when(panel.offline && !panel.rows.is_empty(), |r| {
                r.child(text("暂时无法匹配曲库，仍可管理收藏。", 12., GOLD))
            });
        if panel.loading {
            return page.child(loading("正在匹配本机谱面…"));
        }
        if panel.rows.is_empty() {
            return page.child(
                empty(
                    I::Heart,
                    "还没有练习片段",
                    "打开回放，设置循环起点和终点，再点收藏。",
                )
                .flex_1()
                .when(self.practice.db.is_some() && !self.practice.canceled, |v| {
                    v.child(
                        action("practice-find-replays", I::Film, "查看有回放的成绩", true)
                            .on_click(
                                cx.listener(|s, _, w, cx| s.find_practice_replays(None, w, cx)),
                            )
                            .test_support(),
                    )
                }),
            );
        }
        let list = uniform_list(
            "practice-clip-list",
            panel.rows.len(),
            cx.processor(|s, range: Range<usize>, _, cx| {
                let Some(p) = &s.practice.clips else {
                    return Vec::new();
                };
                range
                    .filter_map(|i| p.rows.get(i).map(|item| clip_row(p, item, i, cx)))
                    .collect()
            }),
        )
        .track_scroll(&panel.scroll)
        .size_full();
        page.child(
            self.scroll_frame("practice-clips-scroll", &panel.scroll, list)
                .flex_1()
                .min_h_0(),
        )
    }
}

fn clip_row(panel: &Manager, item: &Row, i: usize, cx: &Context<Studio>) -> AnyElement {
    let clip = item.clip;
    let mode = clip.chart.mode();
    let hash = clip.chart.hash_hex();
    let id = format!("{}…{}", &hash[..8], &hash[58..]);
    let (title, detail) = if let Some(chart) = &item.chart {
        let rating = if mode == chart.mode {
            "★"
        } else {
            "转谱 · 原谱 ★"
        };
        (
            if chart.title.is_empty() {
                format!("谱面 {id}")
            } else {
                chart.title.clone()
            },
            format!(
                "{rating}{:.2}   ·   {}   ·   {}",
                chart.stars, chart.version, chart.artist
            ),
        )
    } else {
        let label = if panel.offline {
            "曲库不可用"
        } else {
            "当前曲库未匹配"
        };
        (format!("谱面 {id}"), label.into())
    };
    let confirming = panel.confirm == Some(clip);
    let hint = format!("{title}\n{detail}\n版本 {id}");
    let line = row()
        .size_full()
        .gap(px(13.))
        .px(px(14.))
        .rounded(px(11.))
        .bg(rgb(if confirming { SOFT } else { PANEL }))
        .child(
            div()
                .w(px(63.))
                .flex_shrink_0()
                .child(tag(MODES[mode as usize], ACCENT)),
        )
        .child(
            col()
                .id(("practice-clip-label", i))
                .flex_1()
                .min_w_0()
                .gap(px(3.))
                .child(strong(title, 14., INK).truncate())
                .child(text(detail, 12., MUTED).truncate())
                .tooltip(move |w, cx| Tooltip::new(hint.clone()).build(w, cx)),
        )
        .child(
            col()
                .w(px(180.))
                .flex_shrink_0()
                .gap(px(3.))
                .child(strong(
                    format!("{} – {}", stamp(clip.start), stamp(clip.end)),
                    13.,
                    INK,
                ))
                .child(text(
                    format!("时长 {:.2} 秒", (clip.end - clip.start) / 1000.),
                    11.5,
                    MUTED,
                )),
        )
        .when(!confirming && item.chart.is_some(), |r| {
            r.child(
                button(("practice-clip-find", i))
                    .bg(rgb(SOFT))
                    .px(px(10.))
                    .child(icon(I::Film, 14., ACCENT))
                    .child(strong("找回放", 12.5, ACCENT))
                    .tooltip(|w, cx| Tooltip::new("查看当前玩家同版本、同模式的回放").build(w, cx))
                    .on_click(
                        cx.listener(move |s, _, w, cx| s.find_practice_replays(Some(clip), w, cx)),
                    )
                    .test_support(),
            )
        })
        .when(confirming, |r| {
            r.child(
                action(("practice-clip-confirm", i), I::Trash, "确认移除", true)
                    .on_click(cx.listener(move |s, _, _, cx| s.remove_practice_clip(i, clip, cx)))
                    .test_support(),
            )
        })
        .child(
            button((
                if confirming {
                    "practice-clip-cancel"
                } else {
                    "practice-clip-remove"
                },
                i,
            ))
            .w(px(72.))
            .bg(rgb(CARD))
            .child(icon(
                if confirming { I::X } else { I::CircleMinus },
                14.,
                MUTED,
            ))
            .child(text(if confirming { "取消" } else { "移除" }, 12.5, INK))
            .on_click(cx.listener(move |s, _, _, cx| {
                if let Some(p) = &mut s.practice.clips {
                    p.confirm = (!confirming).then_some(clip);
                    cx.notify();
                }
            }))
            .test_support(),
        );
    div()
        .w_full()
        .h(px(72.))
        .py(px(3.))
        .pr(px(12.))
        .child(line)
        .into_any_element()
}
