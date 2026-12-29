//! 独立窗口只渲染自己的控件，不复用主窗口的焦点、滚动句柄或滑块实体。
use super::*;
use crate::studio::{Companion, MusicWindow};
use gpui_kit::component::TitleBar;

impl Studio {
    pub(super) fn music_views(&self, width: f32, cx: &mut Context<Self>) -> Div {
        let mut tools = row().gap(px(3.)).flex_shrink_0();
        for (id, kind, glyph) in [
            ("mini-window", MusicWindow::Mini, I::PictureInPicture2),
            ("desktop-lyrics", MusicWindow::Lyrics, I::Captions),
        ] {
            let active = self.music.windows.open(kind);
            let title = kind.title();
            tools = tools.child(
                button(id)
                    .h(px(32.))
                    .px(px(7.))
                    .gap(px(5.))
                    .when(active, |b| b.bg(rgb(SOFT)))
                    .child(icon(glyph, 17., if active { ACCENT } else { INK }))
                    .when(width >= 1380. && kind == MusicWindow::Lyrics, |b| {
                        b.child(text("桌面歌词", 12., if active { ACCENT } else { MUTED }))
                    })
                    .tooltip(move |w, cx| {
                        Tooltip::new(format!("{}{title}", if active { "关闭" } else { "打开" }))
                            .build(w, cx)
                    })
                    .on_click(cx.listener(move |s, _, w, cx| s.toggle_music_window(kind, w, cx)))
                    .test_support(),
            );
        }
        let active = self.music.immersive;
        tools.child(
            tool(
                "immersive-mode",
                if active { I::Minimize2 } else { I::Maximize2 },
                if active {
                    "退出沉浸播放  Esc"
                } else {
                    "沉浸播放 · F11 全屏"
                },
            )
            .size(px(32.))
            .text_color(rgb(if active { ACCENT } else { INK }))
            .on_click(cx.listener(move |s, _, w, cx| s.immersive_mode(!active, w, cx)))
            .test_support(),
        )
    }
}

impl Companion {
    fn command(
        &self,
        id: &'static str,
        glyph: I,
        tip: &'static str,
        action: impl Fn(&mut Studio, &mut Context<Studio>) + 'static,
        cx: &Context<Self>,
    ) -> AnyElement {
        tool(id, glyph, tip)
            .occlude()
            .size(px(30.))
            .on_click(cx.listener(move |view, _, w, cx| {
                w.focus(&view.focus, cx);
                let _ = view.owner.update(cx, |s, cx| action(s, cx));
            }))
            .test_support()
            .into_any_element()
    }

    fn play_button(&self, playing: bool, cx: &Context<Self>) -> AnyElement {
        circle_button(
            "companion-play",
            if self.kind == MusicWindow::Mini {
                35.
            } else {
                32.
            },
        )
        .occlude()
        .bg(rgb(INK))
        .hover(|b| b.bg(rgb(ACCENT)))
        .child(icon(if playing { I::Pause } else { I::Play }, 17., BG))
        .tooltip(|w, cx| Tooltip::new("播放 / 暂停  空格").build(w, cx))
        .on_click(cx.listener(|view, _, w, cx| {
            w.focus(&view.focus, cx);
            let _ = view.owner.update(cx, |s, cx| s.toggle_music(cx));
        }))
        .test_support()
        .into_any_element()
    }

    #[cfg(windows)]
    fn pin(&self, cx: &Context<Self>) -> Option<AnyElement> {
        Some(
            tool(
                "pin-window",
                I::Pin,
                if self.pinned {
                    "取消置顶"
                } else {
                    "窗口置顶"
                },
            )
            .occlude()
            .size(px(28.))
            .when(self.pinned, |b| b.text_color(rgb(ACCENT)).bg(rgb(SOFT)))
            .on_click(cx.listener(|view, _, w, cx| {
                if !cfg!(test) && crate::platform::pin_player(w, !view.pinned) {
                    view.pinned = !view.pinned;
                    cx.notify();
                }
            }))
            .test_support()
            .into_any_element(),
        )
    }

    #[cfg(not(windows))]
    fn pin(&self, _cx: &Context<Self>) -> Option<AnyElement> {
        None
    }

