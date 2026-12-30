//! 标题栏和侧栏共同控制页面入口。搜索框与快捷键共用 Studio::search_field。
//! 侧栏宽度由整个窗口决定，内容区以扣除侧栏后的可用宽度布局。
use super::*;
use gpui_kit::component::TitleBar;

/// Windows 的原生最小化和关闭热区在持续悬停时会周期性阻塞播放。
/// 播放页让 GPUI 接收这两个按钮的鼠标事件，最大化保留系统的贴靠布局。
#[cfg(windows)]
#[derive(IntoElement)]
struct PlaybackWindowControls {
    tray: bool,
}

#[cfg(windows)]
impl RenderOnce for PlaybackWindowControls {
    fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
        use gpui_kit::component::{IconName, TITLE_BAR_HEIGHT};
        let control = |id: &'static str, label: &'static str, glyph: IconName| {
            row()
                .id(id)
                .role(Role::Button)
                .aria_label(label)
                .w(TITLE_BAR_HEIGHT)
                .h_full()
                .flex_shrink_0()
                .justify_center()
                .occlude()
                .hover(move |el| {
                    if id == "close" {
                        el.bg(rgb(0xc42b3c)).text_color(rgb(0xffffff))
                    } else {
                        el.bg(rgb(HOVER))
                    }
                })
                .child(Icon::new(glyph).size(px(14.)))
                .test_support()
        };
        let (name, glyph) = if window.is_maximized() {
            ("还原", IconName::WindowRestore)
        } else {
            ("最大化", IconName::WindowMaximize)
        };
        row()
            .h_full()
            .flex_shrink_0()
            .child(
                control("minimize", "最小化", IconName::WindowMinimize).on_click(|_, w, cx| {
                    cx.stop_propagation();
                    w.minimize_window()
                }),
            )
            .child(control("maximize", name, glyph).window_control_area(WindowControlArea::Max))
            .child(
                control("close", "关闭", IconName::WindowClose).on_click(move |_, w, cx| {
                    cx.stop_propagation();
                    if !(self.tray && crate::platform::to_tray(w, cx)) {
                        w.remove_window()
                    }
                }),
            )
    }
}

pub(super) fn logo() -> Div {
    row()
        .gap(px(10.))
        .child(
            row()
                .size(px(34.))
                .rounded_full()
                .justify_center()
                .gap(px(2.5))
                .bg(linear_gradient(
                    150.,
                    linear_color_stop(rgb(0xff8caa), 0.),
                    linear_color_stop(rgb(0xe8478b), 1.),
                ))
                .children(
                    [8., 15., 21., 12.]
                        .into_iter()
                        .map(|h| div().h(px(h)).w(px(3.)).bg(rgb(0xffffff)).rounded_full()),
                ),
        )
        .child(
            row()
                .child(strong("osu!", 23., INK).font_weight(FontWeight::BOLD))
                .child(strong("fun", 23., PINK).font_weight(FontWeight::BOLD)),
        )
}

impl Studio {
    pub(super) fn nav_width(&self, width: f32) -> f32 {
        if !self.library.settings.onboarded
            || matches!(self.tab, Tab::Welcome | Tab::Settings | Tab::Music)
        {
            0.
        } else if width >= 1280. && !self.preview.is_open() {
            (width * 0.125).clamp(162., 190.)
        } else {
            78.
        }
    }

