//! 首次启动和本机游戏环境。
use super::*;

// 首次进入只播放一次，由一条动画曲线驱动整幅波形，静止后不再请求动画帧。
fn welcome_wave(small: bool) -> AnyElement {
    motion::spring(
        "welcome-wave",
        div()
            .w_full()
            .h(px(if small { 51. } else { 76. }))
            .flex_shrink_0(),
        1.,
        Some(0.),
        |wave, t| {
            wave.child(
                canvas(
                    |_, _, _| (),
                    move |b, _, win, _| {
                        let count = 44;
                        let step = b.size.width / count as f32;
                        let width = (step - px(2.7)).max(px(1.));
                        for i in 0..count {
                            let f = i as f32;
                            let p = (t * 1.6 - 0.6 * f / count as f32).clamp(0., 1.);
                            let amp =
                                (0.42 + (f * 0.28).sin() * 0.22 + (f * 1.147).sin() * 0.26).abs();
                            let h = px(4.) + (b.size.height - px(5.)) * amp * p;
                            let x = b.left() + step * f;
                            let bounds =
                                Bounds::new(point(x, b.center().y - h / 2.), size(width, h));
                            let ink = if i % 11 < 6 { ACCENT } else { LILAC };
                            win.paint_quad(
                                fill(bounds, rgb(ink).opacity(0.58 + amp * 0.42))
                                    .corner_radii(width / 2.),
                            );
                        }
                    },
                )
                .size_full(),
            )
        },
    )
}

fn welcome_intro(short: bool) -> Div {
    let label = row()
        .gap(px(7.))
        .child(icon(I::Sparkles, 18., ACCENT))
        .child(strong("osu!lazer 桌面助手", 13., ACCENT));
    let art = div()
        .absolute()
        .top(px(-178.))
        .right(px(-105.))
        .size(px(350.))
        .rounded_full()
        .border_color(rgba(0xffffff0d))
        .border(px(43.));
    let note = "在「发现谱面」找新歌，到「个人数据」看成绩和回放。切到音乐模式就能听本机曲库。";
    col()
        .relative()
        .overflow_hidden()
        .rounded(px(17.))
        .w(relative(0.437))
        .p(px(if short { 22. } else { 30. }))
        .gap(px(10.))
        .bg(linear_gradient(
            132.,
            linear_color_stop(rgb(SOFT), 0.),
            linear_color_stop(rgb(0x20203a), 1.),
        ))
        .child(art)
        .child(label)
        .child(space())
        .child(strong(
            "欢迎使用 osu!fun",
            if short { 26. } else { 30. },
            INK,
        ))
        .child(text(note, 14., INK))
        .child(space())
        .child(welcome_wave(short))
}

impl Studio {
    fn health_card(&self, compact: bool, cx: &mut Context<Self>) -> Div {
        let env = self.hub.environment.as_ref();
        let detected = env.is_some();
        let client = env.is_some_and(|p| p.client);
        let runtime = env.and_then(|p| p.runtime.clone());
        let api = self.library.catalog.configured();
        let ready = env.is_some_and(|p| p.ready());
        let metrics = [
            (
                I::Gamepad2,
                "osu!lazer",
                client,
                env.and_then(|p| p.version.clone()).unwrap_or_else(|| {
                    if client {
                        "已找到".into()
                    } else {
                        "未找到客户端".into()
                    }
                }),
            ),
            (
                I::Database,
                "游戏曲库",
                self.bulk.count().is_some(),
                self.bulk.count().map_or_else(
                    || {
                        if self.bulk.indexing() {
                            "正在检测…".into()
                        } else {
                            "请检查数据目录".into()
                        }
                    },
                    |n| format!("{n} 个谱面集"),
                ),
            ),
            (
                I::Cpu,
                "可选运行组件",
                runtime.is_some(),
                if runtime.is_some() {
                    "已安装"
                } else {
                    "可选 · 未安装"
                }
                .into(),
            ),
            (
                I::Activity,
                "PP 计算",
                ready,
                if ready {
                    "已就绪".into()
                } else {
                    "可用本机估算".into()
                },
            ),
            (
                I::KeyRound,
                "官网连接",
                api,
                if api {
                    "已配置".into()
                } else {
                    "可选 · 尚未配置".into()
                },
            ),
        ];
        panel()
            .flex_1()
            .px(px(if compact { 18. } else { 23. }))
            .py(px(16.))
            .gap(px(if compact { 7. } else { 11. }))
            .child(
                row()
                    .gap(px(9.))
                    .child(caption(I::ScanLine, "环境检测"))
                    .child(space())
                    .when(!detected, |r| {
                        r.child(Spinner::new().color(rgb(ACCENT).into()))
                    })
                    .child(
                        button("env-refresh")
                            .gap(px(6.))
                            .px(px(10.))
                            .h(px(29.))
                            .bg(rgb(CARD))
                            .child(icon(I::RefreshCw, 14., MUTED))
                            .child(text("重新检测", 12., INK))
                            .on_click(cx.listener(|s, _, _, cx| {
                                if s.bulk.scan.is_none() {
                                    s.refresh_index(cx)
                                } else {
                                    s.message("批量检查中，请稍后重试", cx)
                                }
                            })),
                    ),
            )
            .child(rule())
            .children(
                metrics
                    .into_iter()
                    .enumerate()
                    .map(|(idx, (i, title, ok, value))| {
                        let pending = (!detected && idx != 4) || (idx == 1 && self.bulk.indexing());
                        let color = if pending {
                            FAINT
                        } else if ok {
                            MINT
                        } else if idx < 2 {
                            GOLD
                        } else {
                            MUTED
                        };
                        row()
                            .gap(px(10.))
                            .h(px(if compact { 32. } else { 37. }))
                            .child(icon(i, 16., MUTED))
                            .child(text(title, 13., INK).whitespace_nowrap())
                            .child(
                                text(
                                    if pending {
                                        "检测中…".into()
                                    } else {
                                        value
                                    },
                                    12.,
                                    color,
                                )
                                .flex_1()
                                .truncate()
                                .text_right(),
                            )
                            .child(icon(
                                if ok { I::CircleCheck } else { I::CircleMinus },
                                15.,
                                color,
                            ))
                    }),
            )
    }

