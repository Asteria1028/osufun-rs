//! 播放效果和谱面画面共用底栏入口。视频及故事板在歌词下方合成，统一暗化。
use super::*;
use crate::music::{
    Tuning,
    effects::{Page, Visuals},
};

impl Studio {
    pub(super) fn music_backdrop(
        &self,
        art: Option<&RenderImage>,
        width: f32,
        height: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let m = &self.music;
        let Some(data) = m.effects.data.as_ref() else {
            return self.ambient_surface(art, width, height, cx);
        };
        let ms = m.position.as_secs_f32() * 1000.;
        let story = data.story.as_ref().filter(|s| s.has_visuals());
        let frame = data
            .video
            .as_ref()
            .filter(|_| !m.scrubbing)
            .and_then(|v| v.layer(ms, !m.paused, window, cx));
        let background = if let Some(layer) = frame {
            div().absolute().inset_0().bg(rgb(0x080912)).child(layer)
        } else if story.is_some() {
            self.ambient(art, width, height)
        } else {
            return self.ambient_surface(art, width, height, cx);
        };
        let dim = f32::from(self.library.player.visuals.dim.clamp(35, 90)) / 100.;
        background
            .when_some(story, |mut el, story| {
                for overlay in [false, true] {
                    el = el.child(div().absolute().inset_0().child(crate::storyboard::layer(
                        story.clone(),
                        ms,
                        overlay,
                    )));
                }
                el
            })
            .child(div().absolute().inset_0().bg(rgb(0x080912).opacity(dim)))
    }

    pub(super) fn kiai_marks(&self) -> impl IntoElement + use<> {
        let marks = self.music.effects.marks.clone();
        canvas(
            |_, _, _| (),
            move |b, _, w, _| {
                let width = f32::from(b.size.width);
                for &(from, to) in marks.iter() {
                    w.paint_quad(quad(
                        Bounds::new(
                            point(b.left() + px(from * width), b.top()),
                            size(px(((to - from) * width).max(1.)), px(2.)),
                        ),
                        px(1.),
                        rgb(GOLD).opacity(0.83),
                        px(0.),
                        transparent_black(),
                        BorderStyle::default(),
                    ));
                }
            },
        )
        .absolute()
        .left_0()
        .right_0()
        .top_0()
        .h(px(2.))
    }

    pub(super) fn effects_button(
        &self,
        width: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let m = &self.music;
        let tune = m.tuning;
        let custom = tune != Tuning::default();
        let label = if !custom {
            "播放效果".into()
        } else if tune.semitones != 0 && !tune.follow {
            format!("{:.2}× {:+}", tune.rate(), tune.semitones)
        } else {
            format!("{:.2}×", tune.rate())
        };
        button("music-effects")
            .px(px(10.))
            .gap(px(6.))
            .bg(rgba(0xffffff12))
            .when(m.effects.panel || custom, |b| {
                b.bg(rgb(SOFT)).text_color(rgb(ACCENT))
            })
            .child(Icon::new(I::SlidersHorizontal).size(px(16.)))
            .when(width >= 940. || custom, |b| b.child(label))
            .when_some(m.sleep.label.clone(), |b, description| {
                b.child(icon(I::Timer, 14., GOLD))
                    .when(width >= 1240., |b| b.child(strong(description, 11., GOLD)))
            })
            .tooltip(|w, cx| Tooltip::new("播放效果 · 速度、氛围、音效和定时停止").build(w, cx))
            .on_click(cx.listener(|s, _, w, cx| {
                w.focus(&s.focus, cx);
                s.music.effects.panel = !s.music.effects.panel;
                cx.notify();
            }))
            .test_support()
    }

