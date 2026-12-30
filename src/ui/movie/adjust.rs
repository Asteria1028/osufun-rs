//! 方案首页保留预设和常用入口。细调页只构造本组控件，预览播放时避免重复布局全部开关。
use super::profile::Parameter;
use super::*;
use crate::preview::export::{Exposure, Trail};

impl Section {
    const ALL: [Self; 8] = [
        Self::Field,
        Self::Cursor,
        Self::Objects,
        Self::Sliders,
        Self::Hits,
        Self::Counters,
        Self::Timing,
        Self::Blur,
    ];
    fn info(self) -> (&'static str, I, u32) {
        match self {
            Self::Field => ("场地与暗化", I::ScanLine, MINT),
            Self::Cursor => ("光标与拖尾", I::Crosshair, ACCENT),
            Self::Objects => ("物件与连线", I::CircleDot, BLUE),
            Self::Sliders => ("滑条", I::SlidersHorizontal, LILAC),
            Self::Hits => ("判定与粒子", I::Sparkles, GOLD),
            Self::Counters => ("实况 HUD", I::Layers, BLUE),
            Self::Timing => ("落点与偏差", I::Clock, MINT),
            Self::Blur => ("运动模糊", I::Film, ACCENT),
        }
    }
}

impl Studio {
    pub(super) fn movie_profiles(&self, cx: &Context<Self>) -> Div {
        let preset = |n: usize, label: &'static str| {
            option(("movie-look", n), label, false)
                .on_click(cx.listener(move |s, _, _, cx| s.movie_preset(n, cx)))
                .test_support()
        };

