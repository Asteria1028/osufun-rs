//! 独立编辑页。拖动 HUD 时只移动选框，释放鼠标才重新绘制一帧预览。
use super::*;
use crate::{
    preview::export::{
        Codec, Encoder, FPS, HEIGHTS,
        layout::{Item, Layout},
    },
    studio::movie::{Editor, Job, Page, Status},
};
use std::{cell::Cell, rc::Rc, sync::atomic::Ordering};

fn time(ms: f32) -> String {
    let t = ms.round() as u32;
    format!("{}:{:02}.{:03}", t / 60000, t % 60000 / 1000, t % 1000)
}

fn group(title: impl Into<SharedString>) -> Div {
    col()
        .flex_shrink_0()
        .gap(px(7.))
        .child(strong(title, 13., INK))
}
fn option(id: impl Into<ElementId>, label: impl Into<SharedString>, on: bool) -> Stateful<Div> {
    button(id)
        .flex_1()
        .min_w_0()
        .h(px(30.))
        .bg(rgb(if on { SOFT } else { CARD }))
        .child(strong(label, 12., if on { ACCENT } else { MUTED }).truncate())
}

fn cycle<T: Copy + Eq>(all: &[T], value: T) -> T {
    let i = all.iter().position(|v| *v == value).unwrap_or_default();
    all[(i + 1) % all.len()]
}

impl Studio {
    pub(super) fn queue_badge(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let active = self.movies.active();
        tool("movie-badge", I::Film, "视频导出队列")
            .size(px(27.))
            .occlude()
            .bg(rgb(if active == 0 { CARD } else { SOFT }))
            .text_color(rgb(if active == 0 { MUTED } else { PINK }))
            .on_click(cx.listener(|s, _, w, cx| {
                w.focus(&s.focus, cx);
                s.movies.show = !s.movies.show;
                cx.notify()
            }))
            .test_support()
    }

    fn movie_job(&self, j: &Job, cx: &Context<Self>) -> Div {
        let (label, tint, pct) = match &j.status {
            Status::Running => {
                let (stage, pct) = j.progress.status();
                if j.progress.cancel.load(Ordering::Acquire) {
                    ("正在取消".to_owned(), GOLD, pct)
                } else {
                    (format!("{stage}  {:.1}%", pct * 100.), BLUE, pct)
                }
            }
            Status::Waiting => ("等待导出".to_owned(), MUTED, 0.),
            Status::Done => ("已完成".to_owned(), MINT, 1.),
            Status::Failed(_) => ("未能导出".to_owned(), PINK, 0.),
            Status::Cancelled => ("已取消".to_owned(), MUTED, 0.),
        };
        let id = j.id;
        let path = j.path.clone();
        let filename = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        panel()
            .flex_shrink_0()
            .p(px(15.))
            .gap(px(8.))
            .child(
                row()
                    .gap(px(9.))
                    .child(icon(I::Film, 17., tint))
                    .child(strong(j.name.clone(), 16., INK).min_w_0().truncate())
                    .child(space())
                    .child(strong(label, 13., tint).flex_shrink_0())
                    .when(j.active(), |r| {
                        r.child(
                            tool(("cancel-movie", id), I::X, "取消并移除未完成文件")
                                .on_click(cx.listener(move |s, _, _, cx| s.cancel_movie(id, cx)))
                                .test_support(),
                        )
                    })
                    .when(matches!(j.status, Status::Done), |r| {
                        r.child(
                            tool(("show-movie", id), I::FolderOpen, "在文件管理器中显示")
                                .on_click(move |_, _, cx| cx.reveal_path(&path)),
                        )
                    }),
            )
            .child(text(format!("{}   ·   {filename}", j.detail), 12., MUTED).truncate())
            .when(matches!(j.status, Status::Running), |r| {
                r.child(bar_track(("movie-progress", id), pct, tint, 4.))
            })
            .when_some(
                match &j.status {
                    Status::Failed(err) => Some(err.clone()),
                    _ => None,
                },
                |r, e| r.child(text(e, 12., GOLD)),
            )
    }

