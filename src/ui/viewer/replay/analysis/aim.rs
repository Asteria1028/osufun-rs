use super::*;
use crate::preview::Point2;
use crate::preview::recording::aim::{AimStats, Direction};

fn part(event: &Event) -> &'static str {
    match event.part {
        Part::Circle => "圆圈",
        Part::Head => "滑条头",
        Part::Tick => "滑条刻度",
        Part::Repeat(_) => "滑条折返",
        Part::Tail => "滑条尾",
        Part::Slider => "滑条",
        Part::Spinner => "转盘",
    }
}

fn timing(aim: &AimStats) -> impl IntoElement + use<> {
    let mean = aim
        .mean_ms
        .map_or_else(|| "暂无样本".into(), |v| format!("均值 {v:+.1} ms"));
    let bins = aim.histogram;
    let peak = bins.iter().copied().max().unwrap_or(0).max(1) as f32;
    let hint = format!(
        "只统计实际命中的圆圈和滑条头，每柱 5 ms。两端合并超出 ±100 ms 的样本。\n早 {} 次  ·  正好 {} 次  ·  晚 {} 次",
        aim.early, aim.exact, aim.late
    );
    col()
        .flex_1()
        .min_h(px(60.))
        .gap(px(4.))
        .id("review-timing")
        .child(
            row()
                .justify_between()
                .child(strong(format!("早 {}", aim.early), 12., BLUE))
                .child(strong(mean, 12., INK))
                .child(strong(format!("晚 {}", aim.late), 12., ACCENT)),
        )
        .child(
            canvas(
                |_, _, _| (),
                move |b, _, w, _| {
                    let width = b.size.width / bins.len() as f32;
                    for i in [0., 0.25, 0.5, 0.75, 1.] {
                        let x = b.left() + b.size.width * i;
                        w.paint_quad(fill(
                            Bounds::new(point(x, b.top()), size(px(1.), b.size.height)),
                            rgb(if i == 0.5 { FAINT } else { LINE }),
                        ));
                    }
                    for (i, n) in bins.into_iter().enumerate() {
                        let color = match i.cmp(&20) {
                            std::cmp::Ordering::Less => BLUE,
                            std::cmp::Ordering::Equal => MINT,
                            std::cmp::Ordering::Greater => PINK,
                        };
                        let height = (b.size.height * (n as f32 / peak)).max(px(2.));
                        let bar = Bounds::new(
                            point(b.left() + width * i as f32 + px(0.8), b.bottom() - height),
                            size((width - px(1.6)).max(px(1.)), height),
                        );
                        w.paint_quad(quad(
                            bar,
                            px(1.5),
                            rgb(if n == 0 { LINE } else { color }),
                            px(0.),
                            transparent_black(),
                            BorderStyle::default(),
                        ));
                    }
                },
            )
            .flex_1()
            .w_full()
            .min_h(px(22.)),
        )
        .child(
            row()
                .justify_between()
                .children(["−100 ms", "0", "+100 ms"].map(|v| text(v, 10., FAINT))),
        )
        .tooltip(move |w, cx| Tooltip::new(hint.clone()).build(w, cx))
        .test_support()
}

fn category_color(f: Filter) -> u32 {
    match f {
        Filter::All => INK,
        Filter::Ok => MINT,
        Filter::Meh => GOLD,
        Filter::Miss => ACCENT,
        Filter::Tick => BLUE,
        Filter::Tail => LILAC,
    }
}

