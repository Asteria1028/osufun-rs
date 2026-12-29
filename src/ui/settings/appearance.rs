//! 通用外观、滚动偏好和快捷键。
use super::*;
use crate::preferences::PlaybackDisplay;

impl Studio {
    pub(super) fn general_page(&self, cx: &mut Context<Self>) -> Div {
        let p = &self.library.settings;
        let swatches = row()
            .gap(px(8.))
            .children(COLORS.iter().enumerate().map(|(i, c)| {
                circle_button(("accent", i), 31.)
                    .bg(gpui_kit::rgb(c[0]))
                    .hover(|h| h.bg(rgb(HOVER)))
                    .when(i == p.accent, |b| b.child(icon(I::Check, 17., BG)))
                    .tooltip(move |w, cx| {
                        Tooltip::new(["樱粉", "紫罗兰", "薄荷", "天蓝"][i]).build(w, cx)
                    })
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.library.settings.accent = i;
                        s.save(cx);
                        cx.notify()
                    }))
            }));
        stack()
            .child(
                block(I::Palette, "界面外观")
                    .child(setting(
                        "配色方案",
                        "保留深色界面，调整背景和卡片色调",
                        choices(
                            "palette",
                            &["经典", "深海", "石墨"],
                            p.palette,
                            cx,
                            |s, i, _, _| s.library.settings.palette = i,
                        ),
                    ))
                    .child(rule())
                    .child(setting("强调色", "按钮、导航与选中状态", swatches))
                    .child(rule())
                    .child(toggle(
                        "motion",
                        "界面动画",
                        "切页、悬停、选中反馈、图表与进度过渡",
                        p.animations,
                        cx,
                        |s, v, _| s.library.settings.animations = v,
                    )),
            )
            .child(self.scroll_settings(cx))
            .child(
                block(I::Gauge, "谱面预览与回放")
                    .child(setting(
                        "帧率上限",
                        "播放时按 F1 调整，不影响观看倍速",
                        choices(
                            "playback-limit",
                            &PlaybackDisplay::LABELS,
                            p.playback_display.index(),
                            cx,
                            |s, i, _, _| {
                                s.library.settings.playback_display.limit =
                                    PlaybackDisplay::RATES[i]
                            },
                        ),
                    ))
                    .child(rule())
                    .child(toggle(
                        "frame-monitor",
                        "性能监视器",
                        "播放时按 F2 查看帧率、帧间隔和谱面速度",
                        p.playback_display.monitor,
                        cx,
                        |s, v, _| s.library.settings.playback_display.monitor = v,
                    )),
            )
            .child(
                block(I::Power, "启动与退出")
                    .child(
                        col()
                            .gap(px(9.))
                            .child(strong("启动默认页面", 14., INK))
                            .child(choices(
                                "start-page",
                                &["发现谱面", "我的收藏", "下载队列", "个人数据", "手速测试"],
                                p.start,
                                cx,
                                |s, i, _, _| s.library.settings.start = i,
                            )),
                    )
                    .child(rule())
                    .child(toggle(
                        "login",
                        "登录系统时启动",
                        "仅为当前用户启用",
                        self.hub.login,
                        cx,
                        |s, on, cx| s.set_login(on, cx),
                    ))
                    .child(rule())
                    .child(toggle(
                        "tray",
                        "关闭窗口时最小化到托盘",
                        if cfg!(target_os = "linux") {
                            "桌面不支持托盘时最小化到任务栏，可在设置左下角退出"
                        } else {
                            "点击托盘图标恢复，设置左下角电源按钮可完全退出"
                        },
                        p.tray,
                        cx,
                        |s, on, _| s.library.settings.tray = on,
                    )),
            )
            .child(block(I::Sparkles, "初次使用").child(setting(
                "重新打开引导",
                "再次查看环境检测和配置提示，保留已有设置",
                action("guide-again", I::ArrowRight, "打开引导", false).on_click(cx.listener(
                    |s, _, w, cx| {
                        w.focus(&s.focus, cx);
                        s.navigate(Tab::Welcome, cx)
                    },
                )),
            )))
    }

    fn scroll_settings(&self, cx: &mut Context<Self>) -> Div {
        let scroll = self.library.settings.scroll;
        block(I::ArrowDown, "滚动体验")
            .child(toggle(
                "smooth-scroll",
                "平滑滚动",
                "为鼠标滚轮和回到顶部添加缓动，触控板保持原有手感",
                scroll.smooth,
                cx,
                |s, on, _| s.library.settings.scroll.smooth = on,
            ))
            .child(rule())
            .child(setting(
                "滚动速度",
                "100% 使用系统设定的滚轮距离",
                choices(
                    "scroll-speed",
                    &["50%", "75%", "100%", "150%", "200%"],
                    Scrolling::SPEEDS
                        .iter()
                        .position(|&v| v == scroll.speed_percent)
                        .unwrap_or(2),
                    cx,
                    |s, i, _, _| s.library.settings.scroll.speed_percent = Scrolling::SPEEDS[i],
                ),
            ))
            .when(scroll.smooth, |b| {
                b.child(rule())
                    .child(setting(
                        "滚动动画时长",
                        "单位为毫秒，时间越短，停得越快",
                        choices(
                            "scroll-duration",
                            &["100", "140", "180", "240", "320"],
                            Scrolling::DURATIONS
                                .iter()
                                .position(|&v| v == scroll.duration_ms)
                                .unwrap_or(2),
                            cx,
                            |s, i, _, _| {
                                s.library.settings.scroll.duration_ms = Scrolling::DURATIONS[i]
                            },
                        ),
                    ))
                    .child(rule())
                    .child(toggle(
                        "scroll-bounce",
                        "边界回弹",
                        "用滚轮滑到顶部或底部时轻微回弹",
                        scroll.bounce,
                        cx,
                        |s, on, _| s.library.settings.scroll.bounce = on,
                    ))
            })
    }

    pub(super) fn shortcuts_page(&self, cx: &mut Context<Self>) -> Div {
        let active = self.hub.binding;
        let mut root = stack().child(text(
            "点击键帽后按下新键，Esc 取消。导航使用 Ctrl 组合键。",
            13.,
            MUTED,
        ));
        for (idx, title, range) in [
            (0, "页面与搜索", 0..NAV_KEYS),
            (1, "谱面预览与回放", NAV_KEYS..KEY_LABELS.len()),
            (2, "手速测试", 0..2),
        ] {
            let mut card = block([I::Compass, I::Play, I::Keyboard][idx], title);
            for i in range {
                let (name, key, which, on) = if idx == 2 {
                    (
                        ["按键一", "按键二"][i],
                        &self.library.tapping.keys[i],
                        Binding::Tap(i),
                        matches!(active,Some(Binding::Tap(j)) if j==i),
                    )
                } else {
                    (
                        KEY_LABELS[i],
                        &self.library.settings.shortcuts[i],
                        Binding::Shortcut(i),
                        matches!(active,Some(Binding::Shortcut(j)) if j==i),
                    )
                };
                let key = if on {
                    "按下新键".into()
                } else {
                    speed::key_label(key)
                };
                card = card.child(
                    row()
                        .gap(px(6.))
                        .child(text(name, 14., INK))
                        .child(space())
                        .when(idx == 0, |r| r.child(text("Ctrl  +", 13., MUTED)))
                        .child(
                            button(("bind", idx * 100 + i))
                                .min_w(px(65.))
                                .px(px(13.))
                                .bg(rgb(if on { SOFT } else { RAISED }))
                                .text_color(rgb(if on { ACCENT } else { INK }))
                                .child(key)
                                .on_click(cx.listener(move |s, _, w, cx| {
                                    w.focus(&s.focus, cx);
                                    s.hub.binding = (!on).then_some(which);
                                    cx.notify()
                                }))
                                .test_support(),
                        ),
                );
            }
            root = root.child(card)
        }
        root
    }
}
