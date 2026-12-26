//! 真实回放的画布、操作面板和时间轴。进度与 A/B 标记使用谱面时间，
//! 键速、间隔统计使用原局的真实时间，慢放时依然可与正常播放直接对比。
use super::*;
mod options;
use crate::{
    preview::recording::ReplayTrack,
    replay::{Replay, Sample},
};
use std::sync::Arc;

const RATES: [(f32, &str); 6] = [
    (0.25, "0.25×"),
    (0.5, "0.5×"),
    (0.75, "0.75×"),
    (1.0, "1×"),
    (1.25, "1.25×"),
    (1.5, "1.5×"),
];

fn timestamp(ms: f32) -> String {
    let ticks = ms.round() as u32;
    format!("{}.{:03}", timer(ticks / 1000), ticks % 1000)
}

impl Playback {
    fn replay_key_available(&self, key: &str, cx: &App) -> bool {
        // 自定义的预览快捷键优先，避免给同一个按键显示两种用途。
        self.owner.upgrade().is_some_and(|owner| {
            !owner.read(cx).library.settings.shortcuts[crate::preferences::NAV_KEYS..]
                .iter()
                .any(|k| k == key)
        })
    }
    pub(super) fn replay_view(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let viewport = window.viewport_size();
        let short = f32::from(viewport.height) < 725.;
        let pane = (f32::from(viewport.width) * 0.235).clamp(284., 350.);
        let p = &self.player;
        let track = p
            .replay
            .as_ref()
            .expect("replay view requires a loaded replay");
        // 只改变当前帧的采样时间，实际播放时钟在拖动过程中继续前进。
        let position = self.scrub.unwrap_or(p.position);
        let sample = track.data.sample(position);
        col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .child(self.replay_header(track, pane, short, cx))
            .child(rule())
            .child(
                row()
                    .flex_1()
                    .min_h_0()
                    .items_stretch()
                    .child(
                        self.replay_stage(track, sample, position, window, cx)
                            .test_support(),
                    )
                    .child(motion::enter(
                        if self.options_open {
                            "replay-options"
                        } else {
                            "replay-stats"
                        },
                        if self.options_open {
                            self.options_panel(track, pane, short, cx)
                        } else {
                            self.replay_panel(track, sample, pane, short, cx)
                        },
                        8.,
                        0,
                    )),
            )
            .child(motion::enter(
                "replay-transport",
                self.replay_controls(short, position, cx),
                6.,
                0,
            ))
    }

