//! 音乐模式、底栏和迷你播放器。曲库列表、唱片和歌词在子模块中组合。
use super::*;
mod ambience;
mod browser;
mod companion;
mod effects;
mod explore;
mod immersive;
mod organizer;
mod sound;
mod stage;
mod words;
use crate::studio::Order;
use gpui_kit::component::slider::Slider;
use std::ops::Range;

impl Studio {
    pub(super) fn sync_music_controls(
        &mut self,
        window: &mut Window,
        animate: bool,
        cx: &mut Context<Self>,
    ) {
        let visible = window.is_visible();
        if visible
            && self.tab == Tab::Music
            && self.music.effects.panel
            && self.music.effects.page == crate::music::effects::Page::Sound
        {
            for (band, db) in self.music.bands.iter().zip(self.library.player.sound.bands) {
                let value = f32::from(db);
                if band.read(cx).value().end() != value {
                    band.update(cx, |slider, cx| slider.set_value(value, window, cx));
                }
            }
        }
        self.sync_music_effects(
            visible
                && self.tab == Tab::Music
                && !self.preview.is_open()
                && self.preview.editor.is_none()
                && !self.movies.show,
            cx,
        );
        let visuals = self.library.player.visuals;
        self.music.animate(
            (self.tab == Tab::Music || self.music.clip.is_some())
                && !self.preview.is_open()
                && self.preview.editor.is_none()
                && !self.movies.show
                && !self.images.hidden
                && visible
                && animate,
            visuals.rhythm
                && visuals.ambience.scene != crate::music::ambience::Scene::Classic
                && (visuals.ambience.rim || !self.music_has_backdrop()),
        );
        self.sync_ambience(visible && animate, window, cx);
        // 拖动时滑块由用户控制，松开后才恢复用音频进度更新滑块，避免两个来源互相拉扯。
        if visible && !self.music.scrubbing && (self.tab == Tab::Music || self.music.clip.is_some())
        {
            let fraction = self
                .music
                .duration
                .filter(|d| !d.is_zero())
                .map_or(0., |d| {
                    (self.music.position.as_secs_f32() / d.as_secs_f32()).clamp(0., 1.)
                });
            if self.music.timeline.read(cx).value().end() != fraction {
                self.music
                    .timeline
                    .update(cx, |slider, cx| slider.set_value(fraction, window, cx));
            }
        }
    }

    fn meter(&self, color: u32) -> Div {
        row()
            .h(px(18.))
            .gap(px(2.))
            .children(self.music.levels()[26..].iter().enumerate().map(|(i, &v)| {
                let level = if self.music.animated {
                    (v * 2.5).min(1.)
                } else {
                    [0.3, 0.65, 0.9, 0.55, 0.75, 0.35][i]
                };
                div()
                    .w(px(2.))
                    .h(px(3. + level * 14.))
                    .rounded_full()
                    .bg(rgb(color))
            }))
    }

    /// 试听时只在正在播放的封面上合成一条音量轮廓。沿用解码器的采样和进度，
    /// 不为列表里的每张卡片创建定时器。没有可靠时长时不画进度。
    pub(super) fn sample_wave(&self, sid: u32, detail: bool) -> Option<impl IntoElement + use<>> {
        let m = &self.music;
        if m.clip != Some(sid) || !m.ready || !m.animated || self.images.hidden {
            return None;
        }
        let levels = m.levels();
        let elapsed = m
            .duration
            .filter(|d| !d.is_zero())
            .map(|d| (m.position.as_secs_f32() / d.as_secs_f32()).clamp(0., 1.));
        let height = if detail { 12. } else { 9. };
        Some(
            canvas(
                |_, _, _| (),
                move |b, _, window, _| {
                    let mut path = PathBuilder::fill();
                    let width = f32::from(b.size.width);
                    let bottom = b.bottom() - px(2.);
                    path.move_to(point(b.left(), bottom));
                    let mut previous = point(b.left(), bottom);
                    for (i, s) in levels.windows(3).enumerate() {
                        let value = (s[0] + 2. * s[1] + s[2]).clamp(0., 1.);
                        let current = point(
                            b.left() + px(width * i as f32 / 29.),
                            bottom - px(value * (height - 2.)),
                        );
                        let mid = previous + (current - previous) * 0.5;
                        path.curve_to(mid, previous);
                        previous = current;
                    }
                    path.line_to(previous);
                    path.line_to(point(b.right(), bottom));
                    path.close();
                    if let Ok(path) = path.build() {
                        window.paint_path(path, rgb(MINT).opacity(0.34));
                    }
                    if let Some(time) = elapsed {
                        window.paint_quad(fill(
                            Bounds::new(point(b.left(), bottom), size(px(width * time), px(2.))),
                            rgb(MINT),
                        ));
                    }
                },
            )
            .absolute()
            .left_0()
            .right_0()
            .bottom_0()
            .h(px(height)),
        )
    }