impl Playback {
    pub(super) fn aim_panel(
        &self,
        track: &ReplayTrack,
        info: &Analysis,
        position: f32,
        short: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let review = &self.review;
        let aim = &info.aim;
        let mut filters = col().gap(px(5.)).flex_shrink_0();
        for (r, group) in Filter::ALL.chunks(3).enumerate() {
            filters = filters.child(row().gap(px(5.)).children(
                group.iter().copied().enumerate().map(|(i, f)| {
                    let active = review.filter == f;
                    let color = category_color(f);
                    let count = aim.indices(f).len();
                    button(("review-filter", r * 3 + i))
                        .flex_1()
                        .min_w_0()
                        .gap(px(4.))
                        .h(px(if short { 27. } else { 31. }))
                        .rounded(px(8.))
                        .bg(rgb(if active { SOFT } else { CARD }))
                        .border_1()
                        .border_color(if active { rgb(PINK) } else { rgb(LINE) })
                        .child(strong(f.label(), 12., color))
                        .child(
                            text(count.to_string(), 11., if active { INK } else { MUTED })
                                .truncate(),
                        )
                        .on_click(cx.listener(move |s, _, w, cx| {
                            w.focus(&s.focus, cx);
                            s.scrub = None;
                            s.review.select(&mut s.player, f);
                            cx.notify();
                        }))
                        .test_support()
                }),
            ));
        }
        let mut panel = col()
            .flex_1()
            .min_h_0()
            .gap(px(if short { 7. } else { 12. }))
            .child(filters);
        let indices = review.indices();
        if let Some(index) = review.ordinal(track, position) {
            let event_id = indices[index];
            let event = &track.judgements.events[event_id];
            let detail = aim
                .detail(event_id, &track.data, &track.judgements)
                .expect("filtered event");
            let ms = event.ms;
            let navigation = |next: bool| {
                let enabled = review.adjacent(track, position, next).is_some();
                let (id, glyph, tip) = if next {
                    ("review-next", I::ChevronRight, "下一处")
                } else {
                    ("review-prev", I::ChevronLeft, "上一处")
                };
                tool(id, glyph, tip)
                    .size(px(25.))
                    .bg(rgb(RAISED))
                    .when(!enabled, |e| e.opacity(0.35))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        w.focus(&s.focus, cx);
                        s.scrub = None;
                        s.review.jump(&mut s.player, next);
                        cx.notify();
                    }))
                    .test_support()
            };
            let note = &self.player.media.chart.notes[event.object];
            let bpm = track
                .bpm(ms)
                .map_or_else(|| "—".into(), |v| format!("{v:.0}"));
            let previous = event
                .object
                .checked_sub(1)
                .and_then(|i| self.player.media.chart.notes.get(i))
                .filter(|prev| !prev.spinner && !note.spinner)
                .map(|prev| {
                    let pt = prev.at(prev.end);
                    format!("{:.0} px", (pt.0 - note.pos.0).hypot(pt.1 - note.pos.1))
                })
                .unwrap_or_else(|| "—".into());
            let offset = detail
                .offset_ms
                .map_or_else(|| "—".into(), |value| format!("{value:+.1} ms"));
            let distance = detail
                .distance
                .map_or_else(|| "—".into(), |v| format!("{v:.1} px"));
            let radius = detail
                .radius
                .map_or_else(|| "—".into(), |r| format!("{r:.1} px"));
            let (source, source_color) = if detail.matched {
                ("命中按键", MINT)
            } else if let Some(direction) = detail.direction {
                let label = match direction {
                    Direction::Overshoot => "附近按键 · 过冲",
                    Direction::Short => "附近按键 · 距离不足",
                };
                (label, GOLD)
            } else if detail.press_ms.is_some() {
                ("附近按键 · 仅供参考", GOLD)
            } else if detail.cursor.is_some() {
                ("节点时刻光标", BLUE)
            } else if note.spinner {
                ("转盘无单点瞄准", MUTED)
            } else {
                ("未找到对应按键", MUTED)
            };
            let grade = Filter::classify(event).unwrap_or(Filter::All);
            let c = col()
                .px(px(11.))
                .py(px(if short { 7. } else { 12. }))
                .gap(px(if short { 5. } else { 9. }))
                .rounded(px(12.))
                .bg(rgb(CARD))
                .flex_shrink_0()
                .id("review-detail")
                .child(
                    row()
                        .gap(px(6.))
                        .child(
                            strong(format!("#{} · {}", event.object + 1, part(event)), 13., INK)
                                .flex_1()
                                .min_w_0()
                                .truncate(),
                        )
                        .child(strong(grade.label(), 12., category_color(grade)))
                        .child(navigation(false))
                        .child(text(format!("{}/{}", index + 1, indices.len()), 11., MUTED))
                        .child(navigation(true)),
                )
                .child(
                    row()
                        .gap(px(5.))
                        .child(text(format!("BPM {bpm}"), 11., MUTED))
                        .child(text(format!("· 前距 {previous}"), 11., MUTED))
                        .child(space())
                        .child(
                            strong(source, 11., source_color)
                                .truncate()
                                .id("review-aim-source")
                                .when_some(detail.direction, |e, _| {
                                    e.tooltip(|w, cx| {
                                        Tooltip::new("以实录轨迹沿上个圆圈到目标的方向判断。仅描述附近按下时的位置，无法确定这次按键的意图或失误原因。")
                                            .build(w, cx)
                                    })
                                }),
                        ),
                )
                .child(rule())
                .child(
                    row()
                        .gap(px(6.))
                        .child(value(
                            match detail.offset_ms {
                                Some(v) if v < 0. => "按早",
                                Some(v) if v > 0. => "按晚",
                                _ => "按键偏差",
                            },
                            offset,
                            match detail.offset_ms {
                                Some(v) if v < 0. => BLUE,
                                Some(v) if v > 0. => ACCENT,
                                _ => INK,
                            },
                            short,
                        ))
                        .child(value("距中心", distance, INK, short))
                        .child(value("命中半径", radius, INK, short)),
                )
                .child(
                    row()
                        .gap(px(6.))
                        .child(
                            button("review-locate")
                                .h(px(28.))
                                .gap(px(5.))
                                .px(px(6.))
                                .bg(rgb(RAISED))
                                .child(icon(I::Crosshair, 14., MINT))
                                .child(strong(timestamp(ms), 12., MINT))
                                .tooltip(|w, cx| {
                                    Tooltip::new("暂停并查看命中区、光标位置和移动轨迹")
                                        .build(w, cx)
                                })
                                .on_click(cx.listener(move |s, _, w, cx| {
                                    w.focus(&s.focus, cx);
                                    s.scrub = None;
                                    s.review.locate(&mut s.player, index);
                                    cx.notify();
                                }))
                                .test_support(),
                        )
                        .child(space())
                        .when_some(self.nearby_clip(ms), |r,clip| {
                            r.child(self.clip_heart("review-save",clip,cx))
                        })
                        .child(self.loop_button(ms, cx)),
                )
                .test_support();
            panel = panel.child(c);
        } else {
            panel = panel.child(
                col()
                    .bg(rgb(CARD))
                    .rounded(px(12.))
                    .h(px(if short { 116. } else { 172. }))
                    .items_center()
                    .justify_center()
                    .gap(px(5.))
                    .id("review-no-events")
                    .child(icon(I::CircleCheck, 21., MINT))
                    .child(strong("没有这类失误", 14., INK))
                    .child(text("可切换分类或查看下方击打偏差", 12., MUTED))
                    .when(self.player.loop_end.is_some(), |r| {
                        r.child(self.loop_button(position, cx))
                    })
                    .test_support(),
            );
        }
        panel
            .child(
                row()
                    .justify_between()
                    .child(caption(I::ChartColumn, "击打偏差"))
                    .child(text("全局  ·  原局时间", 11., FAINT)),
            )
            .child(timing(aim))
    }

    pub(in crate::ui::viewer::replay) fn aim_overlay(
        &self,
        track: &ReplayTrack,
        ms: f32,
    ) -> Option<impl IntoElement + use<>> {
        let idx = self.review.ordinal(track, ms)?;
        let event_id = *self.review.indices().get(idx)?;
        let event = track.judgements.events[event_id];
        if (track.data.real_ms(ms) - track.data.real_ms(event.ms)).abs() > 100.
            || event.part == Part::Spinner
        {
            return None;
        }
        let d = self
            .review
            .data
            .as_ref()?
            .aim
            .detail(event_id, &track.data, &track.judgements)?;
        let replay = track.data.clone();
        let hud_skin = track
            .skin
            .as_ref()
            .filter(|_| track.options.skin_hud)
            .cloned();
        Some(
            div()
                .absolute()
                .inset_0()
                .id("review-aim-overlay")
                .child(
                    row()
                        .absolute()
                        .left(px(12.))
                        .bottom(px(33.))
                        .rounded(px(7.))
                        .px(px(7.))
                        .py(px(3.))
                        .gap(px(8.))
                        .bg(rgba(0x090b18cc))
                        .child(strong("物件中心", 11., MINT))
                        .when(d.cursor.is_some(), |r| {
                            r.child(strong(
                                if d.matched {
                                    "命中位置"
                                } else if d.press_ms.is_some() {
                                    "附近按键"
                                } else {
                                    "节点光标"
                                },
                                11.,
                                if d.matched { ACCENT } else { GOLD },
                            ))
                        }),
                )
                .child(
                    canvas(
                        |_, _, _| (),
                        move |bounds, _, window, _| {
                            // 判定层已经应用 HR/MR，这里仅将谱面坐标投到皮肤内的游戏区。
                            let Some(field) =
                                playfield::FieldTransform::new(bounds, hud_skin.as_deref())
                            else {
                                return;
                            };
                            let center = field.point(d.center);
                            let circle = |window: &mut Window,
                                          p: Point<Pixels>,
                                          r: f32,
                                          color: u32,
                                          opacity: f32| {
                                let size_px = px(r.max(2.));
                                let b = Bounds::new(
                                    p - point(size_px, size_px),
                                    size(size_px * 2., size_px * 2.),
                                );
                                window.paint_quad(quad(
                                    b,
                                    size_px,
                                    rgb(color).opacity(opacity),
                                    px(1.6),
                                    rgb(color),
                                    BorderStyle::default(),
                                ));
                            };
                            circle(
                                window,
                                center,
                                d.radius.map_or(6., |v| v * field.scale),
                                MINT,
                                0.12,
                            );
                            for (x, y) in [(13., 1.7), (1.7, 13.)] {
                                window.paint_quad(fill(
                                    Bounds::new(
                                        center - point(px(x / 2.), px(y / 2.)),
                                        size(px(x), px(y)),
                                    ),
                                    rgb(MINT),
                                ));
                            }
                            if let Some(cursor) = d.cursor {
                                let at = d.press_ms.unwrap_or(event.ms);
                                let p = field.point(cursor);
                                let color = if d.matched { ACCENT } else { GOLD };
                                let mut trail = PathBuilder::stroke(px(2.));
                                for n in (1..=24).rev() {
                                    let t = replay.advance(at, -6. * n as f32).max(replay.first_ms);
                                    let (x, y) = replay.cursor(t);
                                    let pt = field.point(Point2(x, y));
                                    if n == 24 {
                                        trail.move_to(pt);
                                    } else {
                                        trail.line_to(pt);
                                    }
                                }
                                trail.line_to(p);
                                if let Ok(path) = trail.build() {
                                    window.paint_path(path, rgb(color).opacity(0.7));
                                }
                                let mut line = PathBuilder::stroke(px(1.5));
                                line.move_to(center);
                                line.line_to(p);
                                if let Ok(path) = line.build() {
                                    window.paint_path(path, rgb(INK));
                                }
                                circle(window, p, 4.8, color, 0.82);
                            }
                        },
                    )
                    .size_full(),
                )
                .test_support(),
        )
    }
}
