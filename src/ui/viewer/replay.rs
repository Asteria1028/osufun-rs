//! 真实回放的画布、操作面板和时间轴。进度与 A/B 标记使用谱面时间，
//! 键速、间隔统计使用原局的真实时间，慢放时依然可与正常播放直接对比。
use super::*;
mod analysis;
mod clips;
mod comparison;
mod lanes;
mod options;
mod stage;
mod statistics;
mod transport;
use crate::{
    preview::recording::ReplayTrack,
    replay::{Replay, Sample},
};
use std::sync::Arc;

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
    pub(super) fn replay_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let viewport = window.viewport_size();
        let short = f32::from(viewport.height) < 725.;
        let comparing = self.comparison.is_some() && !self.options_open;
        if comparing && !self.clips_open() {
            self.sync_segment();
        }
        if let Some(track) = self.player.replay.as_ref()
            && track.lanes.is_some()
        {
            return self.input_view(track, f32::from(viewport.width), short, cx);
        }
        let analyzing = self.review.open && !self.options_open;
        let pane = if analyzing {
            self.review.update_trace(&self.player);
            (f32::from(viewport.width) * 0.27).clamp(306., 382.)
        } else if comparing {
            (f32::from(viewport.width) * 0.28).clamp(324., 386.)
        } else {
            (f32::from(viewport.width) * 0.235).clamp(284., 350.)
        };
        let p = &self.player;
        let track = p
            .replay
            .as_ref()
            .expect("replay view requires a loaded replay");
        // 只改变当前帧的采样时间，实际播放时钟在拖动过程中继续前进。
        let position = self.scrub.unwrap_or(p.position());
        col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .child(self.replay_header(track, position, pane, short, cx))
            .child(rule())
            .child(
                row()
                    .flex_1()
                    .min_h_0()
                    .items_stretch()
                    .child(
                        col()
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .child(
                                self.replay_stage(track, position, window, cx)
                                    .test_support(),
                            )
                            .when(analyzing, |column| {
                                let narrow = f32::from(viewport.width) < 1180.;
                                column.child(self.trends(track, position, short, narrow, cx))
                            }),
                    )
                    .child(motion::enter(
                        if self.clips_open() {
                            "replay-clips-panel"
                        } else if self.options_open {
                            "replay-options"
                        } else if analyzing {
                            "review-panel"
                        } else if comparing {
                            "comparison-panel"
                        } else {
                            "replay-stats"
                        },
                        if self.clips_open() {
                            self.clips_panel(pane, cx)
                        } else if self.options_open {
                            self.options_panel(track, pane, short, cx)
                        } else if analyzing {
                            self.review_panel(track, pane, short, position, cx)
                        } else if comparing {
                            self.comparison_panel(track, pane, short, position, cx)
                        } else {
                            self.replay_panel(track, track.data.sample(position), pane, short, cx)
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

    fn compare_button(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        button("replay-compare")
            .px(px(9.))
            .bg(rgb(if self.comparison.is_some() {
                0x203647
            } else {
                CARD
            }))
            .child(icon(I::Layers, 16., BLUE))
            .child(strong(
                if self.comparison.is_some() {
                    "退出对比"
                } else {
                    "对比"
                },
                13.,
                BLUE,
            ))
            .tooltip(|w, cx| Tooltip::new("按谱面时间同步另一局回放").build(w, cx))
            .on_click(cx.listener(|s, _, w, cx| {
                w.focus(&s.focus, cx);
                s.toggle_comparison(cx);
            }))
            .test_support()
    }

    fn replay_header(
        &self,
        track: &ReplayTrack,
        position: f32,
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
        let adjustments = self.player.mods.da;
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
                    .child(strong("换回放", 13., ACCENT))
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
                        let mut info = format!("原局 Mods  ·  {mods}");
                        if adjustments.active() {
                            info.push('\n');
                            for field in crate::preview::Parameter::ALL {
                                if let Some(v) = adjustments.get(field) {
                                    info.push_str(&format!("{} {v:.1}   ", field.label()));
                                }
                            }
                        }
                        Tooltip::new(info).build(w, cx)
                    })
                    .test_support(),
            )
            .child(self.compare_button(cx))
            .child(
                button("replay-analysis")
                    .bg(rgb(if self.review.open { SOFT } else { CARD }))
                    .px(px(10.))
                    .child(icon(I::ChartSpline, 16., ACCENT))
                    .child(strong(
                        if self.review.open {
                            "退出复盘"
                        } else {
                            "复盘"
                        },
                        13.,
                        ACCENT,
                    ))
                    .tooltip(|w, cx| Tooltip::new("查看失误、瞄准、手速与局内曲线").build(w, cx))
                    .on_click(cx.listener(|s, _, w, cx| {
                        w.focus(&s.focus, cx);
                        s.toggle_review(cx);
                    }))
                    .test_support(),
            )
            .child(
                row()
                    .w(px(pane))
                    .flex_shrink_0()
                    .gap(px(9.))
                    .pr(px(16.))
                    .child(divider().mr(px(7.)))
                    .child(
                        col()
                            .min_w_0()
                            .flex_1()
                            .child(
                                strong(name.clone(), 14., INK)
                                    .min_w_0()
                                    .truncate()
                                    .id("replay-player-name")
                                    .tooltip(move |w, cx| Tooltip::new(name.clone()).build(w, cx)),
                            )
                            .child(stage::score_badge(track, position)),
                    )
                    .child(
                        strong(if data.is_lazer { "lazer" } else { "stable" }, 12., MINT)
                            .px(px(8.))
                            .py(px(3.))
                            .rounded(px(7.))
                            .bg(rgba(0x6ee5c418)),
                    )
                    .child(
                        button("replay-settings")
                            .px(px(8.))
                            .gap(px(4.))
                            .child(icon(
                                I::SlidersHorizontal,
                                16.,
                                if self.options_open { ACCENT } else { MUTED },
                            ))
                            .child(strong(
                                "设置",
                                12.,
                                if self.options_open { ACCENT } else { MUTED },
                            ))
                            .tooltip(|w, cx| Tooltip::new("皮肤、故事板和打击音效").build(w, cx))
                            .when(self.options_open, |el| {
                                el.bg(rgb(SOFT)).text_color(rgb(ACCENT))
                            })
                            .on_click(cx.listener(|s, _, w, cx| {
                                w.focus(&s.focus, cx);
                                s.close_clips();
                                s.options_open = !s.options_open;
                                s.review.hover = None;
                                s.review.dragging = false;
                                s.scrub = None;
                                cx.notify();
                            }))
                            .test_support(),
                    )
                    .id("replay-player")
                    .test_support(),
            )
    }
}