    pub(super) fn movie_queue(&self, width: f32, cx: &mut Context<Self>) -> Div {
        let tasks = &self.movies.jobs;
        let bar = row()
            .gap(px(10.))
            .flex_shrink_0()
            .pr(px(18.))
            .child(
                tool("leave-movies", I::ArrowLeft, "返回  Esc")
                    .bg(rgb(CARD))
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.movies.show = false;
                        cx.notify()
                    }))
                    .test_support(),
            )
            .child(strong("视频导出", 20., INK))
            .child(text(
                format!("{} 项待完成", self.movies.active()),
                13.,
                MUTED,
            ))
            .child(space())
            .child(
                action("clear-movies", I::Eraser, "清除已结束记录", false)
                    .tooltip(|w, cx| Tooltip::new("保留已保存的视频文件").build(w, cx))
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.movies.jobs.retain(Job::active);
                        if s.movies.jobs.is_empty() {
                            s.movies.show = false;
                        }
                        cx.notify();
                    }))
                    .test_support(),
            );
        col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .pl(px(if width > 950. { 23. } else { 14. }))
            .py(px(16.))
            .gap(px(11.))
            .child(bar)
            .child(text(
                "可以返回继续浏览。退出应用会停止未完成的导出。",
                12.,
                MUTED,
            ))
            .child(
                self.scroll_frame(
                    "movie-queue-bar",
                    &self.movies.scroll,
                    col()
                        .id("movie-queue")
                        .size_full()
                        .overflow_y_scroll()
                        .track_scroll(&self.movies.scroll)
                        .lock_scroll_axis()
                        .pr(px(17.))
                        .gap(px(10.))
                        .children(tasks.iter().rev().map(|j| self.movie_job(j, cx))),
                ),
            )
    }

    fn movie_output(&self, e: &Editor, cx: &Context<Self>) -> Div {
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

    fn movie_suggestions(&self, e: &Editor, cx: &Context<Self>) -> Div {
        let rows = e.suggestions.iter().enumerate().map(|(i, h)| {
            let clip = h.clip;
            let focus = h.focus;
            let on = e.clip == clip;
            button(("movie-highlight", i))
                .h_auto()
                .flex_col()
                .items_stretch()
                .p(px(11.))
                .gap(px(5.))
                .bg(rgb(if on { SOFT } else { CARD }))
                .child(
                    row()
                        .child(strong(h.label, 14., if on { ACCENT } else { INK }))
                        .child(space())
                        .child(text(
                            format!("{:.1}s", clip.seconds(&e.input.track.data)),
                            12.,
                            MINT,
                        )),
                )
                .child(text(h.note.clone(), 12., MUTED))
                .child(text(
                    format!("{}  –  {}", time(clip.start), time(clip.end)),
                    11.,
                    FAINT,
                ))
                .on_click(
                    cx.listener(move |s, _, _, cx| s.edit_movie(|e| e.choose(clip, focus), cx)),
                )
                .test_support()
        });
        col()
            .flex_shrink_0()
            .gap(px(9.))
            .child(text(
                "点击推荐片段预览，可在下方调整起点与终点。",
                12.,
                MUTED,
            ))
            .when(e.suggestions.is_empty(), |v| {
                v.child(text(
                    if e.preparing {
                        "正在分析录像…"
                    } else {
                        "这局没有足够的记录来推荐片段，可以手动选取。"
                    },
                    12.,
                    GOLD,
                ))
            })
            .children(rows)
    }

    fn movie_visuals(&self, e: &Editor, cx: &Context<Self>) -> Div {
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

    fn movie_hud(&self, e: &Editor, cx: &Context<Self>) -> Div {
        let slot = e.slot();
        let mut rows = group("HUD 布局")
            .child(
                row()
                    .gap(px(5.))
                    .children(Layout::NAMES.iter().enumerate().map(|(i, name)| {
                        button(("movie-preset", i))
                            .h(px(29.))
                            .flex_1()
                            .bg(rgb(CARD))
                            .child(text(*name, 12., MUTED))
                            .on_click(cx.listener(move |s, _, _, cx| {
                                s.edit_movie(|e| e.config.style.overlay = Layout::preset(i), cx)
                            }))
                            .test_support()
                    })),
            )
            .child(text("选择组件，在左侧画面拖动色框。", 12., MUTED));
        for group in Item::ALL.chunks(4) {
            rows = rows.child(
                row()
                    .gap(px(4.))
                    .children(group.iter().copied().map(|which| {
                        let selected = e.selection == which;
                        let on = e.config.style.overlay.slots[which as usize].enabled;
                        option(("hud-item", which as usize), which.label(), selected)
                            .opacity(if on || selected { 1. } else { 0.56 })
                            .on_click(cx.listener(move |s, _, _, cx| {
                                if let Some(e) = &mut s.preview.editor {
                                    e.selection = which;
                                    cx.notify()
                                }
                            }))
                            .test_support()
                    })),
            );
        }
        let colors = [0xf5f6ff, 0xff7da8, 0x6cd4ff, 0x70e6c6, 0xffce78, 0xc8a6ff];
        rows.child(
            row()
                .gap(px(6.))
                .my(px(2.))
                .child(strong(e.selection.label(), 13., INK))
                .child(space())
                .child(
                    button("hud-enable")
                        .h(px(27.))
                        .px(px(10.))
                        .bg(rgb(CARD))
                        .child(text(
                            if slot.enabled {
                                "已显示"
                            } else {
                                "已隐藏"
                            },
                            12.,
                            if slot.enabled { MINT } else { FAINT },
                        ))
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.edit_movie(|e| e.adjust_slot(|v| v.enabled = !v.enabled), cx)
                        }))
                        .test_support(),
                ),
        )
        .child(
            row()
                .justify_between()
                .children(colors.into_iter().enumerate().map(|(i, color)| {
                    circle_button(("hud-color", i), 23.)
                        .bg(rgb(color))
                        .when(slot.color == color, |b| b.child(icon(I::Check, 14., BG)))
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.edit_movie(|e| e.adjust_slot(|v| v.color = color), cx)
                        }))
                        .test_support()
                })),
        )
        .children([true, false].into_iter().map(|size| {
            let name = if size { "大小" } else { "不透明度" };
            let value = if size { slot.scale } else { slot.opacity };
            let step = |higher: bool| {
                let delta = if higher { 0.1 } else { -0.1 };
                button((
                    if size { "hud-size" } else { "hud-alpha" },
                    usize::from(higher),
                ))
                .size(px(27.))
                .bg(rgb(CARD))
                .child(if higher { "+" } else { "−" })
                .on_click(cx.listener(move |s, _, _, cx| {
                    s.edit_movie(
                        |e| {
                            e.adjust_slot(|v| {
                                if size {
                                    v.scale = (v.scale + delta).clamp(0.5, 1.8)
                                } else {
                                    v.opacity = (v.opacity + delta).clamp(0.1, 1.)
                                }
                            })
                        },
                        cx,
                    )
                }))
                .test_support()
            };
            row()
                .gap(px(8.))
                .child(text(name, 12., MUTED))
                .child(space())
                .child(step(false))
                .child(
                    strong(format!("{:.0}%", 100. * value), 12., INK)
                        .w(px(40.))
                        .text_center(),
                )
                .child(step(true))
        }))
        .child(
            button("hud-default")
                .bg(rgb(SOFT))
                .child(strong("存为默认布局", 12., ACCENT))
                .on_click(cx.listener(|s, _, _, cx| s.save_movie_style(cx)))
                .test_support(),
        )
        .child(row().gap(px(7.)).children([false, true].map(|save| {
            option(
                if save { "hud-export" } else { "hud-import" },
                if save { "导出布局" } else { "导入布局" },
                false,
            )
            .on_click(cx.listener(move |s, _, _, cx| s.pick_movie_layout(save, cx)))
            .test_support()
        })))
    }

    fn movie_frame(
        &self,
        e: &Editor,
        w: f32,
        h: f32,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let bounds = Rc::new(Cell::new(Bounds::<Pixels>::default()));
        let locate = {
            let bounds = bounds.clone();
            move |p: Point<Pixels>| {
                let r = bounds.get();
                (
                    (f32::from(p.x - r.left()) / w).clamp(0., 1.),
                    (f32::from(p.y - r.top()) / h).clamp(0., 1.),
                )
            }
        };
        let a = locate.clone();
        let editing = e.page == Page::Hud;
        let slot = e.slot();
        let [left, top, width, height] = slot.rect(e.selection);
        let end = || {
            cx.listener(|s, _: &MouseUpEvent, _, cx| {
                if let Some(editor) = s.preview.editor.as_mut()
                    && editor.moving.take().is_some()
                {
                    s.refresh_movie(cx)
                }
            })
        };
        div()
            .relative()
            .id("movie-frame")
            .overflow_hidden()
            .rounded(px(9.))
            .w(px(w))
            .h(px(h))
            .flex_shrink_0()
            .bg(rgb(BG))
            .when_some(e.thumbnail.clone(), |r, frame| {
                r.child(img(frame).size_full().object_fit(ObjectFit::Contain))
            })
            .when(e.thumbnail.is_none(), |r| {
                r.child(col().size_full().items_center().justify_center().child(
                    if let Some(error) = &e.error {
                        text(error.clone(), 13., GOLD)
                    } else {
                        loading("正在绘制视频预览…")
                    },
                ))
            })
            .when(editing, |r| {
                r.cursor_pointer()
                    .child(
                        div().absolute().inset_0().child(
                            canvas(move |r, _, _| bounds.set(r), |_, _, _, _| {}).size_full(),
                        ),
                    )
                    .when(slot.enabled, |r| {
                        r.child(
                            div()
                                .absolute()
                                .left(px(left * w))
                                .top(px(top * h))
                                .w(px(width * w))
                                .h(px(height * h))
                                .border_2()
                                .border_color(rgb(MINT))
                                .bg(rgb(MINT).opacity(0.14))
                                .rounded(px(4.)),
                        )
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |s, event: &MouseDownEvent, window, cx| {
                            window.focus(&s.focus, cx);
                            let Some(e) = s.preview.editor.as_mut() else {
                                return;
                            };
                            let (x, y) = a(event.position);
                            let chosen = Item::ALL.into_iter().rev().find(|&item| {
                                let slot = e.config.style.overlay.slots[item as usize];
                                let [left, top, w, h] = slot.rect(item);
                                slot.enabled
                                    && x >= left
                                    && x <= left + w
                                    && y >= top
                                    && y <= top + h
                            });
                            if let Some(item) = chosen {
                                e.selection = item;
                                let [left, top, _, _] = e.slot().rect(item);
                                e.moving = Some((x - left, y - top));
                            } else {
                                let item = e.selection;
                                let [_, _, w, h] = e.slot().rect(item);
                                e.moving = Some((w * 0.5, h * 0.5));
                                e.adjust_slot(|slot| {
                                    slot.enabled = true;
                                    slot.place(item, x - w * 0.5, y - h * 0.5)
                                });
                            }
                            cx.notify();
                        }),
                    )
                    .on_mouse_move(cx.listener(move |s, event: &MouseMoveEvent, _, cx| {
                        let Some(e) = s.preview.editor.as_mut() else {
                            return;
                        };
                        let Some((dx, dy)) = e.moving else { return };
                        if !event.dragging() {
                            e.moving = None;
                            s.refresh_movie(cx);
                            return;
                        }
                        let (x, y) = locate(event.position);
                        let item = e.selection;
                        e.adjust_slot(|slot| slot.place(item, x - dx, y - dy));
                        cx.notify();
                    }))
                    .on_mouse_up(MouseButton::Left, end())
                    .on_mouse_up_out(MouseButton::Left, end())
            })
            .test_support()
    }

    fn movie_region(&self, e: &Editor, w: f32, cx: &Context<Self>) -> Div {
        let duration = e.input.chart.duration;
        let start = e.clip.start / duration;
        let end = e.clip.end / duration;
        let cursor = e.playhead / duration;
        let coord = Rc::new(Cell::new((0., 1.)));
        let source = coord.clone();
        let bar = div()
            .id("movie-scrub")
            .relative()
            .h(px(25.))
            .w_full()
            .cursor_pointer()
            .flex_shrink_0()
            .child(
                canvas(
                    move |b, _, _| {
                        coord.set((f32::from(b.left()), f32::from(b.size.width).max(1.)))
                    },
                    move |b, _, w, _| {
                        let at = |v: f32| b.left() + b.size.width * v;
                        for (x, y, t, h, color) in
                            [(0., 1., 9., 7., RAISED), (start, end, 9., 7., ACCENT)]
                        {
                            w.paint_quad(fill(
                                Bounds::new(
                                    point(at(x), b.top() + px(t)),
                                    size(at(y) - at(x), px(h)),
                                ),
                                rgb(color),
                            ));
                        }
                        w.paint_quad(fill(
                            Bounds::new(
                                point(at(cursor) - px(1.), b.top() + px(2.)),
                                size(px(3.), px(21.)),
                            ),
                            rgb(INK),
                        ));
                    },
                )
                .size_full(),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, event: &MouseDownEvent, _, cx| {
                    let (x, width) = source.get();
                    let ms = (f32::from(event.position.x) - x) * duration / width;
                    s.edit_movie(|e| e.playhead = ms.clamp(e.clip.start, e.clip.end), cx);
                }),
            )
            .test_support();
        let edges = |left: bool| {
            let step =
                |by: f32| {
                    let id = if left { "movie-in" } else { "movie-out" };
                    button((id, usize::from(by > 0.)))
                        .size(px(25.))
                        .bg(rgb(RAISED))
                        .child(if by > 0. { "+" } else { "−" })
                        .tooltip(|w, cx| Tooltip::new("按原局实际时间微调 1 秒").build(w, cx))
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.edit_movie(|e| e.change_edge(left, by), cx)
                        }))
                        .test_support()
                };
            let ms = if left { e.clip.start } else { e.clip.end };
            row()
                .gap(px(5.))
                .child(step(-1000.))
                .child(
                    button(if left { "movie-start" } else { "movie-end" })
                        .h(px(26.))
                        .px(px(5.))
                        .bg(rgb(CARD))
                        .child(text(
                            format!("{}  {}", if left { "A" } else { "B" }, time(ms)),
                            12.,
                            if left { MINT } else { GOLD },
                        ))
                        .tooltip(|w, cx| Tooltip::new("用当前预览时间设置端点").build(w, cx))
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.edit_movie(
                                |e| {
                                    if left {
                                        e.clip.start = e.playhead.min(e.clip.end - 100.).max(0.)
                                    } else {
                                        e.clip.end = (e.clip.start + 100.)
                                            .max(e.playhead)
                                            .min(e.input.chart.duration)
                                    }
                                },
                                cx,
                            )
                        }))
                        .test_support(),
                )
                .child(step(1000.))
        };
        col()
            .w(px(w))
            .flex_shrink_0()
            .gap(px(4.))
            .child(
                row()
                    .gap(px(7.))
                    .child(
                        button("movie-full")
                            .h(px(27.))
                            .px(px(9.))
                            .bg(rgb(if e.clip == e.full() { SOFT } else { CARD }))
                            .child(text("整局", 12., INK))
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.edit_movie(|e| e.choose(e.full(), e.playhead), cx)
                            }))
                            .test_support(),
                    )
                    .when_some(e.ab, |r, clip| {
                        r.child(
                            button("movie-ab")
                                .h(px(27.))
                                .px(px(9.))
                                .bg(rgb(if e.clip == clip { SOFT } else { CARD }))
                                .child(text("A/B 循环", 12., INK))
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    s.edit_movie(|e| e.choose(clip, e.playhead), cx)
                                }))
                                .test_support(),
                        )
                    })
                    .child(text(time(e.playhead), 12., MUTED))
                    .child(space())
                    .child(strong(format!("{:.2} 秒", e.length()), 13., MINT)),
            )
            .child(bar)
            .child(
                row()
                    .justify_between()
                    .child(edges(true))
                    .child(edges(false)),
            )
    }

    pub(super) fn movie_editor(
        &self,
        e: &Editor,
        width: f32,
        height: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let menu = if width < 970. { 284. } else { 322. };
        let w = (width - menu - 81.)
            .min((height - 278.) * 16. / 9.)
            .max(318.);
        let h = w * 9. / 16.;
        let ready = !e.rendering && !e.preparing && e.thumbnail.is_some() && !e.loading;
        let top = row()
            .gap(px(9.))
            .flex_shrink_0()
            .child(
                tool("exit-movie", I::ArrowLeft, "返回回放  Esc")
                    .bg(rgb(CARD))
                    .on_click(cx.listener(|s, _, w, cx| {
                        w.focus(&s.focus, cx);
                        s.preview.close_editor(cx);
                        cx.notify()
                    }))
                    .test_support(),
            )
            .child(strong("录像制作", 19., INK))
            .child(
                text(e.input.track.title.clone(), 13., MUTED)
                    .min_w_0()
                    .truncate(),
            )
            .child(space())
            .when(e.rendering, |r| {
                r.child(Spinner::new().color(rgb(PINK).into()))
            })
            .when(!self.movies.jobs.is_empty(), |r| {
                r.child(
                    button("show-movies")
                        .px(px(9.))
                        .bg(rgb(CARD))
                        .child(text(format!("队列  {}", self.movies.active()), 12., MUTED))
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.movies.show = true;
                            cx.notify()
                        }))
                        .test_support(),
                )
            })
            .child(
                action("movie-save", I::Download, "导出 MP4", true)
                    .opacity(if ready { 1. } else { 0.45 })
                    .when(ready, |r| {
                        r.on_click(cx.listener(|s, _, _, cx| s.save_movie(cx)))
                    })
                    .test_support(),
            );
        let preview = panel()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .gap(px(13.))
            .items_center()
            .justify_center()
            .child(self.movie_frame(e, w, h, cx))
            .child(self.movie_region(e, w, cx));
        let tabs = row().px(px(10.)).gap(px(5.)).flex_shrink_0().children(
            [
                (Page::Output, "输出"),
                (Page::Highlights, "片段"),
                (Page::Visuals, "画面"),
                (Page::Hud, "HUD"),
            ]
            .into_iter()
            .enumerate()
            .map(|(i, (page, title))| {
                option(("movie-tab", i), title, page == e.page)
                    .on_click(cx.listener(move |s, _, _, cx| s.movie_page(page, cx)))
                    .test_support()
            }),
        );
        let fields = match e.page {
            Page::Output => self.movie_output(e, cx),
            Page::Highlights => self.movie_suggestions(e, cx),
            Page::Visuals => self.movie_visuals(e, cx),
            Page::Hud => self.movie_hud(e, cx),
        };
        let settings = panel()
            .w(px(menu))
            .flex_shrink_0()
            .min_h_0()
            .py(px(12.))
            .gap(px(13.))
            .child(tabs)
            .child(
                self.scroll_frame(
                    "movie-scrollbar",
                    &e.scroll,
                    col()
                        .id("movie-settings")
                        .size_full()
                        .overflow_y_scroll()
                        .lock_scroll_axis()
                        .track_scroll(&e.scroll)
                        .pl(px(13.))
                        .pr(px(17.))
                        .child(fields),
                ),
            );
        col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .p(px(14.))
            .gap(px(13.))
            .child(top)
            .child(
                row()
                    .items_stretch()
                    .min_h_0()
                    .flex_1()
                    .gap(px(14.))
                    .child(preview)
                    .child(settings),
            )
    }
}
