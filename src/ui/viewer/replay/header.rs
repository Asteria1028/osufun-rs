//! 回放顶部工具栏。紧凑读数属于窗口界面，不能随游戏区缩放或盖住边缘物件。
use super::*;

impl Playback {
    pub(super) fn compare_button(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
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

    pub(super) fn replay_header(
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
            .child(self.player_header(track, position, pane, short, cx))
    }

    fn player_header(
        &self,
        track: &ReplayTrack,
        ms: f32,
        width: f32,
        short: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let data = &track.data;
        let name = if data.player.is_empty() {
            SharedString::from("未知玩家")
        } else {
            SharedString::from(data.player.clone())
        };
        let compact = track.hud_skin().is_none();
        let settings = button("replay-settings")
            .h(px(if short { 26. } else { 30. }))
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
            .test_support();
        let identity = row()
            .gap(px(7.))
            .child(
                strong(name.clone(), 14., INK)
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .id("replay-player-name")
                    .tooltip(move |w, cx| Tooltip::new(name.clone()).build(w, cx))
                    .test_support(),
            )
            .when(compact, |r| {
                r.when_some(data.health_at(ms), |r, hp| r.child(health_bar(hp, width)))
            })
            .child(
                strong(if data.is_lazer { "lazer" } else { "stable" }, 12., MINT)
                    .flex_shrink_0()
                    .px(px(7.))
                    .py(px(2.))
                    .rounded(px(7.))
                    .bg(rgba(0x6ee5c418)),
            )
            .child(settings);

        // 普通统计栏和双局对比已有实时读数。其他面板打开时在分数旁补齐。
        let totals = compact && (self.review.open || self.options_open || self.clips_open());
        let score = score_line(track, ms, totals);
        row()
            .id("replay-player")
            .w(px(width))
            .gap(px(12.))
            .pr(px(14.))
            .flex_shrink_0()
            .child(divider().h(px(34.)))
            .child(
                col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(if short { 1. } else { 3. }))
                    .child(identity)
                    .child(score),
            )
            .test_support()
    }
}

pub(super) fn score_line(track: &ReplayTrack, ms: f32, totals: bool) -> Div {
    row()
        .gap(px(6.))
        .child(score_badge(track, ms))
        .when(totals, |r| {
            let stats = track.judgements.at(ms);
            r.child(
                row()
                    .id("replay-compact-hud")
                    .flex_shrink_0()
                    .gap(px(8.))
                    .child(strong(format!("{}×", stats.combo), 14., MINT))
                    .child(divider().h(px(13.)))
                    .child(
                        strong(format!("{:.2}%", stats.accuracy * 100.), 14., INK)
                            .id("replay-compact-accuracy")
                            .min_w(px(62.))
                            .text_right()
                            .test_support(),
                    )
                    .test_support(),
            )
        })
}

fn health_bar(hp: f32, width: f32) -> impl IntoElement {
    let tint = if hp < 0.2 {
        CORAL
    } else if hp < 0.5 {
        GOLD
    } else {
        MINT
    };
    row()
        .id("replay-health")
        .flex_shrink_0()
        .gap(px(4.))
        .child(icon(I::Heart, 13., tint))
        .child(
            div()
                .w(px((width - 254.).clamp(28., 52.)))
                .h(px(5.))
                .rounded_full()
                .bg(rgba(0xffffff38))
                .child(div().h_full().w(relative(hp)).rounded_full().bg(rgb(tint))),
        )
        .tooltip(move |w, cx| Tooltip::new(format!("录像血量 {:.1}%", hp * 100.)).build(w, cx))
        .test_support()
}

fn score_badge(track: &ReplayTrack, ms: f32) -> impl IntoElement + use<> {
    let points = track.score.at(ms);
    let end = track.score.at(track.data.last_ms);
    let agrees = end.map(|n| n == track.data.score);
    let note = track
        .score
        .note
        .unwrap_or("根据回放中的判定、连击和 Mods 计算分数");
    let summary = match agrees {
        Some(true) => "回放结束时的分数与原局一致",
        Some(false) => "回放结束时的分数与原局有差异",
        None => "本局仅显示录像结算分数",
    };
    let in_skin = points.is_some() && track.hud_skin().is_some_and(|skin| skin.shows_score());
    let (label, value, tint) = match points {
        Some(n) => (
            match (in_skin, agrees) {
                (true, Some(true)) => "分数与原局一致",
                (true, _) => "分数有差异",
                (_, Some(true)) => "分数",
                _ => "预估",
            },
            n,
            if agrees == Some(true) { MINT } else { GOLD },
        ),
        None => ("原局", track.data.score, MUTED),
    };
    let multiplier = track.score.multiplier;
    let original = track.data.score;
    let spins = track
        .score
        .spinner_awards(ms)
        .filter(|&counts| counts != [0, 0]);
    row()
        .flex_1()
        .min_w_0()
        .gap(px(6.))
        .h(px(19.))
        .id("replay-current-score")
        .child(text(label, 11.5, tint).flex_shrink_0())
        .when(!in_skin, |el| el.child(strong(format!("{value:08}"), 14., INK).min_w_0().truncate()))
        .tooltip(move |w, cx| {
            let mut details = match (end, multiplier) {
                (Some(terminal), Some(ratio)) => format!(
                    "{summary}\n原局 {original}  ·  回放 {terminal}\n分差 {:+}  ·  计分倍率 {ratio:.3}×\n{note}",i128::from(terminal)-i128::from(original)
                ),
                _ => format!("{summary}\n{note}"),
            };
            if let Some([small, large]) = spins {
                details.push_str(&format!("\n截至此处 · 转盘小加分 {small} 次，大加分 {large} 次"));
                details.push_str("\n奖励时刻根据操作帧估算");
            }
            Tooltip::new(details).build(w, cx)
        })
        .test_support()
}
