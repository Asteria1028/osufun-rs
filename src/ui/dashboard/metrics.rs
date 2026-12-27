//! 表现分、判定和谱面统计。没有上限记录时只显示本局的实际命中数。
use super::*;

fn diff_label(v: f64) -> String {
    let value = format!("{v:.1}");
    value.trim_end_matches(".0").to_string()
}

fn slider_stat(name: &str, hit: u32, max: u32) -> Option<String> {
    match (hit, max) {
        (0, 0) => None,
        _ if max < hit => Some(format!("{name}  {hit}")),
        _ => Some(format!("{name}  {hit}/{max}")),
    }
}

impl Studio {
    pub(super) fn performance_card(
        &self,
        p: &Play,
        a: Option<&Analysis>,
        narrow: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut card = panel().p(px(16.)).gap(px(11.)).flex_1().child(
            row()
                .child(caption(I::TrendingUp, "表现分"))
                .child(space())
                .when_some(p.pp, |r, pp| {
                    r.child(text(format!("官网 {pp:.1} PP"), 12., MINT))
                }),
        );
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
        let estimated = if p.passed {
            "本机估算"
        } else {
            "按已完成部分估算"
        };
        let title = if p.ruleset_id == 0 && p.passed {
            "FC 预估保留 100、50 和滑条尾失误，将 Miss 改为 300，补齐断连的滑条点并恢复满连。"
        } else {
            "按当局判定分布估算整张谱面满连时的 PP。"
        };
        let percentage = if a.fc > 0. { a.pp / a.fc } else { 0. };
        card = card
            .child(
                row()
                    .items_baseline()
                    .gap(px(6.))
                    .child(motion::enter(
                        "pp-result",
                        strong(
                            format!("{:.0}", a.pp),
                            if narrow { 34. } else { 40. },
                            ACCENT,
                        )
                        .line_height(px(48.)),
                        5.,
                        0,
                    ))
                    .child(strong("PP", 17., ACCENT))
                    .child(space())
                    .when(self.library.settings.fc, |r| {
                        r.child(
                            col()
                                .gap(px(3.))
                                .child(text("FC 预估", 12., MUTED))
                                .child(strong(format!("{:.0}", a.fc), 20., INK))
                                .id("fc-explain")
                                .tooltip(move |w, cx| Tooltip::new(title).build(w, cx)),
                        )
                    })
                    .when(self.library.settings.ss && self.library.settings.fc, |r| {
                        r.child(divider().mx(px(5.)))
                    })
                    .when(self.library.settings.ss, |r| {
                        r.child(
                            col()
                                .gap(px(3.))
                                .child(text("SS", 12., MUTED))
                                .child(strong(format!("{:.0}", a.perfect), 20., INK)),
                        )
                    }),
            )
            .child(
                col()
                    .gap(px(5.))
                    .when(self.library.settings.fc, |c| {
                        c.child(bar_track("performance", percentage as f32, ACCENT, 7.))
                    })
                    .child(
                        row()
                            .child(text(
                                if self.library.settings.fc {
                                    format!("本局 / FC   {:.1}%", percentage * 100.)
                                } else {
                                    "本局表现分".into()
                                },
                                12.,
                                MUTED,
                            ))
                            .child(space())
                            .child(text(format!("{:.2} PP", a.pp), 12., INK)),
                    ),
            );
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
        card.when(!p.passed || p.pp.is_none(), |c| {
            c.child(space()).child(
                row()
                    .id("pp-source")
                    .gap(px(6.))
                    .tooltip({
                        let note = a.note.clone();
                        move |w, cx| Tooltip::new(note.clone()).build(w, cx)
                    })
                    .child(icon(I::Info, 13., FAINT))
                    .child(text(estimated, 12., MUTED)),
            )
        })
    }

    pub(super) fn judgments(&self, p: &Play) -> Div {
        let j = &p.statistics;
        use crate::profile::Hit;
        let stats = p.hit_counts();
        let total = stats.clone().map(|(_, _, n)| n).sum::<u64>();
        let mut section = panel()
            .flex_1()
            .p(px(16.))
            .gap(px(if p.ruleset_id == 3 { 7. } else { 10. }))
            .child(
                row()
                    .child(caption(I::Crosshair, "判定分布"))
                    .child(space())
                    .child(
                        text(format!("{} 次", grouped(total)), 12., FAINT)
                            .id("judgment-total")
                            .test_support(),
                    ),
            )
            .children(stats.map(|(hit, name, n)| {
                let color = match hit {
                    Hit::Perfect | Hit::MissedDrop => LILAC,
                    Hit::Great | Hit::Fruit => BLUE,
                    Hit::Good | Hit::Drop | Hit::DrumOk => MINT,
                    Hit::Ok if p.ruleset_id == 0 => MINT,
                    Hit::Meh if p.ruleset_id == 3 => 0xffab70,
                    Hit::DrumGreat | Hit::SmallDrop | Hit::Meh | Hit::Ok => GOLD,
                    Hit::Miss => 0xf97d82,
                };
                row()
                    .gap(px(7.))
                    .child(strong(name, 12., color).w(px(39.)))
                    .child(div().flex_1().child(bar_track(
                        name,
                        n as f32 / total.max(1) as f32,
                        color,
                        9.,
                    )))
                    .child(strong(grouped(n), 12., INK).w(px(49.)).text_right())
            }));
        if p.ruleset_id == 0 && p.lazer() {
            let max = &p.maximum_statistics;
            let ticks = slider_stat("滑条点", j.large_tick_hit, max.large_tick_hit);
            let tails = slider_stat("滑条尾", j.slider_tail_hit, max.slider_tail_hit);
            let bonus = j.large_bonus > 0 || j.small_bonus > 0;
            if ticks.is_some() || tails.is_some() || bonus {
                section = section.child(rule());
            }
            if ticks.is_some() || tails.is_some() {
                section = section.child(
                    row()
                        .when_some(ticks, |r, v| r.child(text(v, 12., MUTED)))
                        .child(space())
                        .when_some(tails, |r, v| r.child(text(v, 12., MUTED))),
                );
            }
            if bonus {
                section = section.child(
                    row()
                        .child(text(format!("大加分  {}", j.large_bonus), 12., FAINT))
                        .child(space())
                        .child(text(format!("小加分  {}", j.small_bonus), 12., FAINT)),
                );
            }
        }
        section
    }
}

