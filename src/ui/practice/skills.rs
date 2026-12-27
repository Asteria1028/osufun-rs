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
    let speed = data.peak.map_or_else(
        || "未测手速".to_string(),
        |v| format!("手速峰值 {v:.0} KPS"),
    );
    let mut result = format!("{account}  ·  {} 局  ·  {}", map.attempts, status(map));
    if let Some(last) = &data.latest {
        let mut parts = Vec::new();
        if !last.mods.is_empty() {
            parts.push(last.mods.clone());
        }
        if let Some(n) = last.misses {
            parts.push(format!("{n} Miss"));
        }
        if let Some(n) = last.drops {
            parts.push(format!("{n} 漏大刻度"));
        }
        if !parts.is_empty() {
            result.push_str(&format!("   /   最近一局 {}", parts.join("  ")));
        }
    }
    panel()
        .id("skills-summary")
        .w_full()
        .flex_shrink_0()
        .child(
            row()
                .w_full()
                .gap(px(9.))
                .child(tag(format!("★ {:.2}", map.stars), GOLD).flex_shrink_0())
                .child(
                    strong(format!("{}   [{}]", map.title, map.version), 17., INK)
                        .flex_1()
                        .min_w_0()
                        .truncate(),
                )
                .child(tag(speed, MINT).flex_shrink_0()),
        )
        .child(
            row()
                .w_full()
                .gap(px(9.))
                .child(text(map.artist.clone(), 12., MUTED).min_w_0().truncate())
                .child(
                    text(
                        format!("{} 个起点", number(data.chart.heads as u64)),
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
    let mut card = panel().flex_1().child(
        row()
            .w_full()
            .gap(px(9.))
            .child(strong(label, 14., color))
            .child(tag(format!("{} 段", pattern.count), color))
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
        row().child(text("未找到符合条件的片段", 12., FAINT))
    };
    card = card.child(strip).child(line);
    card.child(text(criteria(chart, kind), 11.5, MUTED))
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
                .child(strong(format!("★ {:.2}", map.stars), 13.5, GOLD))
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
            .pr(px(10.))
            .gap(px(gap))
            .child(summary(data, account))
            .child(
                row()
                    .w_full()
                    .gap(px(9.))
                    .child(strong("代表片段", 14., INK).flex_shrink_0())
                    .child(
                        text(
                            "按圆圈和滑条头估算，色条标出片段位置。各类配置可重叠。",
                            11.5,
                            MUTED,
                        )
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
                format!("已核验 {} 张候选谱面", data.verified),
                11.5,
                MUTED,
            ));
        }
        body = body.child(heading.test_support());
        if data.picks.is_empty() {
            let reason = if data.focus.is_none() {
                "没有识别到足够连续的配置，暂不推荐。"
            } else if data.map.stars <= 0. {
                "本机尚无这张谱面的星数，无法匹配相近难度。"
            } else {
                "已检查的本机难度中，暂无配置和速度都合适的谱面。"
            };
            body = body.child(
                text(reason, 12.5, MUTED)
                    .p(px(12.))
                    .rounded(px(10.))
                    .bg(rgb(PANEL)),
            );
        } else {
            let why = match data.adjustment {
                Some(Adjustment::Speed) => "代表片段的击打速度超过手速峰值，已调低目标速度。",
                Some(Adjustment::Unpassed) => "本机还没有通过记录，优先选择更易上手的同类片段。",
                Some(Adjustment::Misses) => "最近一局失误较多，已调低推荐星数。",
                None => "按覆盖起点最多的配置匹配，结合星数、片段速度和游玩记录筛选。",
            };
            body = body.child(text(format!("{why}点击查看本机难度。"), 12., MUTED));
            for (i, pick) in data.picks.iter().enumerate() {
                body = body.child(suggestion(i, pick, &data.map, cx));
            }
        }
        body = body.child(text(
            "原谱配置未应用 Mods。KPS 为片段平均每秒击打次数，手速峰值取最近一次测试。",
            11.5,
            MUTED,
        ));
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
                    .child(strong("配置分析", if compact { 18. } else { 21. }, INK))
                    .child(tag("osu! 原谱估算", LILAC)),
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