    fn speed_controls(&self, cx: &mut Context<Self>) -> Div {
        let m = &self.music;
        let tune = m.tuning;
        let v = self.library.player.visuals;
        let data = m.effects.data.as_ref();
        let unavailable = m.effects.error.is_some() || data.is_some_and(|d| d.issue.is_some());
        let common = if m.effects.loading {
            Some("读取中")
        } else if unavailable {
            Some("无法读取")
        } else if m.current.is_none() {
            Some("未选曲")
        } else {
            None
        };
        let movie = data.and_then(|d| d.video.as_ref());
        let movie_text = if !v.video {
            ""
        } else if let Some(label) = common {
            label
        } else {
            match movie {
                None => "本曲无视频",
                Some(video) if video.missing_local() => "本机缺少视频",
                Some(video) if video.error().is_some() => "无法解码",
                Some(_) => "已启用",
            }
        };
        let story_text = if !v.storyboard {
            ""
        } else if let Some(label) = common {
            label
        } else {
            match data.and_then(|d| d.story.as_ref()) {
                None => "本曲无故事板",
                Some(s) if !s.has_visuals() => "本机缺少素材",
                Some(_) => "已启用",
            }
        };
        let set_tune = |id: &'static str, value: Tuning| {
            button(id).on_click(cx.listener(move |s, _, _, cx| s.tune_music(value, cx)))
        };
        let adjust = |id, more: bool, value: Tuning| {
            set_tune(id, value)
                .size(px(28.))
                .bg(rgb(RAISED))
                .child(icon(if more { I::Plus } else { I::Minus }, 14., INK))
                .when(value == tune, |b| b.opacity(0.4))
                .test_support()
        };
        let speed = |percent| Tuning { percent, ..tune };
        let pitch = |semitones| Tuning {
            semitones,
            follow: false,
            ..tune
        };
        let mut presets = row().gap(px(6.)).w_full();
        for (id, percent) in [
            ("rate-slow", 75),
            ("rate-normal", 100),
            ("rate-fast", 125),
            ("rate-faster", 150),
            ("rate-double", 200),
        ] {
            let selected = tune.percent == percent;
            presets = presets.child(
                set_tune(id, speed(percent))
                    .flex_1()
                    .h(px(27.))
                    .bg(rgb(if selected { SOFT } else { CARD }))
                    .child(strong(
                        format!("{:.2}×", speed(percent).rate()),
                        12.,
                        if selected { ACCENT } else { MUTED },
                    ))
                    .test_support(),
            );
        }

