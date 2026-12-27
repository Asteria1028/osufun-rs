//! 设置中心的导航、确认弹窗和通用控件。各页仅组合设置项。
mod about;
mod account;
mod appearance;
mod connection;
mod setup;
mod storage;
#[cfg(all(test, feature = "ui-tests"))]
mod tests;

use super::*;
use crate::{
    cache::{self, Clean, Kind},
    preferences::{KEY_LABELS, NAV_KEYS, Scrolling},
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
        .min_w_0()
        .child(text(label, 12., color).min_w_0().truncate())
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
            .when(active == Section::Account, |r| {
                r.child(
                    action("jump-official", I::KeyRound, "官网连接", false)
                        .on_click(cx.listener(|s, _, w, cx| {
                            w.focus(&s.focus, cx);
                            s.hub.scroll.scroll_to_bottom();
                            cx.notify();
                        }))
                        .test_support(),
                )
            })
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
                    .min_w_0()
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
                                // 长文件名、路径和说明不能决定横向尺寸。把滚动条留白计入页宽。
                                .child(motion::enter(
                                    ("category-page", active as usize),
                                    page.w_full().min_w_0().pr(px(20.)).pb(px(26.)),
                                    6.,
                                    0,
                                )),
                        ),
                    ),
            );
        row()
            .flex_1()
            .min_w_0()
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
                        "将移除保存在系统中的官网凭据。按日期补图和查询官网数据需要重新配置。"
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
