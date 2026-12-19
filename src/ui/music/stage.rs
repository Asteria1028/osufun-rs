use super::*;
use std::{f32::consts::TAU, sync::Arc};

// Sample the decoded BGRA image at fixed intervals. This also works for the
// small cached backgrounds, without keeping a separate full-screen texture.
fn palette(art: Option<&RenderImage>) -> (Hsla, Hsla) {
    let mut tones = [rgb(0xa855ad).into(), rgb(0x687beb).into()];
    if let Some(data) = art.and_then(|a| a.as_bytes(0)) {
        let mut votes = [0f32; 12];
        let mut picks = [0f32; 12];
        for bgra in data
            .as_chunks::<4>()
            .0
            .iter()
            .step_by((data.len() / 1024).max(1))
        {
            let c = Hsla::from(gpui_kit::rgb(u32::from_be_bytes([
                0, bgra[2], bgra[1], bgra[0],
            ])));
            let i = (c.h * 12.) as usize % 12;
            let score = c.s * (1. - (c.l - 0.5).abs() * 2.);
            votes[i] += score;
            picks[i] += score * c.h;
        }
        for tone in &mut tones {
            let (i, &vote) = votes
                .iter()
                .enumerate()
                .max_by(|a, b| a.1.total_cmp(b.1))
                .unwrap();
            if vote < 0.2 {
                break;
            }
            *tone = hsla(picks[i] / vote, 0.58, 0.53, 1.);
            for n in 0..5 {
                votes[(i + 10 + n) % 12] = 0.;
            }
        }
    }
    (tones[0], tones[1])
}

fn glow(tone: Hsla, diameter: f32) -> Div {
    div()
        .absolute()
        .size(px(diameter))
        .rounded_full()
        .shadow(vec![
            BoxShadow::new(px(0.), px(0.), tone).blur_radius(px(diameter * 0.64)),
        ])
}

fn record(angle: f32, tone: Hsla) -> Div {
    div().size_full().rounded_full().shadow_xl().child(
        canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                let radius = bounds.size.width / 2.;
                let center = bounds.center();
                let circle = |r: Pixels| {
                    Bounds::new(point(center.x - r, center.y - r), size(r * 2., r * 2.))
                };
                let gradient = |direction, a, b| {
                    linear_gradient(
                        direction,
                        linear_color_stop(rgba(a), 0.),
                        linear_color_stop(rgba(b), 1.),
                    )
                };
                window.paint_quad(quad(
                    circle(radius),
                    radius,
                    gradient(125., 0x565768ff, 0x11111aff),
                    px(1.),
                    rgba(0xffffff44),
                    BorderStyle::default(),
                ));
                let r = radius - px(3.);
                window.paint_quad(quad(
                    circle(r),
                    r,
                    gradient(65., 0x050509ff, 0x20202cff),
                    px(2.),
                    rgba(0x080810ff),
                    BorderStyle::default(),
                ));
                // Record grooves, with a fixed reflection and a rotating runout mark.
                for i in 0..34 {
                    let r = radius * (0.965 - i as f32 * 0.019);
                    let alpha = if i % 7 == 0 {
                        0x29
                    } else if i % 2 == 0 {
                        0x0c
                    } else {
                        0x17
                    };
                    window.paint_quad(quad(
                        circle(r),
                        r,
                        transparent_black(),
                        px(0.85),
                        rgba(0xffffff00 | alpha),
                        BorderStyle::default(),
                    ));
                }
                let r = radius * 0.96;
                window.paint_quad(quad(
                    circle(r),
                    r,
                    gradient(125. + angle.sin() * 17., 0xffffff39, 0x8d8db000),
                    px(0.),
                    transparent_black(),
                    BorderStyle::default(),
                ));
                for i in 0..64 {
                    let a = angle + TAU * i as f32 / 64.;
                    let dot = if i % 8 == 0 { px(1.5) } else { px(0.66) };
                    let pos = point(
                        center.x + radius * 0.89 * a.cos() - dot,
                        center.y + radius * 0.89 * a.sin() - dot,
                    );
                    window.paint_quad(quad(
                        Bounds::new(pos, size(dot * 2., dot * 2.)),
                        dot,
                        if i == 0 {
                            rgba(0xffffffff)
                        } else {
                            rgba(0xffffff58)
                        },
                        px(0.),
                        transparent_black(),
                        BorderStyle::default(),
                    ));
                }
                let label = radius * 0.34;
                window.paint_quad(quad(
                    circle(label),
                    label,
                    tone,
                    px(4.),
                    rgba(0x000000a0),
                    BorderStyle::default(),
                ));
                window.paint_quad(quad(
                    circle(px(6.)),
                    px(6.),
                    rgb(BG),
                    px(2.),
                    rgba(0xffffff88),
                    BorderStyle::default(),
                ));
            },
        )
        .size_full(),
    )
}

