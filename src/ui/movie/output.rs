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
            button(if music { "movie-music" } else { "movie-hits" })
                .px(px(10.))
                .h(px(33.))
                .flex_1()
                .min_w_0()
                .bg(rgb(CARD))
                .child(strong(if music { "音乐" } else { "打击音" }, 12., INK))
                .child(space())
                .child(motion::toggle(checked))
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
            .child(group("音轨").child(row().gap(px(6.)).child(sound(true)).child(sound(false))))
            .child(text(
                if o.music || o.hits {
                    "按原局速度导出，分享前请确认音轨授权。"
                } else {
                    "将以原局速度导出无声视频。"
                },
                12.,
                MUTED,
            ))
            .when(!e.preparing && !e.ffmpeg_available, |v| {
                v.child(text(
                    "请将 FFmpeg 放到程序所在目录，或加入系统 PATH 后重新检测。",
                    12.,
                    GOLD,
                ))
            })
    }

    pub(super) fn movie_visuals(&self, e: &Editor, cx: &Context<Self>) -> Div {
        let style = &e.config.style;
        let toggles = [
            ("回放皮肤", style.skin, e.has_skin, "默认外观"),
            ("光标拖尾", style.trail, true, ""),
            ("故事板", style.story, e.has_story, "未载入"),
            ("背景视频", style.video, e.has_video, "无本机视频"),
            ("开场曲名", style.intro, true, ""),
            ("结束小结", style.outro, true, ""),
            ("隐藏玩家信息", style.anonymous, true, ""),
            (
                "对照光标",
                e.include_guest,
                e.input.ghost.is_some(),
                "未添加对照",
            ),
        ];
        let choices = toggles
            .into_iter()
            .enumerate()
            .map(|(i, (label, on, enabled, reason))| {
                button(("movie-visual", i))
                    .w_full()
                    .h(px(30.))
                    .px(px(10.))
                    .bg(rgb(CARD))
                    .child(text(label, 12., INK))
                    .child(space())
                    .when(!enabled, |r| {
                        r.cursor_default()
                            .opacity(0.75)
                            .child(text(reason, 12., MUTED))
                    })
                    .when(enabled, |b| {
                        let b = b.child(motion::toggle(on));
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
            .when(style.skin || style.video, |r| {
                let hint = match (style.skin, style.video) {
                    (true, true) => "皮肤光标沿用原色。背景视频仅在导出时显示。",
                    (true, false) => "皮肤光标沿用原色。",
                    _ => "背景视频仅在导出时显示。",
                };
                r.child(text(hint, 11.5, MUTED))
            })
    }
}
