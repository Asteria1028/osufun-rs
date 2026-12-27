use super::*;
mod adjustment;
mod replay;
use crate::studio::{Playback, PreviewState};
use crate::{
    playfield,
    preview::{Mods, Parameter, Player},
};
use std::{cell::Cell, rc::Rc};

fn timeline(player: &Player, cx: &mut Context<Playback>) -> Stateful<Div> {
    let chart = player.media.chart.clone();
    let progress = player.position() / chart.duration;
    let range = Rc::new(Cell::new((0., 1.)));
    let click = range.clone();
    div()
        .id("timeline")
        .flex_1()
        .min_w_0()
        .h(px(44.))
        .cursor_pointer()
        .child(
            canvas(
                move |b, _, _| {
                    range.set((f32::from(b.left()), f32::from(b.size.width)));
                },
                move |b, _, window, _| {
                    let step = b.size.width / chart.density.len() as f32;
                    for (i, &level) in chart.density.iter().enumerate() {
                        let h = px(4. + level * 31.);
                        let left = b.left() + step * i as f32;
                        let bg = if i as f32 / (chart.density.len() as f32) < progress {
                            PINK
                        } else {
                            0x484c61
                        };
                        let area = Bounds::new(
                            point(left, b.center().y - h / 2.),
                            size((step - px(1.2)).max(px(1.)), h),
                        );
                        window.paint_quad(quad(
                            area,
                            px(1.6),
                            rgb(bg),
                            px(0.),
                            transparent_black(),
                            BorderStyle::default(),
                        ));
                    }
                    let marker = point(b.left() + b.size.width * progress, b.top() + px(1.));
                    window.paint_quad(fill(Bounds::new(marker, size(px(2.), px(42.))), rgb(INK)));
                },
            )
            .size_full(),
        )
        .on_click(cx.listener(move |s, e: &ClickEvent, _, cx| {
            let (x, width) = click.get();
            let progress = ((f32::from(e.position().x) - x) / width.max(1.)).clamp(0., 1.);
            let p = &mut s.player;
            p.seek(progress * p.media.chart.duration);
            cx.notify();
        }))
}

impl Render for Playback {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !window.is_visible() {
            self.scrub = None;
            self.review.dragging = false;
            self.review.hover = None;
        }
        // 子实体自己续订播放帧。隐藏时停止请求，恢复后 tick 按音频时钟校准。
        let p = &mut self.player;
        if window.is_visible() {
            p.tick();
            if p.playing {
                window.request_animation_frame();
            }
        }
        if p.replay.is_some() {
            return self.replay_view(window, cx);
        }
        let dance = p.dance().unwrap_or(false);
        let bg = p
            .media
            .background
            .as_ref()
            .and_then(|bg| self.owner.upgrade()?.read(cx).images.preview(bg));
        let scene = div()
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .when_some(bg, |el, image| {
                el.child(
                    img(image)
                        .absolute()
                        .inset_0()
                        .size_full()
                        .object_fit(ObjectFit::Cover),
                )
            })
            .child(div().absolute().inset_0().bg(rgba(0x090b18cc)))
            .child(div().absolute().inset_0().child(playfield::field(
                p.media.chart.clone(),
                p.position(),
                p.mods,
                dance,
            )))
            .child(
                row()
                    .absolute()
                    .top(px(16.))
                    .left(px(18.))
                    .gap(px(7.))
                    .child(div().size(px(7.)).rounded_full().bg(rgb(if p.playing {
                        MINT
                    } else {
                        GOLD
                    })))
                    .child(strong(
                        match (dance, p.playing) {
                            (true, true) => "轨迹演示",
                            (true, false) => "轨迹演示 · 已暂停",
                            (false, true) => "自动预览",
                            (false, false) => "已暂停",
                        },
                        12.,
                        INK,
                    ))
                    .when(!p.has_audio(), |el| {
                        el.child(text(" · 无可用音频", 12., GOLD))
                    }),
            )
            .child(
                row()
                    .absolute()
                    .right(px(18.))
                    .top(px(14.))
                    .gap(px(6.))
                    .children(
                        Mods::OPTIONS
                            .into_iter()
                            .filter(|(id, _)| p.mods.active(id))
                            .map(|(id, _)| {
                                motion::enter(
                                    id,
                                    strong(id, 12., ACCENT)
                                        .rounded(px(5.))
                                        .bg(rgba(0x261629d0))
                                        .px(px(7.))
                                        .py(px(3.)),
                                    -5.,
                                    0,
                                )
                            }),
                    ),
            );

