//! 配置分析页只使用后台已经汇总的片段。切换和滚动时不再读取谱面。
use super::*;
use crate::lazer::practice::skills::{Adjustment, Chart, Goal, Kind, Map, Pick, Segment, Skills};

fn style(kind: Kind) -> (&'static str, u32) {
    match kind {
        Kind::Jump => ("跳跃 Jump", ACCENT),
        Kind::Stream => ("长串 Stream", BLUE),
        Kind::Burst => ("短串 Burst", MINT),
        Kind::Tech => ("技术 Tech", LILAC),
    }
}

fn stamp(ms: f64) -> String {
    let t = (ms * 0.1).round() as u32;
    format!("{}.{:02}", timer(t / 100), t % 100)
}

fn status(map: &Map) -> &'static str {
    if map.full {
        "已 FC"
    } else if map.passed {
        "已通过"
    } else if map.attempts > 0 {
        "未通过"
    } else {
        "未玩"
    }
}

fn panel() -> Div {
    col()
        .min_w_0()
        .rounded(px(13.))
        .border_1()
        .border_color(rgb(LINE))
        .bg(rgb(PANEL))
        .px(px(15.))
        .py(px(12.))
        .gap(px(6.))
}

fn summary(data: &Skills, account: String) -> impl IntoElement {
    let map = &data.map;
    let speed = data.peak.map(|v| format!("手速峰值 {v:.0} KPS"));
    let mut result = format!("{account}  ·  {} 局  ·  {}", map.attempts, status(map));
    if let Some(last) = &data.latest {
        let mut parts = Vec::new();
        if !last.mods.is_empty() {
            parts.push(last.mods.clone());
        }
        if let Some(n) = last.misses {
            parts.push(format!("{n} Miss"));
        }
        if let Some(n) = last.drops.filter(|&n| n > 0) {
            parts.push(format!("漏掉 {n} 个滑条点"));
        }
        if !parts.is_empty() {
            result.push_str(&format!("   /   最近一局 {}", parts.join("  ")));
        }
    }
    panel()
        .bg(linear_gradient(
            118.,
            linear_color_stop(rgb(SOFT), 0.),
            linear_color_stop(rgb(0x24243d), 1.),
        ))
        .id("skills-summary")
        .w_full()
        .flex_shrink_0()
        .child(
            row()
                .w_full()
                .gap(px(9.))
                .child(tag(map_rating(map.stars, false), GOLD).flex_shrink_0())
                .child(
                    strong(format!("{}   [{}]", map.title, map.version), 17., INK)
                        .flex_1()
                        .min_w_0()
                        .truncate(),
                )
                .when_some(speed, |r, v| r.child(tag(v, MINT).flex_shrink_0())),
        )
        .child(
            row()
                .w_full()
                .gap(px(9.))
                .child(text(map.artist.clone(), 12., MUTED).min_w_0().truncate())
                .child(
                    text(
                        format!("圆圈和滑条头 {}", number(data.chart.heads as u64)),
                        12.,
                        MUTED,
                    )
                    .flex_shrink_0(),
                )
                .when(map.bpm > 0., |r| {
                    r.child(text(format!("{:.0} BPM", map.bpm), 12., MUTED).flex_shrink_0())
                }),
        )
        .child(text(result, 12.5, INK).truncate())
        .test_support()
}

fn criteria(chart: &Chart, kind: Kind) -> String {
    match kind {
        Kind::Jump => format!(
            "连续 2 跳以上，单跳至少 {:.0} px，间隔 65–350 ms",
            chart.jump_distance.ceil()
        ),
        Kind::Stream | Kind::Burst => {
            let n = if kind == Kind::Stream {
                "至少 8 连"
            } else {
                "3–7 连"
            };
            format!(
                "{n}，间距 ≤ {:.0} px，间隔 40–150 ms 且节奏均匀",
                chart.close_distance.floor()
            )
        }
        Kind::Tech => "4–8 个起点内，变拍、急转、折返至少 2 类、合计 ≥ 3 次".into(),
    }
}