    pub(super) fn sample_button(
        &self,
        target: library::MapTarget,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let card = target.index.is_some();
        let active = self.music.clip == Some(target.sid);
        let label = if active { "停止" } else { "试听" };
        let name = if card { "card-sample" } else { "detail-sample" };
        button_base((name, target.sid as usize))
            .px(px(9.))
            .gap(px(5.))
            .h(px(if card { 30. } else { 27. }))
            .bg(if active { rgb(MINT) } else { rgba(0x0b0c19df) })
            .text_color(rgb(if active { BG } else { INK }))
            .hover(|s| s.bg(rgb(if active { INK } else { SOFT })))
            .when(card, |b| b.absolute().top(px(9.)).right(px(10.)))
            .when(card && !active, |b| {
                b.opacity(0.).group_hover("beatmap-art", |s| s.opacity(1.))
            })
            .when(card && active && self.music.ready, |b| {
                b.child(self.meter(BG))
            })
            .child(Icon::new(if active { I::Square } else { I::Headphones }).size(px(14.)))
            .when(!card || !active, |b| b.child(label))
            .tooltip(move |w, cx| {
                Tooltip::new(if active {
                    "停止试听  Esc"
                } else {
                    "试听歌曲片段"
                })
                .build(w, cx)
            })
            .on_click(cx.listener(move |s, _, w, cx| {
                cx.stop_propagation();
                if let Some(map) = target.resolve(s).cloned() {
                    w.focus(&s.focus, cx);
                    s.sample(map, cx);
                }
            }))
    }

    fn timeline_slider(&self) -> Div {
        div().min_w_0().flex_1().child(
            Slider::new(&self.music.timeline)
                .bg(rgb(PINK))
                .text_color(rgb(INK))
                .disabled(self.music.duration.is_none())
                .accessibility_label("播放进度"),
        )
    }
    fn volume_slider(&self, sample: bool) -> Div {
        let (slider, volume, label) = if sample {
            (
                &self.music.sample_volume,
                self.library.settings.sample_volume,
                "试听音量",
            )
        } else {
            (
                &self.music.music_volume,
                self.library.settings.music_volume,
                "音乐音量",
            )
        };
        row()
            .gap(px(9.))
            .child(icon(
                if volume == 0 { I::VolumeX } else { I::Volume2 },
                16.,
                MUTED,
            ))
            .child(
                div().min_w_0().flex_1().child(
                    Slider::new(slider)
                        .bg(rgb(ACCENT))
                        .text_color(rgb(INK))
                        .accessibility_label(label),
                ),
            )
            .when(!sample, |r| {
                r.child(
                    text(format!("{volume}%"), 12., MUTED)
                        .w(px(35.))
                        .text_right(),
                )
            })
    }
    fn elapsed(&self, cx: &App) -> String {
        let pos = if self.music.scrubbing {
            self.music
                .duration
                .unwrap_or_default()
                .mul_f32(self.music.timeline.read(cx).value().end())
        } else {
            self.music.position
        };
        timer(pos.as_secs() as u32)
    }
    pub(super) fn sample_controls(&self, cx: &mut Context<Self>) -> Div {
        row()
            .gap(px(10.))
            .h(px(26.))
            .when(!self.music.ready, |r| {
                r.child(text("正在加载试听…", 12., MUTED)).child(space())
            })
            .when(self.music.ready, |r| {
                r.child(strong(self.elapsed(cx), 12., MINT))
                    .child(self.timeline_slider())
            })
            .child(divider())
            .child(self.volume_slider(true).w(px(95.)))
    }