    fn monitor(&self, cx: &Context<Self>) -> Option<AnyElement> {
        self.multiple_displays.then(|| {
            tool("next-display", I::Monitor, "移到另一块屏幕")
                .occlude()
                .size(px(28.))
                .on_click(cx.listener(|view, _, w, cx| view.next_display(w, cx)))
                .test_support()
                .into_any_element()
        })
    }

    fn close(&self) -> AnyElement {
        button_base("companion-close")
            .size(px(28.))
            .occlude()
            .text_color(rgb(MUTED))
            .child(Icon::new(I::X).size(px(16.)))
            .tooltip(|w, cx| Tooltip::new("关闭窗口").build(w, cx))
            .hover(|b| b.bg(rgb(0xc83d58)).text_color(rgb(0xffffff)))
            .on_click(|_, w, _| w.remove_window())
            .test_support()
            .into_any_element()
    }

    fn mini_content(&self, s: &Studio, cx: &Context<Self>) -> Div {
        let m = &s.music;
        let shown = m.shown();
        let track = shown.and_then(|i| m.tracks().get(i));
        let art = shown.and_then(|i| s.images.mini_jacket(m.collection.as_ref()?, i));
        // 缩略图和主播放器的封面尺寸不同。两边分别记住取色结果，避免反复挤掉对方的缓存。
        let tone = if let Some(image) = &art {
            if let Some((id, tone)) = self.tone.get()
                && id == image.id
            {
                tone
            } else {
                let tone = stage::palette(Some(image)).0;
                self.tone.set(Some((image.id, tone)));
                tone
            }
        } else {
            stage::palette(None).0
        };
        let t = m.duration.filter(|d| !d.is_zero());
        let elapsed = if self.dragging {
            t.unwrap_or_default()
                .mul_f32(self.seek.read(cx).value().end())
        } else {
            m.position
        };
        let label = t.map_or_else(
            || "–:––".to_owned(),
            |end| {
                format!(
                    "{} / {}",
                    timer(elapsed.as_secs() as u32),
                    timer(end.as_secs() as u32)
                )
            },
        );
        let cover = row()
            .relative()
            .size(px(57.))
            .rounded(px(11.))
            .justify_center()
            .flex_shrink_0()
            .bg(rgba(0xffffff12))
            .child(icon(I::AudioLines, 24., ACCENT))
            .when_some(art, |r, image| {
                r.child(fade(("mini-art", image.id.0), cover_image(image, 11., 11.)))
            });
        let header = TitleBar::new()
            .window_controls(false)
            .h(px(34.))
            .pl(px(15.))
            .pr(px(7.))
            .bg(rgba(0x00000000))
            .border_color(rgba(0xffffff12))
            .child(
                row()
                    .gap(px(7.))
                    .child(icon(I::AudioLines, 15., ACCENT))
                    .child(strong("osu!fun", 13., INK)),
            )
            .child(space())
            .child(
                row()
                    .gap(px(3.))
                    .children(self.monitor(cx))
                    .children(self.pin(cx))
                    .child(
                        tool("show-music", I::ExternalLink, "打开主播放器")
                            .occlude()
                            .size(px(28.))
                            .on_click(cx.listener(|v, _, _, cx| v.go_to_music(cx)))
                            .test_support(),
                    )
                    .child(
                        tool("minimize-player", I::Minus, "最小化")
                            .occlude()
                            .size(px(28.))
                            .on_click(|_, w, _| w.minimize_window()),
                    )
                    .child(self.close()),
            );
        let playing = m.current.is_some() && !m.paused;
        let mode = match m.order() {
            Order::Loop => I::Repeat,
            Order::One => I::Repeat1,
            Order::Shuffle => I::Shuffle,
        };
        col()
            .size_full()
            .bg(linear_gradient(
                122.,
                linear_color_stop(rgb(BG).blend(tone.to_rgb().opacity(0.38)), 0.),
                linear_color_stop(rgb(PANEL), 1.),
            ))
            .child(header)
            .child(
                col()
                    .min_h_0()
                    .flex_1()
                    .justify_center()
                    .px(px(16.))
                    .pb(px(5.))
                    .gap(px(5.))
                    .child(
                        row()
                            .gap(px(12.))
                            .child(cover)
                            .child(
                                col()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(3.))
                                    .child(
                                        strong(
                                            track.map_or_else(
                                                || "请选择歌曲".to_string(),
                                                |t| t.title.clone(),
                                            ),
                                            16.,
                                            INK,
                                        )
                                        .truncate(),
                                    )
                                    .child(
                                        text(
                                            track.map_or_else(
                                                || "本机曲库".to_string(),
                                                |t| t.artist.clone(),
                                            ),
                                            12.5,
                                            MUTED,
                                        )
                                        .truncate(),
                                    ),
                            )
                            .when_some(shown.and_then(|i| m.song_id(i)), |r, id| {
                                let liked = s.library.player.liked.contains_key(&id);
                                r.child(
                                    tool(
                                        "companion-like",
                                        I::Heart,
                                        if liked { "取消喜欢" } else { "我喜欢" },
                                    )
                                    .size(px(29.))
                                    .when(liked, |b| b.bg(rgb(SOFT)).text_color(rgb(ACCENT)))
                                    .on_click(cx.listener(move |v, _, _, cx| {
                                        let _ = v.owner.update(cx, |s, cx| s.like_song(id, cx));
                                    }))
                                    .test_support(),
                                )
                            }),
                    )
                    .child(
                        row().h(px(17.)).child(
                            Slider::new(&self.seek)
                                .bg(rgb(PINK))
                                .text_color(rgb(INK))
                                .disabled(t.is_none() || m.current.is_none())
                                .accessibility_label("迷你播放器进度"),
                        ),
                    )
                    .child(
                        row()
                            .gap(px(4.))
                            .h(px(36.))
                            .child(text(label, 11.5, MUTED))
                            .child(space())
                            .child(self.command(
                                "companion-order",
                                mode,
                                "切换播放模式",
                                Studio::cycle_music_order,
                                cx,
                            ))
                            .child(self.command(
                                "companion-back",
                                I::SkipBack,
                                "上一首",
                                |s, cx| s.skip_track(false, cx),
                                cx,
                            ))
                            .child(self.play_button(playing, cx))
                            .child(self.command(
                                "companion-next",
                                I::SkipForward,
                                "下一首",
                                |s, cx| s.skip_track(true, cx),
                                cx,
                            ))
                            .child(
                                tool("companion-desktop", I::Captions, "桌面歌词")
                                    .size(px(30.))
                                    .when(m.windows.open(MusicWindow::Lyrics), |b| {
                                        b.text_color(rgb(ACCENT))
                                    })
                                    .on_click(cx.listener(|v, _, w, cx| {
                                        let _ = v.owner.update(cx, |s, cx| {
                                            s.toggle_music_window(MusicWindow::Lyrics, w, cx)
                                        });
                                    }))
                                    .test_support(),
                            ),
                    ),
            )
    }

    fn desktop_content(&self, w: &Window, cx: &Context<Self>) -> Div {
        let line = self.caption.line;
        let title = self.caption.title.as_str();
        let sub = self.caption.subtitle.as_deref();
        let size = content_size(w);
        let width = f32::from(size.width);
        let height = f32::from(size.height);
        let scale = (height / 122.).clamp(0.7, 1.75);
        let available = (width - 136.).max(160.);
        let font = (scale * 29.)
            .min(available * 1.8 / words::lyric_width_em(title).max(1.))
            .max(15.);
        let font = font.min((height - 33.) / 2.45);
        let index = line.map_or(0, |i| i + 1);
        let key = self
            .caption
            .current
            .unwrap_or_default()
            .wrapping_mul(4096)
            .wrapping_add(index);
        let lyric = col()
            .items_center()
            .justify_center()
            .min_w_0()
            .flex_1()
            .mx(px(68.))
            .gap(px(4.))
            .child(lyric_line("desktop-original", title, font, INK, true))
            .when_some(sub, |r, t| {
                r.child(lyric_line(
                    "desktop-subtitle",
                    t,
                    (17. * scale).clamp(13., 24.),
                    if line.is_some() { ACCENT } else { 0xdee1ed },
                    false,
                ))
            });
        // 鼠标跨过子按钮、可拖动区域和文字时都算在同一个窗口内。悬停层
        // 不参与文字布局，移入和移出时歌词不会重新换行或左右跳动。
        let controls = row()
            .absolute()
            .inset_0()
            .justify_between()
            .px(px(10.))
            .rounded(px(12.))
            .bg(rgba(0x10111cbb))
            .child(
                col()
                    .w(px(54.))
                    .gap(px(4.))
                    .items_center()
                    .child(self.play_button(self.caption.playing, cx))
                    .children(self.monitor(cx))
                    .children(self.pin(cx)),
            )
            .child(
                col()
                    .w(px(54.))
                    .items_center()
                    .gap(px(2.))
                    .child(self.close())
                    .child(self.command(
                        "companion-next",
                        I::SkipForward,
                        "下一首",
                        |s, cx| s.skip_track(true, cx),
                        cx,
                    )),
            );
        let hover = if w.is_window_hovered() { 1. } else { 0. };
        div().size_full().child(
            TitleBar::new()
                .window_controls(false)
                .h(size.height)
                .px(px(0.))
                .border_0()
                .bg(transparent_black())
                .border_color(transparent_black())
                .child(motion::spring(
                    "desktop-controls",
                    controls,
                    hover,
                    None,
                    |r, p| r.opacity(p.clamp(0., 1.)),
                ))
                .child(motion::enter(("caption-in", key), lyric, 7., 0)),
        )
    }
}