        col()
            .flex_1()
            .min_h_0()
            .child(fade("playfield", scene))
            .child(motion::enter("controls", self.controls(cx), 7., 0))
    }
}

impl Playback {
    fn controls(&self, cx: &mut Context<Self>) -> Div {
        let p = &self.player;
        let play = if p.playing { I::Pause } else { I::Play };
        let dance = p.dance();
        row()
            .px(px(if dance.is_some() { 16. } else { 22. }))
            .gap(px(if dance.is_some() { 9. } else { 13. }))
            .h(px(80.))
            .flex_shrink_0()
            .bg(rgb(PANEL))
            .border_t_1()
            .border_color(rgb(LINE))
            .child(
                tool("restart", I::RotateCcw, "从头播放")
                    .on_click(cx.listener(|s, _, _, cx| {
                        let p = &mut s.player;
                        p.seek(0.);
                        if !p.playing {
                            p.toggle_play();
                        }
                        cx.notify();
                    }))
                    .test_support(),
            )
            .child(
                circle_button("play", 42.)
                    .bg(rgb(PINK))
                    .text_color(rgb(0x2c1020))
                    .hover(|h| h.bg(rgb(ACCENT)))
                    .child(Icon::new(play).size(px(17.)))
                    .tooltip(|w, cx| Tooltip::new("播放 / 暂停").build(w, cx))
                    .on_click(cx.listener(|s, _, w, cx| {
                        w.focus(&s.focus, cx);
                        let p = &mut s.player;
                        p.toggle_play();
                        cx.notify();
                    }))
                    .test_support(),
            )
            .child(strong(timer((p.position() / 1000.) as u32), 13., INK).w(px(40.)))
            .child(timeline(p, cx).test_support())
            .child(text(
                timer((p.media.chart.duration / 1000.) as u32),
                13.,
                MUTED,
            ))
            .when_some(dance, |row, on| {
                let fg = if on { MINT } else { MUTED };
                row.child(
                    button("preview-dance")
                        .px(px(8.))
                        .gap(px(5.))
                        .bg(rgb(CARD))
                        .child(motion::selection(on, SOFT))
                        .child(icon(I::Sparkles, 15., fg))
                        .child(strong("轨迹演示", 12., fg))
                        .tooltip(|w, cx| {
                            Tooltip::new("根据谱面生成平滑光标轨迹，仅用于预览").build(w, cx)
                        })
                        .on_click(cx.listener(|s, _, w, cx| {
                            w.focus(&s.focus, cx);
                            s.player.toggle_dance();
                            cx.notify();
                        }))
                        .test_support(),
                )
            })
            .child(
                tool(
                    "mute",
                    if p.muted || !p.has_audio() {
                        I::VolumeX
                    } else {
                        I::Volume2
                    },
                    if !p.has_audio() {
                        "音轨或设备不可用，正在静音预览"
                    } else {
                        "切换静音"
                    },
                )
                .on_click(cx.listener(|s, _, _, cx| {
                    let p = &mut s.player;
                    p.toggle_mute();
                    cx.notify();
                }))
                .test_support(),
            )
    }
}

