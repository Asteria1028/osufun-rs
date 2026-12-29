//! 虚拟列表按快照下标绘制，点击时重新核对快照和可选范围。
use super::*;

impl Studio {
    pub(super) fn cleanup_row(&self, index: usize, wide: bool, cx: &mut Context<Self>) -> Div {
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
