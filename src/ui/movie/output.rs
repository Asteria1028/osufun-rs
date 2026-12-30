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
                    if e.config.style.effects.samples > 1 {
                        s.refresh_movie(cx);
                    }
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
        let renderers = [
            (Renderer::Auto, "自动"),
            (Renderer::Gpu, "显卡"),
            (Renderer::Cpu, "CPU"),
        ]
        .into_iter()
        .enumerate()
        .map(|(i, (mode, label))| {
            option(("movie-renderer", i), label, o.renderer == mode)
                .tooltip(move |w, cx| {
                    Tooltip::new(match mode {
                        Renderer::Auto => "优先用显卡绘制，显卡不可用时自动改用 CPU",
                        Renderer::Gpu => "仅用显卡绘制，显卡不可用时停止导出",
                        Renderer::Cpu => "使用 CPU 绘制，适合显卡兼容性较差的设备",
                    })
                    .build(w, cx)
                })
                .on_click(cx.listener(move |s, _, _, cx| {
                    if let Some(e) = &mut s.preview.editor {
                        e.config.renderer = mode;
                        cx.notify();
                    }
                }))
                .test_support()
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
            .child(
                group("帧率")
                    .child(row().gap(px(5.)).children(rates))
                    .child(super::profile::Parameter::Fps.control(e, cx)),
            )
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
            .child(group("画面渲染").child(row().gap(px(5.)).children(renderers)))
            .child(self.movie_encoding(e, cx))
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

    pub(super) fn movie_samples(&self, e: &Editor, cx: &Context<Self>) -> Div {
        let style = &e.config.style;
        let samples = SAMPLES.into_iter().map(|n| {
            let label = if n == 1 {
                "关".into()
            } else {
                format!("{n}×")
            };
            option(
                ("movie-samples", usize::from(n)),
                label,
                style.effects.samples == n,
            )
            .tooltip(move |w, cx| {
                Tooltip::new(if n == 1 {
                    "保留每一帧的清晰画面".to_owned()
                } else {
                    format!("每帧采样 {n} 次，动作更连贯，导出更慢")
                })
                .build(w, cx)
            })
            .on_click(cx.listener(move |s, _, _, cx| {
                s.edit_movie(|e| e.config.style.effects.samples = n, cx)
            }))
            .test_support()
        });
        row().gap(px(4.)).children(samples)
    }

    pub(super) fn movie_visuals(&self, e: &Editor, cx: &Context<Self>) -> Div {
        use crate::preferences::ReplaySkin;
        let style = &e.config.style;
        let track = &e.input.track;
        let current = track.skin.as_ref().map_or_else(
            || {
                if track.options.skin == ReplaySkin::Native {
                    "内置皮肤".to_owned()
                } else {
                    "皮肤不可用，已用内置外观".to_owned()
                }
            },
            |skin| skin.name.clone(),
        );
        let skin_menu = ["内置", "跟随 lazer", ".osk", "目录"]
            .into_iter()
            .enumerate()
            .map(|(i, label)| {
                let chosen = match &track.options.skin {
                    ReplaySkin::Native => 0,
                    ReplaySkin::Lazer => 1,
                    ReplaySkin::File(path)
                        if path
                            .extension()
                            .is_some_and(|ext| ext.eq_ignore_ascii_case("osk")) =>
                    {
                        2
                    }
                    ReplaySkin::File(_) => 3,
                };
                option(("movie-skin", i), label, chosen == i)
                    .when(i == 1, |b| b.min_w(px(78.)))
                    .when(e.loading, |b| b.opacity(0.5).cursor_default())
                    .when(!e.loading, |b| {
                        b.on_click(cx.listener(move |s, _, _, cx| match i {
                            0 => s.apply_skin(ReplaySkin::Native, cx),
                            1 => s.apply_skin(ReplaySkin::Lazer, cx),
                            _ => s.pick_skin(i == 3, cx),
                        }))
                    })
                    .test_support()
            });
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
        let glow = [
            (Glow::Off, "关"),
            (Glow::Soft, "轻柔"),
            (Glow::Bright, "明亮"),
        ]
        .into_iter()
        .enumerate()
        .map(|(i, (mode, label))| {
            option(("movie-glow", i), label, style.effects.glow == mode)
                .on_click(cx.listener(move |s, _, _, cx| {
                    s.edit_movie(|e| e.config.style.effects.glow = mode, cx)
                }))
                .test_support()
        });
        col()
            .flex_shrink_0()
            .gap(px(14.))
            .child(
                group("录像皮肤")
                    .child(row().gap(px(4.)).children(skin_menu))
                    .child(text(current, 12., MUTED).truncate())
                    .child(
                        row()
                            .w_full()
                            .gap(px(4.))
                            .child(strong("备用 HUD", 12., INK))
                            .child(space())
                            .children([(false, ".osk"), (true, "目录")].into_iter().map(
                                |(folder, label)| {
                                    button(("movie-hud-skin", usize::from(folder)))
                                        .px(px(10.))
                                        .bg(rgb(CARD))
                                        .child(text(label, 12., INK))
                                        .when(!e.loading, |b| {
                                            b.on_click(cx.listener(move |s, _, _, cx| {
                                                s.pick_skin_asset(folder, true, cx)
                                            }))
                                        })
                                        .test_support()
                                },
                            ))
                            .when(style.hud_skin.is_some(), |r| {
                                r.child(
                                    button("movie-hud-skin-clear")
                                        .px(px(6.))
                                        .child(text("清除", 12., ACCENT))
                                        .when(!e.loading, |b| {
                                            b.on_click(cx.listener(|s, _, _, cx| {
                                                s.edit_movie(|e| e.config.style.hud_skin = None, cx)
                                            }))
                                        })
                                        .test_support(),
                                )
                            }),
                    )
                    .child(
                        text(
                            style
                                .hud_skin
                                .as_deref()
                                .and_then(|p| p.file_stem())
                                .map(|s| s.to_string_lossy().into_owned())
                                .unwrap_or_else(|| "补充缺少的数字和底图".into()),
                            11.5,
                            MUTED,
                        )
                        .truncate(),
                    ),
            )
            .child(group("运动模糊").child(self.movie_samples(e, cx)))
            .child(group("柔光").child(row().gap(px(4.)).children(glow)))
            .child(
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
                    .child(row().py(px(4.)).justify_between().children(
                        colors.into_iter().enumerate().map(|(i, color)| {
                            circle_button(("movie-cursor", i), 24.)
                                .bg(rgb(color))
                                .when(color == style.cursor_color, |b| {
                                    b.child(icon(I::Check, 14., BG))
                                })
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    s.edit_movie(|e| e.config.style.cursor_color = color, cx)
                                }))
                        }),
                    ))
                    .children(choices)
                    .when(style.skin, |c| {
                        c.child(text("皮肤光标沿用原色。", 11.5, MUTED))
                    }),
            )
            .when(style.video && e.has_video, |c| {
                c.child(
                    group("背景视频画质").child(row().gap(px(5.)).children(
                        [(false, "标准"), (true, "高清")].map(|(hd, label)| {
                            option(
                                ("movie-video-quality", usize::from(hd)),
                                label,
                                e.config.hd_video == hd,
                            )
                            .tooltip(move |w, cx| {
                                Tooltip::new(if hd {
                                    "导出时最高 1080p 60 FPS，取决于源视频和输出设置"
                                } else {
                                    "最高 540p 24 FPS，导出更快"
                                })
                                .build(w, cx)
                            })
                            .on_click(cx.listener(move |s, _, _, cx| {
                                if let Some(e) = &mut s.preview.editor {
                                    e.config.hd_video = hd;
                                    cx.notify()
                                }
                            }))
                            .test_support()
                        }),
                    )),
                )
            })
    }
}
