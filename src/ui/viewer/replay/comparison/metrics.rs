//! 累计数据按两局各自的有效时间取值。片段差异的统计和排版见 segment。
use super::*;

fn key_line(replay: &Replay, ms: f32, mods: &str, color: u32) -> Div {
    let active = (replay.first_ms..=replay.last_ms).contains(&ms);
    let sample = replay.sample(ms);
    let name = player_label(&replay.player);
    let extra = if !active {
        if ms < replay.first_ms {
            "未开始".into()
        } else {
            "已结束".into()
        }
    } else {
        format!("{}  ·  {:.2}×", mods, replay.rate_at(ms))
    };
    let cap = |label: &'static str, down: bool| {
        let on = active && down;
        strong(label, 12., if on { BG } else { color })
            .w(px(28.))
            .h(px(23.))
            .flex_shrink_0()
            .rounded(px(6.))
            .bg(rgb(color).opacity(if on { 1. } else { 0.085 }))
            .flex()
            .items_center()
            .justify_center()
    };
    row()
        .gap(px(5.))
        .flex_shrink_0()
        .child(
            div()
                .size(px(8.))
                .rounded_full()
                .bg(rgb(color))
                .flex_shrink_0(),
        )
        .child(
            strong(name, 13., color)
                .max_w(px(112.))
                .min_w_0()
                .truncate(),
        )
        .child(text(extra, 11., MUTED).flex_1().min_w_0().truncate())
        .child(cap("左", sample.left))
        .child(cap("右", sample.right))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Measure {
    Score,
    Accuracy,
    Combo,
    Pp,
}

impl Measure {
    fn title(self) -> &'static str {
        match self {
            Self::Score => "得分",
            Self::Accuracy => "准确率",
            Self::Combo => "连击",
            Self::Pp => "预估 PP",
        }
    }

    /// 和显示精度一致。极小的浮点差值不应显示成红色的 −0.00 或绿色的 +0.0。
    fn difference(self, a: Option<f64>, b: Option<f64>) -> Option<f64> {
        let d = a? - b?;
        let half_unit = match self {
            Self::Accuracy => 0.005,
            Self::Pp => 0.05,
            Self::Combo | Self::Score => 0.5,
        };
        Some(if d.abs() < half_unit { 0. } else { d })
    }

    fn format(self, value: Option<f64>, delta: bool) -> String {
        let Some(n) = value else { return "—".into() };
        let sign = if delta && n > 0. { "+" } else { "" };
        match self {
            Self::Score => format!("{sign}{n:.0}"),
            Self::Combo => format!("{sign}{n:.0}×"),
            Self::Pp => format!("{sign}{n:.1}"),
            Self::Accuracy if !delta => format!("{n:.2}%"),
            Self::Accuracy if n == 0. => "0 百分点".into(),
            Self::Accuracy => format!("{sign}{n:.2} 百分点"),
        }
    }

    fn row(self, a: Option<f64>, b: Option<f64>, colors: (u32, u32)) -> Div {
        let diff = self.difference(a, b);
        let tint = match diff {
            Some(d) if d > 0. => MINT,
            Some(d) if d < 0. => CORAL,
            _ => MUTED,
        };
        let cell = |value: Option<f64>, color: u32, delta: bool| {
            let size = if delta && self == Self::Accuracy {
                11.
            } else {
                12.
            };
            strong(self.format(value, delta), size, color)
                .flex_1()
                .min_w_0()
                .text_right()
                .truncate()
        };
        row()
            .gap(px(4.))
            .child(text(self.title(), 11., MUTED).w(px(44.)).flex_shrink_0())
            .child(cell(a, colors.0, false))
            .child(cell(b, colors.1, false))
            .child(cell(diff, tint, true))
    }
}

impl Playback {
    pub(super) fn comparison_metrics(
        &self,
        track: &ReplayTrack,
        other: &Companion,
        ms: f32,
        short: bool,
    ) -> Div {
        let c = self.comparison.as_ref().unwrap();
        let a = c.primary;
        let b = c.color;
        let card = col()
            .flex_shrink_0()
            .gap(px(if short { 4. } else { 7. }))
            .p(px(10.))
            .rounded(px(11.))
            .bg(rgb(CARD))
            .child(key_line(&track.data, ms, &track.mods_label, a))
            .child(key_line(&other.data, ms, &other.mods_label, b))
            .child(rule().my(px(2.)));
        if let Some(interval) = c.segment().filter(|_| !c.cumulative) {
            return card.child(segment::metrics(interval, a, b, short));
        }
        let t = ms.min(track.data.last_ms);
        let u = ms.min(other.data.last_ms);
        let left = track.judgements.at(t);
        let right = other.judgements.at(u);
        // 提前结束的一局停在末帧。缺少计分或 PP 样本时保持空值，不以 0 补齐。
        let rows = [
            (
                Measure::Score,
                track.score.at(t).map(|v| v as f64),
                other.score.at(u).map(|v| v as f64),
            ),
            (
                Measure::Accuracy,
                Some(f64::from(left.accuracy) * 100.),
                Some(f64::from(right.accuracy) * 100.),
            ),
            (
                Measure::Combo,
                Some(f64::from(left.combo)),
                Some(f64::from(right.combo)),
            ),
            (
                Measure::Pp,
                other.primary_pp.at(t).map(f64::from),
                other.pp.at(u).map(f64::from),
            ),
        ];
        let head = |v: &'static str, tint: u32| text(v, 11., tint).flex_1().text_right();
        card.child(
            row()
                .gap(px(4.))
                .child(row().w(px(44.)).flex_shrink_0()
                    .child(info_tip("compare-values", "两局按谱面时间对齐。差值为本局减去对照局，准确率相差的单位是百分点。\n连击取当前值，PP 按各自已完成的部分估算。")))
                .child(head("本局", a))
                .child(head("对照", b))
                .child(head("差值", MUTED)),
        )
        .children(rows.into_iter().map(|(measure,left,right)| measure.row(left, right, (a,b))))
    }
}

#[cfg(test)]
mod tests {
    use super::Measure::*;

    #[test]
    fn comparison_labels_distinguish_difference_units_and_missing_data() {
        assert_eq!(Accuracy.format(Some(85.5), false), "85.50%");
        assert_eq!(
            Accuracy.format(Accuracy.difference(Some(85.5), Some(90.24)), true),
            "-4.74 百分点"
        );
        assert_eq!(Accuracy.difference(Some(91.), Some(91.003)), Some(0.));
        assert_eq!(
            Combo.format(Combo.difference(Some(3.), Some(3.)), true),
            "0×"
        );
        assert_eq!(
            Pp.format(Pp.difference(Some(101.), Some(101.01)), true),
            "0.0"
        );
        assert_eq!(Score.format(Some(200.), true), "+200");
        assert_eq!(Pp.format(Pp.difference(Some(50.), None), true), "—");
    }
}
