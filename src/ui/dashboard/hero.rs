//! 单局封面、评级和操作入口。
use super::*;

fn tag(label: impl Into<SharedString>, color: u32) -> Div {
    strong(label, 12., color)
        .rounded(px(7.))
        .bg(rgba(0x10101ac0))
        .px(px(9.))
        .py(px(4.))
        .whitespace_nowrap()
}
/// 评级旁的弧线与准确率一致。拆成两个半圆，避免 100% 时弧线首尾同点而消失。
fn score_grade(p: &Play, small: bool) -> Div {
    let (letter, color) = grade(p);
    let accuracy = p.accuracy.clamp(0., 1.) as f32;
    let diameter = if small { 74. } else { 103. };
    let label = if letter.len() == 2 {
        diameter * 0.46
    } else {
        diameter * 0.62
    };
    let ring = motion::spring(
        "score-accuracy",
        div().absolute().inset_0(),
        accuracy,
        Some(0.),
        move |el, t| {
            el.child(
                canvas(
                    |_, _, _| (),
                    move |b, _, w, _| {
                        let fraction = t.clamp(0., 1.);
                        if !fraction.is_finite() || fraction < 0.001 {
                            return;
                        }
                        let mid = b.center();
                        let radius = b.size.width * 0.5 - px(2.);
                        if radius <= px(0.) {
                            return;
                        }
                        let radii = point(radius, radius);
                        let mut path = PathBuilder::stroke(px(3.));
                        let top = point(mid.x, mid.y - radius);
                        path.move_to(top);
                        if fraction > 0.5 {
                            path.arc_to(radii, px(0.), false, true, point(mid.x, mid.y + radius));
                        }
                        let (sin, cos) = (std::f32::consts::TAU * fraction).sin_cos();
                        let end = if fraction >= 1. {
                            top
                        } else {
                            point(mid.x + radius * sin, mid.y - radius * cos)
                        };
                        path.arc_to(radii, px(0.), false, true, end);
                        if let Ok(path) = path.build() {
                            w.paint_path(path, rgb(color));
                        }
                    },
                )
                .size_full(),
            )
        },
    );
    col()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .gap(px(5.))
        .child(
            row()
                .id("grade-badge")
                .relative()
                .size(px(diameter))
                .justify_center()
                .rounded_full()
                .bg(rgba(0x10101ad9))
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .rounded_full()
                        .border(px(3.))
                        .border_color(rgba(0xffffff25)),
                )
                .child(ring)
                .child(
                    strong(letter, label, color)
                        .font_weight(FontWeight::EXTRA_BOLD)
                        .line_height(px(diameter))
                        .mt(px(-3.)),
                )
                .tooltip(move |w, cx| {
                    Tooltip::new(format!("准确率 {:.2}%", accuracy * 100.)).build(w, cx)
                })
                .test_support(),
        )
        .child(tag(if p.passed { "已通过" } else { "未通过" }, color))
}

fn score_action(id: &'static str, glyph: I, label: &'static str, color: u32) -> Stateful<Div> {
    button(id)
        .bg(rgba(0x10101ac4))
        .h(px(33.))
        .gap(px(5.))
        .child(icon(glyph, 14., color))
        .child(strong(label, 12., color))
}