    pub(in crate::ui) fn guide(&self, width: f32, height: f32, cx: &mut Context<Self>) -> Div {
        let short = height < 725.;
        let detected = self.bulk.count().is_some();
        let scanning = self.bulk.indexing();
        let note = if detected {
            "曲库已就绪。官网连接可稍后设置。"
        } else if scanning {
            "正在查找本机曲库，你可以先开始浏览。"
        } else {
            "暂未找到游戏曲库，仍可浏览和下载谱面。"
        };
        let settings = action(
            "guide-settings",
            if detected {
                I::SlidersHorizontal
            } else {
                I::FolderOpen
            },
            if detected {
                "检查路径"
            } else {
                "设置曲库"
            },
            false,
        )
        .h(px(42.))
        .on_click(cx.listener(|s, _, w, cx| {
            w.focus(&s.focus, cx);
            s.settings_page(Section::Lazer, cx);
        }))
        .test_support();
        let start = action("guide-start", I::ArrowRight, "开始使用", true)
            .h(px(42.))
            .px(px(21.))
            .on_click(cx.listener(|s, _, w, cx| {
                w.focus(&s.focus, cx);
                s.finish_guide(cx);
            }))
            .test_support();
        let guide = col()
            .flex_shrink_0()
            .w(px((width - 72.).min(970.)))
            .gap(px(18.))
            .child(
                row()
                    .gap(px(18.))
                    .items_stretch()
                    .child(welcome_intro(short))
                    .child(self.health_card(short, cx)),
            )
            .child(
                row()
                    .gap(px(10.))
                    .child(icon(
                        if detected { I::CircleCheck } else { I::Info },
                        16.,
                        if detected { MINT } else { MUTED },
                    ))
                    .child(text(note, 13., MUTED).flex_1())
                    .child(settings)
                    .child(start),
            );
        self.scroll_frame(
            "guide-scroll-bar",
            &self.hub.guide_scroll,
            col()
                .id("guide-viewport")
                .size_full()
                .overflow_y_scroll()
                .track_scroll(&self.hub.guide_scroll)
                .items_center()
                .child(space())
                .child(guide.py(px(18.)))
                .child(space()),
        )
    }

    pub(super) fn lazer_page(&self, cx: &mut Context<Self>) -> Div {
        let env = self.hub.environment.as_ref();
        let player = env.map_or("", |e| e.player.as_str());
        let result = self.hub.calculation.as_ref();
        let note = match result {
            Some(Ok(msg)) | Some(Err(msg)) => msg.clone(),
            None => "使用内置样例测试，无需启动游戏".into(),
        };
        let user = if player.is_empty() {
            "暂未识别本机账号".to_owned()
        } else {
            format!("本机账号   {player}")
        };
        let actions = row()
            .gap(px(12.))
            .child(text(user, 12., MUTED).flex_1().min_w_0().truncate());
        #[cfg(target_os = "linux")]
        let actions = actions.child(
            button("flatpak-client")
                .px(px(10.))
                .bg(rgb(CARD))
                .child("使用 Flatpak")
                .on_click(cx.listener(|s, _, _, cx| {
                    if s.bulk.scan.is_some() {
                        return;
                    }
                    if let Some(path) = crate::platform::flatpak_client() {
                        s.library.lazer = Some(path);
                        s.save(cx);
                        s.refresh_index(cx);
                    } else {
                        s.message("未找到 Flatpak 版 sh.ppy.osu", cx)
                    }
                })),
        );
        let detect = button("client-default")
            .px(px(10.))
            .bg(rgb(CARD))
            .child("查找默认客户端")
            .on_click(cx.listener(|s, _, _, cx| {
                if s.bulk.scan.is_some() {
                    return;
                }
                if let Some(path) = crate::preferences::environment::default_client() {
                    s.library.lazer = Some(path);
                    s.save(cx);
                    s.refresh_index(cx);
                } else {
                    s.message("未找到默认客户端，请手动选择", cx)
                }
            }));
        let path_hint = "选择同时包含 client.realm 和 files 的文件夹。";
        let files = block(I::FolderOpen, "客户端与数据")
            .child(path_picker(true, self.library.lazer.as_deref(), cx))
            .child(actions.child(detect))
            .child(rule())
            .child(self.storage_settings(cx))
            .child(text(path_hint, 12., MUTED));
        let test = action(
            "pp-test",
            I::Play,
            if self.hub.testing {
                "计算中…"
            } else {
                "测试计算"
            },
            false,
        )
        .on_click(cx.listener(|s, _, _, cx| s.test_calculator(cx)));
        let download = external(
            "dotnet",
            "微软下载页",
            "https://dotnet.microsoft.com/zh-cn/download/dotnet/10.0",
        );
        let components = block(I::Activity, "游戏组件")
            .child(setting("测试 PP 计算", note, test))
            .child(rule())
            .child(setting(
                "安装可选组件",
                "使用游戏组件计算 PP、星级和回放分数需要 .NET 10。未安装时可使用自动模式。",
                download,
            ));
        stack()
            .child(self.health_card(true, cx).flex_none())
            .child(files)
            .child(components)
    }
}
