//! 放大只切换窗口内的布局，不改变系统窗口大小、播放时钟或当前选择。
use super::*;

impl Studio {
    pub(in crate::ui) fn player_actions(&self, width: f32, cx: &Context<Self>) -> Div {
        let large = self.expanded_playback(cx);
        let key = self.library.settings.player_key_free("f");
        let label = if large { "还原布局" } else { "大画面" };
        let hint = match (large, key) {
            (true, _) => "还原布局  Esc",
            (false, true) => "放大画面，收起侧栏  F",
            (false, false) => "放大画面，收起侧栏",
        };
        row().gap(px(5.)).flex_shrink_0().child(
            button("viewer-expand")
                .occlude()
                .h(px(32.))
                .gap(px(5.))
                .px(px(9.))
                .bg(rgb(if large { SOFT } else { CARD }))
                .text_color(rgb(if large { ACCENT } else { INK }))
                .child(Icon::new(if large { I::Minimize2 } else { I::Maximize2 }).size(px(16.)))
                .when(
                    large || width >= 1080. || self.movies.jobs.is_empty(),
                    |b| b.child(label),
                )
                .tooltip(move |w, cx| Tooltip::new(hint).build(w, cx))
                .on_click(cx.listener(|s, _, w, cx| {
                    w.focus(&s.focus, cx);
                    s.player_command(crate::studio::PlaybackCommand::Layout, w, cx);
                }))
                .test_support(),
        )
    }

    /// 仅放静态信息，实际分数和进度由播放器的子视图刷新。
    pub(in crate::ui) fn player_caption(&self, v: &Playback) -> Div {
        let (title, subtitle, badge) = if let Some(track) = &v.player.replay {
            let title = if track.title.trim().is_empty() {
                "录像回放"
            } else {
                track.title.as_str()
            };
            let subtitle = if track.version.is_empty() {
                track.data.player.clone()
            } else {
                format!("{}  ·  [{}]", track.data.player, track.version)
            };
            (title.to_owned(), subtitle, track.mods_label.clone())
        } else if let (Some(map), Some(diff)) = (self.inspector().selected.as_ref(), self.diff()) {
            (
                map.title.clone(),
                format!("{}  ·  [{}]", map.artist, diff.version),
                diff.mode_name().to_owned(),
            )
        } else {
            ("谱面预览".into(), String::new(), String::new())
        };
        let full = format!("{title}\n{subtitle}");
        row()
            .flex_1()
            .min_w_0()
            .gap(px(14.))
            .mr(px(18.))
            .child(divider())
            .child(
                col()
                    .id("viewer-title")
                    .min_w_0()
                    .child(strong(title, 14., INK).truncate().line_height(px(20.)))
                    .when(!subtitle.is_empty(), |c| {
                        c.child(text(subtitle, 12., MUTED).line_height(px(17.)).truncate())
                    })
                    .tooltip(move |w, cx| Tooltip::new(full.clone()).build(w, cx))
                    .test_support(),
            )
            .when(!badge.is_empty(), |r| {
                r.child(
                    strong(badge, 12., ACCENT)
                        .max_w(px(135.))
                        .truncate()
                        .rounded(px(7.))
                        .bg(rgb(SOFT))
                        .px(px(8.))
                        .py(px(4.)),
                )
            })
    }
}
