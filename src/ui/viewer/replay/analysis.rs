//! 复盘沿用原来的回放画布与播放控制条。右侧只切换分析内容，曲线共用同一播放头。
use super::*;
use crate::preview::recording::{
    aim::Filter,
    analysis::{Analysis, Metric, Trace},
    judgement::{Event, Part},
};

mod aim;
mod keys;
mod trends;

fn value(label: &'static str, content: String, color: u32, short: bool) -> Div {
    col()
        .flex_1()
        .min_w_0()
        .child(text(label, 11., MUTED).truncate())
        .child(strong(content, if short { 16. } else { 19. }, color).truncate())
}

fn percent(v: Option<f32>) -> String {
    v.map_or_else(|| "—".into(), |v| format!("{v:.1}%"))
}

impl Playback {
    pub(super) fn review_panel(
        &self,
        track: &ReplayTrack,
        width: f32,
        short: bool,
        position: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let tabs = row()
            .w_full()
            .bg(rgb(BG))
            .rounded(px(10.))
            .p(px(3.))
            .flex_shrink_0()
            .children(
                [
                    ("review-aim", "击打分析", I::Crosshair, false),
                    ("review-keys", "实战手速", I::Keyboard, true),
                ]
                .into_iter()
                .map(|(id, label, glyph, keys)| {
                    let selected = self.review.keys == keys;
                    button(id)
                        .flex_1()
                        .h(px(if short { 28. } else { 32. }))
                        .when(selected, |e| e.bg(rgb(RAISED)))
                        .child(icon(glyph, 15., if selected { ACCENT } else { FAINT }))
                        .child(strong(label, 13., if selected { INK } else { MUTED }))
                        .on_click(cx.listener(move |s, _, w, cx| {
                            w.focus(&s.focus, cx);
                            if s.review.keys != keys {
                                s.review.keys = keys;
                                s.choose_metric(if keys { Metric::Kps } else { Metric::Combo }, cx);
                                s.review.hover = None;
                                cx.notify();
                            }
                        }))
                        .test_support()
                }),
            );
        let column = col()
            .w(px(width))
            .min_h_0()
            .flex_shrink_0()
            .px(px(if short { 12. } else { 16. }))
            .py(px(if short { 9. } else { 14. }))
            .gap(px(if short { 7. } else { 12. }))
            .bg(rgb(PANEL))
            .border_l_1()
            .border_color(rgb(LINE))
            .child(tabs);
        let Some(info) = &self.review.data else {
            return if self.review.failed {
                column.child(empty(I::CircleAlert, "无法分析本局", "请重新打开这场回放"))
            } else {
                column.child(loading("正在分析本局输入…"))
            };
        };
        if self.review.keys {
            column.child(motion::enter(
                "review-speed-content",
                self.keys_panel(info, position, short, cx),
                5.,
                0,
            ))
        } else {
            column.child(motion::enter(
                "review-aim-content",
                self.aim_panel(track, info, position, short, window, cx),
                5.,
                0,
            ))
        }
    }

    fn locate_review_event(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.scrub = None;
        self.review.dragging = false;
        self.review.hover = None;
        self.review.locate(&mut self.player, index);
        cx.notify();
    }

    pub(super) fn inspect_ms(&mut self, ms: f32, cx: &mut Context<Self>) {
        self.scrub = None;
        self.review.dragging = false;
        self.review.inspect(&mut self.player, ms);
        cx.notify();
    }

    fn loop_button(&self, at: f32, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let looping = self.player.loop_end.is_some();
        button("review-loop")
            .h(px(28.))
            .px(px(10.))
            .bg(rgb(if looping { RAISED } else { SOFT }))
            .child(icon(I::Repeat, 14., if looping { MINT } else { ACCENT }))
            .child(strong(
                if looping {
                    "清除循环"
                } else {
                    "循环回看"
                },
                12.,
                if looping { MINT } else { ACCENT },
            ))
            .on_click(cx.listener(move |s, _, w, cx| {
                w.focus(&s.focus, cx);
                if looping {
                    s.player.clear_loop();
                } else {
                    s.review.center(at, s.player.media.chart.duration);
                    s.player.review_at(at);
                }
                cx.notify();
            }))
            .test_support()
    }
}