/// 共用同一份文字和行宽绘制窄描边，浅色桌面上也能直接看清两行歌词。
fn lyric_line(
    id: &'static str,
    value: &str,
    size: f32,
    color: u32,
    primary: bool,
) -> impl IntoElement {
    // 窗口缩放和不同长度的歌词共用有限的字号，避免为每个小数尺寸缓存字形。
    let size = size.floor().max(1.);
    let value = SharedString::from(value.to_owned());
    let line = || {
        div()
            .w_full()
            .text_center()
            .text_size(px(size))
            .when(primary, |r| {
                r.font_weight(FontWeight::BOLD)
                    .line_height(px(size * 1.21))
                    .line_clamp(2)
                    .text_ellipsis()
            })
            .when(!primary, |r| r.line_height(px(size * 1.42)).truncate())
            .child(value.clone())
    };
    div()
        .id(id)
        .relative()
        .w_full()
        .children([(-1., 0.), (1., 0.), (0., -1.), (0., 1.5)].map(|(x, y)| {
            line()
                .absolute()
                .left(px(x))
                .top(px(y))
                .text_color(rgba(0x060810cf))
        }))
        .child(line().text_color(rgb(color)))
        .test_support()
}

impl Render for Companion {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(owner) = self.owner.upgrade() else {
            return div();
        };
        let body = if self.kind == MusicWindow::Mini {
            let m = &owner.read(cx).music;
            let t = m.duration.filter(|d| !d.is_zero());
            let value = t.map_or(0., |d| {
                (m.position.as_secs_f32() / d.as_secs_f32()).clamp(0., 1.)
            });
            if !self.dragging && self.seek.read(cx).value().end() != value {
                self.seek
                    .update(cx, |slider, cx| slider.set_value(value, w, cx));
            }
            let s = owner.read(cx);
            let prefs = &s.library.settings;
            LOOK.set((
                prefs.palette,
                prefs.accent,
                prefs.animations && !cx.reduce_motion(),
            ));
            self.mini_content(s, cx)
        } else {
            let (palette, accent, animations) = self.caption.style;
            LOOK.set((palette, accent, animations && !cx.reduce_motion()));
            self.desktop_content(w, cx)
        };
        div()
            .size_full()
            .font(crate::platform::ui_font(cx))
            .text_color(rgb(INK))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|v, ev: &KeyDownEvent, w, cx| {
                let mods = ev.keystroke.modifiers;
                if ev.is_held || mods.control || mods.alt || mods.platform || mods.shift {
                    return;
                }
                let key = ev.keystroke.key.as_str();
                if key == "escape" {
                    w.remove_window();
                    return;
                }
                let _ = v.owner.update(cx, |s, cx| match key {
                    "left" => s.skip_track(false, cx),
                    "right" => s.skip_track(true, cx),
                    "space" => s.toggle_music(cx),
                    _ => {}
                });
            }))
            .child(body)
    }
}