fn evidence(s: Segment, kind: Kind) -> String {
    match kind {
        Kind::Jump => format!(
            "连续 {} 跳，平均 {:.0} px",
            s.notes - 1,
            s.distance / (s.notes - 1) as f32
        ),
        Kind::Stream | Kind::Burst => {
            format!("{} 连，等效 16 分音符 {:.0} BPM", s.notes, s.kps() * 15.)
        }
        Kind::Tech => format!(
            "变拍 {} · 急转 {} · 折返 {}",
            s.changes, s.turns, s.reverses
        ),
    }
}

fn section(chart: &Chart, kind: Kind) -> Div {
    let pattern = &chart.sections[kind as usize];
    let (label, tint) = style(kind);
    let color = if pattern.count == 0 { FAINT } else { tint };
    let card = panel().flex_1().child(
        row()
            .w_full()
            .gap(px(9.))
            .child(strong(label, 14., color))
            .child(tag(format!("{} 段", pattern.count), color))
            .child(info_tip(
                ("section-rule", kind as usize),
                criteria(chart, kind),
            ))
            .child(space())
            .when_some(pattern.best, |r, s| {
                r.child(strong(format!("{:.1} KPS", s.kps()), 15., color))
            }),
    );
    let mut strip = div()
        .relative()
        .rounded_full()
        .h(px(5.))
        .w_full()
        .bg(rgb(LINE))
        .overflow_hidden();
    let line = if let Some(s) = pattern.best {
        let duration = chart.end.max(1.);
        let start = (s.start / duration).clamp(0., 0.985) as f32;
        let width = ((s.end - s.start) / duration).clamp(0.015, 1.) as f32;
        strip = strip.child(
            div()
                .absolute()
                .h_full()
                .rounded_full()
                .bg(rgb(color))
                .left(relative(start))
                .w(relative(width)),
        );
        row()
            .w_full()
            .gap(px(7.))
            .child(
                strong(format!("{} – {}", stamp(s.start), stamp(s.end)), 12., INK).flex_shrink_0(),
            )
            .child(space())
            .child(text(evidence(s, kind), 12., INK).min_w_0().truncate())
    } else {
        row()
    };
    card.child(strip).child(line)
}

fn suggestion(i: usize, pick: &Pick, original: &Map, cx: &mut Context<Studio>) -> impl IntoElement {
    let map = &pick.map;
    let key = map.key;
    let (label, color) = match pick.goal {
        Goal::Warmup => ("热身", MINT),
        Goal::Focus => ("专项", BLUE),
        Goal::Challenge => ("挑战", ACCENT),
    };
    let reason = format!(
        "{}  ·  {} – {}  ·  {:.1} KPS  ·  {}",
        style(pick.kind).0,
        stamp(pick.segment.start),
        stamp(pick.segment.end),
        pick.segment.kps(),
        status(map)
    );
    button(("skills-map", i))
        .w_full()
        .h(px(63.))
        .px(px(13.))
        .gap(px(12.))
        .bg(rgb(PANEL))
        .rounded(px(11.))
        .child(tag(label, color).flex_shrink_0())
        .child(
            col()
                .flex_1()
                .min_w_0()
                .gap(px(3.))
                .child(strong(format!("{}  [{}]", map.title, map.version), 13.5, INK).truncate())
                .child(text(reason, 12., MUTED).truncate()),
        )
        .child(
            col()
                .flex_shrink_0()
                .items_end()
                .child(strong(map_rating(map.stars, false), 13.5, GOLD))
                .child(text(
                    format!("{:+.2} ★", map.stars - original.stars),
                    11.5,
                    MUTED,
                )),
        )
        .child(icon(I::ChevronRight, 16., MUTED))
        .on_click(cx.listener(move |s, _, w, cx| s.practice_locate_map(key, w, cx)))
        .test_support()
}