        let switch =
            |id: &'static str, title: &'static str, hint: &'static str, on: bool, next: Visuals| {
                button(id)
                    .h(px(31.))
                    .w_full()
                    .px(px(4.))
                    .child(strong(title, 13., INK))
                    .child(space())
                    .child(text(hint, 12., MUTED))
                    .child(motion::toggle(on))
                    .on_click(cx.listener(move |s, _, _, cx| s.change_visuals(next, cx)))
                    .test_support()
            };
        let rhythm_hint = if !motion::enabled() {
            "已关闭界面动效"
        } else if let Some(hint) = common {
            hint
        } else if m.beat().is_none() {
            "本曲无节拍"
        } else {
            ""
        };
        let contents = col()
            .gap(px(6.))
            .child(
                row()
                    .gap(px(5.))
                    .child(strong("播放速度", 13., INK))
                    .when_some(m.beat(), |r, beat| {
                        r.child(strong(
                            format!("{:.0} BPM", beat.bpm),
                            12.,
                            if beat.kiai { GOLD } else { MINT },
                        ))
                    })
                    .child(space())
                    .child(adjust(
                        "rate-down",
                        false,
                        speed((tune.percent - 5).max(50)),
                    ))
                    .child(
                        strong(format!("{:.2}×", tune.rate()), 14., ACCENT)
                            .w(px(64.))
                            .text_center(),
                    )
                    .child(adjust("rate-up", true, speed((tune.percent + 5).min(200)))),
            )
            .child(presets)
            .child(
                row()
                    .gap(px(5.))
                    .mt(px(2.))
                    .child(strong("音调", 13., INK))
                    .child(
                        set_tune(
                            "pitch-follow",
                            Tuning {
                                follow: !tune.follow,
                                ..tune
                            },
                        )
                        .px(px(7.))
                        .h(px(28.))
                        .child(text(
                            "随速度变化",
                            12.,
                            if tune.follow { MINT } else { MUTED },
                        ))
                        .child(motion::toggle(tune.follow))
                        .test_support(),
                    )
                    .child(space())
                    .when(tune.follow, |r| {
                        r.child(strong(
                            format!("{:+.1} 半音", 12. * tune.rate().log2()),
                            13.,
                            MINT,
                        ))
                    })
                    .when(!tune.follow, |r| {
                        r.child(adjust(
                            "pitch-down",
                            false,
                            pitch((tune.semitones - 1).max(-12)),
                        ))
                        .child(
                            strong(format!("{:+} 半音", tune.semitones), 13., INK)
                                .w(px(64.))
                                .text_center(),
                        )
                        .child(adjust(
                            "pitch-up",
                            true,
                            pitch((tune.semitones + 1).min(12)),
                        ))
                    }),
            )
            .child(
                row()
                    .mt(px(3.))
                    .pt(px(7.))
                    .h(px(33.))
                    .border_t_1()
                    .border_color(rgb(LINE))
                    .child(strong("谱面画面", 13., MUTED))
                    .child(space())
                    .when_some(m.next_kiai(), |r, ms| {
                        r.child(
                            button("next-kiai")
                                .px(px(7.))
                                .h(px(25.))
                                .bg(rgb(GOLD).opacity(0.09))
                                .child(icon(I::Zap, 13., GOLD))
                                .child(strong(
                                    format!("下一段 Kiai  {}", timer((ms / 1000.) as u32)),
                                    12.,
                                    GOLD,
                                ))
                                .on_click(cx.listener(|s, _, _, cx| s.jump_to_kiai(cx)))
                                .test_support(),
                        )
                    }),
            )
            .child(switch(
                "pulse-effect",
                "节拍动效",
                rhythm_hint,
                v.rhythm,
                Visuals {
                    rhythm: !v.rhythm,
                    ..v
                },
            ))
            .child(switch(
                "music-video",
                "背景视频",
                movie_text,
                v.video,
                Visuals {
                    video: !v.video,
                    ..v
                },
            ))
            .child(switch(
                "music-story",
                "故事板",
                story_text,
                v.storyboard,
                Visuals {
                    storyboard: !v.storyboard,
                    ..v
                },
            ));
        let mut dim = row()
            .px(px(4.))
            .gap(px(5.))
            .child(text("背景暗化", 13., INK))
            .child(space());
        for level in [40, 65, 80] {
            dim = dim.child(
                button(("music-dim", level as usize))
                    .h(px(26.))
                    .px(px(10.))
                    .when(v.dim == level, |b| b.bg(rgb(SOFT)).text_color(rgb(ACCENT)))
                    .child(format!("{level}%"))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.change_visuals(Visuals { dim: level, ..v }, cx)
                    })),
            );
        }
        contents.child(dim)
    }

    pub(super) fn effects_panel(&self, width: f32, cx: &mut Context<Self>) -> Div {
        let page = self.music.effects.page;
        let mut header = row().gap(px(4.)).h(px(28.)).flex_shrink_0();
        for (id, label, selected) in [
            ("speed-page", "速度与画面", Page::Playback),
            ("atmosphere-page", "氛围", Page::Atmosphere),
            ("audio-page", "音效与定时", Page::Sound),
        ] {
            header = header.child(
                button(id)
                    .h(px(28.))
                    .px(px(7.))
                    .when(selected == page, |b| b.bg(rgb(SOFT)))
                    .child(strong(
                        label,
                        13.,
                        if selected == page { ACCENT } else { MUTED },
                    ))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        w.focus(&s.focus, cx);
                        s.music.effects.page = selected;
                        cx.notify();
                    }))
                    .test_support(),
            );
        }
        let header = header
            .child(space())
            .child(
                tool(
                    match page {
                        Page::Sound => "sound-reset",
                        Page::Playback => "tuning-reset",
                        Page::Atmosphere => "atmosphere-reset",
                    },
                    I::RotateCcw,
                    match page {
                        Page::Sound => "重置音量均衡、淡入淡出和均衡器",
                        Page::Playback => "重置速度和音调",
                        Page::Atmosphere => "重置播放氛围",
                    },
                )
                .size(px(28.))
                .on_click(cx.listener(move |s, _, _, cx| match page {
                    Page::Sound => s.change_sound(Default::default(), cx),
                    Page::Playback => s.tune_music(Tuning::default(), cx),
                    Page::Atmosphere => s.set_ambience(Default::default(), cx),
                }))
                .test_support(),
            )
            .child(
                tool("effects-close", I::X, "关闭  Esc")
                    .size(px(28.))
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.music.effects.panel = false;
                        cx.notify();
                    }))
                    .test_support(),
            );
        let body = match page {
            Page::Sound => self.sound_controls(cx),
            Page::Playback => self.speed_controls(cx),
            Page::Atmosphere => self.ambience_controls(cx),
        };
        let contents = col()
            .gap(px(8.))
            .child(header)
            .child(fade(("effects-in", page as usize), body));
        div()
            .absolute()
            .inset_0()
            .bottom(px(110.))
            .child(
                div()
                    .id("dismiss-effects")
                    .absolute()
                    .inset_0()
                    .occlude()
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.music.effects.panel = false;
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .id("effects-panel")
                    .absolute()
                    .left(px(if width < 1100. { 27. } else { 41. }))
                    .bottom(px(4.))
                    .occlude()
                    .w(px(348.))
                    .h(px(356.))
                    .p(px(16.))
                    .rounded(px(18.))
                    .border_1()
                    .border_color(rgb(HOVER))
                    .bg(rgb(PANEL))
                    .shadow(vec![
                        BoxShadow::new(px(0.), px(9.), rgba(0x04030c66).into())
                            .blur_radius(px(32.)),
                    ])
                    .child(contents)
                    .test_support(),
            )
    }
}
