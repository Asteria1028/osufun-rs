//! 四种玩法共用片段面板。切换时保留复盘和双局对比的状态。
use super::*;
use crate::preview::recording::clips::Clip;

fn range_label(clip: Clip) -> String {
    format!("{}  –  {}", timestamp(clip.start), timestamp(clip.end))
}

impl Playback {
    pub(super) fn clips_button(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let count = self.clips.as_ref().map_or(0, |p| p.entries().len());
        let active = self.clips_open();
        button("replay-clips")
            .px(px(9.))
            .gap(px(5.))
            .bg(rgb(if active { SOFT } else { CARD }))
            .child(icon(
                I::Heart,
                15.,
                if count > 0 || active { ACCENT } else { MUTED },
            ))
            .child(strong("片段", 12., if active { ACCENT } else { INK }))
            .when(count > 0, |b| {
                b.child(strong(count.to_string(), 12., ACCENT))
            })
            .tooltip(|w, cx| Tooltip::new("收藏、循环回看这张谱面的练习片段").build(w, cx))
            .on_click(cx.listener(|s, _, w, cx| {
                w.focus(&s.focus, cx);
                s.toggle_clips(cx)
            }))
            .test_support()
    }

    pub(super) fn clip_heart(
        &self,
        id: &'static str,
        clip: Clip,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let saved = self.clips.as_ref().is_some_and(|p| p.contains(clip));
        button(id)
            .size(px(25.))
            .when(saved, |r| r.bg(rgb(SOFT)))
            .child(icon(I::Heart, 15., if saved { ACCENT } else { MUTED }))
            .tooltip(move |w, cx| {
                let action = if saved {
                    "取消收藏"
                } else {
                    "收藏片段"
                };
                Tooltip::new(format!("{action}  {}", range_label(clip))).build(w, cx)
            })
            .on_click(cx.listener(move |s, _, w, cx| {
                w.focus(&s.focus, cx);
                s.set_clip(clip, !saved, cx);
            }))
            .test_support()
    }

    pub(super) fn clips_panel(&self, width: f32, cx: &mut Context<Self>) -> Div {
        let panel = self.clips.as_ref().expect("paired lazer replay");
        let entries = panel.entries();
        let looping = self.loop_clip();
        let pending = self.player.loop_start.is_some() && looping.is_none();
        let proposed = looping.or_else(|| panel.opened_at.and_then(|ms| self.nearby_clip(ms)));
        let selected = proposed.filter(|_| !pending);
        let saved = selected.is_some_and(|clip| panel.contains(clip));
        let header = row()
            .px(px(12.))
            .gap(px(7.))
            .flex_shrink_0()
            .child(icon(I::Heart, 16., ACCENT))
            .child(strong("练习片段", 15., INK))
            .child(strong(entries.len().to_string(), 13., MUTED))
            .child(space())
            .child(
                tool("clips-close", I::X, "返回  Esc")
                    .on_click(cx.listener(|s, _, w, cx| {
                        w.focus(&s.focus, cx);
                        s.toggle_clips(cx)
                    }))
                    .test_support(),
            );
        let label = if saved {
            "已收藏"
        } else if pending {
            "请先设置终点 B"
        } else if looping.is_some() {
            "收藏当前循环"
        } else {
            "收藏这段时间"
        };
        let save = button("clip-save")
            .w_full()
            .h(px(48.))
            .bg(rgb(if saved || selected.is_none() {
                CARD
            } else {
                SOFT
            }))
            .child(icon(
                if saved { I::CircleCheck } else { I::Heart },
                16.,
                if saved { MINT } else { ACCENT },
            ))
            .child(
                col()
                    .child(strong(label, 13., INK))
                    .when_some(selected, |c, clip| {
                        c.child(text(range_label(clip), 12., MUTED))
                    }),
            )
            .when(saved || selected.is_none(), |b| b.cursor_default())
            .when_some(selected.filter(|_| !saved), |b, clip| {
                b.on_click(cx.listener(move |s, _, w, cx| {
                    w.focus(&s.focus, cx);
                    s.set_clip(clip, true, cx);
                }))
            })
            .test_support();
        let edit = col()
            .mx(px(12.))
            .flex_shrink_0()
            .gap(px(7.))
            .child(self.replay_loop(cx))
            .child(save)
            .when_some(panel.error, |c, err| c.child(text(err, 12., GOLD)));
        let list = if entries.is_empty() {
            text("用 A 和 B 自选区间，或直接收藏上方片段。", 12., MUTED)
                .mx(px(12.))
                .p(px(12.))
                .rounded(px(9.))
                .bg(rgb(CARD))
                .into_any_element()
        } else {
            // 播放时每帧都要更新。滚出可视区域的片段不创建按钮和时间文字。
            uniform_list(
                "clip-scroll",
                entries.len(),
                cx.processor(|s, range: std::ops::Range<usize>, _, cx| {
                    let Some(panel) = &s.clips else {
                        return Vec::new();
                    };
                    let entries = panel.entries();
                    range
                        .filter_map(|i| entries.get(i).map(|&clip| s.clip_row(i, clip, cx)))
                        .collect()
                }),
            )
            .size_full()
            .track_scroll(&panel.scroll)
            .test_support()
            .into_any_element()
        };
        col()
            .w(px(width))
            .min_h_0()
            .flex_shrink_0()
            .border_l_1()
            .border_color(rgb(LINE))
            .bg(rgb(PANEL))
            .py(px(10.))
            .gap(px(9.))
            .child(header)
            .child(edit)
            .child(rule())
            .when(!entries.is_empty(), |el| {
                el.child(
                    row()
                        .mx(px(12.))
                        .gap(px(6.))
                        .child(text("点击片段循环回看", 12., MUTED))
                        .child(info_tip("clip-note", "同一难度版本和玩法的回放共用收藏。")),
                )
            })
            .child(self.scroll_frame("clip-bar", &panel.scroll, list, cx))
    }