    pub(super) fn sidebar(&self, width: f32, height: f32, cx: &mut Context<Self>) -> Div {
        let compact = width < 100.;
        let short = height < 640.;
        let entry_height = match (compact, short) {
            (true, true) => 45.,
            (true, false) => 54.,
            (false, true) => 38.,
            (false, false) => 44.,
        };
        let active = self.library.jobs.stats().active;
        let mut rail = col()
            .w(px(width))
            .flex_shrink_0()
            .min_h_0()
            .bg(rgb(PANEL))
            .border_r_1()
            .border_color(rgb(LINE))
            .px(px(if compact { 7. } else { 12. }))
            .py(px(if short { 9. } else { 16. }))
            .gap(px(if short { 3. } else { 5. }));
        let tabs = [
            (Tab::Discover, I::Compass, "发现谱面"),
            (Tab::Favorites, I::Heart, "我的收藏"),
            (Tab::Downloads, I::Download, "下载队列"),
            (Tab::Profile, I::UserRound, "个人数据"),
            (Tab::Speed, I::Keyboard, "手速测试"),
            (Tab::Cleanup, I::HardDrive, "曲库清理"),
            (Tab::Practice, I::Crosshair, "练习室"),
            (Tab::Movies, I::Film, "录像制作"),
        ];
        for (index, (tab, i, label)) in tabs.into_iter().enumerate() {
            if index == 0 || index == 3 {
                if index == 3 {
                    rail = rail.child(rule().my(px(if short { 5. } else { 9. })));
                }
                if !compact {
                    rail = rail.child(
                        strong(
                            if index == 0 {
                                "谱面"
                            } else {
                                "玩家与工具"
                            },
                            12.,
                            FAINT,
                        )
                        .pl(px(13.))
                        .mb(px(5.)),
                    );
                }
            }
            let on = self.tab == tab;
            let color = if on { ACCENT } else { MUTED };
            let pending = match tab {
                Tab::Downloads => active,
                Tab::Movies if !on => self.movies.active(),
                _ => 0,
            };
            let entry = button(("tab", index))
                .relative()
                .w_full()
                .h(px(entry_height))
                .when(compact, |b| {
                    b.flex_col().gap(px(if short { 1. } else { 4. }))
                })
                .when(!compact, |b| b.justify_start().gap(px(10.)).px(px(12.)))
                .child(motion::selection(on, SOFT))
                .child(icon(i, if compact { 20. } else { 18. }, color))
                .child(strong(label, if compact { 11.5 } else { 14. }, color))
                .when(pending > 0, |b| {
                    let count = if pending > 99 {
                        "99+".to_string()
                    } else {
                        pending.to_string()
                    };
                    b.when(!compact, |b| b.child(space())).child(
                        div()
                            .when(compact, |d| d.absolute().top(px(1.)).right(px(2.)))
                            .child(motion::enter(
                                ("queue-count", pending),
                                strong(count, 10.5, BG)
                                    .rounded_full()
                                    .bg(rgb(PINK))
                                    .px(px(4.)),
                                -4.,
                                0,
                            )),
                    )
                })
                .on_click(cx.listener(move |s, _, w, cx| {
                    w.focus(&s.focus, cx);
                    s.navigate(tab, cx)
                }))
                .test_support();
            rail = rail.child(entry);
        }
        let count = self.bulk.count();
        let hint = self.bulk.library_status();
        rail.child(space()).child(rule().mb(px(6.))).child(
            button("library-status")
                .h(px(if compact { 42. } else { 56. }))
                .w_full()
                .when(!compact, |b| b.justify_start().px(px(10.)).gap(px(9.)))
                .child(icon(
                    I::Database,
                    17.,
                    if count.is_some() { MINT } else { FAINT },
                ))
                .when(!compact, |b| {
                    b.child(
                        col()
                            .gap(px(1.))
                            .child(strong("本机曲库", 12., INK))
                            .child(text(
                                count.map_or_else(|| "查看配置".into(), |n| format!("{n} 套谱面")),
                                11.5,
                                MUTED,
                            )),
                    )
                })
                .tooltip(move |w, cx| Tooltip::new(hint.clone()).build(w, cx))
                .on_click(cx.listener(|s, _, w, cx| {
                    w.focus(&s.focus, cx);
                    s.settings_page(crate::studio::Section::Lazer, cx)
                }))
                .test_support(),
        )
    }

