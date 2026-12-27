//! 整局概览使用加载时生成的峰值，播放和回拖只需画固定数量的柱子。
use super::*;
use std::{cell::Cell, rc::Rc};

impl Playback {
    pub(super) fn input_activity(
        &self,
        input: &Arc<Inputs>,
        duration: f32,
        ms: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let peak = input.activity.peak;
        let (title, unit, hint) = if input.mode == 2 {
            (
                "冲刺频率",
                "次/秒",
                "每段取原局一秒内开始冲刺的最多次数。点击柱子定位这一段的峰值。",
            )
        } else {
            (
                "按键速度",
                "KPS",
                "每段取原局一秒内按键次数的最高值。和弦按键数分别计入，点击柱子定位该段峰值。",
            )
        };
        let area = Rc::new(Cell::new((0., 1.)));
        let plot = area.clone();
        let hover = area.clone();
        let source = Arc::downgrade(input);
        let data = input.clone();
        let duration = duration.max(1.);
        let graph = div()
            .id("input-activity-plot")
            .flex_1()
            .min_h_0()
            .cursor_pointer()
            .rounded(px(9.))
            .overflow_hidden()
            .bg(rgb(BG))
            .child(
                canvas(
                    move |b, _, _| plot.set((f32::from(b.left()), f32::from(b.size.width).max(1.))),
                    move |b, _, w, _| {
                        if b.size.height < px(10.) {
                            return;
                        }
                        let height = b.size.height - px(10.);
                        let bins = &data.activity.bins;
                        let step = b.size.width / bins.len() as f32;
                        for i in 1..4 {
                            let y = b.top() + px(5.) + height * (i as f32 / 4.);
                            w.paint_quad(fill(
                                Bounds::new(point(b.left(), y), size(b.size.width, px(1.))),
                                rgb(LINE).opacity(0.55),
                            ));
                        }
                        let shade = |color, strength: f32| {
                            linear_gradient(
                                180.,
                                linear_color_stop(rgb(color).opacity(strength), 0.),
                                linear_color_stop(rgb(color).opacity(strength * 0.22), 1.),
                            )
                        };
                        let past = shade(MINT, 0.86);
                        let upcoming = shade(LILAC, 0.65);
                        let highlight = shade(GOLD, 1.);
                        for (i, bin) in bins.iter().enumerate().filter(|(_, bin)| bin.count != 0) {
                            let h = height * (bin.count as f32 / peak.count as f32);
                            let color = if bin.ms == peak.ms {
                                highlight
                            } else if bin.ms <= ms {
                                past
                            } else {
                                upcoming
                            };
                            let left = b.left() + step * i as f32;
                            let width = (step * 0.72).max(px(1.)).min(px(15.));
                            w.paint_quad(
                                fill(
                                    Bounds::new(
                                        point(left + (step - width) * 0.5, b.bottom() - px(5.) - h),
                                        size(width, h.max(px(1.))),
                                    ),
                                    color,
                                )
                                .corner_radii(px(1.5)),
                            );
                        }
                        let x = b.left() + (b.size.width - px(2.)) * (ms / duration).clamp(0., 1.);
                        w.paint_quad(fill(
                            Bounds::new(point(x, b.top()), size(px(2.), b.size.height)),
                            rgb(INK),
                        ));
                    },
                )
                .size_full(),
            )
            .tooltip(move |w, cx| {
                let Some(input) = source.upgrade() else {
                    return Tooltip::new(title).build(w, cx);
                };
                let (left, width) = hover.get();
                let p = input
                    .activity
                    .point_at((f32::from(w.mouse_position().x) - left) / width);
                let label = if p.count == 0 {
                    timestamp(p.ms)
                } else {
                    format!("{} · {} {unit}", timestamp(p.ms), p.count)
                };
                Tooltip::new(label).build(w, cx)
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, e: &MouseDownEvent, w, cx| {
                    let (left, width) = area.get();
                    let Some(inputs) = s.player.replay.as_ref().and_then(|r| r.lanes.as_ref())
                    else {
                        return;
                    };
                    let target = inputs
                        .activity
                        .point_at((f32::from(e.position.x) - left) / width);
                    w.focus(&s.focus, cx);
                    s.inspect_ms(target.ms, cx);
                }),
            )
            .test_support();
        let peak_hint = format!("定位首次达到峰值的时刻  {}", timestamp(peak.ms));
        col()
            .gap(px(6.))
            .flex_1()
            .min_h_0()
            .max_h(px(186.))
            .child(
                row()
                    .gap(px(4.))
                    .child(caption(I::ChartLine, title))
                    .child(info_tip("input-activity-info", hint))
                    .child(space())
                    .child(
                        button("input-peak")
                            .h(px(27.))
                            .px(px(7.))
                            .gap(px(4.))
                            .bg(rgb(CARD))
                            .child(icon(I::Crosshair, 13., GOLD))
                            .child(strong(format!("峰值 {} {unit}", peak.count), 12., GOLD))
                            .tooltip(move |w, cx| Tooltip::new(peak_hint.clone()).build(w, cx))
                            .on_click(cx.listener(move |s, _, w, cx| {
                                w.focus(&s.focus, cx);
                                s.inspect_ms(peak.ms, cx);
                            }))
                            .test_support(),
                    ),
            )
            .child(graph)
            .child(
                row()
                    .justify_between()
                    .child(text("0:00", 11., FAINT))
                    .child(text(timestamp(ms), 11., MUTED))
                    .child(text(timer((duration / 1000.) as u32), 11., FAINT)),
            )
    }
}
