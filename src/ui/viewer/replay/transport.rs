//! 倍速、循环、逐帧播放和时间轴，标准模式与其他模式共用。
use super::*;

const RATES: [(f32, &str); 6] = [
    (0.25, "0.25×"),
    (0.5, "0.5×"),
    (0.75, "0.75×"),
    (1.0, "1×"),
    (1.25, "1.25×"),
    (1.5, "1.5×"),
];

impl Playback {
    pub(super) fn replay_rates(&self, clock_rate: f32, cx: &mut Context<Self>) -> Div {
        let inputs = self
            .player
            .replay
            .as_ref()
            .and_then(|t| t.lanes.as_ref())
            .filter(|i| i.input_only || i.map_clock());
        let rate_label = if inputs.is_some_and(|i| i.map_clock()) {
            "按谱面时间".into()
        } else {
            format!("原局 {clock_rate:.2}×")
        };
        let pitch = self
            .player
            .replay
            .as_ref()
            .and_then(|r| r.data.music_pitch());
        let rate_hint = match pitch {
            _ if inputs.is_some() => String::new(),
            Some(1.) => "保持音高".into(),
            Some(n) if (clock_rate - n).abs() > 0.001 => format!("音高 {n:.2}×"),
            _ if clock_rate != 1. => "音高随速".into(),
            _ => String::new(),
        };
        let buttons = RATES.into_iter().enumerate().map(|(idx, (rate, name))| {
            let on = self.player.watch_rate == rate;
            button(("replay-speed", idx))
                .h(px(29.))
                .flex_1()
                .min_w_0()
                .child(motion::selection(on, SOFT))
                .child(strong(name, 11.5, if on { ACCENT } else { MUTED }))
                .on_click(cx.listener(move |s, _, w, cx| {
                    w.focus(&s.focus, cx);
                    s.player.set_watch_rate(rate);
                    cx.notify();
                }))
                .test_support()
        });
        col()
            .flex_shrink_0()
            .gap(px(6.))
            .child(
                row()
                    .child(caption(I::Gauge, "观看倍速"))
                    .child(space())
                    .child(text(rate_hint, 11., FAINT).min_w_0().truncate().mr(px(6.)))
                    .child(text(rate_label, 12., MUTED).flex_shrink_0()),
            )
            .child(
                row()
                    .rounded(px(10.))
                    .p(px(3.))
                    .bg(rgb(BG))
                    .children(buttons),
            )
    }

    pub(super) fn replay_loop(&self, cx: &mut Context<Self>) -> Div {
        let p = &self.player;
        let selected = p.loop_start.is_some() || p.loop_end.is_some();
        let clear = button("replay-loop-clear")
            .h(px(24.))
            .px(px(6.))
            .gap(px(4.))
            .child(icon(I::X, 13., MUTED))
            .child(text("清除", 12., MUTED))
            .when(!selected, |b| b.opacity(0.45))
            .on_click(cx.listener(|s, _, w, cx| {
                w.focus(&s.focus, cx);
                s.player.clear_loop();
                cx.notify();
            }))
            .test_support();
        col()
            .flex_shrink_0()
            .gap(px(5.))
            .child(
                row()
                    .child(caption(I::Repeat, "区间循环"))
                    .child(space())
                    .when(p.loop_end.is_some(), |r| {
                        r.child(strong("已开启", 11., MINT).mr(px(8.)))
                    })
                    .when_some(
                        self.loop_clip().filter(|_| !self.clips_open()),
                        |r, clip| r.child(self.clip_heart("loop-save", clip, cx)),
                    )
                    .child(clear),
            )
            .child(
                row().gap(px(8.)).children(
                    [
                        (
                            "replay-loop-a",
                            "A",
                            p.loop_start,
                            MINT,
                            "设置起点",
                            if self.replay_key_available("[", cx) {
                                "将当前位置设为循环起点  [　请至少预留 0.1 秒"
                            } else {
                                "将当前位置设为循环起点，请至少预留 0.1 秒"
                            },
                        ),
                        (
                            "replay-loop-b",
                            "B",
                            p.loop_end,
                            GOLD,
                            "设置终点",
                            if self.replay_key_available("]", cx) {
                                "将当前位置设为终点  ]　区间至少 0.1 秒，未设置 A 时从头循环"
                            } else {
                                "区间至少 0.1 秒，未设置 A 时从头循环"
                            },
                        ),
                    ]
                    .into_iter()
                    .map(|(id, mark, at, color, label, hint)| {
                        let valid = if mark == "A" {
                            p.position() + 100. <= p.media.chart.duration
                        } else {
                            p.position() >= p.loop_start.unwrap_or(0.) + 100.
                        };
                        button(id)
                            .h(px(34.))
                            .bg(rgb(CARD))
                            .flex_1()
                            .min_w_0()
                            .when(!valid && at.is_none(), |b| b.opacity(0.55))
                            .child(strong(mark, 13., color))
                            .child(text(
                                at.map_or_else(|| label.into(), timestamp),
                                12.,
                                if at.is_some() { INK } else { MUTED },
                            ))
                            .tooltip(move |w, cx| Tooltip::new(hint).build(w, cx))
                            .on_click(cx.listener(move |s, _, w, cx| {
                                w.focus(&s.focus, cx);
                                if mark == "A" {
                                    s.player.mark_a()
                                } else {
                                    s.player.mark_b()
                                }
                                cx.notify();
                            }))
                            .test_support()
                    }),
                ),
            )
    }

