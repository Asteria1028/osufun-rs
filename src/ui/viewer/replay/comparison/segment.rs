//! 固定的练习片段读数。上方按键继续随播放变化，本卡不依赖当前播放位置。
use super::*;
use crate::preview::recording::judgement::segment::{Segment, Stats};

fn cell(content: impl Into<SharedString>, color: u32) -> Div {
    strong(content, 12., color)
        .flex_1()
        .min_w_0()
        .text_right()
        .truncate()
}

fn grades(name: &'static str, stats: &Stats, tint: u32) -> Div {
    row()
        .gap(px(3.))
        .child(strong(name, 12., tint).w(px(33.)))
        .children(stats.grades.iter().map(|n| cell(n.to_string(), INK)))
}

pub(super) fn metrics(
    s: &Segment,
    primary: u32,
    secondary: u32,
    short: bool,
) -> impl IntoElement + use<> {
    let incomplete = s.cut_short || s.total != s.shared;
    let status = if s.cut_short {
        "提前结束"
    } else if s.total != s.shared {
        "部分可比"
    } else if s.different_rules {
        "规则不同"
    } else if !s.verified {
        "估算"
    } else {
        ""
    };
    let mut body = col().id("compare-segment").gap(px(if short {3.} else {5.}))
        .flex_shrink_0()
        .child(row().gap(px(5.))
            .child(icon(I::Repeat,14.,MINT))
            .child(strong(format!("片段  ·  {} / {} 个物件",s.shared,s.total),12.,INK))
            .child(space()).child(text(status,11.,GOLD)))
        .tooltip(|w,cx|Tooltip::new("只比较完整落在 A/B 内、两局都已判定的物件。时差和 UR 只用双方都命中的圆圈和滑条头，按各自游玩速度换算。").build(w,cx));
    if s.shared == 0 {
        return body
            .child(text(
                if s.total == 0 {
                    "区间内没有完整物件，请扩大 A/B 范围"
                } else {
                    "两局没有可对比的完整物件"
                },
                12.,
                MUTED,
            ))
            .test_support();
    }
    let (l, r) = (&s.left, &s.right);
    let pair = |label: String, x: String, y: String| {
        row()
            .gap(px(3.))
            .child(text(label, 11., MUTED).w(px(109.)))
            .child(cell(x, primary))
            .child(cell(y, secondary))
    };
    let percent = |s: &Stats| format!("{:.2}%", s.accuracy * 100.);
    let timing = |s: &Stats| {
        s.mean_ms
            .map_or_else(|| "—".to_string(), |ms| format!("{ms:+.1} ms"))
    };
    let ur = |s: &Stats| s.ur.map_or_else(|| "—".to_string(), |v| format!("{v:.1}"));
    let slider = |s: &Stats| format!("{} / {}", s.lost_ticks, s.lost_tails);
    let diff = f64::from(l.accuracy - r.accuracy) * 100.;
    body = body
        .child(
            row()
                .gap(px(3.))
                .child(div().w(px(33.)))
                .child(cell("300", MINT))
                .child(cell("100", BLUE))
                .child(cell("50", GOLD))
                .child(cell("Miss", ACCENT)),
        )
        .child(grades("本局", l, primary))
        .child(grades("对照", r, secondary))
        .child(rule().my(px(1.)))
        .child(pair("准确率".into(), percent(l), percent(r)))
        .when(s.has_sliders, |c| {
            c.child(pair("漏点 / 掉尾".into(), slider(l), slider(r)))
        })
        .child(pair(
            format!("平均偏差 · {} 击", s.timed),
            timing(l),
            timing(r),
        ))
        .child(pair("UR".into(), ur(l), ur(r)));
    if s.different_rules {
        body = body.child(text("两局滑条计分规则不同，准度仅供参考", 11., GOLD));
    } else {
        let caption = if incomplete {
            "可比部分准度"
        } else {
            "本局准度差"
        };
        let color = if diff >= 0.005 {
            MINT
        } else if diff <= -0.005 {
            ACCENT
        } else {
            MUTED
        };
        body = body.child(
            row()
                .child(text(caption, 11., MUTED))
                .child(space())
                .child(strong(
                    if diff.abs() < 0.005 {
                        "持平".to_string()
                    } else {
                        format!("{diff:+.2} 个百分点")
                    },
                    12.,
                    color,
                )),
        );
    }
    body.test_support()
}