    fn replay_header(
        &self,
        track: &ReplayTrack,
        pane: f32,
        short: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let owner = self.owner.clone();
        let focus = self.focus.clone();
        let picker = self.owner.clone();
        let picker_focus = self.focus.clone();
        let data = &track.data;
        let name = if data.player.is_empty() {
            SharedString::from("未知玩家")
        } else {
            SharedString::from(data.player.clone())
        };
        let details = format!("{}  ·  [{}]", track.artist, track.version);
        let full_title = format!("{}\n{}", track.title, details);
        let mods = SharedString::from(track.mods_label.clone());
        row()
            .h(px(if short { 58. } else { 68. }))
            .flex_shrink_0()
            .pl(px(12.))
            .gap(px(12.))
            .child(
                button("replay-back")
                    .px(px(10.))
                    .child(icon(I::ArrowLeft, 17., INK))
                    .child("返回")
                    .tooltip(|w, cx| Tooltip::new("退出回放  Esc").build(w, cx))
                    // 关闭时父窗口需读取播放器的静音状态，避免先以可变方式借用播放器。
                    .on_click(move |_, w, cx| {
                        w.focus(&focus, cx);
                        let _ = owner.update(cx, |s, cx| {
                            s.close_preview(cx);
                            cx.notify();
                        });
                    })
                    .test_support(),
            )
            .child(divider())
            .child(
                button("replay-open")
                    .px(px(8.))
                    .child(icon(I::FolderOpen, 16., ACCENT))
                    .child(strong("回放", 13., ACCENT))
                    .tooltip(|w, cx| Tooltip::new("打开另一个 .osr 回放").build(w, cx))
                    .on_click(move |_, w, cx| {
                        w.focus(&picker_focus, cx);
                        let _ = picker.update(cx, |s, cx| s.pick_replay(false, cx));
                    })
                    .test_support(),
            )
            .child(
                col()
                    .min_w_0()
                    .flex_1()
                    .id("replay-title")
                    .child(strong(track.title.clone(), 16., INK).truncate())
                    .child(text(details, 12., MUTED).truncate())
                    .tooltip(move |w, cx| Tooltip::new(full_title.clone()).build(w, cx))
                    .test_support(),
            )
            .child(
                strong(mods.clone(), 12., ACCENT)
                    .truncate()
                    .max_w(px(pane * 0.48))
                    .px(px(9.))
                    .py(px(4.))
                    .bg(rgb(SOFT))
                    .rounded(px(7.))
                    .id("replay-mods")
                    .tooltip(move |w, cx| {
                        Tooltip::new(format!("原局 Mods  ·  {mods}")).build(w, cx)
                    })
                    .test_support(),
            )
            .child(
                row()
                    .w(px(pane))
                    .flex_shrink_0()
                    .gap(px(9.))
                    .pr(px(16.))
                    .child(divider().mr(px(7.)))
                    .child(icon(I::UserRound, 16., MUTED))
                    .child(strong(name.clone(), 14., INK).flex_1().min_w_0().truncate())
                    .child(
                        strong(if data.is_lazer { "lazer" } else { "stable" }, 12., MINT)
                            .px(px(8.))
                            .py(px(3.))
                            .rounded(px(7.))
                            .bg(rgba(0x6ee5c418)),
                    )
                    .child(
                        tool(
                            "replay-settings",
                            I::SlidersHorizontal,
                            "皮肤、故事板和打击音效",
                        )
                        .when(self.options_open, |el| {
                            el.bg(rgb(SOFT)).text_color(rgb(ACCENT))
                        })
                        .on_click(cx.listener(|s, _, w, cx| {
                            w.focus(&s.focus, cx);
                            s.options_open = !s.options_open;
                            cx.notify();
                        }))
                        .test_support(),
                    )
                    .id("replay-player")
                    .tooltip(move |w, cx| Tooltip::new(name.clone()).build(w, cx))
                    .test_support(),
            )
    }