    pub(super) fn replay_controls(
        &self,
        short: bool,
        position: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let movie = self.owner.clone();
        let focus = self.focus.clone();
        let p = &self.player;
        let step = |forward: bool, cx: &mut Context<Self>| {
            let (id, i, hint) = if forward {
                (
                    "replay-next",
                    I::StepForward,
                    if self.replay_key_available(".", cx) {
                        "下一帧  ."
                    } else {
                        "下一帧"
                    },
                )
            } else {
                (
                    "replay-prev",
                    I::StepBack,
                    if self.replay_key_available(",", cx) {
                        "上一帧  ,"
                    } else {
                        "上一帧"
                    },
                )
            };
            tool(id, i, hint)
                .on_click(cx.listener(move |s, _, w, cx| {
                    w.focus(&s.focus, cx);
                    s.player.step_frame(forward);
                    cx.notify();
                }))
                .test_support()
        };
        let silent = p.muted || !p.has_audio();
        row()
            .flex_shrink_0()
            .h(px(if short { 68. } else { 78. }))
            .gap(px(10.))
            .px(px(if short { 13. } else { 20. }))
            .border_t_1()
            .border_color(rgb(LINE))
            .bg(rgb(PANEL))
            .child(
                row()
                    .gap(px(4.))
                    .child(
                        tool("replay-restart", I::RotateCcw, "从头播放")
                            .on_click(cx.listener(|s, _, w, cx| {
                                w.focus(&s.focus, cx);
                                let p = &mut s.player;
                                p.clear_loop();
                                p.seek(0.);
                                if !p.playing {
                                    p.toggle_play();
                                }
                                cx.notify();
                            }))
                            .test_support(),
                    )
                    .child(step(false, cx))
                    .child(
                        circle_button("replay-play", 42.)
                            .bg(rgb(PINK))
                            .text_color(rgb(BG))
                            .hover(|h| h.bg(rgb(ACCENT)))
                            .child(
                                Icon::new(if p.playing { I::Pause } else { I::Play }).size(px(18.)),
                            )
                            .tooltip(|w, cx| Tooltip::new("播放 / 暂停").build(w, cx))
                            .on_click(cx.listener(|s, _, w, cx| {
                                w.focus(&s.focus, cx);
                                s.player.toggle_play();
                                cx.notify();
                            }))
                            .test_support(),
                    )
                    .child(step(true, cx)),
            )
            .child(
                strong(
                    timestamp(position),
                    13.,
                    if self.scrub.is_some() { MINT } else { INK },
                )
                .id("replay-position")
                .when_some(p.replay.as_ref(), |label, track| {
                    // 帧号按需查询，暂停时不再挪动场上的失误导航。
                    let replay = Arc::downgrade(&track.data);
                    label.tooltip(move |w, cx| {
                        let Some(data) = replay.upgrade() else {
                            return Tooltip::new("回放时间").build(w, cx);
                        };
                        let frame = data.frame_number(position);
                        Tooltip::new(format!("{frame} / {} 帧", data.frame_count())).build(w, cx)
                    })
                })
                .w(px(79.))
                .text_right()
                .flex_shrink_0(),
            )
            .child(timeline(self, position, cx).test_support())
            .child(text(timer((p.media.chart.duration / 1000.) as u32), 13., MUTED).flex_shrink_0())
            .when(self.expanded, |r| {
                r.when_some(
                    p.replay
                        .as_ref()
                        .filter(|track| track.lanes.is_none() && track.hud_skin().is_none()),
                    |r, track| {
                        r.child(divider()).child(
                            header::score_line(track, position, true)
                                .w(px(266.))
                                .flex_shrink_0(),
                        )
                    },
                )
                .when(p.watch_rate != 1., |r| {
                    r.child(strong(format!("{}×", p.watch_rate), 12., MINT))
                })
            })
            .when(!self.expanded && self.clips.is_some(), |r| {
                r.child(self.clips_button(cx))
            })
            .when(
                !self.expanded && p.replay.as_ref().is_some_and(|r| r.lanes.is_none()),
                |r| {
                    r.child(
                        button("movie-open")
                            .px(px(if short { 7. } else { 10. }))
                            .bg(rgb(CARD))
                            .child(icon(I::Film, 15., ACCENT))
                            .child(strong("导出", 12., ACCENT))
                            .tooltip(|w, cx| {
                                Tooltip::new("导出视频、选取精彩片段和调整 HUD").build(w, cx)
                            })
                            .on_click(move |_, w, cx| {
                                w.focus(&focus, cx);
                                let _ = movie.update(cx, |s, cx| s.open_movie(cx));
                            })
                            .test_support(),
                    )
                },
            )
            .child(
                tool(
                    "replay-mute",
                    if silent { I::VolumeX } else { I::Volume2 },
                    if p.has_audio() {
                        "切换静音"
                    } else {
                        "音轨或设备不可用，正在静音回放"
                    },
                )
                .on_click(cx.listener(|s, _, w, cx| {
                    w.focus(&s.focus, cx);
                    s.player.toggle_mute();
                    cx.notify();
                }))
                .test_support(),
            )
    }
}