impl Studio {
    pub(super) fn music_art(&self) -> Option<Arc<RenderImage>> {
        let m = &self.music;
        let path = m.art.as_deref().or_else(|| {
            let (i, path) = m.poster.as_ref()?;
            (m.shown() == Some(*i)).then_some(path.as_path())
        })?;
        self.images.local_background(path)
    }

    fn colors(&self, art: Option<&RenderImage>) -> (Hsla, Hsla) {
        let Some(art) = art else { return palette(None) };
        if let Some((id, a, b)) = self.music.palette.get()
            && id == art.id
        {
            return (a, b);
        }
        let (a, b) = palette(Some(art));
        self.music.palette.set(Some((art.id, a, b)));
        (a, b)
    }

    // All continuous effects share the audio clock. Pausing the track
    // freezes them, and no animation timer survives a page change.
    fn phase(&self, seconds: f32) -> f32 {
        if motion::enabled() {
            (self.music.position.as_secs_f32() / seconds).fract()
        } else {
            0.
        }
    }

    pub(super) fn ambient(&self, art: Option<&RenderImage>, width: f32, height: f32) -> Div {
        let (a, b) = self.colors(art);
        let paint = move |d: Div, t: f32| {
            let phase = t * TAU;
            d.child(
                glow(a.opacity(0.64), height * 0.69)
                    .left(px(width * (0.06 + 0.055 * phase.sin())))
                    .top(px(-height * 0.12)),
            )
            .child(
                glow(b.opacity(0.48), height * 0.74)
                    .left(px(width * (0.62 + 0.09 * phase.cos())))
                    .top(px(height * 0.38)),
            )
        };
        let lights = div().absolute().inset_0();
        let layer = paint(lights, self.phase(26.));
        div()
            .absolute()
            .inset_0()
            .bg(rgb(0x100e1b))
            .child(fade(
                ("ambient", art.map_or(0, |i| i.id.0 + 1)),
                div()
                    .absolute()
                    .inset_0()
                    .bg(linear_gradient(
                        125.,
                        linear_color_stop(a.opacity(0.28), 0.),
                        linear_color_stop(b.opacity(0.13), 1.),
                    ))
                    .child(layer),
            ))
            .child(div().absolute().inset_0().bg(linear_gradient(
                174.,
                linear_color_stop(rgba(0x0a08110a), 0.),
                linear_color_stop(rgba(0x0a081193), 1.),
            )))
    }