    fn header_search(&self, width: f32, cx: &mut Context<Self>) -> Div {
        // 编辑器会拦截页面快捷键。这里显示实际的输出设置，避免搜索框悄悄改变背后的列表。
        if self.movies.show {
            return div();
        }
        if let Some(e) = self.preview.editor.as_ref() {
            let o = &e.config;
            return row()
                .gap(px(9.))
                .child(icon(I::Film, 16., MUTED))
                .child(text(
                    format!("{}p  ·  {} FPS  ·  {}", o.height, o.fps, o.codec.label()),
                    13.,
                    MUTED,
                ))
                .when(!o.music && !o.hits, |r| r.child(text("静音", 12., GOLD)));
        }
        if self.profile_search_visible() {
            return self.profile_search(width, cx);
        }
        let scope = match self.tab {
            Tab::Favorites => Some("收藏"),
            Tab::Downloads => Some("队列"),
            Tab::Movies => Some("录像"),
            Tab::Music
                if !self.music.immersive
                    && self.music.shelf() == crate::music::library::Shelf::Copies =>
            {
                Some("重复组")
            }
            Tab::Cleanup | Tab::Music | Tab::Practice => Some("本机"),
            _ => None,
        };
        let submitted_search = scope.is_none() && !self.query.text.is_empty();
        let ratio = if self.visible_playback().is_some() && width < 1080. {
            0.305
        } else {
            0.34
        };
        row()
            .occlude()
            .w(px((width * ratio).clamp(260., 498.)))
            .h(px(36.))
            .rounded(px(10.))
            .bg(rgb(CARD))
            .border_1()
            .border_color(rgb(LINE))
            .px(px(12.))
            .gap(px(6.))
            .child(icon(I::Search, 16., MUTED))
            .when_some(scope, |r, scope| {
                r.child(
                    strong(scope, 11., ACCENT)
                        .bg(rgb(SOFT))
                        .rounded(px(5.))
                        .px(px(5.))
                        .py(px(2.)),
                )
            })
            .child(
                div().flex_1().min_w_0().child(
                    Input::new(self.search_field())
                        .appearance(false)
                        .cleanable(!submitted_search),
                ),
            )
            .when(submitted_search, |r| {
                r.child(
                    tool("clear-query", I::X, "清空搜索")
                        .size(px(23.))
                        .on_click(cx.listener(|s, _, w, cx| s.clear_search(w, cx)))
                        .test_support(),
                )
            })
            .when(width >= 1050., |el| {
                el.child(
                    text(
                        format!(
                            "Ctrl {}",
                            speed::key_label(&self.library.settings.shortcuts[0])
                        ),
                        11.,
                        MUTED,
                    )
                    .bg(rgb(RAISED))
                    .rounded(px(4.))
                    .px(px(6.))
                    .py(px(2.)),
                )
            })
    }