    pub(super) fn mode_switch(&self, music: bool, width: f32, cx: &mut Context<Self>) -> Div {
        let width = if width < 1090. { 60. } else { 74. };
        let mut switch = row()
            .occlude()
            .relative()
            .flex_shrink_0()
            .h(px(36.))
            .rounded(px(11.))
            .bg(rgb(BG))
            .px(px(3.))
            .child(motion::spring(
                "mode-pill",
                div()
                    .absolute()
                    .top(px(3.))
                    .w(px(width))
                    .h(px(30.))
                    .rounded(px(8.))
                    .bg(rgb(SOFT))
                    .border_1()
                    .border_color(rgba(0xffffff12)),
                if music { 1. } else { 0. },
                None,
                move |b, t| b.left(px(3. + t * width)),
            ));
        for (id, icon_id, label, to_music) in [
            ("game-mode", I::Gamepad2, "游戏", false),
            ("music-mode", I::Headphones, "音乐", true),
        ] {
            let color = if to_music == music { ACCENT } else { MUTED };
            switch = switch.child(
                button_base(id)
                    .h(px(30.))
                    .gap(px(5.))
                    .w(px(width))
                    .child(icon(icon_id, 15., color))
                    .child(strong(label, 12.5, color))
                    .tooltip(move |w, cx| {
                        Tooltip::new(if to_music {
                            "音乐播放器模式"
                        } else {
                            "游戏模式"
                        })
                        .build(w, cx)
                    })
                    .on_click(cx.listener(move |s, _, w, cx| {
                        w.focus(&s.focus, cx);
                        s.switch_mode(to_music, cx);
                    }))
                    .test_support(),
            );
        }
        switch
    }

    pub(super) fn mini_player(&self, width: f32, cx: &mut Context<Self>) -> Stateful<Div> {
        let title = self
            .music
            .track()
            .map_or_else(String::new, |t| t.title.clone());
        row()
            .id("mini-player")
            .occlude()
            .gap(px(1.))
            .flex_shrink_0()
            .when(width >= 1360., |r| {
                r.child(
                    button("mini-music")
                        .px(px(6.))
                        .child(strong(title.clone(), 12., INK).max_w(px(82.)).truncate())
                        .on_click(cx.listener(|s, _, w, cx| {
                            w.focus(&s.focus, cx);
                            s.switch_mode(true, cx)
                        })),
                )
            })
            .child(
                circle_button("mini-toggle", 32.)
                    .bg(rgb(CARD))
                    .hover(|h| h.bg(rgb(HOVER)))
                    .child(icon(
                        if self.music.paused { I::Play } else { I::Pause },
                        15.,
                        ACCENT,
                    ))
                    .tooltip(move |w, cx| {
                        Tooltip::new(format!("{title}  ·  播放 / 暂停")).build(w, cx)
                    })
                    .on_click(cx.listener(|s, _, _, cx| s.toggle_music(cx)))
                    .test_support(),
            )
            .when(width >= 1150., |r| {
                r.child(
                    tool("mini-next", I::SkipForward, "下一首")
                        .on_click(cx.listener(|s, _, _, cx| s.skip_track(true, cx))),
                )
            })
    }

