//! 真实回放的画布、操作面板和时间轴。进度与 A/B 标记使用谱面时间，
//! 键速、间隔统计使用原局的真实时间，慢放时依然可与正常播放直接对比。
use super::*;
mod analysis;
mod clips;
mod comparison;
mod header;
mod lanes;
mod nearby;
mod options;
mod stage;
mod statistics;
mod transport;
use crate::{
    preview::recording::{ReplayTrack, aim::Filter, judgement::Part},
    replay::{Replay, Sample},
};
use std::sync::Arc;

fn part_name(part: Part) -> &'static str {
    match part {
        Part::Circle => "圆圈",
        Part::Head => "滑条头",
        Part::Tick => "滑条刻度",
        Part::Repeat(_) => "滑条折返",
        Part::Tail => "滑条尾",
        Part::Slider => "滑条",
        Part::Spinner => "转盘",
    }
}

fn category(f: Filter) -> (&'static str, u32) {
    match f {
        Filter::All => ("失分", INK),
        Filter::Ok => ("100", MINT),
        Filter::Meh => ("50", GOLD),
        Filter::Miss => ("Miss", CORAL),
        Filter::Tick => ("漏点", BLUE),
        Filter::Tail => ("掉尾", LILAC),
    }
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
                            self.review_panel(track, pane, short, position, window, cx)
                        } else if comparing {
                            self.comparison_panel(track, pane, short, position, cx)
                        } else {
                            self.replay_panel(
                                track,
                                track.data.sample(position),
                                pane,
                                short,
                                window,
                                cx,
                            )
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
}
