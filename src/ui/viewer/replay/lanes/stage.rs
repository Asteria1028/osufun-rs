//! 单局操作图与图上的定位按钮。实时读数使用原局时间，观看速度只影响播放。
use super::*;

impl Playback {
    pub(super) fn input_stage(
        &self,
        t: &ReplayTrack,
        ms: f32,
        short: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let input = t.lanes.as_ref().unwrap();
        let data = &t.data;
        let map_clock = input.map_clock();
        let second = data.advance(ms, -1000.);
        let mut counts = [0usize; crate::replay::MAX_COLUMNS];
        let (mut held, mut count, mut now) = (0u32, 0, 0);
        for (i, lane) in input.lanes.iter().enumerate() {
            let (on, n, s) = lane.at(ms, second);
            held |= u32::from(on) << i;
            counts[i] = n;
            count += n;
            now += s;
        }
        let down = held.count_ones();
        let cursor = if matches!(input.mode, 0 | 2) {
            let frames = data.frames();
            let index = frames.partition_point(|f| f.ms <= ms);
            position(frames, index, ms, input.mode == 0, max_gap(input, data))
        } else {
            None
        };
        let compact = short && input.lanes.len() > 12;
        let steps = counts[..input.lanes.len()]
            .iter()
            .enumerate()
            .map(|(i, n)| {
                let on = held & (1 << i) != 0;
                let c = tone(input.mode, i, input.lanes.len());
                row()
                    .flex_1()
                    .min_h_0()
                    .gap(px(if compact { 2. } else { 4. }))
                    .rounded(px(6.))
                    .px(px(if compact { 4. } else { 6. }))
                    .bg(rgb(c).opacity(if on { 0.92 } else { 0.08 }))
                    .child(strong(
                        input.name(i),
                        if compact { 11. } else { 12. },
                        if on { BG } else { c },
                    ))
                    .child(space())
                    .child(
                        text(
                            n.to_string(),
                            if compact { 10. } else { 11. },
                            if on { BG } else { MUTED },
                        )
                        .truncate(),
                    )
            });
        let mut labels = col().w(px(85.)).gap(px(2.)).flex_shrink_0().children(steps);
        if input.mode == 0 {
            let axis = |label: &'static str, value: Option<f32>, max: u16, ink| {
                let value = value.map_or_else(|| "—".to_owned(), |v| format!("{v:.0}"));
                row()
                    .gap(px(4.))
                    .child(div().rounded_full().size(px(6.)).bg(rgb(ink)))
                    .child(strong(label, 12., ink))
                    .child(text(format!("{value}/{max}"), 11., MUTED))
            };
            labels = labels.child(
                col()
                    .flex_shrink_0()
                    .h(relative(1. - 2. * lane_height(input)))
                    .py(px(6.))
                    .justify_between()
                    .child(text("左 / 上", 11., FAINT))
                    .child(
                        col()
                            .gap(px(5.))
                            .child(axis("X", cursor.map(|p| p.0), 512, BLUE))
                            .child(axis("Y", cursor.map(|p| p.1), 384, GOLD)),
                    )
                    .child(text("右 / 下", 11., FAINT)),
            );
        } else if input.mode == 2 {
            labels = labels.child(
                col()
                    .flex_grow(1.)
                    .flex_shrink_0()
                    .h(relative(1. - lane_height(input)))
                    .justify_between()
                    .child(text("左侧", 12., BLUE))
                    .child(text("位置", 12., FAINT))
                    .child(text("右侧", 12., BLUE)),
            );
        }
        let section = input.drums.at(ms);
        let (edge_label, edge_tip) = if input.mode == 3 {
            (
                "临界松键",
                "暂停并查看下一次临界松键。录像只保留整数毫秒，取整可能改变长按尾判。",
            )
        } else {
            (
                "临界击打",
                "暂停并查看下一次接近判定边界的击打。毫秒取整可能改变这一拍的判定。",
            )
        };
        col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .p(px(14.))
            .gap(px(10.))
            .child(
                row()
                    .gap(px(8.))
                    .child(strong(
                        match input.mode {
                            0 => "按键与光标",
                            1 if section.is_some_and(|s| s.swell()) => "转盘",
                            1 if section.is_some() => "连打",
                            2 => "移动与冲刺",
                            _ => "按键时间图",
                        },
                        16.,
                        INK,
                    ))
                    .when(input.estimated_rate,|r|r.child(text("AS 倍速估算",12.,GOLD).flex_shrink_0()))
                    .when_some(input.next_banana(ms), |r, at| r.child(
                        button("input-banana")
                            .h(px(22.)).px(px(7.)).bg(rgb(CARD))
                            .child(icon(I::Crosshair, 13., GOLD))
                            .child(text("下一颗香蕉",12.,GOLD))
                            .tooltip(|w,cx| Tooltip::new("暂停并定位下一颗接住的香蕉。金点只计入奖励分。").build(w,cx))
                            .on_click(cx.listener(move |s,_,w,cx|{
                                w.focus(&s.focus,cx);
                                s.inspect_ms(at,cx);
                            })).test_support()
                    ))
                    .when_some(input.next_border(ms), |r, at| r.child(
                        button("input-border")
                            .h(px(22.)).px(px(7.)).bg(rgb(CARD))
                            .child(icon(I::Crosshair, 13., GOLD))
                            .child(text(format!("{edge_label} {}",input.borders.len()),12.,GOLD))
                            .tooltip(move |w,cx| Tooltip::new(edge_tip).build(w,cx))
                            .on_click(cx.listener(move |s,_,w,cx|{
                                w.focus(&s.focus,cx);
                                s.inspect_ms(at,cx);
                            })).test_support()
                    ))
                    .when_some(input.next_release(ms),|r,at|r.child(
                        button("input-early-release")
                            .h(px(22.)).px(px(7.)).bg(rgb(CARD))
                            .child(text(format!("断按 {}",input.early_releases().len()),12.,GOLD))
                            .tooltip(|w,cx| Tooltip::new("定位下一次长按中途松键。黄色短线表示首次断按，不额外计 Miss。").build(w,cx))
                            .on_click(cx.listener(move |s,_,w,cx|{
                                w.focus(&s.focus,cx);
                                s.player.seek(at);
                                cx.notify();
                            })).test_support()))
                    .when_some(input.end_marker(),|r,end|r.child(
                        button("input-play-end")
                            .h(px(22.)).px(px(7.)).bg(rgb(CARD))
                            .child(text(format!("计分至 {}",timestamp(end)),12.,MINT))
                            .tooltip(|w,cx| Tooltip::new("定位到计分结束处。绿色竖线之后仍可查看原始操作。").build(w,cx))
                            .on_click(cx.listener(move |s,_,w,cx|{
                                w.focus(&s.focus,cx);
                                s.player.seek(end);
                                cx.notify();
                            })).test_support()))
                    .child(space())
                    .child(strong(
                        if input.mode == 2 {
                            cursor.map_or_else(|| "X —".into(), |(x, _)| format!("X {x:.0}"))
                        } else if map_clock {
                            "谱面时间".into()
                        } else {
                            format!("{now} KPS")
                        },
                        14.,
                        MINT,
                    ))
                    .child(
                        text(
                            if input.mode == 2 {
                                format!(
                                    "冲刺 {count}/{}  ·  {}",
                                    input.total,
                                    if down > 0 {
                                        "冲刺中"
                                    } else {
                                        "普通移动"
                                    }
                                )
                            } else if let Some(s) = section {
                                let presses = input
                                    .lanes
                                    .iter()
                                    .map(|lane| lane.presses_between(s.start, ms))
                                    .sum::<usize>();
                                format!("区间已按 {presses} 次  ·  按住 {down}")
                            } else if map_clock {
                                format!("已按 {count}/{}  ·  按住 {down}", input.total)
                            } else {
                                format!(
                                    "峰值 {}  ·  已按 {count}/{}  ·  按住 {down}",
                                    input.peak, input.total
                                )
                            },
                            12.,
                            MUTED,
                        )
                        .truncate(),
                    ),
            )
            .child(
                row()
                    .flex_1()
                    .min_h_0()
                    .items_stretch()
                    .gap(px(6.))
                    .child(labels)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .rounded(px(8.))
                            .id("input-history")
                            .child(intervals(input.clone(), data.clone(), ms, held, None))
                            .test_support(),
                    ),
            )
            .child(
                row()
                    .pl(px(91.))
                    .justify_between()
                    .child(text(
                        if map_clock { "−2000 ms" } else { "−2 秒" },
                        12.,
                        FAINT,
                    ))
                    .child(strong(timestamp(ms), 12., INK))
                    .child(text(
                        if map_clock { "+2000 ms" } else { "+2 秒" },
                        12.,
                        FAINT,
                    )),
            )
    }
}