    fn transport(&self, width: f32, cx: &mut Context<Self>) -> Div {
        let m = &self.music;
        let active = m.current.is_some();
        let play = if !active || m.paused {
            I::Play
        } else {
            I::Pause
        };
        let duration = m
            .duration
            .map_or_else(|| "–:––".to_owned(), |d| timer(d.as_secs() as u32));
        let (order_icon, order_hint) = match m.order() {
            Order::Loop => (I::Repeat, "列表循环 · 点击切换为单曲循环"),
            Order::One => (I::Repeat1, "单曲循环 · 点击切换为随机播放"),
            Order::Shuffle => (I::Shuffle, "随机播放 · 点击切换为列表循环"),
        };
        let small = width < 1100.;
        col()
            .h(px(110.))
            .flex_shrink_0()
            .px(px(if small { 27. } else { 41. }))
            .pb(px(18.))
            .bg(linear_gradient(
                180.,
                linear_color_stop(rgba(0x0c0b1600), 0.),
                linear_color_stop(rgba(0x0a0a14bb), 1.),
            ))
            .child(
                row()
                    .h(px(25.))
                    .relative()
                    .child(self.timeline_slider())
                    .when(!m.effects.marks.is_empty(), |r| r.child(self.kiai_marks())),
            )
            .child(
                row()
                    .flex_1()
                    .child(
                        row()
                            .flex_1()
                            .gap(px(10.))
                            .child(strong(self.elapsed(cx), 14., INK))
                            .child(text("/", 13., FAINT))
                            .child(text(duration, 14., MUTED))
                            .child(self.effects_button(width, cx))
                            .when(width >= 1130., |r| r.child(self.audio_bars(width < 1300.))),
                    )
                    .child(
                        row()
                            .gap(px(if small { 14. } else { 22. }))
                            .child(
                                tool("music-order", order_icon, order_hint)
                                    .when(m.order() != Order::Loop, |b| {
                                        b.bg(rgb(SOFT)).text_color(rgb(ACCENT))
                                    })
                                    .on_click(cx.listener(|s, _, w, cx| {
                                        w.focus(&s.focus, cx);
                                        s.cycle_music_order(cx);
                                    }))
                                    .test_support(),
                            )
                            .child(
                                button("music-prev")
                                    .size(px(42.))
                                    .child(icon(I::SkipBack, 22., INK))
                                    .tooltip(|w, cx| Tooltip::new("上一首  ←").build(w, cx))
                                    .on_click(cx.listener(|s, _, w, cx| {
                                        w.focus(&s.focus, cx);
                                        s.skip_track(false, cx)
                                    })),
                            )
                            .child(
                                circle_button("music-play", 58.)
                                    .bg(rgb(INK))
                                    .child(motion::enter(
                                        ("play-symbol", usize::from(play == I::Play)),
                                        icon(play, 25., 0x161222),
                                        4.,
                                        0,
                                    ))
                                    .hover(|h| h.bg(rgb(ACCENT)))
                                    .tooltip(|w, cx| Tooltip::new("播放 / 暂停  空格").build(w, cx))
                                    .when(!active && m.browsing().is_empty(), |b| b.opacity(0.45))
                                    .on_click(cx.listener(|s, _, w, cx| {
                                        w.focus(&s.focus, cx);
                                        s.toggle_music(cx)
                                    }))
                                    .test_support(),
                            )
                            .child(
                                button("music-next")
                                    .size(px(42.))
                                    .child(icon(I::SkipForward, 22., INK))
                                    .tooltip(|w, cx| Tooltip::new("下一首  →").build(w, cx))
                                    .on_click(cx.listener(|s, _, w, cx| {
                                        w.focus(&s.focus, cx);
                                        s.skip_track(true, cx)
                                    }))
                                    .test_support(),
                            )
                            .child(
                                tool("music-stop", I::Square, "停止播放并清空队列与续播位置")
                                    .when(!active, |b| b.opacity(0.45))
                                    .on_click(cx.listener(|s, _, w, cx| {
                                        w.focus(&s.focus, cx);
                                        if s.music.current.is_some() {
                                            s.stop_music(cx);
                                        }
                                    }))
                                    .test_support(),
                            ),
                    )
                    .child(
                        row()
                            .flex_1()
                            .justify_end()
                            .gap(px(if small { 5. } else { 12. }))
                            .child(self.music_views(width, cx))
                            .child(self.volume_slider(false).w(px(if small {
                                125.
                            } else {
                                184.
                            }))),
                    ),
            )
    }

    pub(super) fn music_page(
        &self,
        width: f32,
        height: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        if self.music.immersive {
            return self.immersive_music(width, height, window, cx);
        }
        let pad = (width * 0.037).round();
        let available = height - 58. - 110.;
        let gap = (available * 0.052).round();
        let right = (width * 0.455).round();
        let left = width - right - pad * 2.;
        let art = self.music_art();
        col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .relative()
            .overflow_hidden()
            .child(self.music_backdrop(art.as_deref(), width, height, window, cx))
            .child(
                row()
                    .relative()
                    .h(px(available))
                    .px(px(pad))
                    .flex_shrink_0()
                    .child(self.jacket(art, left, available, cx))
                    .child(self.music_browser(right, available - gap * 2., cx)),
            )
            .child(self.transport(width, cx))
            .when(self.music.effects.panel, |el| {
                el.child(self.effects_panel(width, cx))
            })
    }
}