    fn clip_row(&self, index: usize, clip: Clip, cx: &mut Context<Self>) -> Div {
        let playing = self.loop_clip() == Some(clip);
        let available = clip.within(self.player.media.chart.duration).is_some();
        let animation = available
            && self
                .player
                .replay
                .as_ref()
                .is_some_and(|p| clip.end > p.played_until);
        row()
            .w_full()
            .pl(px(12.))
            .pr(px(scroll::GUTTER))
            .h(px(51.))
            .gap(px(4.))
            .flex_shrink_0()
            .child(
                button(("clip-play", index))
                    .h(px(46.))
                    .flex_1()
                    .min_w_0()
                    .px(px(9.))
                    .bg(rgb(if playing { SOFT } else { CARD }))
                    .child(icon(
                        if playing { I::Repeat } else { I::Play },
                        15.,
                        if available { ACCENT } else { FAINT },
                    ))
                    .child(
                        col()
                            .flex_1()
                            .min_w_0()
                            .child(
                                strong(range_label(clip), 12., if available { INK } else { FAINT })
                                    .truncate(),
                            )
                            .child(text(
                                if animation {
                                    "含失败动画 · 可手动回看".to_string()
                                } else if available {
                                    format!(
                                        "谱面时间  ·  {:.2} 秒",
                                        (clip.end - clip.start) / 1000.
                                    )
                                } else {
                                    "录像未覆盖整段".to_string()
                                },
                                11.,
                                MUTED,
                            )),
                    )
                    .when(!available, |b| b.cursor_default())
                    .when(available, |b| {
                        b.on_click(cx.listener(move |s, _, w, cx| {
                            w.focus(&s.focus, cx);
                            s.play_clip(clip, cx)
                        }))
                    })
                    .test_support(),
            )
            .child(
                tool(("clip-remove", index), I::Trash, "移除收藏，保留当前循环")
                    .on_click(cx.listener(move |s, _, w, cx| {
                        w.focus(&s.focus, cx);
                        s.set_clip(clip, false, cx);
                    }))
                    .test_support(),
            )
    }
}