impl Studio {
    pub(super) fn chart_card(&self, p: &Play, a: Option<&Analysis>) -> Div {
        let b = &p.beatmap;
        let stats = a.map_or([b.cs, b.ar, b.accuracy, b.drain], |a| a.stats);
        let rate = a
            .map(|a| a.rate)
            .filter(|v| v.is_finite() && *v > 0.)
            .unwrap_or(1.);
        let duration = if b.hit_length > 0 {
            b.hit_length
        } else {
            b.total_length
        };
        let values = [
            (
                "BPM",
                if b.bpm.is_finite() && b.bpm > 0. {
                    format!("{:.0}", b.bpm * rate)
                } else {
                    "—".into()
                },
            ),
            (
                "时长",
                if duration > 0 {
                    timer((duration as f64 / rate).round() as u32)
                } else {
                    "—".into()
                },
            ),
            ("CS", diff_label(stats[0])),
            ("AR", diff_label(stats[1])),
            ("OD", diff_label(stats[2])),
            ("HP", diff_label(stats[3])),
        ];
        panel()
            .flex_1()
            .p(px(16.))
            .gap(px(11.))
            .child(
                row()
                    .child(caption(I::SlidersHorizontal, "谱面参数"))
                    .child(space())
                    .child(text(format!("{rate:.2}×"), 12., MUTED)),
            )
            .children(values.chunks(3).map(|chunk| {
                row().gap(px(8.)).children(
                    chunk
                        .iter()
                        .map(|(name, val)| metric(name, val.clone(), INK, 17.)),
                )
            }))
            .child(rule())
            .child(text(
                format!(
                    "圆圈 {}   滑条 {}   转盘 {}",
                    b.count_circles, b.count_sliders, b.count_spinners
                ),
                12.,
                MUTED,
            ))
    }
    pub(super) fn plots_card(&self, p: &Play, a: Option<&Analysis>) -> Div {
        let b = &p.beatmap;
        let ratio = if b.playcount > 0 {
            format!(
                "通过率 {:.1}%",
                100. * b.passcount as f64 / b.playcount as f64
            )
        } else {
            "—".into()
        };
        let mut plots = panel().p(px(16.)).gap(px(9.)).flex_1().child(
            row()
                .child(caption(I::ChartSpline, "物件密度"))
                .child(space())
                .child(text(ratio, 12., MUTED).id("plots-pass-rate").test_support()),
        );
        if let Some(a) = a {
            let mx = a.density.iter().copied().max().unwrap_or(1) as f32;
            plots = plots.child(div().h(px(54.)).child(line_plot(
                a.density.iter().map(|&v| v as f32).collect(),
                a.density.len(),
                mx,
                MINT,
            )));
        }
        if let Some(t) = &self.dashboard.fail_times {
            let data: Vec<_> = t
                .fail
                .iter()
                .zip(&t.exit)
                .map(|(&fail, &exit)| (fail as f32, exit as f32))
                .collect();
            let mx = data.iter().map(|(v, w)| v + w).fold(1.0_f32, f32::max);
            plots = plots
                .child(
                    row()
                        .gap(px(9.))
                        .child(text("全站分布", 12., MUTED))
                        .child(space())
                        .child(text("● 失败", 12., ACCENT))
                        .child(text("● 退出", 12., GOLD)),
                )
                .child(row().h(px(51.)).items_end().children(data.into_iter().map(
                    |(fail, exit)| {
                        col()
                            .flex_1()
                            .min_w_0()
                            .child(div().bg(rgb(GOLD)).h(px(exit / mx * 51.)))
                            .child(div().bg(rgb(ACCENT)).h(px(fail / mx * 51.)))
                    },
                )))
        } else if b.playcount == 0 {
            plots = plots.child(rule()).child(text("暂无全站统计", 12., FAINT));
        } else {
            plots = plots.child(rule()).child(text(
                format!(
                    "通过 {} 次 / 游玩 {} 次",
                    grouped(b.passcount),
                    grouped(b.playcount)
                ),
                12.,
                FAINT,
            ))
        }
        plots
    }
}

#[cfg(test)]
mod tests {
    use super::slider_stat;
    #[test]
    fn absent_slider_totals_do_not_imply_an_impossible_ratio() {
        assert_eq!(slider_stat("尾", 0, 0), None);
        assert_eq!(slider_stat("尾", 195, 0).as_deref(), Some("尾  195"));
        assert_eq!(slider_stat("尾", 195, 130).as_deref(), Some("尾  195"));
        assert_eq!(slider_stat("尾", 0, 128).as_deref(), Some("尾  0/128"));
    }
}