    fn replay_stage(
        &self,
        track: &ReplayTrack,
        sample: Sample,
        position: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = &self.player;
        let visible = track.options.background_visible();
        let story = track
            .storyboard
            .as_ref()
            .filter(|s| track.options.storyboard && s.has_visuals());
        // 拖动时预览物件，松开后只提交最后一次视频定位，避免每个鼠标事件重启解码。
        let movie = track
            .video
            .as_ref()
            .filter(|_| track.options.video_visible());
        let video = movie
            .filter(|_| self.scrub.is_none())
            .and_then(|movie| movie.layer(position, window, cx));
        // 视频自带不透明底色。全暗时只保留游戏层上方的故事板和音效。
        let bg = p
            .media
            .background
            .as_ref()
            .filter(|_| visible && video.is_none())
            .and_then(|bg| self.owner.upgrade()?.read(cx).images.preview(bg));
        let error = movie.and_then(|movie| movie.error());
        let story_warning = track
            .story_warning
            .as_deref()
            .filter(|_| track.options.storyboard);
        let notice = [track.warning.as_deref(), story_warning, error.as_deref()]
            .into_iter()
            .flatten()
            .map(str::to_owned)
            .reduce(|a, b| format!("{a}  ·  {b}"));
        let dim = !visible || bg.is_some() || story.is_some() || video.is_some();
        let animated = story.is_some() || video.is_some();
        let shade = track
            .options
            .dim
            .map_or(if animated { 0.47 } else { 0.8 }, |v| {
                v.min(100) as f32 / 100.
            });
        let status = if self.scrub.is_some() {
            "拖动预览"
        } else if p.playing {
            "正在回放"
        } else if p.position >= p.media.chart.duration {
            "回放结束"
        } else {
            "已暂停"
        };
        let status_color = if p.playing { MINT } else { GOLD };
        div()
            .id("replay-field")
            .relative()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .bg(linear_gradient(
                145.,
                linear_color_stop(rgb(PANEL), 0.),
                linear_color_stop(rgb(BG), 1.),
            ))
            .when_some(bg, |el, image| {
                el.child(
                    img(image)
                        .absolute()
                        .inset_0()
                        .size_full()
                        .object_fit(ObjectFit::Cover),
                )
            })
            .when_some(video, |el, layer| {
                el.child(div().absolute().inset_0().bg(rgb(0x05060b)).child(layer))
            })
            .when_some(story.filter(|_| visible), |el, story| {
                el.child(div().absolute().inset_0().child(crate::storyboard::layer(
                    story.clone(),
                    position,
                    false,
                )))
            })
            .when(dim, |el| {
                el.child(div().absolute().inset_0().bg(rgb(0x090b18).opacity(shade)))
            })
            .child(div().absolute().inset_0().child(playfield::replay_field(
                p.media.chart.clone(),
                position,
                p.mods,
                track,
                track.options.skin_hud,
            )))
            .when_some(story, |el, story| {
                el.child(div().absolute().inset_0().child(crate::storyboard::layer(
                    story.clone(),
                    position,
                    true,
                )))
            })
            .child(
                row()
                    .absolute()
                    .top(px(12.))
                    .left(px(14.))
                    .right(px(14.))
                    .gap(px(9.))
                    .child(
                        row()
                            .flex_shrink_0()
                            .gap(px(7.))
                            .px(px(10.))
                            .py(px(5.))
                            .rounded(px(8.))
                            .bg(rgba(0x090b18aa))
                            .child(div().size(px(7.)).rounded_full().bg(rgb(status_color)))
                            .child(strong(status, 12., INK))
                            .when(!p.has_audio(), |row| row.child(text("无音频", 12., GOLD))),
                    )
                    .when_some(notice.as_ref(), |r, msg| {
                        let tip = msg.clone();
                        r.child(
                            row()
                                .id("replay-note")
                                .gap(px(5.))
                                .min_w_0()
                                .px(px(9.))
                                .py(px(4.))
                                .bg(rgba(0x090b18a0))
                                .rounded(px(7.))
                                .child(icon(I::TriangleAlert, 14., GOLD))
                                .child(text(msg.clone(), 12., GOLD).min_w_0().truncate())
                                .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx)),
                        )
                    }),
            )
            .child(
                row()
                    .absolute()
                    .bottom(px(10.))
                    .left(px(15.))
                    .gap(px(6.))
                    .child(icon(I::Film, 13., MUTED))
                    .child(text(
                        format!(
                            "{} / {} 帧",
                            if position < track.data.first_ms {
                                0
                            } else {
                                sample.frame_index + 1
                            },
                            track.data.frame_count()
                        ),
                        12.,
                        MUTED,
                    )),
            )
            .child(self.mistake_controls(track, position, cx))
            .child(score_badge(track, position))
            .on_click(cx.listener(|s, _, w, cx| {
                w.focus(&s.focus, cx);
                s.player.toggle_play();
                cx.notify();
            }))
    }

    fn replay_panel(
        &self,
        track: &ReplayTrack,
        sample: Sample,
        width: f32,
        short: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let data = &track.data;
        let position = self.scrub.unwrap_or(self.player.position);
        let stats = track.judgements.at(position);
        let total = |label: &'static str, value: String| {
            col()
                .flex_1()
                .min_w_0()
                .child(text(label, 12., MUTED))
                .child(strong(value, if short { 18. } else { 22. }, INK).truncate())
        };
        let totals = row()
            .gap(px(12.))
            .flex_shrink_0()
            .child(total("当前连击", format!("{}×", stats.combo)))
            .child(divider().h(px(28.)))
            .child(total("准确率", format!("{:.2}%", stats.accuracy * 100.)))
            .child(divider().h(px(28.)))
            .child(total(
                "UR",
                track
                    .judgements
                    .ur(position)
                    .map_or("—".into(), |v| format!("{v:.1}")),
            ));
        let stats_row = row().justify_between().children(
            [
                ("300", stats.great, BLUE),
                ("100", stats.ok, MINT),
                ("50", stats.meh, GOLD),
                ("Miss", stats.miss, ACCENT),
            ]
            .into_iter()
            .map(|(label, n, color)| {
                row()
                    .gap(px(4.))
                    .child(text(label, 11., color))
                    .child(strong(n.to_string(), 13., INK))
            }),
        );
        let original = format!("原局  {} 分  ·  {}×", data.score, data.max_combo);
        let counts = &data.recorded;
        let end = track.judgements.at(data.last_ms);
        let differences = track.judgements.slider_differences.clone();
        let same_grades = (counts.great, counts.ok, counts.meh, counts.miss)
            == (end.great, end.ok, end.meh, end.miss);
        let tip = format!(
            "300 / 100 / 50 / Miss  ·  最高连击\n原局  {} / {} / {} / {}  ·  {}×\n回放  {} / {} / {} / {}  ·  {}×",
            counts.great,
            counts.ok,
            counts.meh,
            counts.miss,
            data.max_combo,
            end.great,
            end.ok,
            end.meh,
            end.miss,
            end.max_combo
        );
        let check = track.judgements.aligned;
        let detail = row()
            .gap(px(4.))
            .child(text(original, 11., MUTED).truncate().flex_1().min_w_0())
            .child(strong(
                if check {
                    "统计吻合"
                } else if !same_grades {
                    "判定有差异"
                } else if end.max_combo != data.max_combo {
                    "连击有差异"
                } else if track.judgements.sliders_aligned() == Some(false) {
                    "滑条有差异"
                } else {
                    "结果仅供参考"
                },
                11.,
                if check { MINT } else { GOLD },
            ))
            .id("replay-alignment")
            .tooltip(move |w, cx| {
                let mut details = tip.clone();
                match differences.as_deref() {
                    Some([]) => details.push_str("\n滑条明细吻合"),
                    None => details.push_str("\n录像未提供滑条明细"),
                    Some(rows) => {
                        details.push_str("\n滑条差异 · 原局 / 回放");
                        for (name, original, computed) in rows {
                            details.push_str(&format!("\n{name}  {original} / {computed}"));
                        }
                    }
                }
                details.push_str("\nUR 为命中时间标准差的 10 倍。");
                Tooltip::new(details).build(w, cx)
            })
            .test_support();
        let keys = col()
            .gap(px(if short { 5. } else { 9. }))
            .flex_shrink_0()
            .child(
                row()
                    .gap(px(6.))
                    .child(caption(I::Keyboard, "实时按键"))
                    .child(space())
                    .child(
                        strong(sample.kps.to_string(), if short { 21. } else { 25. }, MINT)
                            .id("replay-kps")
                            .test_support(),
                    )
                    .child(strong("KPS", 12., MUTED)),
            )
            .child(
                row()
                    .id("replay-keys")
                    .gap(px(9.))
                    .child(keycap("左键", sample.left, ACCENT, short))
                    .child(keycap("右键", sample.right, BLUE, short))
                    .tooltip(|w, cx| {
                        Tooltip::new("显示左右操作和原局过去一秒的按下次数。左右键表示游戏操作，不区分鼠标和键盘。").build(w, cx)
                    })
                    .test_support(),
            );
        col()
            .w(px(width))
            .flex_shrink_0()
            .min_h_0()
            .px(px(if short { 14. } else { 18. }))
            .py(px(if short { 8. } else { 17. }))
            .gap(px(if short { 5. } else { 12. }))
            .bg(rgb(PANEL))
            .border_l_1()
            .border_color(rgb(LINE))
            .child(
                col()
                    .flex_shrink_0()
                    .gap(px(4.))
                    .child(totals)
                    .child(stats_row)
                    .child(detail),
            )
            .child(rule())
            .child(keys)
            .child(interval_card(data, sample.press_count))
            .child(rule())
            .child(self.replay_rates(data.rate_at(position), cx))
            .child(self.replay_loop(cx))
    }

    fn replay_rates(&self, clock_rate: f32, cx: &mut Context<Self>) -> Div {
        let pitch = self
            .player
            .replay
            .as_ref()
            .and_then(|r| r.data.music_pitch());
        let rate_hint = match pitch {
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
                    .child(text(format!("原局 {clock_rate:.2}×"), 12., MUTED).flex_shrink_0()),
            )
            .child(
                row()
                    .rounded(px(10.))
                    .p(px(3.))
                    .bg(rgb(BG))
                    .children(buttons),
            )
    }

    fn replay_loop(&self, cx: &mut Context<Self>) -> Div {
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
                            p.position + 100. <= p.media.chart.duration
                        } else {
                            p.position >= p.loop_start.unwrap_or(0.) + 100.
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

    fn replay_controls(&self, short: bool, position: f32, cx: &mut Context<Self>) -> Div {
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
                .w(px(79.))
                .text_right()
                .flex_shrink_0(),
            )
            .child(replay_timeline(p, position, cx).test_support())
            .child(text(timer((p.media.chart.duration / 1000.) as u32), 13., MUTED).flex_shrink_0())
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

fn score_badge(track: &ReplayTrack, ms: f32) -> impl IntoElement + use<> {
    let points = track.score.at(ms);
    let agrees = track.score.agrees(&track.data);
    let note = track
        .score
        .note
        .unwrap_or("根据回放中的判定、连击和 Mods 计算分数");
    let summary = match agrees {
        Some(true) => "回放结束时的分数与原局一致",
        Some(false) => "回放结束时的分数与原局有差异",
        None => "本局仅显示录像结算分数",
    };
    let in_skin = track.options.skin_hud
        && track.skin.as_ref().is_some_and(|skin| skin.shows_score())
        && points.is_some();
    let (label, value, tint) = match points {
        Some(n) => (
            match (in_skin, agrees) {
                (true, Some(true)) => "回放分数 · 与原局一致",
                (true, _) => "预估分数 · 与原局有差异",
                (_, Some(true)) => "回放分数",
                _ => "预估分数",
            },
            format!("{n:08}"),
            if agrees == Some(true) { MINT } else { GOLD },
        ),
        None => ("原局总分", format!("{:08}", track.data.score), MUTED),
    };
    let end = track.score.at(track.data.last_ms);
    let multiplier = track.score.multiplier;
    let original = track.data.score;
    row()
        .absolute()
        .bottom(px(13.))
        .right(px(14.))
        .gap(px(9.))
        .px(px(11.))
        .py(px(5.))
        .rounded(px(9.))
        .bg(rgba(0x090b18ce))
        .id("replay-current-score")
        .child(text(label, 12., tint))
        .when(!in_skin, |el| el.child(strong(value, 18., INK)))
        .tooltip(move |w, cx| {
            let details = match (end, multiplier) {
                (Some(terminal), Some(ratio)) => format!(
                    "{summary}\n原局 {original}  ·  回放 {terminal}\n分差 {:+}  ·  计分倍率 {ratio:.3}×\n{note}",i128::from(terminal)-i128::from(original)
                ),
                _ => format!("{summary}\n{note}"),
            };
            Tooltip::new(details).build(w, cx)
        })
        .test_support()
}

fn keycap(label: &'static str, held: bool, tint: u32, short: bool) -> impl IntoElement {
    let c = rgb(tint);
    motion::spring(
        label,
        row()
            .h(px(if short { 37. } else { 49. }))
            .min_w_0()
            .flex_1()
            .justify_center()
            .gap(px(8.))
            .rounded(px(10.))
            .border_1()
            .border_color(c.opacity(if held { 1. } else { 0.35 }))
            .bg(c.opacity(if held { 1. } else { 0.08 }))
            .child(
                div()
                    .size(px(6.))
                    .rounded_full()
                    .bg(rgb(if held { BG } else { tint })),
            )
            .child(strong(label, 14., if held { BG } else { tint })),
        if held { 1. } else { 0. },
        None,
        |el, t| el.top(px(2. * t)),
    )
}

const INTERVALS: usize = 32;

fn interval_card(data: &Arc<Replay>, end: usize) -> Div {
    let latest = data.presses()[..end].last().and_then(|p| p.interval_ms);
    let hint = "相邻两次按下的真实间隔，图中超过 250 ms 的间隔显示在顶端。点的颜色对应左右键。";
    let plot =
        div()
            .min_h_0()
            .flex_1()
            .rounded(px(8.))
            .bg(rgb(BG))
            .p(px(6.))
            .id("replay-intervals")
            .relative()
            .child(interval_plot(data.clone(), end))
            .when(end < 2, |r| {
                r.child(row().absolute().inset_0().justify_center().child(text(
                    "等待按键",
                    12.,
                    FAINT,
                )))
            })
            .tooltip(move |w, cx| Tooltip::new(hint).build(w, cx))
            .test_support();
    col()
        .min_h_0()
        .flex_1()
        .gap(px(5.))
        .child(
            row()
                .child(caption(I::ChartLine, "按键间隔"))
                .child(space())
                .child(strong(
                    latest.map_or_else(|| "—".into(), |n| format!("{n:.0} ms")),
                    13.,
                    INK,
                )),
        )
        .child(plot)
        .child(
            row()
                .child(text(format!("最近 {INTERVALS} 次 · 0–250 ms"), 11., FAINT))
                .child(space())
                .child(text(format!("累计 {end} 次"), 11., MUTED)),
        )
}

fn interval_plot(data: Arc<Replay>, end: usize) -> impl IntoElement {
    // 每帧只访问游标之前的有限窗口，长谱面和频繁跳转也不需要重扫回放。
    canvas(
        |_, _, _| (),
        move |b, _, w, _| {
            for frac in [0.25, 0.5, 0.75] {
                w.paint_quad(fill(
                    Bounds::new(
                        point(b.left(), b.top() + b.size.height * frac),
                        size(b.size.width, px(1.)),
                    ),
                    rgba(0xffffff13),
                ));
            }
            let mut stroke = PathBuilder::stroke(px(1.7));
            let mut count = 0;
            let points = || {
                data.presses()[end.saturating_sub(INTERVALS)..end]
                    .iter()
                    .rev()
                    .enumerate()
                    .filter_map(|(i, press)| {
                        let ms = press.interval_ms?;
                        let x = b.right()
                            - px(3.)
                            - (b.size.width - px(6.)) * (i as f32 / (INTERVALS - 1) as f32);
                        let y = b.bottom()
                            - px(3.)
                            - (b.size.height - px(6.)) * (ms / 250.).clamp(0., 1.);
                        Some((point(x, y), if press.left { ACCENT } else { BLUE }))
                    })
            };
            for (pt, _) in points() {
                if count == 0 {
                    stroke.move_to(pt)
                } else {
                    stroke.line_to(pt)
                }
                count += 1;
            }
            if count >= 2
                && let Ok(path) = stroke.build()
            {
                w.paint_path(path, rgba(0xd4cbee99));
            }
            for (i, (pt, tint)) in points().enumerate() {
                let r = if i == 0 { px(3.) } else { px(2.) };
                w.paint_quad(quad(
                    Bounds::new(pt - point(r, r), size(r * 2., r * 2.)),
                    r,
                    rgb(tint),
                    px(0.),
                    transparent_black(),
                    BorderStyle::default(),
                ));
            }
        },
    )
    .size_full()
}

// 拖动时更新预览位置，松开鼠标才实际跳转一次，避免连续重建音频解码器。
fn replay_timeline(p: &Player, position: f32, cx: &mut Context<Playback>) -> Stateful<Div> {
    let chart = p.media.chart.clone();
    let duration = chart.duration.max(1.);
    let mistakes = p.replay.as_ref().unwrap().mistakes.clone();
    let progress = position / duration;
    let a = p.loop_start.map(|ms| ms / duration);
    let b = p.loop_end.map(|ms| ms / duration);
    let area = Rc::new(Cell::new((0f32, 1f32, 0f32)));
    let coords = area.clone();
    let fraction = move |x: Pixels| {
        let (left, width, _) = coords.get();
        ((f32::from(x) - left) / width).clamp(0., 1.)
    };
    let markers = area.clone();
    let finish = || {
        let fraction = fraction.clone();
        cx.listener(move |s, e: &MouseUpEvent, _, cx| {
            if s.scrub.take().is_some() {
                s.player.seek(fraction(e.position.x) * duration);
                cx.notify();
            }
        })
    };

    div()
        .id("replay-timeline")
        .min_w_0()
        .flex_1()
        .h(px(46.))
        .cursor_pointer()
        .child(
            canvas(
                move |bounds, _, _| {
                    area.set((
                        f32::from(bounds.left()),
                        f32::from(bounds.size.width).max(1.),
                        f32::from(bounds.bottom()),
                    ));
                },
                move |bounds, _, w, _| {
                    let at = |frac: f32| bounds.left() + bounds.size.width * frac;
                    let step = bounds.size.width / chart.density.len().max(1) as f32;
                    if let (Some(start), Some(end)) = (a, b) {
                        w.paint_quad(fill(
                            Bounds::new(
                                point(at(start), bounds.top()),
                                size(at(end) - at(start), bounds.size.height),
                            ),
                            rgb(MINT).opacity(0.11),
                        ));
                    }
                    for (i, &level) in chart.density.iter().enumerate() {
                        let h = px(4. + level * 30.);
                        let x = bounds.left() + step * i as f32;
                        let rect = Bounds::new(
                            point(x, bounds.center().y - h / 2.),
                            size((step - px(1.2)).max(px(1.)), h),
                        );
                        w.paint_quad(quad(
                            rect,
                            px(1.6),
                            rgb(if x < at(progress) { PINK } else { 0x484c61 }),
                            px(0.),
                            transparent_black(),
                            BorderStyle::default(),
                        ));
                    }
                    for &t in mistakes.iter() {
                        w.paint_quad(fill(
                            Bounds::new(
                                point(at(t) - px(1.), bounds.bottom() - px(5.)),
                                size(px(2.), px(5.)),
                            ),
                            rgb(GOLD),
                        ));
                    }
                    for (frac, tint) in [(a, MINT), (b, GOLD), (Some(progress), INK)] {
                        if let Some(frac) = frac {
                            let pt = point(at(frac) - px(1.), bounds.top());
                            w.paint_quad(fill(
                                Bounds::new(pt, size(px(2.), bounds.size.height)),
                                rgb(tint),
                            ));
                            w.paint_quad(fill(
                                Bounds::new(pt - point(px(2.), px(0.)), size(px(6.), px(4.))),
                                rgb(tint),
                            ));
                        }
                    }
                },
            )
            .size_full(),
        )
        .on_mouse_down(
            MouseButton::Left,
            cx.listener({
                let fraction = fraction.clone();
                move |s, e: &MouseDownEvent, w, cx| {
                    w.focus(&s.focus, cx);
                    let (_, width, bottom) = markers.get();
                    let ms = fraction(e.position.x) * duration;
                    // 只把最下方的金色标记当作循环入口，密度柱仍可精确拖动。
                    if bottom - f32::from(e.position.y) <= 8.
                        && let Some(i) = s.player.nearest_mistake(ms, 4. * duration / width)
                    {
                        s.scrub = None;
                        s.player.review_mistake(i);
                    } else {
                        s.scrub = Some(ms);
                    }
                    cx.notify();
                }
            }),
        )
        .on_mouse_move(cx.listener({
            let fraction = fraction.clone();
            move |s, e: &MouseMoveEvent, _, cx| {
                if s.scrub.is_some() {
                    s.scrub = e.dragging().then(|| fraction(e.position.x) * duration);
                    cx.notify();
                }
            }
        }))
        .on_mouse_up(MouseButton::Left, finish())
        .on_mouse_up_out(MouseButton::Left, finish())
}