impl Studio {
    fn mods_panel(&self, diff: &api::Difficulty, cx: &mut Context<Self>) -> Div {
        let buttons = Mods::OPTIONS.chunks(2).map(|pair| {
            row()
                .gap(px(8.))
                .flex_shrink_0()
                .children(pair.iter().map(|&(id, name)| {
                    let on = self.preview.mods().active(id);
                    button(id)
                        .flex_1()
                        .justify_start()
                        .px(px(10.))
                        .gap(px(9.))
                        .h(px(37.))
                        .bg(rgb(CARD))
                        .child(motion::selection(on, SOFT))
                        .border_1()
                        .border_color(rgb(if on { PINK } else { LINE }))
                        .child(strong(id, 13., if on { ACCENT } else { INK }))
                        .child(text(name, 12., if on { INK } else { MUTED }))
                        .on_click(cx.listener(move |s, _, _, cx| s.toggle_mod(id, cx)))
                        .test_support()
                }))
        });
        col()
            .gap(px(8.))
            .flex_shrink_0()
            .child(
                row()
                    .gap(px(10.))
                    .child(strong("Mods", 17., INK))
                    .child(
                        self.star_badge(self.inspector().difficulty, diff, true)
                            .id("preview-stars")
                            .tooltip(|w, cx| {
                                Tooltip::new("无 Mod 星级 → 当前星级，≈ 表示预估值").build(w, cx)
                            })
                            .test_support(),
                    )
                    .child(space())
                    .child(
                        button("reset-mods")
                            .h(px(26.))
                            .px(px(8.))
                            .text_color(rgb(MUTED))
                            .child("重置")
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.preview.da_edit = None;
                                s.set_mods(Mods::default(), cx);
                                cx.notify();
                            }))
                            .test_support(),
                    ),
            )
            .children(buttons)
    }

    pub(super) fn viewer(&self, pane: f32, cx: &mut Context<Self>) -> Div {
        if self.preview.is_replay() {
            return self.recording_page(cx);
        }
        let Some(map) = self.inspector().selected.as_ref() else {
            return div();
        };
        let Some(diff) = self.diff() else {
            return div();
        };
        let mut left = col()
            .flex_1()
            .min_w_0()
            .child(
                row()
                    .px(px(18.))
                    .h(px(60.))
                    .flex_shrink_0()
                    .gap(px(14.))
                    .child(
                        button("back")
                            .px(px(10.))
                            .child(icon(I::ArrowLeft, 18., INK))
                            .child("返回")
                            .tooltip(|w, cx| Tooltip::new("退出预览  Esc").build(w, cx))
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.close_preview(cx);
                                cx.notify();
                            }))
                            .test_support(),
                    )
                    .child(divider())
                    .child(strong(map.title.clone(), 16., INK).truncate())
                    .child(text(format!("[{}]", diff.version), 14., MUTED).truncate())
                    .child(space())
                    .child(strong(diff.mode_name(), 14., ACCENT)),
            )
            .child(rule());
        left = match self.preview.state() {
            PreviewState::Ready(view) => left.child(view.clone()),
            PreviewState::Failed(error) => left.child(
                empty(I::CloudOff, "无法加载该难度", error).flex_1().child(
                    action("retry-preview", I::RefreshCw, "重试", false)
                        .on_click(cx.listener(|s, _, _, cx| s.open_preview(cx))),
                ),
            ),
            PreviewState::Loading(label) => left.child(loading(label.clone()).flex_1()),
            PreviewState::Closed => return div(),
        };
        let mods = self.preview.mods();
        let rate = mods.speed();
        let bpm = self.inspector().detail.as_ref().unwrap().bpm * rate;
        let base = self
            .preview
            .playback()
            .and_then(|p| p.read(cx).player.media.preview_difficulty)
            .unwrap_or([diff.cs, diff.ar, diff.od, diff.hp]);
        let cs = if diff.mode == 3 {
            format!("{}K", diff.cs as u32)
        } else {
            format!("CS {:.1}", mods.parameter(Parameter::Cs, base[0]))
        };
        let edit = self.preview.da_edit.filter(|_| diff.mode == 0);
        let right = col()
            .w(px(pane))
            .flex_shrink_0()
            .px(px(19.))
            .py(px(16.))
            .gap(px(if edit.is_some() { 8. } else { 14. }))
            .bg(rgb(PANEL))
            .border_l_1()
            .border_color(rgb(LINE))
            .child(self.mods_panel(diff, cx))
            .child(
                row()
                    .justify_between()
                    .child(strong(format!("{rate}×"), 14., ACCENT))
                    .child(text(format!("{bpm:.0} BPM"), 13., INK))
                    .child(text(cs, 13., MUTED))
                    .child(text(
                        format!("AR {:.1}", mods.parameter(Parameter::Ar, base[1])),
                        13.,
                        MUTED,
                    ))
                    .when(diff.mode == 0, |row| row.child(self.da_button(cx))),
            )
            .when_some(edit, |panel, field| {
                panel.child(self.da_controls(field, base, cx))
            })
            .child(rule())
            .child(self.difficulties(cx))
            .child(
                action(
                    "preview-download",
                    I::Download,
                    format!("下载谱面 · {}", self.library.kind.title()),
                    true,
                )
                .h(px(40.))
                .on_click(cx.listener(|s, _, _, cx| {
                    if let Some(m) = s.inspector().selected.clone() {
                        s.enqueue(vec![m], cx)
                    }
                }))
                .test_support(),
            );
        row()
            .flex_1()
            .min_h_0()
            .items_stretch()
            .child(left)
            .child(right)
    }

    fn recording_page(&self, cx: &mut Context<Self>) -> Div {
        let page = col().flex_1().min_w_0().min_h_0();
        match self.preview.state() {
            PreviewState::Ready(view) => page.child(view.clone()),
            PreviewState::Closed => page,
            state => {
                let back = button("recording-cancel")
                    .px(px(12.))
                    .child(icon(I::ArrowLeft, 16., INK))
                    .child("返回")
                    .on_click(cx.listener(|s, _, w, cx| {
                        w.focus(&s.focus, cx);
                        s.close_preview(cx);
                        cx.notify();
                    }))
                    .test_support();
                let page = page
                    .child(
                        row()
                            .h(px(58.))
                            .px(px(16.))
                            .gap(px(12.))
                            .child(back)
                            .child(divider())
                            .child(strong("录像回放", 16., INK)),
                    )
                    .child(rule());
                match state {
                    PreviewState::Loading(text) => page.child(loading(text.clone()).flex_1()),
                    PreviewState::Failed(error) => page.child(
                        empty(
                            I::Film,
                            if self.preview.allow_input_only {
                                "原始谱面不可用"
                            } else {
                                "回放未能打开"
                            },
                            error,
                        )
                        .flex_1()
                        .child(
                            row()
                                .mt(px(12.))
                                .gap(px(10.))
                                .child(
                                    action("recording-file", I::FolderOpen, "打开其他回放", true)
                                        .on_click(
                                            cx.listener(|s, _, _, cx| s.pick_replay(false, cx)),
                                        )
                                        .test_support(),
                                )
                                .child(
                                    action("recording-map", I::Disc3, "选择原始谱面", false)
                                        .on_click(
                                            cx.listener(|s, _, _, cx| s.pick_replay(true, cx)),
                                        )
                                        .test_support(),
                                )
                                .when(self.preview.allow_input_only, |r| {
                                    r.child(
                                        action(
                                            "recording-inputs",
                                            I::ChartLine,
                                            "仅查看操作",
                                            false,
                                        )
                                        .on_click(
                                            cx.listener(|s, _, _, cx| s.watch_inputs_only(cx)),
                                        )
                                        .test_support(),
                                    )
                                }),
                        )
                        .child(text(
                            "也可以同时拖入 .osr 和对应的 .osz 或 .osu 文件",
                            12.,
                            MUTED,
                        )),
                    ),
                    _ => unreachable!(),
                }
            }
        }
    }
}
