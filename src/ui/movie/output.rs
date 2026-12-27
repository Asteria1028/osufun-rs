//! 视频、音轨和光标选项。
use super::*;

impl Studio {
    pub(super) fn movie_output(&self, e: &Editor, cx: &Context<Self>) -> Div {
        let o = &e.config;
        let sizes = HEIGHTS.into_iter().map(|h| {
            option(
                ("movie-resolution", h as usize),
                if h == 2160 {
                    "4K".into()
                } else {
                    format!("{h}p")
                },
                o.height == h,
            )
            .on_click(cx.listener(move |s, _, _, cx| {
                if let Some(e) = &mut s.preview.editor {
                    e.config.height = h;
                    cx.notify();
                }
            }))
            .test_support()
        });
        let rates = FPS.into_iter().map(|fps| {
            option(
                ("movie-framerate", fps as usize),
                format!("{fps} FPS"),
                o.fps == fps,
            )
            .on_click(cx.listener(move |s, _, _, cx| {
                if let Some(e) = &mut s.preview.editor {
                    e.config.fps = fps;
                    cx.notify()
                }
            }))
            .test_support()
        });
        let codecs = Codec::ALL.into_iter().enumerate().map(|(i, c)| {
            option(("movie-codec", i), c.label(), o.codec == c).on_click(cx.listener(
                move |s, _, _, cx| {
                    if let Some(e) = &mut s.preview.editor {
                        e.config.codec = c;
                        cx.notify()
                    }
                },
            ))
        });
        let sound = |music: bool| {
            let checked = if music { o.music } else { o.hits };
            option(
                if music { "movie-music" } else { "movie-hits" },
                match (music, checked) {
                    (true, true) => "✓ 音乐",
                    (true, false) => "音乐关",
                    (false, true) => "✓ 打击音",
                    (false, false) => "打击音关",
                },
                checked,
            )
            .on_click(cx.listener(move |s, _, _, cx| {
                if let Some(e) = &mut s.preview.editor {
                    if music {
                        e.config.music = !e.config.music
                    } else {
                        e.config.hits = !e.config.hits
                    }
                    cx.notify();
                }
            }))
            .test_support()
        };
        col()
            .gap(px(15.))
            .flex_shrink_0()
            .child(group("分辨率").child(row().gap(px(5.)).children(sizes)))
            .child(group("帧率").child(row().gap(px(5.)).children(rates)))
            .child(
                group("视频编码")
                    .child(row().gap(px(5.)).children(codecs))
                    .child(
                        button("movie-encoder")
                            .w_full()
                            .px(px(10.))
                            .bg(rgb(CARD))
                            .child(text("编码器", 12., MUTED))
                            .child(space())
                            .child(strong(o.encoder.label(), 12., INK))
                            .child(icon(I::ChevronRight, 14., FAINT))
                            .tooltip(|w, cx| {
                                Tooltip::new(
                                    "自动优先使用可用的硬件编码器，不可用时使用同格式软件编码",
                                )
                                .build(w, cx)
                            })
                            .on_click(cx.listener(|s, _, _, cx| {
                                if let Some(e) = &mut s.preview.editor {
                                    e.config.encoder = cycle(&Encoder::ALL, e.config.encoder);
                                    cx.notify()
                                }
                            }))
                            .test_support(),
                    ),
            )
            .child(
                group("原局声音").child(row().gap(px(6.)).child(sound(true)).child(sound(false))),
            )
            .child(text(
                "导出遵循原局速度，忽略观看倍速。音乐和音效来自本机文件，分享前请确认使用授权。",
                12.,
                MUTED,
            ))
            .child(text(
                "需要 FFmpeg。可将可执行文件放在程序旁，或加入系统 PATH。",
                12.,
                MUTED,
            ))
    }

    pub(super) fn movie_visuals(&self, e: &Editor, cx: &Context<Self>) -> Div {
        let style = &e.config.style;
        let toggles = [
            ("原局皮肤", style.skin, e.has_skin),
            ("光标拖尾", style.trail, true),
            ("故事板", style.story, e.has_story),
            ("背景视频", style.video, e.has_video),
            ("开场曲名", style.intro, true),
            ("结束小结", style.outro, true),
            ("匿名展示", style.anonymous, true),
            ("对照光标", e.include_guest, e.input.ghost.is_some()),
        ];
        let choices = toggles
            .into_iter()
            .enumerate()
            .map(|(i, (label, on, enabled))| {
                button(("movie-visual", i))
                    .w_full()
                    .h(px(30.))
                    .px(px(10.))
                    .bg(rgb(CARD))
                    .child(text(label, 12., INK))
                    .child(space())
                    .child(text(
                        if !enabled {
                            "不可用"
                        } else if on {
                            "已开启"
                        } else {
                            "关闭"
                        },
                        12.,
                        if on { MINT } else { MUTED },
                    ))
                    .opacity(if enabled { 1. } else { 0.58 })
                    .when(enabled, |b| {
                        b.on_click(cx.listener(move |s, _, _, cx| {
                            s.edit_movie(
                                |e| {
                                    let style = &mut e.config.style;
                                    match i {
                                        0 => style.skin = !on,
                                        1 => style.trail = !on,
                                        2 => style.story = !on,
                                        3 => style.video = !on,
                                        4 => {
                                            style.intro = !on;
                                            if !on {
                                                e.playhead = e.clip.start
                                            }
                                        }
                                        5 => {
                                            style.outro = !on;
                                            if !on {
                                                e.playhead = e.clip.end
                                            }
                                        }
                                        6 => style.anonymous = !on,
                                        _ => e.include_guest = !on,
                                    }
                                },
                                cx,
                            );
                        }))
                    })
                    .test_support()
            });
        let colors = [0xffdf71, 0xff729e, 0x72dcff, 0x69e9bd, 0xd2acff, 0xf9fafa];
        group("画面与光标")
            .child(
                button("movie-dim")
                    .px(px(10.))
                    .bg(rgb(CARD))
                    .child(text("背景暗化", 12., INK))
                    .child(space())
                    .child(text(format!("{}%", style.dim), 12., MINT))
                    .child(icon(I::ChevronRight, 14., FAINT))
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.edit_movie(
                            |e| {
                                let style = &mut e.config.style;
                                style.dim = cycle(&[0, 35, 50, 68, 80, 90, 100], style.dim);
                            },
                            cx,
                        )
                    }))
                    .test_support(),
            )
            .child(
                button("movie-scale")
                    .px(px(10.))
                    .bg(rgb(CARD))
                    .child(text("光标大小", 12., INK))
                    .child(space())
                    .child(text(format!("{:.2}×", style.cursor_scale), 12., MINT))
                    .child(icon(I::ChevronRight, 14., FAINT))
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.edit_movie(
                            |e| {
                                let v = &mut e.config.style.cursor_scale;
                                *v = if *v >= 2. { 0.5 } else { *v + 0.25 };
                            },
                            cx,
                        )
                    })),
            )
            .child(
                row()
                    .py(px(4.))
                    .justify_between()
                    .children(colors.into_iter().enumerate().map(|(i, color)| {
                        circle_button(("movie-cursor", i), 24.)
                            .bg(rgb(color))
                            .when(color == style.cursor_color, |b| {
                                b.child(icon(I::Check, 14., BG))
                            })
                            .on_click(cx.listener(move |s, _, _, cx| {
                                s.edit_movie(|e| e.config.style.cursor_color = color, cx)
                            }))
                    })),
            )
            .children(choices)
            .child(text(
                "皮肤自带的光标使用原有配色。背景视频仅在导出时解码。",
                11.5,
                MUTED,
            ))
    }
}
