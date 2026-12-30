use super::*;
use std::{f32::consts::TAU, sync::Arc};

// 从已解码封面中等间隔取样，用色相投票选出两种背景色，避免再保留一张全屏位图。
pub(super) fn palette(art: Option<&RenderImage>) -> (Hsla, Hsla) {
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

// 固定 SVG 蒙版的栅格化尺寸，窗口缩放只改变变换矩阵，避免为每种窗口大小缓存一份纹理。
fn rotating_layer(
    id: &'static str,
    mask: Svg,
    pose: Transformation,
    seconds: u64,
    music: &crate::studio::Music,
) -> AnyElement {
    let period = Duration::from_secs(seconds);
    let clock = music.clock;
    if !music.animated {
        let angle = if music.paused && motion::enabled() {
            clock.phase(period) * TAU
        } else {
            0.
        };
        return mask
            .with_transformation(pose.with_rotation(radians(angle)))
            .into_any_element();
    }

    // repeat_synced 和场景旋转共用 GPUI 的时间起点。用音乐进度减去 GPUI 的周期进度，
    // 例如音乐已转 1/4 圈、GPUI 时钟已走 1/8 圈，就补上 1/8 圈。
    // with_max_fps(1.) 限制外层校准主动请求重绘的频率。内层 TimedTransformation
    // 仍能在显示帧之间更新旋转角度，复用已经布局好的歌单。
    let real_period = period.div_f32(music.tuning.rate());
    mask.with_animation(
        id,
        Animation::new(real_period).repeat_synced().with_max_fps(1.),
        move |mask, synced| {
            let angle = (clock.phase(period) - synced) * TAU;
            mask.with_timed_transformation(TimedTransformation::rotation(
                real_period,
                pose.with_rotation(radians(angle)),
            ))
        },
    )
    .into_any_element()
}

pub(super) fn record(diameter: f32, music: &crate::studio::Music, rim: Option<[Hsla; 2]>) -> Div {
    const SIZE: f32 = 384.;
    let scale = diameter / SIZE;
    let pose = Transformation::scale(size(scale, scale));
    let mask = |data| {
        svg()
            .data(data)
            .size(px(SIZE))
            .flex_shrink_0()
            .text_color(rgb(0xffffff))
    };
    // 同心纹路旋转后形状不变。把它固定下来，只旋转刻度，避免细线在采样时闪烁。
    div()
        .size_full()
        .relative()
        .rounded_full()
        .bg(rgb(0x0b0b13))
        .child(
            row().absolute().inset_0().justify_center().child(
                mask(include_bytes!("../../../assets/record.svg")).with_transformation(pose),
            ),
        )
        .child(
            row()
                .absolute()
                .inset_0()
                .justify_center()
                .child(rotating_layer(
                    "vinyl",
                    mask(include_bytes!("../../../assets/record-marks.svg")),
                    pose,
                    12,
                    music,
                )),
        )
        .when_some(rim, |disc, tone| {
            disc.child(rim_meter(music.bands().unwrap_or_default(), tone))
        })
}

/// 只画露在封面右侧的弧段。把频谱合入同一条路径，
/// 角度固定，相邻的频带共同决定长度，不额外触发窗口刷新。
fn rim_meter(levels: [f32; 32], tones: [Hsla; 2]) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, w, _| {
            let center = bounds.center();
            let r = f32::from(bounds.size.width) * 0.5;
            let mut path = PathBuilder::fill();
            for (i, samples) in levels.windows(3).enumerate() {
                let portion = i as f32 / 29.;
                let angle = portion * 1.86 - 0.93;
                let (sn, cs) = angle.sin_cos();
                let energy = ((samples[0] + 2. * samples[1] + samples[2]) * 0.25).clamp(0., 1.);
                let envelope = 1. - (portion * 2. - 1.).abs().powi(4);
                let height = 1.5 + r * 0.163 * energy * energy * envelope;
                let width = (0.006 * r).clamp(0.8, 2.);
                let at = |rad: f32, offset: f32| {
                    center + point(px(cs * rad - sn * offset), px(sn * rad + cs * offset))
                };
                let outer = r * 0.943;
                path.move_to(at(outer, -width));
                path.line_to(at(outer, width));
                path.line_to(at(outer - height, width));
                path.line_to(at(outer - height, -width));
                path.close();
            }
            if let Ok(path) = path.build() {
                w.paint_path(
                    path,
                    linear_gradient(
                        180.,
                        linear_color_stop(tones[0].opacity(0.90), 0.),
                        linear_color_stop(tones[1].opacity(0.86), 1.),
                    ),
                );
            }
        },
    )
    .absolute()
    .inset_0()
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

    pub(super) fn colors(&self, art: Option<&RenderImage>) -> (Hsla, Hsla) {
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

    pub(super) fn ambient(&self, art: Option<&RenderImage>, width: f32, height: f32) -> Div {
        let (a, b) = self.colors(art);
        // 旋转中心略微偏离光斑中心，旋转时就能产生漂移感。柔边已画在蒙版里，
        // 每一帧都可以复用，省去两次大面积模糊计算。
        let light = |id, tone: Hsla, x, y, diameter: f32| {
            let scale = (height * diameter).max(width * 1.2) / 128.;
            rotating_layer(
                id,
                svg()
                    .data(include_bytes!("../../../assets/ambient.svg"))
                    .size(px(128.))
                    .absolute()
                    .left(px(width * x - 64.))
                    .top(px(height * y - 64.))
                    .text_color(tone),
                Transformation::scale(size(scale, scale)),
                26,
                &self.music,
            )
        };
        let layer = div()
            .absolute()
            .inset_0()
            .child(light("ambient-a", a.opacity(0.82), 0.16, 0.09, 2.28))
            .child(light("ambient-b", b.opacity(0.50), 0.78, 0.34, 2.46));
        let base = rgb(0x100e1b)
            .blend(a.to_rgb().opacity(0.05))
            .blend(b.to_rgb().opacity(0.025));
        div()
            .absolute()
            .inset_0()
            .bg(base)
            .child(fade(("ambient", art.map_or(0, |i| i.id.0 + 1)), layer))
    }

    pub(super) fn audio_bars(&self, small: bool) -> Div {
        let m = &self.music;
        let n = if small { 15 } else { 28 };
        let playing = m.animated;
        let levels = m.levels();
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
        let key = m.shown().map_or(0, |i| i + 1);
        let playing = m.current.is_some() && !m.paused;
        let beat = m.beat();
        let mut shadows =
            vec![BoxShadow::new(px(2.), px(12.), rgba(0x05040db0).into()).blur_radius(px(32.))];
        // 只改变封面边缘的光晕，不缩放文字或整幅背景。暂停和关闭动效后不再跳动。
        if let Some(beat) = &beat
            && m.animated
            && self.library.player.visuals.rhythm
        {
            let strength = (1. - beat.phase).powi(3) * if beat.downbeat { 1. } else { 0.72 };
            let tone = if beat.kiai { GOLD } else { ACCENT };
            let glow = rgb(tone).opacity(0.06 + strength * if beat.kiai { 0.46 } else { 0.27 });
            shadows.push(
                BoxShadow::new(px(0.), px(0.), glow.into()).blur_radius(px(19. + strength * 13.)),
            );
        }
        let record_size = side * 0.94;
        let vinyl = div().absolute().top(px(side * 0.03)).size(px(record_size));
        let visuals = self.library.player.visuals;
        let rim = (visuals.ambience.rim
            && visuals.ambience.scene != crate::music::ambience::Scene::Classic
            && visuals.rhythm
            && m.animated)
            .then(|| {
                let (a, b) = self.colors(art.as_deref());
                let low = if beat.as_ref().is_some_and(|b| b.kiai) {
                    rgb(GOLD).into()
                } else {
                    hsla(a.h, 0.8, 0.78, 1.)
                };
                [low, hsla(b.h, 0.85, 0.74, 1.)]
            });
        let spinning = vinyl.child(record(record_size, m, rim));
        let cover = div()
            .size_full()
            .rounded(px(17.))
            .overflow_hidden()
            .relative();
        let cover = if let Some(image) = art {
            cover
                .bg(rgb(CARD))
                .child(fade(("sleeve", image.id.0), cover_image(image, 17., 17.)))
        } else {
            let (tone, accent) = palette(None);
            cover
                .bg(linear_gradient(
                    132.,
                    linear_color_stop(tone, 0.),
                    linear_color_stop(accent, 1.),
                ))
                .child(row().size_full().justify_center().child(icon(
                    I::AudioLines,
                    side * 0.24,
                    INK,
                )))
        };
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
            .shadow(shadows)
            .child(cover)
            .on_click(cx.listener(|s, _, w, cx| {
                w.focus(&s.focus, cx);
                s.toggle_music(cx)
            }))
            .test_support();
        // 封面会挡住唱片左侧。裁剪时给封面圆角留出 17 像素，减少被遮住的区域的绘制量。
        let overlap = side - 17.;
        let stage = div()
            .w(px(side * 1.245))
            .h(px(side))
            .relative()
            .flex_shrink_0()
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .left(px(overlap))
                    .overflow_hidden()
                    .child(motion::spring(
                        ("record", key),
                        div().absolute().top_0().child(spinning),
                        if playing { 0.304 } else { 0.185 },
                        Some(0.065),
                        move |el, v| el.left(px(side * v - overlap)),
                    )),
            )
            .child(sleeve);
        let state = if m.current.is_none() {
            "准备播放"
        } else if m.failed() {
            "播放失败 · 按播放重试"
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
                            .when_some(beat.as_ref(), |r, b| {
                                r.child(text("·", 13., MUTED))
                                    .child(strong(
                                        format!("{:.0} BPM", b.bpm),
                                        12.,
                                        if b.kiai { GOLD } else { MINT },
                                    ))
                                    .when(b.kiai, |r| r.child(strong("Kiai", 12., GOLD)))
                            })
                            .when_some(
                                track.map(|t| t.sid).filter(|id| *id != 0 && width > 520.),
                                |r, sid| {
                                    r.child(text("·", 13., MUTED)).child(text(
                                        format!("#{sid}"),
                                        12.,
                                        0xd6cfdc,
                                    ))
                                },
                            )
                            .when_some(m.shown().and_then(|i| m.song_id(i)), |r, key| {
                                r.child(self.like_button("jacket-like", key, cx))
                                    .child(self.add_song_button("jacket-add", key, cx))
                                    .child(
                                        tool(
                                            "jacket-related",
                                            I::Disc3,
                                            "谱面详情、本机成绩与练习室",
                                        )
                                        .size(px(29.))
                                        .on_click(cx.listener(|s, _, w, cx| s.explore_song(w, cx)))
                                        .test_support(),
                                    )
                            }),
                    ),
                9.,
                40,
            ))
    }
}
