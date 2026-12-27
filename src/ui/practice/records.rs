//! 有采样才画一个点，日期间没有样本的地方留白，避免把离线期画成平台期。
use super::*;
use crate::profile::records::Entry;
use crate::tapping::Record;
use chrono::{Datelike, NaiveDate};

fn segment(entries: &[Entry], day: NaiveDate) -> &[Entry] {
    &entries[..entries.partition_point(|e| e.day <= day)]
}
fn rank(v: Option<u32>) -> String {
    v.map_or("—".into(), |v| format!("#{}", number(v as u64)))
}
fn difference(a: Option<u32>, b: Option<u32>) -> String {
    a.zip(b).map_or_else(
        || "—".into(),
        |(a, b)| format!("{:+}", i64::from(a) - i64::from(b)),
    )
}

fn empty_record(
    title: &'static str,
    note: &'static str,
    destination: Tab,
    cx: &Context<Studio>,
) -> Div {
    let (id, icon, action_text) = if destination == Tab::Speed {
        ("growth-speed", I::Keyboard, "测试手速")
    } else {
        ("growth-profile", I::UserRound, "个人数据")
    };
    col()
        .gap(px(9.))
        .child(strong(title, 14., INK))
        .child(text(note, 12., MUTED))
        .child(
            row().child(
                action(id, icon, action_text, false)
                    .h(px(31.))
                    .px(px(11.))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        w.focus(&s.focus, cx);
                        s.navigate(destination, cx);
                    }))
                    .test_support(),
            ),
        )
}

fn profile_samples(
    samples: &[Entry],
    first: NaiveDate,
    last: NaiveDate,
    cx: &Context<Studio>,
) -> Div {
    let Some(start) = samples.first() else {
        return empty_record(
            "官网记录",
            "这段时间内暂无记录。更新官网资料后会保存当天的 PP 和排名。",
            Tab::Profile,
            cx,
        );
    };
    let end = samples.last().unwrap();
    let days = (last - first).num_days().max(1) as f32;
    let points = samples
        .iter()
        .filter_map(|s| {
            s.pp.map(|pp| ((s.day - first).num_days() as f32 / days, pp))
        })
        .collect::<Vec<_>>();
    let min = points.iter().map(|p| p.1).reduce(f64::min).unwrap_or(0.);
    let max = points.iter().map(|p| p.1).reduce(f64::max).unwrap_or(1.);
    let range = (max - min).max(1.);
    let diff = start
        .pp
        .zip(end.pp)
        .map_or("—".into(), |(a, b)| format!("{:+.1}", b - a));
    let column = |name: &'static str, value: String, delta: String, tint: u32| {
        col()
            .flex_1()
            .min_w_0()
            .gap(px(2.))
            .child(text(name, 11., MUTED))
            .child(strong(value, 17., tint).truncate())
            .when(samples.len() > 1, |r| r.child(text(delta, 11., MUTED)))
    };
    col()
        .gap(px(7.))
        .child(
            row()
                .gap(px(6.))
                .child(strong("官网记录", 14., INK))
                .child(info_tip(
                    "growth-samples-note",
                    "每个点代表当天的总 PP。变化量对比首末两次记录，排名正数表示上升。",
                ))
                .child(tag(format!("{} 天", samples.len()), MINT))
                .child(space())
                .child(text(
                    format!(
                        "{}  –  {}",
                        start.day.format("%m/%d"),
                        end.day.format("%m/%d")
                    ),
                    12.,
                    MUTED,
                )),
        )
        .child(
            row()
                .gap(px(7.))
                .child(column(
                    "总 PP",
                    end.pp.map_or("—".into(), |p| format!("{p:.1}")),
                    diff,
                    ACCENT,
                ))
                .child(column(
                    "全球排名",
                    rank(end.world),
                    difference(start.world, end.world),
                    BLUE,
                ))
                .child(column(
                    "地区排名",
                    rank(end.region),
                    difference(start.region, end.region),
                    GOLD,
                )),
        )
        .child(
            canvas(
                |_, _, _| (),
                move |b, _, w, _| {
                    for y in [0., 0.5, 1.] {
                        w.paint_quad(fill(
                            Bounds::new(
                                point(b.left(), b.top() + b.size.height * y),
                                size(b.size.width, px(1.)),
                            ),
                            rgb(LINE),
                        ));
                    }
                    for &(x, value) in &points {
                        let at = b.left() + px(2.) + (b.size.width - px(4.)) * x;
                        let fraction = if (max - min).abs() < 0.001 {
                            0.5
                        } else {
                            ((value - min) / range) as f32
                        };
                        let y = b.bottom() - px(2.) - (b.size.height - px(4.)) * fraction;
                        w.paint_quad(fill(
                            Bounds::new(point(at - px(1.5), y - px(1.5)), size(px(3.), px(3.))),
                            rgb(ACCENT),
                        ));
                    }
                },
            )
            .h(px(50.))
            .w_full(),
        )
}

