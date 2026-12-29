//! 四个模式共用大画面底栏。浮层只拦截画布上的点击，选区间时仍能拖动时间轴。
use super::*;

impl Playback {
    pub(super) fn tools_button(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let open = self.tools_open();
        let marked = self.player.loop_start.is_some();
        let rate = self.player.watch_rate;
        let tone = if open {
            ACCENT
        } else if marked || rate != 1. {
            MINT
        } else {
            INK
        };
        button("replay-tools")
            .bg(rgb(if open { SOFT } else { CARD }))
            .w(px(80.))
            .gap(px(4.))
            .child(icon(if marked { I::Repeat } else { I::Gauge }, 15., tone))
            .child(strong(format!("{rate}×"), 12., tone))
            .child(icon(
                if open { I::ChevronDown } else { I::ChevronUp },
                13.,
                tone,
            ))
            .tooltip(|w, cx| Tooltip::new("观看倍速与区间循环").build(w, cx))
            .on_click(cx.listener(|s, _, w, cx| {
                w.focus(&s.focus, cx);
                s.toggle_tools(cx);
            }))
            .test_support()
    }

    pub(super) fn wide_replay(
        &self,
        stage: impl IntoElement,
        track: &ReplayTrack,
        position: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let field = col()
            .relative()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .child(stage)
            .when(self.tools_open(), |layer| {
                let content = panel()
                    .id("replay-tools-panel")
                    .w(px(344.))
                    .p(px(15.))
                    .gap(px(12.))
                    .shadow_lg()
                    .occlude()
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(self.replay_rates(track.data.rate_at(position), cx))
                    .child(rule())
                    .child(self.replay_loop(cx))
                    .test_support();
                layer.child(
                    div()
                        .id("replay-tools-backdrop")
                        .absolute()
                        .inset_0()
                        .occlude()
                        .on_click(cx.listener(|s, _, w, cx| {
                            cx.stop_propagation();
                            w.focus(&s.focus, cx);
                            s.toggle_tools(cx);
                        }))
                        .child(
                            div()
                                .absolute()
                                .right(px(14.))
                                .bottom(px(10.))
                                .child(motion::enter("replay-tools-entry", content, 8., 0)),
                        )
                        .test_support(),
                )
            });
        col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .child(field)
            .child(self.replay_controls(true, position, cx))
    }
}
