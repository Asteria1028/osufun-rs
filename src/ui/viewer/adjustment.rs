//! DA 的展开状态属于界面。选择字段时不修改播放参数，第一次调值才启用 DA。
use super::*;

impl Studio {
    pub(super) fn preview_parameters(
        &self,
        diff: &api::Difficulty,
        bpm: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let mods = self.preview.mods();
        let rate = mods.speed();
        let bpm = bpm * rate;
        let base = self
            .preview
            .playback()
            .and_then(|p| p.read(cx).player.media.preview_difficulty)
            .unwrap_or([diff.cs, diff.ar, diff.od, diff.hp]);
        let edit = self.preview.da_edit.filter(|_| diff.mode == 0);
        col()
            .gap(px(8.))
            .flex_shrink_0()
            .child(
                row()
                    .justify_between()
                    .child(strong(format!("{rate}×"), 14., ACCENT))
                    .child(text(format!("{bpm:.0} BPM"), 13., INK))
                    .when(matches!(diff.mode, 0 | 2), |row| {
                        let cs = mods.parameter(Parameter::Cs, base[0]);
                        let ar = mods.effective_ar(base[1]);
                        row.child(text(format!("CS {cs:.1}"), 13., MUTED)).child(
                            text(format!("AR {ar:.1}"), 13., MUTED)
                                .id("preview-ar")
                                .tooltip(move |w, cx| {
                                    let raw = mods.parameter(Parameter::Ar, base[1]);
                                    let ms = mods.approach(base[1]) / rate;
                                    let hint = if rate == 1. {
                                        format!("物件提前 {ms:.0} ms 出现")
                                    } else {
                                        format!("变速前 AR {raw:.1}，当前提前 {ms:.0} ms 出现")
                                    };
                                    Tooltip::new(hint).build(w, cx)
                                })
                                .test_support(),
                        )
                    })
                    .when(diff.mode == 3, |row| {
                        row.child(text(format!("{:.0}K", base[0]), 13., MUTED))
                    })
                    .when(matches!(diff.mode, 1 | 3) && diff.length > 0, |row| {
                        row.child(text(format!("谱长 {}", timer(diff.length)), 13., MUTED))
                    })
                    .when(diff.mode == 0, |row| row.child(self.da_button(cx))),
            )
            .when_some(edit, |panel, field| {
                panel.child(self.da_controls(field, base, cx))
            })
    }

    fn da_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let expanded = self.preview.da_edit.is_some();
        let active = self.preview.mods().da.active();
        button("DA")
            .h(px(26.))
            .px(px(7.))
            .gap(px(4.))
            .bg(rgb(if active || expanded { SOFT } else { CARD }))
            .child(strong("DA 调整", 12.5, if active { ACCENT } else { INK }))
            .child(icon(
                if expanded {
                    I::ChevronDown
                } else {
                    I::ChevronRight
                },
                12.,
                MUTED,
            ))
            .tooltip(|w, cx| Tooltip::new("调整难度参数，修改时会关闭 HR 和 EZ").build(w, cx))
            .on_click(cx.listener(|s, _, _, cx| {
                let open = s.preview.da_edit.is_none();
                s.preview.da_edit = open.then_some(Parameter::Cs);
                cx.notify();
            }))
            .test_support()
    }

    fn da_controls(
        &self,
        field: Parameter,
        base: [f32; 4],
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let da = self.preview.mods().da;
        let fields = Parameter::ALL
            .into_iter()
            .zip(["da-cs", "da-ar", "da-od", "da-hp"])
            .map(|(option, id)| {
                let chosen = field == option;
                let value = da.get(option);
                let label = format!(
                    "{} {:.1}",
                    option.label(),
                    value.unwrap_or(base[option as usize])
                );
                button(id)
                    .flex_1()
                    .min_w_0()
                    .h(px(28.))
                    .bg(rgb(CARD))
                    .child(motion::selection(chosen, SOFT))
                    .border_1()
                    .border_color(rgb(if chosen { PINK } else { LINE }))
                    .child(
                        strong(
                            label,
                            11.5,
                            if value.is_some() {
                                MINT
                            } else if chosen {
                                INK
                            } else {
                                MUTED
                            },
                        )
                        .truncate(),
                    )
                    .tooltip(move |w, cx| {
                        let hint = match option {
                            Parameter::Cs => "圆圈大小  ·  0 – 11",
                            Parameter::Ar => "缩圈速度  ·  −10 – 11",
                            Parameter::Od => "判定难度  ·  0 – 11",
                            Parameter::Hp => "掉血速度  ·  0 – 11",
                        };
                        Tooltip::new(hint).build(w, cx)
                    })
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.preview.da_edit = Some(option);
                        cx.notify();
                    }))
                    .test_support()
            });
        let raw = base[field as usize];
        let current = da.get(field);
        let units = |v: f32| (v * 10.).round() as i16;
        let selected = units(current.unwrap_or(raw));
        let step = |id: &'static str, label: &'static str, delta: i16| {
            let enabled = if delta < 0 {
                selected > field.minimum()
            } else {
                selected < 110
            };
            button(id)
                .h(px(27.))
                .w(px(38.))
                .bg(rgb(CARD))
                .child(strong(label, 12., INK))
                .when(!enabled, |b| b.opacity(0.4).cursor_default())
                .when(enabled, |b| {
                    b.on_click(cx.listener(move |s, _, _, cx| {
                        let mut mods = s.preview.mods();
                        let old = units(mods.da.get(field).unwrap_or(raw));
                        mods.change_da(field, Some(old.saturating_add(delta)));
                        s.set_mods(mods, cx);
                    }))
                })
                .test_support()
        };
        col()
            .id("da-controls")
            .w_full()
            .flex_shrink_0()
            .gap(px(6.))
            .child(row().w_full().gap(px(4.)).children(fields))
            .child(
                row()
                    .w_full()
                    .gap(px(4.))
                    .child(step("da-minus-one", "−1", -10))
                    .child(step("da-minus", "−0.1", -1))
                    .child(
                        text(format!("原谱 {raw:.1}"), 11.5, MUTED)
                            .flex_1()
                            .min_w_0()
                            .text_center()
                            .truncate(),
                    )
                    .child(step("da-plus", "+0.1", 1))
                    .child(step("da-plus-one", "+1", 10))
                    .child(
                        tool("da-reset", I::RotateCcw, "恢复这一项的原谱值")
                            .size(px(27.))
                            .when(current.is_none(), |b| b.opacity(0.4).cursor_default())
                            .on_click(cx.listener(move |s, _, _, cx| {
                                let mut mods = s.preview.mods();
                                mods.change_da(field, None);
                                s.set_mods(mods, cx);
                            }))
                            .test_support(),
                    ),
            )
            .test_support()
    }
}
