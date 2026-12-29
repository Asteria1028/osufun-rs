//! 兼容无谱面操作回放和同图双局对比。按视图状态选择画布及侧栏，避免为隐藏面板创建元素。
use super::*;
use crate::preview::recording::lanes::Inputs;
mod activity;
mod chart;
mod dual;
mod stage;
mod stats;
use chart::{intervals, lane_height, max_gap, position, tone};

impl Playback {
    pub(super) fn input_view(
        &self,
        t: &ReplayTrack,
        viewport: Size<Pixels>,
        short: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let ms = self.scrub.unwrap_or(self.player.position());
        let width = f32::from(viewport.width);
        let activity = !self.expanded
            && viewport.height >= px(840.)
            && !self.clips_open()
            && self.comparison.is_none()
            && t.lanes
                .as_ref()
                .is_some_and(|i| !i.map_clock() && i.activity.peak.count > 0);
        let pane = if self.comparison.is_some() {
            (width * 0.28).clamp(324., 386.)
        } else {
            (width * 0.25).clamp(284., 352.)
        };
        let info = if let Some(pair) = self.comparison.as_ref().and_then(|c| c.lanes()) {
            self.dual_stage(t, pair, ms, short)
        } else {
            self.input_stage(t, ms, short, activity, cx)
        };
        if self.expanded {
            return col()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .child(info)
                .child(self.replay_controls(true, ms, cx));
        }
        let header = self.input_header(t, short, cx);
        let side = if self.clips_open() {
            motion::enter("input-clips", self.clips_panel(pane, cx), 8., 0).into_any_element()
        } else if self.comparison.is_some() {
            motion::enter(
                "input-comparison",
                self.comparison_panel(t, pane, short, ms, cx),
                8.,
                0,
            )
            .into_any_element()
        } else {
            self.input_panel(t, pane, short, activity, ms, cx)
                .into_any_element()
        };
        self.input_layout(header, info, side, short, ms, cx)
    }

    fn input_header(&self, t: &ReplayTrack, short: bool, cx: &mut Context<Self>) -> Div {
        let input = t.lanes.as_ref().unwrap();
        let data = &t.data;
        let focus = self.focus.clone();
        let owner = self.owner.clone();
        let view = if input.input_only {
            "仅查看操作"
        } else {
            "操作回放"
        };
        row()
            .flex_shrink_0()
            .gap(px(10.))
            .px(px(13.))
            .h(px(if short { 54. } else { 64. }))
            .child(
                action("replay-back", I::ArrowLeft, "返回", false)
                    .on_click(move |_, w, cx| {
                        w.focus(&focus, cx);
                        let _ = owner.update(cx, |s, cx| {
                            s.close_preview(cx);
                            cx.notify()
                        });
                    })
                    .test_support(),
            )
            .child(strong(format!("{}  ·  {view}", input.title()), 15., ACCENT).flex_shrink_0())
            .child(divider())
            .child(
                col()
                    .min_w_0()
                    .flex_1()
                    .child(strong(t.title.clone(), 15., INK).truncate())
                    .when(!input.input_only, |c| {
                        c.child(
                            text(format!("{}  ·  [{}]", t.artist, t.version), 12., MUTED)
                                .truncate(),
                        )
                    }),
            )
            .child(
                text(t.mods_label.clone(), 12., BLUE)
                    .max_w(px(116.))
                    .truncate(),
            )
            .child(
                strong(data.player.clone(), 13., INK)
                    .max_w(px(155.))
                    .truncate(),
            )
            .when(t.clip_key.is_some(), |r| r.child(self.compare_button(cx)))
            .when(input.input_only, |r| {
                let owner = self.owner.clone();
                let focus = self.focus.clone();
                r.child(
                    button("input-map")
                        .px(px(10.))
                        .bg(rgb(SOFT))
                        .child(icon(I::FolderOpen, 15., ACCENT))
                        .child(strong("补原谱", 13., ACCENT))
                        .tooltip(|w, cx| {
                            Tooltip::new("选择游玩时的原始 .osz 或 .osu 文件").build(w, cx)
                        })
                        .on_click(move |_, w, cx| {
                            w.focus(&focus, cx);
                            let _ = owner.update(cx, |s, cx| s.pick_replay(true, cx));
                        })
                        .test_support(),
                )
            })
    }

    fn input_layout(
        &self,
        header: Div,
        info: Div,
        side: AnyElement,
        short: bool,
        ms: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .child(header)
            .child(rule())
            .child(
                row()
                    .flex_1()
                    .min_h_0()
                    .items_stretch()
                    .child(info)
                    .child(side),
            )
            .child(self.replay_controls(short, ms, cx))
    }
}