impl Studio {
    pub(super) fn score_hero(
        &self,
        p: &Play,
        a: Option<&Analysis>,
        small: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let b = &p.beatmap;
        let m = &p.beatmapset;
        let url = format!("https://osu.ppy.sh/scores/{}", p.id);
        let sid = b.beatmapset_id;
        let rating = a.map_or(b.difficulty_rating, |a| a.stars);
        let title = m.title.clone();
        let hint = format!(
            "{}  ·  {}\n{}",
            m.artist,
            m.title,
            m.title_unicode.clone().unwrap_or_default()
        );
        let mods = p.mods_text();
        let version = if p.lazer() { "lazer" } else { "stable" };
        let info = col()
            .flex_1()
            .min_w_0()
            .gap(px(3.))
            .child(
                row()
                    .gap(px(7.))
                    .when(rating > 0., |r| {
                        r.child(tag(format!("★ {rating:.2}"), GOLD))
                    })
                    .when(!b.status.is_empty() && b.status != "本机", |r| {
                        r.child(tag(b.status.to_uppercase(), MINT))
                    })
                    .when(!small && p.local.is_some(), |r| {
                        r.child(tag("本机", source_badge(p).1))
                    })
                    .child(tag(version, BLUE))
                    .child(tag(mods, ACCENT).min_w_0().truncate())
                    .when(!small, |row| {
                        row.child(text(p.time(), 12., INK).flex_shrink_0())
                    }),
            )
            .child(space())
            .child(
                strong(title, if small { 20. } else { 25. }, INK)
                    .line_height(px(if small { 24. } else { 30. }))
                    .line_clamp(2)
                    .text_ellipsis()
                    .id("score-title")
                    .tooltip(move |w, cx| Tooltip::new(hint.clone()).build(w, cx))
                    .test_support(),
            )
            .child(text(format!("{}   ·   [{}]", m.artist, b.version), 14., INK).truncate())
            .child(
                row()
                    .gap(px(7.))
                    .mt(px(4.))
                    .child(icon(I::PenTool, 13., MUTED))
                    .child(text(m.creator.clone(), 12., MUTED).truncate())
                    .when(m.play_count > 0 || m.favourite_count > 0, |r| {
                        r.child(icon(I::Heart, 13., ACCENT))
                            .child(text(count(m.favourite_count), 12., INK))
                            .child(icon(I::Play, 13., MUTED))
                            .child(text(count(m.play_count), 12., INK))
                    })
                    .when(!small && b.id > 0, |r| {
                        r.child(text(format!("  ·  BID {}", b.id), 12., MUTED))
                    }),
            );
        let h = if small { 165. } else { 178. };
        let image = self
            .dashboard
            .background
            .as_deref()
            .and_then(|path| self.images.local_background(path))
            .or_else(|| self.images.cover(sid, SizeClass::Detail, self.web_cover(p)));
        let tint = grade(p).1;
        div()
            .id("score-hero")
            .test_support()
            .relative()
            .flex_shrink_0()
            .rounded(px(15.))
            .overflow_hidden()
            .h(px(h))
            .bg(linear_gradient(
                118.,
                linear_color_stop(rgb(SOFT), 0.),
                linear_color_stop(rgb(0x393351), 1.),
            ))
            .map(|el| match image {
                Some(image) => el.child(fade(
                    ("score-art", sid as usize),
                    cover_image(image, 15., 15.),
                )),
                None => el.child(
                    div()
                        .absolute()
                        .inset_0()
                        .rounded(px(15.))
                        .bg(linear_gradient(
                            45.,
                            linear_color_stop(rgba((tint << 8) | 0x05), 0.),
                            linear_color_stop(rgba((tint << 8) | 0x6a), 1.),
                        )),
                ),
            })
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(px(15.))
                    .bg(linear_gradient(
                        90.,
                        linear_color_stop(rgba(0x0c0e1ce6), 0.),
                        linear_color_stop(rgba(0x100e1b45), 1.),
                    )),
            )
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(px(15.))
                    .bg(linear_gradient(
                        180.,
                        linear_color_stop(rgba(0x100e1b12), 0.),
                        linear_color_stop(rgba(0x10101bdc), 1.),
                    )),
            )
            .child(
                row()
                    .relative()
                    .size_full()
                    .px(px(18.))
                    .py(px(14.))
                    .items_stretch()
                    .gap(px(13.))
                    .child(info)
                    .child(score_grade(p, small))
                    .child(
                        col()
                            .w(px(if small { 90. } else { 101. }))
                            .flex_shrink_0()
                            .justify_center()
                            .gap(px(7.))
                            .child(
                                score_action("open-card", I::Image, "成绩卡", ACCENT)
                                    .tooltip(|w, cx| {
                                        Tooltip::new("制作、复制或保存这局成绩").build(w, cx)
                                    })
                                    .on_click(cx.listener(|s, _, w, cx| {
                                        w.focus(&s.focus, cx);
                                        s.open_cards(cx);
                                    }))
                                    .test_support(),
                            )
                            .when(p.id > 0, |c| {
                                c.child(
                                    score_action("go-score", I::ExternalLink, "官网成绩", INK)
                                        .on_click(move |_, _, cx| cx.open_url(&url))
                                        .test_support(),
                                )
                            })
                            .when(sid > 0, |c| {
                                c.child(score_action("go-set", I::Disc3, "谱面详情", INK).on_click(
                                    cx.listener(move |s, _, w, cx| {
                                        w.focus(&s.focus, cx);
                                        s.tab = Tab::Discover;
                                        s.query.mode = None;
                                        s.query.text = sid.to_string();
                                        s.search.update(cx, |input, cx| {
                                            input.set_value(sid.to_string(), w, cx)
                                        });
                                        s.refresh(cx);
                                    }),
                                ))
                            }),
                    ),
            )
    }
}