    pub(super) fn header(&self, width: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let titlebar = TitleBar::new();
        #[cfg(target_os = "linux")]
        let titlebar = {
            let tray = self.library.settings.tray;
            titlebar.on_close_window(move |_, w, cx| {
                if !(tray && crate::platform::to_tray(w, cx)) {
                    w.remove_window();
                }
            })
        };
        let player = self.visible_playback();
        #[cfg(windows)]
        let titlebar = titlebar.window_controls(player.is_none());
        #[cfg(windows)]
        let controls = player.map(|_| PlaybackWindowControls {
            tray: self.library.settings.tray,
        });
        #[cfg(not(windows))]
        let controls: Option<Div> = None;
        if let Some(view) = player.map(|p| p.read(cx)).filter(|p| p.expanded()) {
            return titlebar
                .h(px(50.))
                .pl(px(16.))
                .bg(rgb(PANEL))
                .border_color(rgb(LINE))
                .child(self.player_actions(width, cx).mr(px(14.)))
                .child(self.player_caption(view))
                .child(row().mr(px(12.)).child(self.keys_button(true, cx)))
                .children(controls);
        }
        if !self.preview.is_open() && (self.tab == Tab::Welcome || !self.library.settings.onboarded)
        {
            return titlebar
                .h(px(64.))
                .pl(px(24.))
                .bg(rgb(PANEL))
                .border_color(rgb(LINE))
                .child(logo())
                .child(
                    row()
                        .gap(px(10.))
                        .mr(px(16.))
                        .child(text("首次设置", 13., MUTED))
                        .child(
                            button("guide-skip")
                                .occlude()
                                .px(px(14.))
                                .bg(rgb(CARD))
                                .child("跳过引导")
                                .on_click(cx.listener(|s, _, w, cx| {
                                    w.focus(&s.focus, cx);
                                    s.finish_guide(cx)
                                })),
                        ),
                );
        }
        if self.tab == Tab::Music && self.music.immersive && !self.preview.is_open() {
            return titlebar
                .h(px(58.))
                .pl(px(18.))
                .bg(rgb(BG))
                .border_color(rgb(BG))
                .child(
                    button("leave-immersive")
                        .occlude()
                        .px(px(12.))
                        .gap(px(9.))
                        .child(icon(I::ChevronDown, 18., MUTED))
                        .child(strong("退出沉浸", 14., INK))
                        .tooltip(|w, cx| Tooltip::new("返回播放器  Esc").build(w, cx))
                        .on_click(cx.listener(|s, _, w, cx| s.immersive_mode(false, w, cx)))
                        .test_support(),
                )
                .child(space())
                .child(
                    row()
                        .gap(px(7.))
                        .mr(px(14.))
                        .child(
                            button("manage-lyrics")
                                .occlude()
                                .px(px(12.))
                                .child(icon(I::MicVocal, 15., MUTED))
                                .child("歌词设置")
                                .on_click(cx.listener(|s, _, w, cx| {
                                    s.music_panel(crate::studio::MusicPanel::Lyrics, cx);
                                    s.immersive_mode(false, w, cx);
                                }))
                                .test_support(),
                        )
                        .child(
                            tool("music-fullscreen", I::Fullscreen, "切换全屏  F11")
                                .occlude()
                                .on_click(cx.listener(|s, _, w, cx| s.music_fullscreen(w, cx)))
                                .test_support(),
                        ),
                );
        }
        let mini =
            self.music.current.is_some() && self.tab != Tab::Music && !self.preview.is_open();
        let music_mode =
            self.tab == Tab::Music || (self.tab == Tab::Settings && self.hub.back == Tab::Music);
        titlebar
            .h(px(58.))
            .pl(px(20.))
            .bg(rgb(PANEL))
            .border_color(rgb(LINE))
            .child(
                row()
                    .flex_1()
                    .min_w(px(144.))
                    .gap(px(7.))
                    .child(logo())
                    .when(player.is_some(), |r| {
                        r.child(self.player_actions(width, cx))
                    })
                    .when(
                        !self.movies.jobs.is_empty()
                            && self.tab != Tab::Movies
                            && self.preview.editor.is_none()
                            && !self.movies.show,
                        |r| r.child(self.queue_badge(cx)),
                    ),
            )
            .child(self.header_search(width, cx))
            .child(
                row()
                    .flex_1()
                    .justify_end()
                    .gap(px(8.))
                    .mr(px(12.))
                    .when(mini, |r| r.child(self.mini_player(width, cx)))
                    .when(player.is_some(), |r| {
                        r.child(self.keys_button(width >= 1220., cx))
                    })
                    .child(self.mode_switch(music_mode, width, cx))
                    .child(
                        tool("open-settings", I::Settings, "设置中心")
                            .occlude()
                            .when(self.tab == Tab::Settings, |b| {
                                b.bg(rgb(SOFT)).text_color(rgb(ACCENT))
                            })
                            .on_click(cx.listener(|s, _, w, cx| {
                                w.focus(&s.focus, cx);
                                if s.tab == Tab::Settings {
                                    s.leave_settings(cx)
                                } else {
                                    s.settings_page(s.hub.section, cx)
                                }
                            }))
                            .test_support(),
                    )
                    // Linux 的窗口按钮可能在左侧或由桌面绘制，右侧不留孤立的分隔线。
                    .when(cfg!(windows), |r| r.child(divider())),
            )
            .children(controls)
    }
}