    pub(super) fn audio_bars(&self, small: bool) -> Div {
        let m = &self.music;
        let n = if small { 15 } else { 28 };
        let playing = motion::enabled() && m.ready && !m.paused;
        let levels = m.levels;
        let accent = rgb(ACCENT);
        div()
            .h(px(30.))
            .w(px(n as f32 * 4.5))
            .ml(px(if small { 3. } else { 11. }))
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, _| {
                        for (i, samples) in levels[30 - n..].windows(3).enumerate() {
                            let smooth = (samples[0] + 2. * samples[1] + samples[2]) * 0.25;
                            let level = if playing {
                                (smooth * 2.6).min(1.)
                            } else {
                                0.11
                            };
                            let h = px(2. + level * 25.);
                            let pos = point(
                                bounds.left() + px(i as f32 * 4.5),
                                bounds.center().y - h / 2.,
                            );
                            let alpha = 0.32 + (i as f32 / n as f32) * 0.62;
                            window.paint_quad(quad(
                                Bounds::new(pos, size(px(2.5), h)),
                                px(1.25),
                                accent.opacity(alpha),
                                px(0.),
                                transparent_black(),
                                BorderStyle::default(),
                            ));
                        }
                    },
                )
                .size_full(),
            )
    }
    pub(super) fn jacket(
        &self,
        art: Option<Arc<RenderImage>>,
        width: f32,
        height: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let m = &self.music;
        let track = m.shown().and_then(|idx| m.tracks().get(idx));
        let title = track.map_or_else(
            || {
                if m.scanning {
                    "正在读取曲库"
                } else {
                    "本机音乐"
                }
                .to_owned()
            },
            |t| t.title.clone(),
        );
        let artist = track.map_or_else(|| "osu!lazer".to_owned(), |t| t.artist.clone());
        let short = height < 515.;
        let side = ((width - 46.) / 1.29)
            .min(height - if short { 142. } else { 175. })
            .max(160.)
            .floor();
        let (tone, accent) = self.colors(art.as_deref());
        let key = m.shown().map_or(0, |i| i + 1);
        let playing = m.current.is_some() && !m.paused;
        let record_size = side * 0.94;
        let vinyl = div().absolute().top(px(side * 0.03)).size(px(record_size));
        let spinning = vinyl.child(record(TAU * self.phase(12.), tone));
        let mut cover = div()
            .size_full()
            .rounded(px(17.))
            .overflow_hidden()
            .relative()
            .bg(linear_gradient(
                132.,
                linear_color_stop(tone, 0.),
                linear_color_stop(accent, 1.),
            ))
            .child(
                row()
                    .size_full()
                    .justify_center()
                    .child(icon(I::AudioLines, side * 0.24, INK)),
            );
        if let Some(image) = art {
            cover = cover.child(fade(
                ("sleeve", image.id.0),
                div().absolute().inset_0().child(
                    img(image)
                        .size_full()
                        .rounded(px(17.))
                        .object_fit(ObjectFit::Cover),
                ),
            ));
        }
        let cover = cover
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(px(17.))
                    .border_1()
                    .border_color(rgba(0xffffff40)),
            )
            .child(
                div()
                    .absolute()
                    .top(px(3.))
                    .bottom(px(3.))
                    .left(px(7.))
                    .w(px(2.))
                    .bg(rgba(0x0b071732)),
            )
            .child(
                row()
                    .absolute()
                    .inset_0()
                    .rounded(px(17.))
                    .justify_center()
                    .opacity(0.)
                    .group_hover("sleeve", |b| b.opacity(1.))
                    .bg(rgba(0x08071644))
                    .child(
                        row()
                            .size(px(58.))
                            .justify_center()
                            .rounded_full()
                            .bg(rgba(0x0b071790))
                            .child(icon(if playing { I::Pause } else { I::Play }, 25., INK)),
                    ),
            );
        let sleeve = div()
            .id("jacket")
            .group("sleeve")
            .relative()
            .size(px(side))
            .cursor_pointer()
            .rounded(px(17.))
            .shadow(vec![
                BoxShadow::new(px(0.), px(20.), rgba(0x05040db0).into()).blur_radius(px(38.)),
                BoxShadow::new(px(5.), px(0.), rgba(0x05040d66).into()).blur_radius(px(10.)),
            ])
            .child(cover)
            .on_click(cx.listener(|s, _, w, cx| {
                w.focus(&s.focus, cx);
                s.toggle_music(cx)
            }))
            .test_support();
        let stage = div()
            .w(px(side * 1.245))
            .h(px(side))
            .relative()
            .flex_shrink_0()
            .child(motion::spring(
                ("record", key),
                div().absolute().top_0().child(spinning),
                if playing { 0.304 } else { 0.185 },
                Some(0.065),
                move |el, v| el.left(px(side * v)),
            ))
            .child(sleeve);
        let state = if m.current.is_none() {
            "准备播放"
        } else if !m.ready {
            "正在加载"
        } else if m.paused {
            "已暂停"
        } else {
            "正在播放"
        };
        col()
            .w(px(width))
            .h(px(height))
            .items_center()
            .justify_center()
            .pr(px(width * 0.063))
            .min_w_0()
            .child(motion::enter(("jacket-in", key), stage, 16., 0))
            .child(motion::enter(
                ("track-in", key),
                col()
                    .w_full()
                    .items_center()
                    .gap(px(if short { 4. } else { 7. }))
                    .mt(px(if short { 18. } else { 26. }))
                    .child(
                        strong(title.clone(), if short { 23. } else { 29. }, INK)
                            .font_weight(FontWeight::BOLD)
                            .max_w(px(width * 0.90))
                            .truncate()
                            .id("music-title")
                            .tooltip(move |w, cx| Tooltip::new(title.clone()).build(w, cx)),
                    )
                    .child(
                        text(artist, if short { 15. } else { 17. }, 0xd8d5e4)
                            .max_w(px(width * 0.88))
                            .truncate(),
                    )
                    .child(
                        row()
                            .mt(px(7.))
                            .gap(px(8.))
                            .child(self.meter(ACCENT))
                            .child(strong(state, 12., INK))
                            .when_some(track.map(|t| t.sid).filter(|id| *id != 0), |r, sid| {
                                r.child(text("·", 13., MUTED)).child(text(
                                    format!("#{sid}"),
                                    12.,
                                    0xd6cfdc,
                                ))
                            }),
                    ),
                9.,
                40,
            ))
    }
}
