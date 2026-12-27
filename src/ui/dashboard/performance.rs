//! 单局的记录值与假设成绩分开展示。对比图和历史列表共用 Play::recorded_pp。
use super::*;

fn source(play: &Play, analysis: &Analysis) -> impl IntoElement + use<> {
    let recorded = play.recorded_pp().is_some();
    let (label, tint) = if recorded {
        (
            if play.local.is_some() && play.id == 0 {
                "本机记录"
            } else {
                "官网记录"
            },
            MINT,
        )
    } else if play.passed {
        ("本机估算", MUTED)
    } else {
        ("按已玩部分估算", MUTED)
    };
    let note = analysis.note.clone();
    let estimate = analysis.pp;
    row()
        .id("pp-source")
        .gap(px(5.))
        .child(text(label, 12., tint))
        .child(icon(I::Info, 13., tint))
        .tooltip(move |w, cx| {
            let hint = if recorded {
                format!("本机复算 {estimate:.2} PP\n{note}")
            } else {
                note.clone()
            };
            Tooltip::new(hint).build(w, cx)
        })
        .test_support()
}

fn projection(label: &'static str, value: f64, compact: bool) -> Div {
    col()
        .gap(px(3.))
        .child(text(label, 12., MUTED))
        .child(strong(
            format!("{value:.0}"),
            if compact { 16. } else { 20. },
            INK,
        ))
}

impl Studio {
    pub(super) fn performance_card(
        &self,
        p: &Play,
        a: Option<&Analysis>,
        narrow: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let recorded = p.recorded_pp();
        let header = row()
            .child(caption(I::TrendingUp, "表现分"))
            .child(space())
            .map(|row| match a {
                Some(a) => row.child(source(p, a)),
                None => row.when_some(recorded, |r, pp| {
                    r.child(text(format!("{pp:.2} PP"), 12., MINT))
                }),
            });
        let mut card = panel().p(px(16.)).gap(px(11.)).flex_1().child(header);
        let Some(a) = a else {
            if let Some(err) = &self.dashboard.chart_error {
                return card.child(text(err.clone(), 13., GOLD)).child(
                    action("retry-pp", I::RefreshCw, "重新计算", false).on_click(cx.listener(
                        |s, _, _, cx| {
                            if let Some(i) = s.dashboard.selected {
                                s.select_play(i, cx)
                            }
                        },
                    )),
                );
            }
            return card.child(loading("正在计算表现分…").flex_1());
        };
        let points = recorded.unwrap_or(a.pp);
        let settings = &self.library.settings;
        let compact = narrow && points.max(a.fc).max(a.perfect) >= 999.5;
        let value_size = if compact {
            23.
        } else if narrow {
            28.
        } else {
            35.
        };
        let title = if p.ruleset_id == 0 && p.passed {
            "FC 预估保留 100、50 和滑条尾失误，将 Miss 改为 300，补齐断连的滑条点并恢复满连。"
        } else {
            "按当局判定分布估算整张谱面满连时的 PP。"
        };
        // FC / SS 各有两行，整行基线对齐会让右侧整组下沉一行。
        let value = row()
            .items_end()
            .gap(px(4.))
            .child(
                strong(format!("{points:.2}"), value_size, ACCENT)
                    .line_height(px(value_size * 1.15)),
            )
            .child(
                strong("PP", if narrow { 14. } else { 17. }, ACCENT)
                    .mb(px((value_size - 16.) * 0.13))
                    .id("pp-unit")
                    .test_support(),
            );
        card = card.child(
            row()
                .gap(px(if compact { 4. } else { 6. }))
                .child(motion::enter("pp-result", value, 5., 0))
                .child(space())
                .when(settings.fc, |r| {
                    r.child(
                        projection("FC 预估", a.fc, compact)
                            .id("fc-explain")
                            .tooltip(move |w, cx| Tooltip::new(title).build(w, cx))
                            .test_support(),
                    )
                })
                .when(settings.ss && settings.fc, |r| {
                    r.child(divider().mx(px(if compact { 2. } else { 5. })))
                })
                .when(settings.ss, |r| {
                    r.child(
                        projection("SS", a.perfect, compact)
                            .id("ss-estimate")
                            .test_support(),
                    )
                }),
        );
        if settings.fc && a.fc > 0. {
            let percentage = points / a.fc;
            let gap = a.fc - points;
            card = card.child(
                col()
                    .gap(px(5.))
                    .child(bar_track("performance", percentage as f32, ACCENT, 7.))
                    .child(
                        row()
                            .child(text(
                                format!("本局 / FC   {:.1}%", percentage * 100.),
                                12.,
                                MUTED,
                            ))
                            .child(space())
                            .when(gap >= 0.05, |row| {
                                row.child(text(format!("相差 {gap:.1} PP"), 12., INK))
                            }),
                    ),
            );
        }
        if self.library.settings.fc
            && let Some(best) = &self.dashboard.best
            && let Some(selected) = self.dashboard.selected
            && let Some((rank, delta)) = crate::api::player::gain(best, selected, a.fc)
        {
            card = card.child(
                row()
                    .id("weighted-gain")
                    .rounded(px(8.))
                    .bg(rgb(SOFT))
                    .gap(px(5.))
                    .px(px(9.))
                    .py(px(6.))
                    .child(icon(I::TrendingUp, 14., MINT))
                    .child(text(format!("FC 后约 #{rank}"), 12., INK))
                    .child(space())
                    .child(strong(format!("{delta:+.1} 加权 PP"), 12., MINT))
                    .tooltip(|w, cx| {
                        Tooltip::new("用预估满连成绩重新排序，只计算这份列表的加权变化。")
                            .build(w, cx)
                    }),
            );
        }
        if !a.parts.is_empty() {
            card = card.child(row().gap(px(5.)).children(a.parts.iter().enumerate().map(
                |(i, (name, value))| {
                    metric(
                        name,
                        format!("{value:.1}"),
                        [BLUE, MINT, GOLD, ACCENT, LILAC][i % 5],
                        if narrow { 13. } else { 15. },
                    )
                },
            )))
        }
        card
    }
}
