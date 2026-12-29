//! 普通和沉浸模式共用的音效与定时页。拖动任一频段会自动开启均衡器。
use super::*;
use crate::{
    music::sound::{BANDS, PRESETS, Sound},
    studio::Sleep,
};

impl Studio {
    pub(super) fn sound_controls(&self, cx: &mut Context<Self>) -> Div {
        let sound = self.library.player.sound;
        let switch = |id: &'static str, label: &'static str, on: bool, next: Sound| {
            button(id)
                .flex_1()
                .h(px(30.))
                .px(px(9.))
                .bg(rgb(CARD))
                .child(strong(label, 13., INK))
                .child(space())
                .child(motion::toggle(on))
                .on_click(cx.listener(move |s, _, _, cx| s.change_sound(next, cx)))
                .test_support()
        };
        let mut presets = row()
            .w_full()
            .gap(px(3.))
            .child(
                button("sound-eq")
                    .h(px(27.))
                    .px(px(4.))
                    .child(strong("均衡器", 13., INK))
                    .child(motion::toggle(sound.equalizer))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.change_sound(
                            Sound {
                                equalizer: !sound.equalizer,
                                ..sound
                            },
                            cx,
                        )
                    }))
                    .test_support(),
            )
            .child(space());
        for (index, (name, bands)) in PRESETS.iter().copied().enumerate() {
            let on = sound.equalizer && bands == sound.bands;
            presets = presets.child(
                button(("eq-preset", index))
                    .h(px(25.))
                    .px(px(9.))
                    .when(on, |b| b.bg(rgb(SOFT)))
                    .child(strong(name, 12., if on { ACCENT } else { MUTED }))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.change_sound(
                            Sound {
                                bands,
                                equalizer: true,
                                ..sound
                            },
                            cx,
                        )
                    }))
                    .test_support(),
            );
        }

        let mut sliders = row()
            .h(px(112.))
            .flex_shrink_0()
            .rounded(px(11.))
            .bg(rgb(0x12131b))
            .w_full()
            .px(px(3.));
        for (i, hz) in BANDS.iter().enumerate() {
            let value = sound.bands[i];
            let label = if *hz >= 1000 {
                format!("{} kHz", hz / 1000)
            } else {
                format!("{hz} Hz")
            };
            let accent = if !sound.equalizer {
                FAINT
            } else if value < 0 {
                BLUE
            } else {
                ACCENT
            };
            sliders = sliders.child(
                col()
                    .flex_1()
                    .items_center()
                    .gap(px(8.))
                    .child(strong(
                        if value == 0 {
                            "0 dB".into()
                        } else {
                            format!("{value:+} dB")
                        },
                        11.,
                        accent,
                    ))
                    .child(
                        div()
                            .id(("eq-slider", i))
                            .flex()
                            .justify_center()
                            .w(px(36.))
                            .h(px(55.))
                            .child(
                                Slider::new(&self.music.bands[i])
                                    .vertical()
                                    .h(px(55.))
                                    .bg(rgb(accent))
                                    .text_color(rgb(if sound.equalizer { INK } else { MUTED }))
                                    .accessibility_label(format!("{hz} Hz 增益，分贝")),
                            )
                            .test_support(),
                    )
                    .child(text(label, 11., MUTED)),
            );
        }

        let keys = !self.library.player.media_keys_disabled;
        let status = if self.music.media.unavailable {
            "系统暂不可用"
        } else if !keys {
            ""
        } else if self.music.media.connected() {
            "已连接 · 播放、暂停和切歌"
        } else {
            "播放时连接"
        };
        let mut timers = row().gap(px(4.)).w_full();
        for (id, mode, label) in [
            ("sleep-off", Sleep::Off, "关闭"),
            ("sleep-end", Sleep::End, "播完本首"),
            ("sleep-15", Sleep::Minutes(15), "15 分"),
            ("sleep-30", Sleep::Minutes(30), "30 分"),
            ("sleep-60", Sleep::Minutes(60), "60 分"),
            ("sleep-90", Sleep::Minutes(90), "90 分"),
        ] {
            let selected = mode == self.music.sleep.mode;
            timers = timers.child(
                button(id)
                    .h(px(26.))
                    .when(mode == Sleep::End, |b| b.w(px(67.)))
                    .when(mode != Sleep::End, |b| b.flex_1())
                    .bg(rgb(if selected { SOFT } else { CARD }))
                    .child(strong(label, 12., if selected { ACCENT } else { MUTED }))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        w.focus(&s.focus, cx);
                        s.set_sleep_timer(mode, cx)
                    }))
                    .test_support(),
            );
        }
        col()
            .gap(px(6.))
            .child(
                row()
                    .gap(px(7.))
                    .w_full()
                    .child(switch(
                        "sound-level",
                        "音量均衡",
                        sound.normalize,
                        Sound {
                            normalize: !sound.normalize,
                            ..sound
                        },
                    ))
                    .child(switch(
                        "sound-fade",
                        "淡入淡出",
                        sound.fade,
                        Sound {
                            fade: !sound.fade,
                            ..sound
                        },
                    )),
            )
            .child(presets)
            .child(sliders)
            .child(
                button("media-keys")
                    .h(px(29.))
                    .px(px(4.))
                    .w_full()
                    .child(strong("系统媒体键", 13., INK))
                    .child(space())
                    .child(text(
                        status,
                        12.,
                        if self.music.media.unavailable {
                            GOLD
                        } else {
                            MUTED
                        },
                    ))
                    .child(motion::toggle(keys))
                    .on_click(cx.listener(|s, _, _, cx| s.toggle_media_keys(cx)))
                    .test_support(),
            )
            .child(
                row()
                    .h(px(26.))
                    .border_t_1()
                    .border_color(rgb(LINE))
                    .pt(px(5.))
                    .gap(px(6.))
                    .child(icon(I::Timer, 14., GOLD))
                    .child(strong("定时停止", 13., INK))
                    .child(space())
                    .when_some(self.music.sleep.label.clone(), |r, label| {
                        r.child(strong(label, 12., GOLD))
                    }),
            )
            .child(timers)
    }
}
