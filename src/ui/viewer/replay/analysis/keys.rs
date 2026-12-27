use super::*;

const RECENT_TESTS: usize = 3;

fn recent_peak(records: &[crate::tapping::Record]) -> Option<(usize, f32)> {
    let count = records.len().min(RECENT_TESTS);
    (count > 0).then(|| {
        let sum = records[..count].iter().map(|r| r.peak as f32).sum::<f32>();
        (count, sum / count as f32)
    })
}

impl Playback {
    fn play_stream(&mut self, start_ms: f32, end_ms: f32) {
        let p = &mut self.player;
        let Some(track) = &p.replay else { return };
        let from = track.data.advance(start_ms, -300.).max(0.);
        let to = track.data.advance(end_ms, 300.).min(p.media.chart.duration);
        if to <= from {
            return;
        }
        self.scrub = None;
        self.review.hover = None;
        self.review.dragging = false;
        self.review.metric = Metric::Kps;
        self.review.center((from + to) / 2., p.media.chart.duration);
        p.loop_start = Some(from);
        p.loop_end = Some(to);
        p.seek(from);
        if !p.playing {
            p.toggle_play();
        }
    }

    pub(super) fn keys_panel(
        &self,
        info: &Analysis,
        position: f32,
        short: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let stats = &info.keys;
        let sample = stats.at(position);
        let peak = stats.peak_ms;
        let total = stats.left + stats.right;
        let ratio = stats.left as f32 / total.max(1) as f32;
        let side = |label: &str, n: u32, color| {
            let share = if total > 0 {
                format!("{:.1}%", n as f32 / total as f32 * 100.)
            } else {
                "—".to_owned()
            };
            row()
                .gap(px(5.))
                .child(strong(format!("{label} {n}"), 12., color))
                .child(text(share, 11., MUTED))
        };
        let peak_card = col()
            .gap(px(if short { 5. } else { 9. }))
            .px(px(11.))
            .py(px(if short { 7. } else { 11. }))
            .flex_shrink_0()
            .rounded(px(12.))
            .bg(rgb(CARD))
            .child(
                row()
                    .gap(px(6.))
                    .child(value("当前 KPS", format!("{:.0}", sample.kps), MINT, short))
                    .child(value("稳定度", percent(sample.stability), BLUE, short))
                    .child(value("交替率", percent(stats.alternation), LILAC, short)),
            )
            .child(rule())
            .child(
                button("review-peak")
                    .h(px(23.))
                    .justify_between()
                    .gap(px(3.))
                    .child(strong(format!("峰值 {} KPS", stats.peak_kps), 12., INK))
                    .child(text(
                        format!("≈ {:.0} BPM", stats.peak_kps as f32 * 15.),
                        11.,
                        MUTED,
                    ))
                    .child(text(timestamp(peak), 11., MINT))
                    .child(icon(I::Crosshair, 13., MINT))
                    .when(total == 0, |e| e.opacity(0.4))
                    .tooltip(|w, cx| {
                        Tooltip::new("定位原局 1 秒内的最高按键数。BPM 按均匀十六分音符换算。")
                            .build(w, cx)
                    })
                    .on_click(cx.listener(move |s, _, w, cx| {
                        if total > 0 {
                            w.focus(&s.focus, cx);
                            s.review.metric = Metric::Kps;
                            s.inspect_ms(peak, cx);
                        }
                    }))
                    .test_support(),
            );
        let hands = col()
            .gap(px(5.))
            .flex_shrink_0()
            .child(
                row()
                    .justify_between()
                    .child(side("左", stats.left, ACCENT))
                    .child(side("右", stats.right, BLUE)),
            )
            .child(
                div()
                    .h(px(6.))
                    .w_full()
                    .rounded_full()
                    .overflow_hidden()
                    .bg(rgb(if total > 0 { BLUE } else { LINE }))
                    .child(div().h_full().w(relative(ratio)).bg(rgb(PINK))),
            )
            .child(
                row()
                    .justify_between()
                    .gap(px(5.))
                    .child(text("最长连续交替", 12., MUTED))
                    .child(strong(format!("{} 次", stats.longest_alt), 12., INK))
                    .when(self.player.loop_end.is_some(), |r| {
                        r.child(space()).child(self.loop_button(position, cx))
                    }),
            );
        let recent = self
            .owner
            .upgrade()
            .and_then(|owner| recent_peak(&owner.read(cx).library.tapping.history));
        let hands = hands.when_some(recent, |hands, (count, mean)| {
            let diff = stats.peak_kps as f32 - mean;
            let owner = self.owner.clone();
            hands.child(
                row()
                    .id("review-comparison")
                    .justify_between()
                    .child(
                        text(
                            format!("近 {count} 次测试峰值均值  {mean:.1} KPS"),
                            12.,
                            MUTED,
                        )
                        .truncate(),
                    )
                    .child(strong(
                        format!("本局 {diff:+.1}"),
                        12.,
                        if diff >= 0. { MINT } else { GOLD },
                    ))
                    .tooltip(move |w, cx| {
                        let mut hint =
                            String::from("取各次手速测试的 1 秒峰值。实战受谱面节奏影响。");
                        if let Some(owner) = owner.upgrade() {
                            for r in owner
                                .read(cx)
                                .library
                                .tapping
                                .history
                                .iter()
                                .take(RECENT_TESTS)
                            {
                                hint.push_str(&format!(
                                    "\n{}  ·  {} 秒  ·  {} KPS",
                                    r.date, r.seconds, r.peak
                                ));
                            }
                        }
                        Tooltip::new(hint).build(w, cx)
                    })
                    .test_support(),
            )
        });
        let halves = row()
            .id("review-stability")
            .gap(px(5.))
            .flex_shrink_0()
            .child(strong("稳定度", 12., MUTED))
            .child(space())
            .child(text("前半", 11., MUTED))
            .child(strong(percent(stats.first_stability), 13., BLUE))
            .child(icon(I::ArrowRight, 13., FAINT))
            .child(text("后半", 11., MUTED))
            .child(strong(percent(stats.second_stability), 13., MINT))
            .tooltip(|w, cx| {
                Tooltip::new("稳定度取决于单键间隔是否均匀。忽略同刻双键和超过 250 ms 的停顿。")
                    .build(w, cx)
            })
            .test_support();
        let best = stats.best;
        let caption = row().justify_between().child(caption(I::Zap, "连打片段"));
        let caption = if let Some(drop) = stats.slowdown {
            caption.child(
                button("review-slowdown")
                    .h(px(23.))
                    .px(px(5.))
                    .gap(px(4.))
                    .bg(rgb(CARD))
                    .child(icon(I::Repeat, 12., GOLD))
                    .child(strong(format!("降速 {:.0}%", drop.loss), 12., GOLD))
                    .child(text(timestamp(drop.start_ms), 11., MUTED))
                    .tooltip(move |w, cx| {
                        Tooltip::new(format!(
                            "{} – {}  ·  等效 {:.0} → {:.0} BPM\n点击循环降速最明显的区间。与同一长串最初 6 个按键间隔相比，后续连续 6 个间隔中至少 5 个拉长 8%，均速降低至少 10%。也可能来自谱面节奏变化。",
                            timestamp(drop.start_ms), timestamp(drop.end_ms), drop.initial_bpm, drop.bpm
                        )).build(w, cx)
                    })
                    .on_click(cx.listener(move |s, _, w, cx| {
                        w.focus(&s.focus, cx);
                        s.play_stream(drop.start_ms, drop.end_ms);
                        cx.notify();
                    }))
                    .test_support(),
            )
        } else {
            caption.child(text("等效 BPM  ·  点击循环", 11., MUTED))
        };
        let mut bands = col()
            .gap(px(if short { 3. } else { 5. }))
            .flex_shrink_0()
            .child(caption);
        for (i, band) in stats.bands.iter().copied().enumerate() {
            let selected = band
                .best
                .is_some_and(|v| best.is_some_and(|b| b.start_ms == v.start_ms));
            let mut item = button(("review-band", i))
                .h(px(if short { 23. } else { 30. }))
                .rounded(px(7.))
                .px(px(8.))
                .bg(rgb(if selected { SOFT } else { CARD }))
                .gap(px(5.))
                .child(strong(
                    band.label,
                    12.,
                    if selected { ACCENT } else { MUTED },
                ))
                .child(space());
            if let Some(segment) = band.best {
                item = item
                    .when_some(segment.change, |r, change| {
                        r.child(text(
                            format!("速度 {change:+.0}%"),
                            11.,
                            if change < -3. { GOLD } else { MUTED },
                        ))
                    })
                    .child(strong(format!("{} 键", segment.presses), 12., INK))
                    .child(
                        text(format!("{:.0}%", segment.stability), 11., MINT)
                            .w(px(37.))
                            .text_right(),
                    )
                    .child(icon(I::Repeat, 13., ACCENT))
                    .tooltip(move |w, cx| {
                        let change = segment.change.map_or_else(
                            || "满 16 键才比较首尾速度".to_owned(),
                            |v| format!("末段比开头 {v:+.1}%（比较首尾各三分之一）"),
                        );
                        Tooltip::new(format!(
                            "{} – {}  ·  {:.1} BPM  ·  稳定度 {:.1}%\n{change}\n收录至少 8 键的稳定连打，含单点与交替。",
                            timestamp(segment.start_ms), timestamp(segment.end_ms), segment.bpm, segment.stability
                        )).build(w, cx)
                    })
                    .on_click(cx.listener(move |s, _, w, cx| {
                        w.focus(&s.focus, cx);
                        s.play_stream(segment.start_ms, segment.end_ms);
                        cx.notify();
                    }));
            } else {
                item = item
                    .cursor_default()
                    .child(text("—", 12., FAINT))
                    .tooltip(|w, cx| {
                        Tooltip::new("未找到此速度下的稳定片段。需至少连续 8 键，稳定度达到 75%。")
                            .build(w, cx)
                    });
            }
            bands = bands.child(item.test_support());
        }
        col()
            .flex_1()
            .min_h_0()
            .justify_between()
            .gap(px(if short { 5. } else { 8. }))
            .child(peak_card)
            .child(hands)
            .child(halves)
            .child(bands)
    }
}

#[cfg(test)]
mod tests {
    use super::recent_peak;
    use crate::tapping::Record;

    #[test]
    fn recent_tests_use_each_one_second_peak_once() {
        let records = [12, 13, 17, 21].map(|peak| Record {
            peak,
            ..Default::default()
        });
        assert_eq!(recent_peak(&[]), None);
        assert_eq!(recent_peak(&records[..1]), Some((1, 12.)));
        assert_eq!(recent_peak(&records[..2]), Some((2, 12.5)));
        assert_eq!(recent_peak(&records), Some((3, 14.)));
    }
}