        let rows = Section::ALL.as_chunks::<2>().0.iter().map(|pair| {
            row()
                .gap(px(6.))
                .children(pair.iter().copied().map(|section| {
                    let (title, glyph, tint) = section.info();
                    button(("movie-adjust", section as usize))
                        .flex_1()
                        .min_w_0()
                        .h(px(34.))
                        .px(px(8.))
                        .gap(px(6.))
                        .bg(rgb(CARD))
                        .child(icon(glyph, 14., tint))
                        .child(strong(title, 12., INK).truncate())
                        .child(space())
                        .child(icon(I::ChevronRight, 12., FAINT))
                        .on_click(
                            cx.listener(move |s, _, _, cx| s.movie_page(Page::Adjust(section), cx)),
                        )
                        .test_support()
                }))
        });
        col()
            .flex_shrink_0()
            .gap(px(10.))
            .child(
                group("画面预设")
                    .gap(px(5.))
                    .child(
                        row()
                            .gap(px(5.))
                            .child(preset(0, "实况"))
                            .child(preset(1, "经典"))
                            .child(preset(2, "动感"))
                            .child(preset(3, "精简")),
                    )
                    .child(
                        button("movie-default")
                            .w_full()
                            .bg(rgb(SOFT))
                            .child(strong("将当前方案设为默认", 12., ACCENT))
                            .on_click(cx.listener(|s, _, _, cx| s.save_movie_profile(cx)))
                            .test_support(),
                    )
                    .child(row().gap(px(5.)).children([false, true].map(|save| {
                        option(
                            if save {
                                "movie-profile-save"
                            } else {
                                "movie-profile-load"
                            },
                            if save { "导出方案" } else { "导入方案" },
                            false,
                        )
                        .on_click(cx.listener(move |s, _, _, cx| s.pick_movie_profile(save, cx)))
                        .test_support()
                    })))
                    .child(text("可导入 danser JSON，换肤请到「画面」", 11.5, MUTED)),
            )
            .child(group("精细调整").gap(px(5.)).children(rows))
    }

    pub(super) fn movie_section_bar(&self, section: Section, cx: &Context<Self>) -> Div {
        let step = |forward: bool| {
            let size = Section::ALL.len();
            let next = Section::ALL[(section as usize + if forward { 1 } else { size - 1 }) % size];
            tool(
                if forward {
                    "movie-next-tool"
                } else {
                    "movie-prev-tool"
                },
                if forward {
                    I::ChevronRight
                } else {
                    I::ChevronLeft
                },
                next.info().0,
            )
            .size(px(25.))
            .on_click(cx.listener(move |s, _, _, cx| s.movie_page(Page::Adjust(next), cx)))
            .test_support()
        };
        row()
            .px(px(12.))
            .gap(px(5.))
            .flex_shrink_0()
            .child(
                button("movie-adjust-back")
                    .h(px(27.))
                    .gap(px(3.))
                    .px(px(6.))
                    .child(icon(I::ArrowLeft, 14., ACCENT))
                    .child(strong("方案", 12., ACCENT))
                    .tooltip(|w, cx| Tooltip::new("返回方案  Esc").build(w, cx))
                    .on_click(cx.listener(|s, _, _, cx| s.movie_page(Page::Profile, cx)))
                    .test_support(),
            )
            .child(strong(section.info().0, 13., INK).truncate())
            .child(space())
            .child(step(false))
            .child(step(true))
    }

    pub(super) fn movie_section(&self, section: Section, e: &Editor, cx: &Context<Self>) -> Div {
        let style = &e.config.style;
        let look = style.look;
        let controls = |params: &[Parameter]| {
            col()
                .gap(px(6.))
                .children(params.iter().map(|p| p.control(e, cx)))
        };
        let mut snapshot = style.clone();
        let mut toggle =
            |id: &'static str,
             label: &'static str,
             check: fn(&mut crate::preview::export::Style) -> &mut bool| {
                let on = *check(&mut snapshot);
                button(id)
                    .w_full()
                    .px(px(10.))
                    .h(px(30.))
                    .bg(rgb(CARD))
                    .child(text(label, 12., INK))
                    .child(space())
                    .child(motion::toggle(on))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.edit_movie(
                            |e| {
                                let value = check(&mut e.config.style);
                                *value = !*value;
                            },
                            cx,
                        )
                    }))
                    .test_support()
            };
        let exposure = [
            (Exposure::Center, "均匀"),
            (Exposure::Linear, "拖影"),
            (Exposure::Gaussian, "高斯"),
        ];
        let automatic_long = style.skin
            && look.skin_cursor
            && e.input
                .track
                .skin
                .as_ref()
                .is_some_and(|s| s.frame("cursormiddle", 0.).is_some());
        let trails = [
            (
                Trail::Classic,
                if automatic_long {
                    "随皮肤"
                } else {
                    "经典"
                },
            ),
            (Trail::Smooth, "平滑"),
            (Trail::Long, "长尾"),
        ];

        let form = col().gap(px(8.)).flex_shrink_0();
        match section {
            Section::Field => form
                .child(controls(&[
                    Parameter::Zoom,
                    Parameter::Left,
                    Parameter::Down,
                    Parameter::Dim,
                    Parameter::IntroDim,
                    Parameter::BreakDim,
                ]))
                .child(toggle("movie-dark", "纯黑暗化", |s| &mut s.black_dim)),
            Section::Cursor => form
                .child(
                    row()
                        .gap(px(4.))
                        .children(trails.into_iter().enumerate().map(|(i, (v, label))| {
                            option(("movie-trail", i), label, v == look.trail)
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    s.edit_movie(|e| e.config.style.look.trail = v, cx)
                                }))
                                .test_support()
                        })),
                )
                .child(controls(&[
                    Parameter::Cursor,
                    Parameter::TrailSize,
                    Parameter::TrailAlpha,
                ]))
                .when(
                    look.trail == Trail::Long || (look.trail == Trail::Classic && automatic_long),
                    |panel| {
                        panel.child(controls(&[Parameter::TrailLength, Parameter::TrailDensity]))
                    },
                )
                .child(toggle("movie-pointer", "显示光标", |s| {
                    &mut s.look.cursor
                }))
                .child(toggle("movie-pointer-skin", "使用皮肤光标", |s| {
                    &mut s.look.skin_cursor
                }))
                .child(toggle("movie-ripple", "点击波纹", |s| {
                    &mut s.look.ripples
                })),
            Section::Objects => form
                .child(toggle("movie-objects", "显示物件", |s| {
                    &mut s.look.objects
                }))
                .child(toggle("movie-approach", "缩圈", |s| &mut s.look.approach))
                .child(toggle("movie-numbers", "连击数字", |s| {
                    &mut s.look.numbers
                }))
                .child(toggle("movie-follow", "连接点", |s| {
                    &mut s.look.follow_points
                }))
                .child(toggle(
                    "movie-follow-hidden",
                    "HD 下显示连接点",
                    |s| &mut s.look.hidden_follow,
                )),
            Section::Sliders => form
                .child(controls(&[
                    Parameter::SliderWidth,
                    Parameter::Border,
                    Parameter::SliderLight,
                ]))
                .child(
                    row()
                        .gap(px(6.))
                        .child(
                            toggle("movie-slider-in", "逐渐展开", |s| &mut s.look.snake_in)
                                .flex_1(),
                        )
                        .child(
                            toggle("movie-slider-out", "跟随收尾", |s| {
                                &mut s.look.snake_out
                            })
                            .flex_1(),
                        ),
                )
                .child(
                    row()
                        .gap(px(6.))
                        .child(
                            toggle("movie-slider-end", "尾圈", |s| &mut s.look.slider_end).flex_1(),
                        )
                        .child(
                            toggle("movie-ticks", "刻度", |s| &mut s.look.slider_ticks).flex_1(),
                        ),
                )
                .child(toggle("movie-slider-follow", "滑条跟随圈", |s| {
                    &mut s.look.slider_follow
                }))
                .child(toggle("movie-follow-ease", "跟随圈缩放过渡", |s| {
                    &mut s.look.follow_transition
                }))
                .child(toggle("movie-reverse-arrows", "折返箭头", |s| {
                    &mut s.look.reverse_arrows
                })),
            Section::Hits => form
                .child(toggle("movie-judgment", "判定动画", |s| {
                    &mut s.look.judgments
                }))
                .child(Parameter::ResultTime.control(e, cx))
                .child(toggle("movie-judgment-drift", "判定上浮", |s| {
                    &mut s.look.result_drift
                }))
                .child(toggle("movie-lighting", "皮肤击中光效", |s| {
                    &mut s.look.hit_light
                }))
                .child(toggle("movie-point-pop", "滑条得分点反馈", |s| {
                    &mut s.look.tick_flash
                }))
                .when(
                    look.live
                        && style.skin
                        && e.input.track.skin.as_ref().is_some_and(|skin| {
                            ["particle300", "particle100", "particle50"]
                                .iter()
                                .any(|key| skin.frame(key, 0.).is_some())
                        }),
                    |r| {
                        r.child(toggle("movie-skin-particles", "皮肤击中粒子", |s| {
                            &mut s.look.skin_particles
                        }))
                    },
                )
                .child(toggle("movie-particles", "击中火花", |s| {
                    &mut s.look.particles
                })),
            Section::Counters => form
                .gap(px(5.))
                .child(toggle("movie-key-counts", "按键排除休息段", |s| {
                    &mut s.look.active_keys
                }))
                .child(toggle("movie-hit-great", "判定计数显示 300", |s| {
                    &mut s.look.show_great
                }))
                .child(controls(&[Parameter::PpDecimals, Parameter::UrDecimals]))
                .child(toggle("movie-roll-score", "得分滚动", |s| {
                    &mut s.rolling_score
                }))
                .child(toggle("movie-roll-accuracy", "准确率过渡", |s| {
                    &mut s.rolling_accuracy
                }))
                .when(look.live, |r| {
                    r.child(toggle("movie-combo-pulse", "连击弹跳动画", |s| {
                        &mut s.look.combo_pulse
                    }))
                })
                .when(style.overlay.game && !e.include_guest, |r| {
                    r.child(toggle(
                        "movie-solo-number",
                        "单人计分板显示序号",
                        |s| &mut s.look.solo_number,
                    ))
                })
                .child(toggle("movie-roll-pp", "PP 过渡", |s| &mut s.rolling_pp)),
            Section::Timing => form
                .gap(px(5.))
                .child(toggle(
                    "movie-aim-direction",
                    "按移动方向对齐落点",
                    |s| &mut s.look.aim_normalize,
                ))
                .child(toggle("movie-aim-cap", "圈外落点收至边缘", |s| {
                    &mut s.look.aim_cap
                }))
                .child(toggle("movie-aim-ur", "显示瞄准稳定度 (UR)", |s| {
                    &mut s.look.aim_ur
                }))
                .child(toggle(
                    "movie-timing-misses",
                    "偏差条显示圈外按键",
                    |s| &mut s.look.timing_misses,
                ))
                .child(toggle(
                    "movie-timing-speed",
                    "偏差条随倍速缩放",
                    |s| &mut s.look.timing_speed,
                ))
                .child(toggle(
                    "movie-timing-pointer",
                    "显示平均偏差指针",
                    |s| &mut s.look.timing_pointer,
                ))
                .child(controls(&[
                    Parameter::AimDuration,
                    Parameter::AimSize,
                    Parameter::TimingDuration,
                ])),
            Section::Blur => form
                .child(group("每帧采样").child(self.movie_samples(e, cx)))
                .child(strong("采样权重", 13., INK))
                .child(
                    row()
                        .gap(px(4.))
                        .children(exposure.into_iter().enumerate().map(|(i, (v, label))| {
                            option(("movie-exposure", i), label, v == look.exposure)
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    s.edit_movie(|e| e.config.style.look.exposure = v, cx)
                                }))
                                .test_support()
                        })),
                )
                .child(Parameter::Shutter.control(e, cx))
                .when(style.overlay.game, |r| {
                    r.child(toggle(
                        "movie-hud-motion",
                        "实况 HUD 参与运动模糊",
                        |s| &mut s.look.hud_motion,
                    ))
                })
                .when(style.effects.samples == 1, |r| {
                    r.child(text("开启多次采样后，权重和快门设置生效。", 11.5, MUTED))
                }),
        }
    }
}