fn tapping(history: &[Record], day: NaiveDate, cx: &Context<Studio>) -> Div {
    let fallback = history.iter().all(|r| r.day.is_none());
    let records = history
        .iter()
        .filter(|r| fallback || r.day.is_some_and(|d| d.year() == day.year() && d <= day))
        .collect::<Vec<_>>();
    if records.is_empty() {
        return empty_record(
            "手速与稳定度",
            "这段时间内暂无成绩。完成一轮测试即可查看峰值和稳定度。",
            Tab::Speed,
            cx,
        );
    }
    let mut panel = col().gap(px(6.)).child(
        row()
            .gap(px(6.))
            .child(strong("手速与稳定度", 14., INK))
            .child(tag(format!("{} 次", records.len()), LILAC)),
    );

    let max = records.iter().map(|r| r.peak).max().unwrap_or(1).max(1);
    let latest = records[0];
    let stability = latest.stability.map_or("—".into(), |v| format!("{v:.1}%"));
    panel = panel.child(
        row()
            .gap(px(5.))
            .child(stat("最近峰值", format!("{} KPS", latest.peak), MINT))
            .child(stat("平均速度", format!("{:.1}", latest.kps()), INK))
            .child(stat("整轮稳定度", stability, LILAC)),
    );
    let bars = records.iter().rev().enumerate().map(|(i, r)| {
        let hint = format!(
            "{} · {} 秒\n{} KPS  ·  稳定度 {}",
            r.date,
            r.seconds,
            r.peak,
            r.stability.map_or("—".into(), |v| format!("{v:.1}%"))
        );
        row()
            .flex_1()
            .min_w_0()
            .max_w(px(34.))
            .h_full()
            .gap(px(2.))
            .items_end()
            .id(("growth-tap", i))
            .child(
                div()
                    .flex_1()
                    .rounded(px(3.))
                    .bg(rgb(MINT))
                    .h(px(52. * r.peak as f32 / max as f32)),
            )
            .child(
                div()
                    .flex_1()
                    .rounded(px(3.))
                    .bg(rgb(LILAC))
                    .h(px(52. * r.stability.unwrap_or(0.).clamp(0., 100.) / 100.)),
            )
            .tooltip(move |w, cx| Tooltip::new(hint.clone()).build(w, cx))
    });
    panel
        .child(row().h(px(55.)).gap(px(4.)).items_end().children(bars))
        .child(text(
            if fallback {
                "本机旧记录无年份，独立展示。绿色为峰值，紫色为稳定度。"
            } else {
                "本机记录不区分账号。绿色为峰值，紫色为稳定度。"
            },
            11.,
            MUTED,
        ))
}
impl Studio {
    pub(super) fn growth_records(&self, cx: &Context<Self>) -> Div {
        let p = &self.practice;
        let Some(g) = p.growth.as_ref() else {
            return div();
        };
        let day = g.selected(p.growth_day);
        row()
            .w_full()
            .gap(px(11.))
            .items_stretch()
            .flex_shrink_0()
            .child(panel().flex_1().min_w_0().p(px(14.)).child(profile_samples(
                segment(&p.snapshots, day),
                g.first,
                g.last,
                cx,
            )))
            .child(panel().flex_1().min_w_0().p(px(14.)).child(tapping(
                &self.library.tapping.history,
                day,
                cx,
            )))
    }
}