impl Studio {
    pub(super) fn practice_skills(&self, width: f32, height: f32, cx: &mut Context<Self>) -> Div {
        let p = &self.practice;
        let Some(data) = p.skills.as_deref() else {
            return div();
        };
        let compact = width < 1020. || height < 700.;
        let gap = if compact { 8. } else { 12. };
        let account = p.account().map_or_else(|| "本机".into(), |a| a.label());
        let mut body = col()
            .w_full()
            .flex_shrink_0()
            .pr(px(scroll::GUTTER))
            .gap(px(gap))
            .child(summary(data, account))
            .child(
                row()
                    .w_full()
                    .gap(px(9.))
                    .child(strong("代表片段", 14., INK).flex_shrink_0())
                    .child(
                        text("色条表示在谱面中的位置", 11.5, MUTED)
                            .min_w_0()
                            .truncate(),
                    ),
            );
        for pair in Kind::ALL.chunks(if width >= 840. { 2 } else { 1 }) {
            body = body.child(
                row()
                    .w_full()
                    .items_stretch()
                    .flex_shrink_0()
                    .gap(px(gap))
                    .children(pair.iter().map(|k| section(&data.chart, *k))),
            );
        }
        let mut heading = row()
            .id("skills-recommend")
            .w_full()
            .gap(px(9.))
            .child(strong("推荐练习", 14., INK))
            .when_some(data.focus, |r, k| r.child(tag(style(k).0, style(k).1)))
            .child(space());
        if data.verified > 0 {
            heading = heading.child(text(
                format!("已比较 {} 张谱面", data.verified),
                11.5,
                MUTED,
            ));
        }
        body = body.child(heading.test_support());
        if data.picks.is_empty() {
            let limited = data.adjustment == Some(Adjustment::Speed) && data.verified > 0;
            let reason = if data.focus.is_none() {
                "没有识别到足够连续的配置，暂不推荐。"
            } else if data.map.stars <= 0. {
                "本机尚无这张谱面的星数，无法匹配相近难度。"
            } else if limited {
                "按最近一次手速测试的峰值，未找到合适的练习谱面。"
            } else {
                "已检查的本机难度中，暂无配置和速度都合适的谱面。"
            };
            body = body.child(
                row()
                    .gap(px(10.))
                    .p(px(12.))
                    .rounded(px(10.))
                    .bg(rgb(PANEL))
                    .child(text(reason, 12.5, MUTED).flex_1().min_w_0())
                    .when(limited, |r| {
                        r.child(
                            action("skills-chart-speed", I::RefreshCw, "按原谱速度重试", false)
                                .text_color(rgb(ACCENT))
                                .tooltip(|w, cx| {
                                    Tooltip::new("仅本次忽略手速峰值，保留测试记录").build(w, cx)
                                })
                                .on_click(cx.listener(|s, _, _, cx| s.retry_at_chart_speed(cx)))
                                .test_support(),
                        )
                    }),
            );
        } else {
            let why = match data.adjustment {
                Some(Adjustment::Speed) => "代表片段的击打速度超过手速峰值，已调低目标速度。",
                Some(Adjustment::Unpassed) => "本机还没有通过记录，优先选择更易上手的同类片段。",
                Some(Adjustment::Misses) => "最近一局失误较多，已调低推荐星数。",
                None => "",
            };
            if !why.is_empty() {
                body = body.child(text(why, 12., MUTED));
            }
            for (i, pick) in data.picks.iter().enumerate() {
                body = body.child(suggestion(i, pick, &data.map, cx));
            }
        }

        let handle = &p.skills_scroll;
        col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .px(px(if compact { 15. } else { 22. }))
            .py(px(if compact { 11. } else { 18. }))
            .gap(px(gap))
            .child(
                row()
                    .w_full()
                    .flex_shrink_0()
                    .gap(px(11.))
                    .child(
                        action("skills-back", I::ArrowLeft, "返回练习室", false)
                            .on_click(cx.listener(|s, _, w, cx| {
                                w.focus(&s.focus, cx);
                                s.close_practice_skills(cx);
                            }))
                            .test_support(),
                    )
                    .child(strong("谱面分析与推荐", if compact { 18. } else { 21. }, INK))
                    .child(tag("osu! 原谱", LILAC))
                    .child(info_tip("skill-note","按原谱的圆圈和滑条头估算，未应用 Mods，片段可能重叠。\nKPS 是片段平均每秒击打次数，手速峰值来自最近一次测试。\n推荐参考主要配置、星级、速度和本机游玩记录。")),
            )
            .child(
                self.scroll_frame(
                    "practice-skills-scroll",
                    handle,
                    div()
                        .id("practice-skills-view")
                        .track_scroll(handle)
                        .overflow_y_scroll()
                        .size_full()
                        .child(body)
                        .test_support(),
                ),
            )
    }
}
