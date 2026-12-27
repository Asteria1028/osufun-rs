use super::*;
use crate::{
    cache::{self, Clean, Kind},
    preferences::{Engine, KEY_LABELS, NAV_KEYS, Scrolling},
    profile::Source,
    studio::{Binding, Confirm, Section},
};
use gpui_kit::component::switch::Switch;
use std::time::SystemTime;

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn section_icon(section: Section) -> I {
    match section {
        Section::General => I::SlidersHorizontal,
        Section::Lazer => I::Gamepad2,
        Section::Downloads => I::Download,
        Section::Network => I::Globe,
        Section::Account => I::UserRound,
        Section::Shortcuts => I::Keyboard,
        Section::Storage => I::HardDrive,
        Section::About => I::Info,
    }
}
fn block(icon: I, title: &'static str) -> Div {
    panel()
        .p(px(19.))
        .gap(px(15.))
        .flex_shrink_0()
        .child(caption(icon, title))
}
fn stack() -> Div {
    col().gap(px(14.)).min_w_0().flex_shrink_0()
}
fn setting(
    title: impl Into<SharedString>,
    hint: impl Into<SharedString>,
    control: impl IntoElement,
) -> Div {
    row()
        .gap(px(20.))
        .min_h(px(39.))
        .child(
            col()
                .min_w_0()
                .flex_1()
                .gap(px(3.))
                .child(strong(title, 14., INK))
                .child(text(hint, 12., MUTED)),
        )
        .child(control)
}
fn toggle(
    id: &'static str,
    title: &'static str,
    hint: &'static str,
    on: bool,
    cx: &mut Context<Studio>,
    change: impl Fn(&mut Studio, bool, &mut Context<Studio>) + 'static,
) -> Div {
    setting(
        title,
        hint,
        Switch::new(id)
            .accessibility_label(title)
            .checked(on)
            .color(rgb(PINK))
            .on_change(cx.listener(move |s, value, w, cx| {
                w.focus(&s.focus, cx);
                change(s, *value, cx);
                s.save(cx);
                cx.notify();
            })),
    )
}
fn choices(
    id: &'static str,
    options: &[&'static str],
    index: usize,
    cx: &mut Context<Studio>,
    change: impl Fn(&mut Studio, usize, &mut Window, &mut Context<Studio>) + Copy + 'static,
) -> Div {
    row()
        .bg(rgb(BG))
        .rounded(px(10.))
        .p(px(3.))
        .gap(px(2.))
        .flex_shrink_0()
        .children(options.iter().enumerate().map(|(i, &label)| {
            button((id, i))
                .h(px(29.))
                .px(px(10.))
                .text_color(rgb(if index == i { ACCENT } else { MUTED }))
                .child(motion::selection(i == index, SOFT))
                .child(label)
                .on_click(cx.listener(move |s, _, w, cx| {
                    w.focus(&s.focus, cx);
                    change(s, i, w, cx);
                    s.save(cx);
                    cx.notify();
                }))
                .test_support()
        }))
}
fn external(id: &'static str, title: &'static str, url: &'static str) -> Stateful<Div> {
    button(id)
        .px(px(12.))
        .bg(rgb(RAISED))
        .child(title)
        .child(icon(I::ArrowUpRight, 14., MUTED))
        .on_click(move |_, _, cx| cx.open_url(url))
}
fn chip(label: impl Into<SharedString>, color: u32) -> Div {
    row()
        .gap(px(6.))
        .px(px(10.))
        .py(px(4.))
        .rounded(px(8.))
        .bg(rgb(CARD))
        .child(div().size(px(6.)).rounded_full().bg(rgb(color)))
        .child(text(label, 12., color))
}
fn path_picker(exe: bool, path: Option<&std::path::Path>, cx: &mut Context<Studio>) -> Div {
    let title = if exe {
        "osu!lazer 程序"
    } else {
        "下载目录"
    };
    let path = path.map(|p| p.display().to_string()).unwrap_or_else(|| {
        if exe {
            crate::platform::CLIENT_HINT.into()
        } else {
            "请选择下载目录".into()
        }
    });
    col().gap(px(8.)).child(strong(title, 13., MUTED)).child(
        row()
            .gap(px(8.))
            .child(
                button(if exe { "client-path" } else { "save-path" })
                    .flex_1()
                    .min_w_0()
                    .h(px(39.))
                    .bg(rgb(CARD))
                    .px(px(12.))
                    .child(icon(I::FolderOpen, 16., MUTED))
                    .child(text(path.clone(), 13., INK).flex_1().truncate())
                    .child(text("浏览", 13., ACCENT))
                    .tooltip(move |w, cx| Tooltip::new(path.clone()).build(w, cx))
                    .on_click(cx.listener(move |s, _, _, cx| s.choose_path(exe, cx))),
            )
            .when(!exe, |r| {
                r.child(
                    tool("open-downloads", I::ExternalLink, "打开下载目录").on_click(cx.listener(
                        |s, _, _, cx| {
                            s.open_directory(s.library.dir.clone(), cx);
                        },
                    )),
                )
            }),
    )
}

impl Studio {
    pub(super) fn settings_center(&self, width: f32, height: f32, cx: &mut Context<Self>) -> Div {
        let active = self.hub.section;
        let pad = if width < 1100. { 16. } else { 26. };
        let short = height < 710.;
        let back = if self.hub.back == Tab::Welcome {
            "返回引导"
        } else {
            "返回"
        };
        let nav = col()
            .w(px(if width < 1050. { 189. } else { 220. }))
            .flex_shrink_0()
            .bg(rgb(PANEL))
            .border_r_1()
            .border_color(rgb(LINE))
            .p(px(14.))
            .gap(px(if short { 4. } else { 7. }))
            .child(
                row()
                    .h(px(50.))
                    .gap(px(10.))
                    .child(
                        tool("settings-back", I::ArrowLeft, back)
                            .bg(rgb(CARD))
                            .on_click(cx.listener(|s, _, w, cx| {
                                w.focus(&s.focus, cx);
                                s.leave_settings(cx)
                            }))
                            .test_support(),
                    )
                    .child(strong("设置中心", 19., INK)),
            )
            .child(rule().mb(px(6.)))
            .children(Section::ALL.into_iter().map(|section| {
                let on = section == active;
                let color = if on { ACCENT } else { MUTED };
                button(("category", section as usize))
                    .h(px(if short { 39. } else { 45. }))
                    .px(px(13.))
                    .gap(px(12.))
                    .justify_start()
                    .child(motion::selection(on, SOFT))
                    .child(icon(section_icon(section), 17., color))
                    .child(strong(section.title(), 14., color))
                    .child(space())
                    .when(on, |b| {
                        b.child(div().size(px(6.)).rounded_full().bg(rgb(ACCENT)))
                    })
                    .on_click(cx.listener(move |s, _, w, cx| {
                        w.focus(&s.focus, cx);
                        s.settings_page(section, cx)
                    }))
                    .test_support()
            }))
            .child(space())
            .when(self.hub.back == Tab::Welcome, |c| {
                c.child(
                    action("guide-return", I::ArrowLeft, "返回引导", true).on_click(cx.listener(
                        |s, _, w, cx| {
                            w.focus(&s.focus, cx);
                            s.leave_settings(cx)
                        },
                    )),
                )
            })
            .child(
                row()
                    .px(px(8.))
                    .h(px(28.))
                    .child(text(format!("osu!fun   v{VERSION}"), 12., FAINT))
                    .child(space())
                    .child(
                        tool("quit", I::Power, "退出 osu!fun")
                            .size(px(27.))
                            .on_click(|_, w, _| w.remove_window()),
                    ),
            );
        let title = row()
            .h(px(if short { 68. } else { 84. }))
            .gap(px(12.))
            .flex_shrink_0()
            .child(strong(active.title(), 23., INK))
            .when(
                self.bulk.scan.is_some() && matches!(active, Section::Lazer | Section::Downloads),
                |r| r.child(chip("批量检查中", GOLD)),
            )
            .child(space())
            .when(active != Section::About, |r| {
                r.child(
                    action("reset-section", I::RotateCcw, "恢复本页默认", false)
                        .on_click(cx.listener(move |s, _, w, cx| {
                            w.focus(&s.focus, cx);
                            s.confirm(Confirm::Reset(active), cx)
                        }))
                        .test_support(),
                )
            });
        let page = match active {
            Section::General => self.general_page(cx),
            Section::Lazer => self.lazer_page(cx),
            Section::Downloads => self.download_page(cx),
            Section::Network => self.network_page(cx),
            Section::Account => self.account_page(cx),
            Section::Shortcuts => self.shortcuts_page(cx),
            Section::Storage => self.cache_page(cx),
            Section::About => self.about_page(cx),
        };
        let body = col()
            .flex_1()
            .items_center()
            .min_w_0()
            .min_h_0()
            .px(px(pad))
            .child(
                col()
                    .w_full()
                    .max_w(px(990.))
                    .flex_1()
                    .min_h_0()
                    .child(title.mr(px(20.)))
                    .child(
                        self.scroll_frame(
                            "settings-page-bar",
                            &self.hub.scroll,
                            col()
                                .id("settings-page-scroll")
                                .size_full()
                                .overflow_y_scroll()
                                .lock_scroll_axis()
                                .track_scroll(&self.hub.scroll)
                                .child(motion::enter(
                                    ("category-page", active as usize),
                                    page.mr(px(20.)).pb(px(26.)),
                                    6.,
                                    0,
                                )),
                        ),
                    ),
            );
        row()
            .flex_1()
            .min_h_0()
            .items_stretch()
            .child(nav)
            .child(body)
    }

    pub(super) fn settings_dialog(
        &self,
        confirm: Confirm,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let (title, hint, label) = match confirm {
            Confirm::Clean(action, now) => {
                let usage = self.hub.inventory.estimate(action, now);
                let note = match action {
                    Clean::Only(Kind::Records) => {
                        "将删除本机积累的 PP 与排名快照，无法从官网补回。"
                    }
                    Clean::Only(Kind::Practice) => {
                        "下次进入练习室会重建索引，练习清单和游戏数据均保留。"
                    }
                    Clean::All => {
                        "保留官网成长快照、清单、下载文件、收藏和游戏数据。下次进入练习室会重建索引。"
                    }
                    _ => "下次使用可能需要联网。下载文件、收藏、设置和游戏数据均会保留。",
                };
                (
                    format!("清理{}？", action.title()),
                    format!(
                        "将移除 {} 个文件，预计释放 {}。{note}",
                        usage.files,
                        cache::size(usage.bytes)
                    ),
                    "确认清理",
                )
            }
            Confirm::RemoveMaps => self.cleanup.confirmation(),
            Confirm::UndoMaps => (
                "撤销上次删除？".into(),
                format!(
                    "将恢复上次标记的 {} 套谱面。若游戏已经更改曲库，将停止恢复以保护新数据。",
                    self.cleanup.undo.as_ref().map_or(0, |u| u.count)
                ),
                "确认撤销",
            ),
            Confirm::Forget => {
                if self.library.catalog.vault {
                    (
                        "清除 API v2 凭据？".into(),
                        "将从 系统凭据管理器中移除本工具保存的 OAuth 凭据。按日期补图需要重新配置。"
                            .into(),
                        "移除凭据",
                    )
                } else {
                    (
                        "解除配置文件关联？".into(),
                        "原文件会留在磁盘上。重新选择配置文件后可以继续按日期补图。".into(),
                        "解除关联",
                    )
                }
            }
            Confirm::Reset(section) => (
                format!("恢复「{}」的默认设置？", section.title()),
                match section {
                    Section::Account => {
                        "恢复自动识别账号、模式及成绩偏好，保留 API 配置和已有缓存。"
                    }
                    Section::Storage => "仅重置缓存策略，关闭自动清理。现有文件全部保留。",
                    Section::General => "恢复默认外观和启动页面，关闭登录启动与关闭到托盘。",
                    Section::Lazer => "重新自动识别游戏程序与曲库位置，保留游戏文件。",
                    _ => "本页自定义设置会被重置。下载记录、收藏和测试历史全部保留。",
                }
                .into(),
                "恢复默认",
            ),
        };
        row()
            .id("confirm-shade")
            .absolute()
            .inset_0()
            .occlude()
            .justify_center()
            .bg(rgba(0x060713bc))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                panel()
                    .w(px(436.))
                    .p(px(24.))
                    .gap(px(16.))
                    .shadow_lg()
                    .child(
                        row()
                            .gap(px(10.))
                            .child(icon(I::CircleAlert, 21., GOLD))
                            .child(strong(title, 18., INK)),
                    )
                    .child(text(hint, 14., MUTED))
                    .child(
                        row()
                            .gap(px(10.))
                            .child(space())
                            .child(
                                button("cancel-confirm")
                                    .px(px(18.))
                                    .bg(rgb(CARD))
                                    .child("取消")
                                    .on_click(cx.listener(|s, _, _, cx| {
                                        s.hub.confirmed = None;
                                        cx.notify()
                                    })),
                            )
                            .child(
                                button("accept-confirm")
                                    .px(px(17.))
                                    .bg(rgb(PINK))
                                    .text_color(rgb(BG))
                                    .child(label)
                                    .on_click(
                                        cx.listener(|s, _, w, cx| s.submit_confirmation(w, cx)),
                                    )
                                    .test_support(),
                            ),
                    ),
            )
    }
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
                        if self.bulk.library_status.starts_with("正在") {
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
                    "未安装"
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
                    "可使用预估值".into()
                },
            ),
            (
                I::KeyRound,
                "API v2",
                api,
                if api {
                    "已配置 · 可测试".into()
                } else {
                    "未配置 · 仅按日期补图需要".into()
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
                        let pending = (!detected && idx != 4)
                            || (idx == 1 && self.bulk.library_status.starts_with("正在"));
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
    pub(super) fn guide(&self, width: f32, height: f32, cx: &mut Context<Self>) -> Div {
        let short = height < 725.;
        let guide=col().flex_shrink_0().w(px((width-72.).min(970.))).gap(px(18.))
            .child(row().gap(px(18.)).items_stretch()
                .child(col().relative().overflow_hidden().rounded(px(17.)).p(px(if short{23.}else{31.})).w(relative(0.437))
                    .gap(px(13.)).bg(linear_gradient(132.,linear_color_stop(rgb(SOFT),0.),linear_color_stop(rgb(0x20203a),1.)))
                    .child(div().absolute().top(px(-178.)).right(px(-105.)).size(px(350.)).rounded_full().border_color(rgba(0xffffff0d)).border(px(43.)))
                    .child(row().relative().gap(px(8.)).child(icon(I::Sparkles,18.,ACCENT)).child(strong(format!("osu!fun    /    v{VERSION}"),14.,ACCENT)))
                    .child(space())
                    .child(strong("欢迎使用 osu!fun",if short{26.}else{30.},INK))
                    .child(text("先看看本机的游戏环境。识别成功后，就能跳过已安装的谱面，查看离线成绩。",14.,INK))
                    .child(row().gap(px(3.)).h(px(if short{45.}else{76.})).children((0..44).map(|i|{
                        let t=i as f32;
                        let wave=(0.42+(t*0.28).sin()*0.22+(t*1.147).sin()*0.26).abs();
                        div().flex_1().rounded_full().h(px(5.+wave*if short{38.}else{63.}))
                            .bg(rgb(if i%11<6{ACCENT}else{LILAC})).opacity(0.55+wave*0.44)
                    })))
                    .child(row().gap(px(7.)).child(icon(I::ShieldCheck,15.,MINT)).child(text("清理前需确认 · 无需游戏密码",12.,MINT))))
                .child(self.health_card(short,cx)))
            .child(row().gap(px(10.)).child(text("缺少可选组件也能开始。稍后可在设置中补充。",13.,MUTED).flex_1())
                .child(action("guide-settings",I::SlidersHorizontal,"修改配置",false).h(px(42.))
                    .on_click(cx.listener(|s,_,w,cx|{w.focus(&s.focus,cx);s.settings_page(Section::Lazer,cx)})).test_support())
                .child(action("guide-start",I::ArrowRight,"开始使用",true).h(px(42.)).px(px(21.))
                    .on_click(cx.listener(|s,_,w,cx|{w.focus(&s.focus,cx);s.finish_guide(cx)})).test_support()));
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
    fn general_page(&self, cx: &mut Context<Self>) -> Div {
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
    fn lazer_page(&self, cx: &mut Context<Self>) -> Div {
        let env = self.hub.environment.as_ref();
        let player = env.map_or("", |e| e.player.as_str());
        let result = self.hub.calculation.as_ref();
        let note = match result {
            Some(Ok(msg)) | Some(Err(msg)) => msg.clone(),
            None => "使用内置样例测试，无需启动游戏".into(),
        };
        stack().child(self.health_card(true,cx).flex_none())
        .child(block(I::FolderOpen,"客户端与数据")
            .child(path_picker(true,self.library.lazer.as_deref(),cx))
            .child(row().gap(px(12.)).child(text(if player.is_empty(){"暂未识别本机账号".to_owned()}else{format!("本机账号   {player}")},12.,MUTED))
                .child(space())
                .map(|row| {
                    #[cfg(target_os="linux")]
                    let row = row.child(button("flatpak-client").px(px(10.)).bg(rgb(CARD)).child("使用 Flatpak")
                        .on_click(cx.listener(|s,_,_,cx|{
                            if s.bulk.scan.is_some(){return}
                            if let Some(path)=crate::platform::flatpak_client(){
                                s.library.lazer=Some(path);s.save(cx);s.refresh_index(cx);
                            }else{s.message("未找到 Flatpak 版 sh.ppy.osu",cx)}
                        })));
                    row
                })
                .child(button("client-default").px(px(10.)).bg(rgb(CARD)).child("查找默认客户端")
                .on_click(cx.listener(|s,_,_,cx|{
                    if s.bulk.scan.is_some(){return}
                    if let Some(path)=crate::preferences::environment::default_client(){
                        s.library.lazer=Some(path);s.save(cx);s.refresh_index(cx);
                    }else{s.message("未找到默认客户端，请手动选择",cx)}
                }))))
            .child(rule()).child(self.storage_settings(cx))
            .child(text("选择同时包含 client.realm 和 files 的文件夹。移动曲库后可重新检测，或手动指定新目录。",12.,FAINT)))
        .child(block(I::Activity,"游戏组件")
            .child(setting("测试 PP 计算",note,
                action("pp-test",I::Play,if self.hub.testing{"计算中…"}else{"测试计算"},false)
                    .on_click(cx.listener(|s,_,_,cx|s.test_calculator(cx)))))
            .child(rule())
            .child(setting("安装可选组件","使用游戏组件计算 PP、星级和回放分数需要 .NET 10。未安装时仍可使用自动模式。",
                external("dotnet","微软下载页","https://dotnet.microsoft.com/zh-cn/download/dotnet/10.0"))))
    }
}

impl Studio {
    fn download_page(&self, cx: &mut Context<Self>) -> Div {
        let lib = &self.library;
        let p = &lib.settings;
        let speed = [0, 1, 5, 10, 20];
        stack()
            .child(
                block(I::FolderDown, "文件与导入")
                    .child(path_picker(false, Some(&lib.dir), cx))
                    .child(setting(
                        "默认下载规格",
                        "批量下载可在队列中单独选择",
                        div().w(px(276.)).child(self.packages(cx)),
                    ))
                    .child(rule())
                    .child(toggle(
                        "auto-import",
                        "下载完成后自动导入 osu!lazer",
                        if lib.lazer.is_none() {
                            "请先在 osu!lazer 页面选择程序路径"
                        } else {
                            "可能启动游戏。单张即时导入，批量每 50 张一组，结束时提交剩余谱面。"
                        },
                        lib.auto_import,
                        cx,
                        |s, v, _| s.library.set_auto_import(v),
                    ))
                    .child(toggle(
                        "skip-installed",
                        "批量下载跳过已有谱面",
                        "关闭后无需读取曲库，可能重复下载。单张下载不受影响。",
                        p.skip_installed,
                        cx,
                        |s, v, cx| {
                            if s.bulk.scan.is_some() {
                                s.message("检查结束后可修改查重方式", cx);
                                return;
                            }
                            s.library.settings.skip_installed = v;
                            s.bulk.summary = None
                        },
                    )),
            )
            .child(
                block(I::Globe, "下载源与速度")
                    .child(setting(
                        "主下载源",
                        "下载谱面包时优先使用",
                        choices(
                            "primary",
                            &["Sayobot", "osu.direct"],
                            usize::from(p.direct_first),
                            cx,
                            |s, i, _, _| s.library.settings.direct_first = i == 1,
                        ),
                    ))
                    .child(toggle(
                        "backup",
                        "下载备用源",
                        "单张、批量和预览下载失败时尝试另一个镜像。",
                        lib.fallback,
                        cx,
                        |s, on, _| s.library.fallback = on,
                    ))
                    .child(rule())
                    .child(setting(
                        "并行任务数",
                        "降低并发可减少对游戏网络的影响",
                        choices(
                            "concurrency",
                            &["1", "2", "3", "4", "5"],
                            lib.concurrency - 1,
                            cx,
                            |s, i, _, cx| {
                                s.library.concurrency = i + 1;
                                s.pump(cx)
                            },
                        ),
                    ))
                    .child(setting(
                        "下载限速",
                        "新启动的下载任务共享带宽上限，单位为 MiB/s",
                        choices(
                            "rate",
                            &["不限", "1", "5", "10", "20"],
                            speed
                                .iter()
                                .position(|v| *v == p.speed_mib)
                                .unwrap_or_default(),
                            cx,
                            move |s, i, _, _| s.library.settings.speed_mib = speed[i],
                        ),
                    ))
                    .child(setting(
                        "失败自动重试",
                        "网络超时或服务器错误时，按间隔从头重试",
                        choices(
                            "retries",
                            &["关闭", "1 次", "2 次", "3 次"],
                            p.retries as usize,
                            cx,
                            |s, i, _, _| s.library.settings.retries = i as u8,
                        ),
                    )),
            )
            .child(block(I::Bell, "通知").child(toggle(
                "download-toast",
                "下载完成提示",
                "队列完成时在应用内提示，下载失败始终提示。",
                p.notify,
                cx,
                |s, on, _| s.library.settings.notify = on,
            )))
    }
    fn network_page(&self, cx: &mut Context<Self>) -> Div {
        use crate::network::{Preference, ProxyMode, Service, Settings};
        let p = &self.library.settings.network;
        let pending = self.hub.probes > 0;
        let custom = self.hub.edit_proxy;
        let configured = self.library.catalog.configured();
        stack()
            .child(
                block(I::Globe, "谱面数据")
                    .child(setting(
                        "优先来源",
                        "自动模式根据近期响应速度选择，首次优先国内。",
                        choices(
                            "source-order",
                            &["国内优先", "自动", "官方优先"],
                            p.preference as usize,
                            cx,
                            |s, i, _, cx| {
                                let mut p = s.library.settings.network.clone();
                                p.preference =
                                    [Preference::Domestic, Preference::Auto, Preference::Official]
                                        [i];
                                s.apply_network(p, cx)
                            },
                        ),
                    ))
                    .child(toggle(
                        "data-fallback",
                        "自动切换备用源",
                        "搜索、详情和封面加载失败时尝试另一个来源。",
                        p.fallback,
                        cx,
                        |s, on, cx| {
                            let mut p = s.library.settings.network.clone();
                            p.fallback = on;
                            s.apply_network(p, cx)
                        },
                    ))
                    .child(
                        row()
                            .gap(px(10.))
                            .child(
                                text(
                                    if configured {
                                        "已配置 API v2，按上架日期扫描始终使用官方记录。"
                                    } else {
                                        "官方搜索和详情需要 API v2 凭据，未配置时使用 Sayobot。"
                                    },
                                    12.,
                                    if configured { MUTED } else { GOLD },
                                )
                                .flex_1(),
                            )
                            .child(
                                action("network-account", I::KeyRound, "账号与数据", false)
                                    .on_click(cx.listener(|s, _, _, cx| {
                                        s.settings_page(Section::Account, cx)
                                    })),
                            ),
                    )
                    .child(setting(
                        "谱面文件",
                        "单张、批量和预览共用镜像设置，官网不提供第三方直连下载。",
                        action("network-download", I::Download, "下载设置", false).on_click(
                            cx.listener(|s, _, _, cx| s.settings_page(Section::Downloads, cx)),
                        ),
                    )),
            )
            .child(
                block(I::SlidersHorizontal, "连接策略")
                    .child(setting(
                        "连接超时",
                        "仅限制连接建立时间",
                        choices(
                            "net-timeout",
                            &["3 秒", "5 秒", "10 秒", "15 秒"],
                            Settings::TIMEOUTS
                                .iter()
                                .position(|v| *v == p.timeout)
                                .unwrap_or_default(),
                            cx,
                            |s, i, _, cx| {
                                let mut p = s.library.settings.network.clone();
                                p.timeout = Settings::TIMEOUTS[i];
                                s.apply_network(p, cx)
                            },
                        ),
                    ))
                    .child(setting(
                        "数据请求重试",
                        "连续失败的服务会暂时跳过，30 秒后自动检测。",
                        choices(
                            "net-retries",
                            &["关闭", "1 次", "2 次", "3 次"],
                            p.retries as usize,
                            cx,
                            |s, i, _, cx| {
                                let mut p = s.library.settings.network.clone();
                                p.retries = i as u8;
                                s.apply_network(p, cx)
                            },
                        ),
                    ))
                    .child(rule())
                    .child(setting(
                        "代理",
                        "新请求使用当前代理，下载中的任务不受影响。",
                        choices(
                            "net-proxy",
                            &["跟随系统", "直连", "自定义"],
                            if custom { 2 } else { p.proxy as usize },
                            cx,
                            |s, i, _, cx| {
                                s.hub.edit_proxy = i == 2;
                                if i != 2 {
                                    let mut p = s.library.settings.network.clone();
                                    p.proxy = if i == 0 {
                                        ProxyMode::System
                                    } else {
                                        ProxyMode::Direct
                                    };
                                    s.apply_network(p, cx)
                                }
                            },
                        ),
                    ))
                    .when(custom, |b| {
                        b.child(
                            row()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .child(Input::new(&self.hub.proxy_input)),
                                )
                                .child(
                                    action("apply-proxy", I::Check, "应用代理", true)
                                        .on_click(cx.listener(|s, _, _, cx| s.apply_proxy(cx)))
                                        .test_support(),
                                ),
                        )
                        .child(text(
                            if p.proxy == ProxyMode::Custom {
                                format!("当前代理  {}", p.address)
                            } else {
                                "填写地址后点击应用，支持 HTTP(S) 和 SOCKS5(H) 无密码代理。".into()
                            },
                            12.,
                            MUTED,
                        ))
                    })
                    .when(self.bulk.scan.is_some(), |b| {
                        b.child(text(
                            "扫描中的任务沿用开始时的连接设置，下次启动扫描时生效。",
                            12.,
                            GOLD,
                        ))
                    }),
            )
            .child(
                block(I::Activity, "服务连接")
                    .child(setting(
                        "连接测试",
                        "只检查各站点的 HTTP 响应，不验证账号或下载谱面。",
                        action(
                            "probe-network",
                            I::Activity,
                            if pending {
                                "检测中…"
                            } else {
                                "开始检测"
                            },
                            false,
                        )
                        .on_click(cx.listener(|s, _, _, cx| s.probe_network(cx)))
                        .test_support(),
                    ))
                    .children(Service::ALL.into_iter().map(|service| {
                        let status = self.hub.network_status[service as usize].clone();
                        let (label, color) = match status {
                            Some(v) if v.contains("失败") || v.contains("HTTP") => (v, GOLD),
                            Some(v) => (v, MINT),
                            None if pending => ("检测中…".into(), MUTED),
                            None => ("未检测".into(), FAINT),
                        };
                        row()
                            .child(text(service.label(), 13., INK))
                            .child(space())
                            .child(chip(label, color))
                    })),
            )
    }

    fn account_page(&self, cx: &mut Context<Self>) -> Div {
        let prefs = &self.library.settings;
        let account = &self.library.profile;
        let automatic = account.name.is_empty();
        let mode = account.mode.map_or(0, |m| m as usize + 1);
        let env = self.hub.environment.as_ref();
        let player = env
            .map(|e| e.player.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("未识别");
        let source = [Source::Combined, Source::Local, Source::Web];
        let intervals = [1000, 1500, 3000, 5000];
        let limits = [20, 50, 100];
        let engines = [Engine::Auto, Engine::Official, Engine::Rust];
        let api = &self.library.catalog;
        let api_configured = api.configured();
        let api_note = if self.hub.key_busy {
            "处理中…".into()
        } else if let Some(error) = &api.config_error {
            error.clone()
        } else if let Some(status) = self.hub.key_status.as_ref() {
            status.clone()
        } else if api.vault {
            "已保存到 系统凭据管理器".into()
        } else if let Some(path) = api.config_path() {
            format!("已关联 {}", path.display())
        } else {
            "未配置 · 可使用国内源浏览".into()
        };
        let identity = if automatic {
            format!("本机账号  ·  {player}")
        } else {
            format!("官网查询  ·  {}", account.name)
        };
        stack().child(block(I::UserRound,"玩家与游戏模式")
            .child(row().gap(px(10.)).child(chip(identity,if automatic{MINT}else{BLUE})).child(space())
                .child(button("detect-account").bg(rgb(RAISED)).px(px(12.)).child("使用本机账号")
                    .on_click(cx.listener(|s,_,w,cx|{
                        s.library.profile.name.clear();s.library.profile.mode=None;
                        s.dashboard.input.update(cx,|v,cx|v.set_value("",w,cx));w.focus(&s.focus,cx);s.account_changed(cx);
                    }))))
            .child(row().gap(px(8.)).child(div().min_w_0().flex_1().child(Input::new(&self.dashboard.input).cleanable(true)))
                .child(action("apply-profile",I::Check,"保存账号",false).on_click(cx.listener(|s,_,w,cx|s.apply_profile(w,cx)))))
            .child(text("手动填写用户名或 ID 后，仅查询该玩家的官网资料。清空后保存可恢复本机账号。",12.,FAINT))
            .child(rule())
            .child(setting("默认模式","可跟随客户端",choices("profile-mode-setting",&["跟随游戏","osu!","taiko","catch","mania"],mode,cx,|s,i,_,_|{
                s.library.profile.mode=i.checked_sub(1).map(|v|v as u8);s.invalidate_profile()
            })))
            .child(setting("本机账号的数据来源","合并会从官网补充公开成绩",choices("profile-source",&["合并","本机","官网"],source.iter().position(|v|*v==account.source).unwrap_or(0),cx,move|s,i,_,_|{
                s.library.profile.source=source[i];s.invalidate_profile()
            }))))
        .child(block(I::ChartColumn,"最近游玩")
            .child(toggle("auto-scores","自动刷新成绩","个人数据和练习室会检查本机成绩。合并视图还会每分钟检查官网。",prefs.live,cx,|s,on,_|{s.library.settings.live=on;s.invalidate_profile()}))
            .when(prefs.live,|el|el.child(setting("本机检查间隔","单位为秒",choices("poll",&["1","1.5","3","5"],intervals.iter().position(|v|*v==prefs.refresh_ms).unwrap_or(1),cx,move|s,i,_,_|{s.library.settings.refresh_ms=intervals[i];s.invalidate_profile()}))))
            .child(setting("显示记录上限","官网最多保留 50 条",choices("recent-limit",&["20","50","100"],limits.iter().position(|v|*v==prefs.recent).unwrap_or(2),cx,move|s,i,_,_|{s.library.settings.recent=limits[i];s.invalidate_profile()})))
            .child(toggle("fail-filter","显示未通过成绩","未通过的成绩按已完成部分估算",!prefs.passed_only,cx,|s,on,_|{s.library.settings.passed_only = !on;s.invalidate_profile()})))
        .child(block(I::TrendingUp,"表现分")
            .child(setting("PP 与星级计算方式","影响个人数据和谱面预览。自动模式在游戏组件不可用时仍会提供预估值。",choices("engine",&["自动","仅用游戏","仅用内置"],engines.iter().position(|v|*v==prefs.engine).unwrap_or(0),cx,move|s,i,_,_|{s.library.settings.engine=engines[i];s.invalidate_profile()})))
            .child(toggle("show-fc","显示 FC 预估","满连表现分与本局占比",prefs.fc,cx,|s,on,_|s.library.settings.fc=on))
            .child(toggle("show-ss","显示 SS 理论值","保留本局 Mods，按满分计算",prefs.ss,cx,|s,on,_|s.library.settings.ss=on)))
        .child(block(I::KeyRound,"osu! API v2")
            .child(text(api_note,13.,if api.config_error.is_some(){GOLD}else{MUTED}))
            .child(row().gap(px(8.)).child(div().w(px(122.)).child(Input::new(&self.hub.client_id)))
                .child(div().flex_1().min_w_0().child(Input::new(&self.hub.key_input)))
                .child(action("api-save",I::LockKeyhole,"保存到系统",true).on_click(cx.listener(|s,_,w,cx|s.change_key(true,w,cx)))))
            .child(text("官方搜图、按日期补图、BP、通过进度和常玩歌单使用公开读取权限。凭据仅发送给 osu! 官网。",12.,FAINT))
            .child(row().gap(px(8.))
                .child(action("api-create",I::ExternalLink,"管理 OAuth 应用",false)
                    .on_click(|_,_,cx|cx.open_url("https://osu.ppy.sh/home/account/edit#oauth")))
                .when(!api.vault,|r|r.child(action("api-link",I::FolderOpen,"关联 JSON",false)
                    .on_click(cx.listener(|s,_,_,cx|if !s.hub.key_busy{s.choose_bulk_path(true,cx)}))))
                .when(api_configured,|r|r.child(action("api-test",I::Activity,"测试配置",false)
                    .on_click(cx.listener(|s,_,_,cx|s.verify_key(cx)))))
                .child(space())
                .when(api_configured||api.config_path().is_some(),|r|r.child(button("forget-key").px(px(12.)).text_color(rgb(ACCENT))
                    .child(if api.vault{"清除凭据"}else{"解除关联"}).on_click(cx.listener(|s,_,w,cx|{w.focus(&s.focus,cx);s.confirm(Confirm::Forget,cx)}))))))
    }
}

impl Studio {
    fn shortcuts_page(&self, cx: &mut Context<Self>) -> Div {
        let active = self.hub.binding;
        let mut root=stack().child(text("点击键帽，再按一个新键。Esc 取消改键。导航快捷键固定使用 Ctrl，预览和手速测试使用单键。",13.,MUTED));
        for (idx, title, range) in [
            (0, "页面与搜索", 0..NAV_KEYS),
            (1, "谱面预览", NAV_KEYS..KEY_LABELS.len()),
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
    fn cache_page(&self, cx: &mut Context<Self>) -> Div {
        let inv = &self.hub.inventory;
        let busy = self.hub.cache_busy;
        let policy = self.library.settings.retention;
        let cap = policy.limit();
        let total = inv.total.bytes;
        let denominator = if policy.automatic {
            cap.max(total)
        } else {
            total
        }
        .max(1);
        let colors = [ACCENT, BLUE, MINT, LILAC, GOLD, 0x70b5a2];
        let icons = [
            I::Play,
            I::Image,
            I::UserRound,
            I::ChartSpline,
            I::Database,
            I::TrendingUp,
        ];
        let mut overview = block(I::HardDrive, "本机缓存")
            .child(
                row()
                    .gap(px(9.))
                    .items_baseline()
                    .child(strong(cache::size(total), 28., INK))
                    .child(text(format!("{} 个文件", inv.total.files), 13., MUTED))
                    .child(space())
                    .when(busy, |r| r.child(Spinner::new().color(rgb(ACCENT).into())))
                    .child(
                        tool("refresh-cache", I::RefreshCw, "重新统计")
                            .on_click(cx.listener(|s, _, _, cx| s.refresh_cache(None, cx))),
                    ),
            )
            .child(
                row()
                    .rounded_full()
                    .h(px(9.))
                    .bg(rgb(RAISED))
                    .overflow_hidden()
                    .children(inv.usage.iter().enumerate().map(|(i, stat)| {
                        div()
                            .h_full()
                            .w(relative(stat.bytes as f32 / denominator as f32))
                            .bg(rgb(colors[i]))
                    })),
            )
            .child(text(
                if policy.automatic && cap > 0 {
                    format!(
                        "媒体与资料缓存上限 {} GB · 自动清理保留练习索引和官网成长快照",
                        policy.gib
                    )
                } else {
                    "自动清理保留练习索引和官网成长快照。清理全部缓存也会保留成长快照。".into()
                },
                12.,
                MUTED,
            ));
        for (i, kind) in Kind::ALL.into_iter().enumerate() {
            let usage = inv.usage[i];
            let available = !busy && usage.files > 0;
            overview = overview.child(
                row()
                    .gap(px(11.))
                    .child(
                        row()
                            .justify_center()
                            .size(px(32.))
                            .rounded(px(8.))
                            .bg(rgb(CARD))
                            .child(icon(icons[i], 17., colors[i])),
                    )
                    .child(strong(kind.title(), 13., INK))
                    .child(text(format!("{} 项", usage.files), 12., FAINT))
                    .child(space())
                    .child(text(cache::size(usage.bytes), 13., MUTED))
                    .child(
                        button(("clear-kind", i))
                            .px(px(15.))
                            .h(px(30.))
                            .bg(rgb(CARD))
                            .opacity(if available { 1. } else { 0.4 })
                            .child("清理")
                            .when(available, |btn| {
                                btn.on_click(cx.listener(move |s, _, w, cx| {
                                    w.focus(&s.focus, cx);
                                    s.confirm(
                                        Confirm::Clean(Clean::Only(kind), SystemTime::now()),
                                        cx,
                                    )
                                }))
                            })
                            .test_support(),
                    ),
            );
        }
        let sizes = [0, 1, 3, 5, 10];
        let days = [0, 30, 90, 180];
        let estimate = inv.estimate(Clean::Policy(policy), SystemTime::now());
        let folder = self.hub.cache_root.clone();
        let usage = self.images.usage();
        let (count, bytes) = (usage.count, usage.bytes);
        let memory = self.library.settings.image_mib;
        let limits = crate::preferences::IMAGE_LIMITS_MIB;
        stack()
            .child(
                overview
                    .child(rule())
                    .when(inv.protected > 0, |el| {
                        el.child(text(
                            format!("已跳过 {} 个受保护目录", inv.protected),
                            12.,
                            GOLD,
                        ))
                    })
                    .when_some(self.hub.cache_status.clone(), |el, status| {
                        el.child(text(status, 13., INK))
                    })
                    .child(
                        row()
                            .gap(px(10.))
                            .child(
                                action("cache-dir", I::FolderOpen, "打开缓存目录", false).on_click(
                                    cx.listener(move |s, _, _, cx| {
                                        s.open_directory(folder.clone(), cx);
                                    }),
                                ),
                            )
                            .child(space())
                            .child(
                                action("clear-all", I::Trash, "清理全部缓存", false)
                                    .when(busy || inv.total.files == 0, |el| el.opacity(0.4))
                                    .when(!busy && inv.total.files > 0, |el| {
                                        el.on_click(cx.listener(|s, _, w, cx| {
                                            w.focus(&s.focus, cx);
                                            s.confirm(
                                                Confirm::Clean(Clean::All, SystemTime::now()),
                                                cx,
                                            )
                                        }))
                                    }),
                            ),
                    ),
            )
            .child(
                block(I::Image, "图片内存")
                    .child(
                        row()
                            .gap(px(9.))
                            .items_baseline()
                            .child(strong(
                                format!("{:.1} MiB", bytes as f64 / 1048576.),
                                23.,
                                INK,
                            ))
                            .child(text(format!("共 {count} 张"), 13., MUTED))
                            .child(space())
                            .child(
                                action("release-images", I::Eraser, "释放内存", false)
                                    .on_click(cx.listener(|s, _, _, cx| {
                                        s.images.clear(cx);
                                        s.message("已释放图片内存，磁盘缓存已保留", cx);
                                    }))
                                    .test_support(),
                            ),
                    )
                    .child(bar_track(
                        "image-memory",
                        bytes as f32 / (memory as f32 * 1048576.),
                        PINK,
                        6.,
                    ))
                    .child(
                        row().gap(px(8.)).children(
                            [
                                ("谱面封面", usage.covers, ACCENT),
                                ("预览背景", usage.preview, LILAC),
                                ("本机背景", usage.local_backgrounds, BLUE),
                                ("玩家头像", usage.avatars, MINT),
                            ]
                            .into_iter()
                            .map(|(label, n, color)| {
                                col()
                                    .flex_1()
                                    .min_w_0()
                                    .rounded(px(10.))
                                    .bg(rgb(BG))
                                    .px(px(12.))
                                    .py(px(10.))
                                    .gap(px(5.))
                                    .child(
                                        row()
                                            .gap(px(6.))
                                            .child(div().size(px(6.)).rounded_full().bg(rgb(color)))
                                            .child(text(label, 12., MUTED)),
                                    )
                                    .child(strong(crate::cache::size(n as u64), 15., INK))
                            }),
                        ),
                    )
                    .child(text(
                        "仅统计已解码的图片。共享背景只计一次，释放内存会保留磁盘文件。",
                        12.,
                        FAINT,
                    ))
                    .child(setting(
                        "内存上限",
                        "单位为 MiB，四类图片共用同一上限",
                        choices(
                            "image-mib",
                            &["64", "128", "256", "512"],
                            limits.iter().position(|v| *v == memory).unwrap_or(1),
                            cx,
                            move |s, i, _, cx| {
                                s.library.settings.image_mib = limits[i];
                                s.images.trim(limits[i], cx);
                            },
                        ),
                    ))
                    .child(toggle(
                        "trim-hidden",
                        "最小化时释放图片",
                        "隐藏到托盘时同步释放，恢复窗口后按需重新加载。",
                        self.library.settings.trim_hidden,
                        cx,
                        |s, on, _| s.library.settings.trim_hidden = on,
                    )),
            )
            .child(
                block(I::Timer, "清理策略")
                    .child(toggle(
                        "auto-clean",
                        "自动清理",
                        "启用后，在下次启动或打开缓存页时按下方规则清理，无需再次确认。",
                        policy.automatic,
                        cx,
                        |s, on, _| s.library.settings.retention.automatic = on,
                    ))
                    .child(rule())
                    .child(setting(
                        "容量上限",
                        "单位为 GB",
                        choices(
                            "gib",
                            &["不限", "1", "3", "5", "10"],
                            sizes.iter().position(|n| *n == policy.gib).unwrap_or(3),
                            cx,
                            move |s, i, _, _| s.library.settings.retention.gib = sizes[i],
                        ),
                    ))
                    .child(setting(
                        "保留时间",
                        "自文件最后一次写入开始计算",
                        choices(
                            "days",
                            &["不限", "30 天", "90 天", "180 天"],
                            days.iter().position(|n| *n == policy.days).unwrap_or(2),
                            cx,
                            move |s, i, _, _| s.library.settings.retention.days = days[i],
                        ),
                    ))
                    .child(
                        row()
                            .child(text(
                                format!("按当前规则可释放 {}", cache::size(estimate.bytes)),
                                13.,
                                MUTED,
                            ))
                            .child(space())
                            .child(
                                action("run-policy", I::Eraser, "按规则清理", false)
                                    .when(busy || estimate.files == 0, |el| el.opacity(0.4))
                                    .when(!busy && estimate.files > 0, |el| {
                                        el.on_click(cx.listener(move |s, _, w, cx| {
                                            w.focus(&s.focus, cx);
                                            s.confirm(
                                                Confirm::Clean(
                                                    Clean::Policy(policy),
                                                    SystemTime::now(),
                                                ),
                                                cx,
                                            )
                                        }))
                                    }),
                            ),
                    ),
            )
    }
    fn about_page(&self, cx: &mut Context<Self>) -> Div {
        let env = self.hub.environment.as_ref();
        let diagnostics = format!(
            "osu!fun v{VERSION} · {} {} \nosu!lazer {} · .NET {} · 曲库 {} · PP 组件 {}",
            std::env::consts::OS,
            std::env::consts::ARCH,
            env.and_then(|e| e.version.as_deref()).unwrap_or("未识别"),
            env.and_then(|e| e.runtime.as_deref()).unwrap_or("未识别"),
            if self.bulk.count().is_some() {
                "已识别"
            } else {
                "未就绪"
            },
            if env.is_some_and(|e| e.ready()) {
                "检测通过"
            } else {
                "未就绪"
            }
        );
        stack().child(panel().p(px(23.)).gap(px(16.)).bg(linear_gradient(120.,linear_color_stop(rgb(SOFT),0.),linear_color_stop(rgb(PANEL),1.)))
            .child(row().gap(px(12.)).child(logo()).child(chip(format!("v{VERSION}"),MINT)).child(space())
                .child(action("check-update",I::RefreshCw,if self.hub.updating{"正在检查…"}else{"检查更新"},false)
                    .on_click(cx.listener(|s,_,_,cx|s.check_updates(cx)))))
            .when_some(self.hub.update_status.clone(),|el,msg|el.child(text(msg,13.,INK)))
            .child(text("面向 osu!lazer 的第三方桌面工具，用于浏览、预览和下载谱面，查看成绩与测试手速。",14.,INK))
            .child(row().gap(px(8.))
                .child(external("repo","GitHub",env!("CARGO_PKG_REPOSITORY")))
                .child(external("updates","查看发布版本",concat!(env!("CARGO_PKG_REPOSITORY"),"/releases")))
                .child(external("issues","反馈问题",concat!(env!("CARGO_PKG_REPOSITORY"),"/issues")))))
        .child(block(I::ShieldCheck,"数据与隐私")
            .child(text("查重和成绩分析只读访问曲库。仅在你确认清理或撤销后更新本地曲库。不会上传游戏成绩，玩家查询只读取公开资料、成绩和游玩记录。",13.,MUTED))
            .child(text("谱面数据默认使用 Sayobot，可接入 osu! 官方 API v2。文件由 Sayobot 或 osu.direct 提供，官方凭据仅用于官网授权。",13.,MUTED))
            .child(text(if cfg!(target_os="linux"){"设置与历史默认保存在 ~/.config/osuFun，缓存保存在 ~/.cache/osuFun/cache，可通过 XDG 目录更改。"}else{"设置与下载历史默认保存到 %APPDATA%\\osuFun，缓存保存在 %LOCALAPPDATA%\\osuFun\\cache。"},13.,MUTED)))
        .child(block(I::Info,"运行诊断")
            .child(text("反馈问题时可复制版本和环境信息，帮助排查原因。",13.,MUTED))
            .child(setting("复制诊断信息","不包含用户名、路径、密钥或成绩",
                action("copy-diag",I::Copy,"复制",false).on_click(cx.listener(move|s,_,_,cx|{
                    cx.write_to_clipboard(ClipboardItem::new_string(diagnostics.clone()));s.message("已复制诊断信息",cx)
                })))))
        .child(block(I::BookOpen,"开源组件")
            .child(text("查看本项目使用的开源组件与许可。",13.,MUTED))
            .child(row().gap(px(8.))
                .child(external("gpui-license","GPUI Kit","https://crates.io/crates/gpui-kit"))
                .child(external("rosu-license","rosu-pp","https://crates.io/crates/rosu-pp-gemini"))
                .child(external("lucide","Lucide 许可","https://lucide.dev/license"))))
    }
}
