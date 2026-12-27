//! GPUI 视图入口。[`Studio`] 保存跨帧状态，`render` 根据当前页构造本帧的元素树。
//! 阅读按钮代码时可以从 `cx.listener` 跳到事件处理函数，再看哪些字段会影响下一次绘制。

mod cards;
mod charts;
mod cleanup;
mod dashboard;
mod detail;
mod library;
mod motion;
mod movie;
mod music;
mod planner;
mod practice;
mod queue;
mod scroll;
mod settings;
mod speed;
mod viewer;

use crate::{
    api::{self, MODES, Set},
    download::{Package, Status},
    studio::{SizeClass, Studio, Tab},
};
use gpui_kit::{
    assets::IconName as I,
    component::{
        Icon, InteractiveElementExt, TitleBar,
        input::{Input, Textarea},
        scroll::{Scrollbar, ScrollbarHandle, ScrollbarMode},
        spinner::Spinner,
        tooltip::Tooltip,
    },
    prelude::FluentBuilder,
    *,
};
use std::time::Duration;

pub const BG: u32 = 0x101117;
pub const PINK: u32 = 0xff6699;
const ACCENT: u32 = 0xff80ac;
const SOFT: u32 = 0x432439;
const PANEL: u32 = 0x181921;
const CARD: u32 = 0x20212c;
const RAISED: u32 = 0x2a2c39;
const HOVER: u32 = 0x353744;
const LINE: u32 = 0x30313f;
const INK: u32 = 0xf5f5fc;
const MUTED: u32 = 0xabb0c4;
const FAINT: u32 = 0x878ca4;
const MINT: u32 = 0x6ee5c4;
const GOLD: u32 = 0xffcd78;
const BLUE: u32 = 0x68cdff;
const LILAC: u32 = 0xc5a4ff;

// 目前只有一个应用窗口。render 先写入本帧的配色和动效偏好，辅助函数再按需读取。
// thread_local! 按线程隔离，多窗口共用 UI 线程时不能靠它区分各个窗口的主题。
thread_local! {static LOOK:std::cell::Cell<(usize,usize,bool)>=const {std::cell::Cell::new((0,0,true))};}
const COLORS: [[u32; 3]; 4] = [
    [PINK, ACCENT, SOFT],
    [0x9b87ff, 0xc2afff, 0x352951],
    [0x42cfa9, 0x7be4c6, 0x173d38],
    [0x60afff, 0x94cdff, 0x1c3653],
];
fn rgb(hex: u32) -> Rgba {
    let (theme, accent, _) = LOOK.get();
    let colors = COLORS[accent];
    let tone = match hex {
        PINK => colors[0],
        ACCENT => colors[1],
        SOFT => colors[2],
        BG => [BG, 0x0b1321, 0x111213][theme],
        PANEL => [PANEL, 0x111e31, 0x1b1d20][theme],
        CARD => [CARD, 0x17273d, 0x242629][theme],
        RAISED => [RAISED, 0x22344c, 0x303336][theme],
        LINE => [LINE, 0x29405d, 0x383a3d][theme],
        HOVER => [HOVER, 0x2c4664, 0x424447][theme],
        _ => hex,
    };
    gpui_kit::rgb(tone)
}
fn panel() -> Div {
    col()
        .min_w_0()
        .rounded(px(15.))
        .bg(rgb(PANEL))
        .border_1()
        .border_color(rgb(LINE))
}
fn bar_track(id: impl Into<ElementId>, ratio: f32, color: u32, height: f32) -> Div {
    div()
        .h(px(height))
        .flex_shrink_0()
        .rounded_full()
        .bg(rgb(RAISED))
        .overflow_hidden()
        .child(motion::fill_bar(id, ratio, color))
}
fn caption(i: I, label: impl Into<SharedString>) -> Div {
    row()
        .gap(px(8.))
        .child(icon(i, 16., ACCENT))
        .child(strong(label, 14., INK))
}

fn row() -> Div {
    div().flex().flex_row().items_center()
}
fn col() -> Div {
    div().flex().flex_col()
}

// The bar must be a sibling of the viewport. As a child of the moving content
// it would inherit the scroll offset and get clipped when dragged down.
fn with_scrollbar(
    id: &'static str,
    handle: &(impl ScrollbarHandle + Clone),
    viewport: impl IntoElement,
) -> Div {
    div()
        .relative()
        .flex_1()
        .min_h_0()
        .min_w_0()
        .overflow_hidden()
        .child(viewport)
        .child(
            Scrollbar::vertical(handle)
                .id(id)
                .mode(ScrollbarMode::Always)
                .styles(|s| {
                    s.track(|t| {
                        t.width(px(14.))
                            .bg(transparent_black())
                            .border_color(transparent_black())
                    })
                    .track_hover(|t| t.bg(transparent_black()))
                    .track_active(|t| t.bg(transparent_black()))
                    .thumb(|t| {
                        t.bg(rgb(0x56596e))
                            .width(px(6.))
                            .radius(px(5.))
                            .min_length(px(38.))
                    })
                    .thumb_hover(|t| t.bg(rgb(0x959ab0)).width(px(9.)))
                    .thumb_active(|t| t.bg(rgb(PINK)).width(px(9.)))
                }),
        )
}
fn space() -> Div {
    div().flex_1()
}

/// 图片和覆盖它的渐变需要共用父容器的四条边。嵌套的百分比高度在
/// 150% 缩放下会独立取整，滚动到半像素时可能多画一行未遮暗的原图。
fn cover_image(image: std::sync::Arc<RenderImage>, top: f32, bottom: f32) -> Img {
    img(image)
        .absolute()
        .inset_0()
        .size_full()
        .rounded_t(px(top))
        .rounded_b(px(bottom))
        .object_fit(ObjectFit::Cover)
}
fn text(value: impl Into<SharedString>, sz: f32, hex: u32) -> Div {
    div()
        .text_size(px(sz))
        .line_height(px(sz * 1.42))
        .text_color(rgb(hex))
        .child(value.into())
}
fn strong(value: impl Into<SharedString>, sz: f32, hex: u32) -> Div {
    text(value, sz, hex).font_weight(FontWeight::SEMIBOLD)
}
fn icon(i: I, sz: f32, hex: u32) -> Icon {
    Icon::new(i).size(px(sz)).text_color(rgb(hex))
}
fn fade<T: IntoElement + Styled + 'static>(id: impl Into<ElementId>, el: T) -> impl IntoElement {
    if !LOOK.get().2 {
        return el.into_any_element();
    }
    el.with_animation(
        id,
        Animation::new(Duration::from_millis(240)).with_easing(ease_out_quint()),
        |el, p| el.opacity(0.15 + 0.85 * p),
    )
    .into_any_element()
}
fn button(id: impl Into<ElementId>) -> Stateful<Div> {
    button_base(id).hover(|s| s.bg(rgb(HOVER)))
}
fn button_base(id: impl Into<ElementId>) -> Stateful<Div> {
    button_with_radius(id, px(9.))
}
fn circle_button(id: impl Into<ElementId>, diameter: f32) -> Stateful<Div> {
    button_with_radius(id, px(diameter / 2.)).size(px(diameter))
}
fn button_with_radius(id: impl Into<ElementId>, radius: Pixels) -> Stateful<Div> {
    row()
        .id(id)
        .flex_shrink_0()
        .justify_center()
        .gap(px(7.))
        .h(px(34.))
        .rounded(radius)
        .cursor_pointer()
        .text_color(rgb(INK))
        .text_size(px(13.))
        .font_weight(FontWeight::MEDIUM)
        .active(|s| s.opacity(0.73))
        .when(motion::enabled(), |el| el.child(motion::Hover { radius }))
}
fn action(
    id: impl Into<ElementId>,
    i: I,
    label: impl Into<SharedString>,
    primary: bool,
) -> Stateful<Div> {
    button_base(id)
        .hover(|s| s.bg(rgb(if primary { ACCENT } else { HOVER })))
        .px(px(14.))
        .when(primary, |b| b.bg(rgb(PINK)).text_color(rgb(0x250f1d)))
        .when(!primary, |b| b.bg(rgb(RAISED)))
        .child(Icon::new(i).size(px(16.)))
        .child(label.into())
}
fn tool(id: impl Into<ElementId>, i: I, hint: &'static str) -> Stateful<Div> {
    button(id)
        .size(px(34.))
        .text_color(rgb(MUTED))
        .child(Icon::new(i).size(px(17.)))
        .tooltip(move |w, cx| Tooltip::new(hint).build(w, cx))
}
/// 详细口径放在标题旁边，保留信息入口且不占用正文行。
fn info_tip(id: impl Into<ElementId>, hint: impl Into<SharedString>) -> Stateful<Div> {
    let hint = hint.into();
    row()
        .id(id)
        .size(px(22.))
        .flex_shrink_0()
        .rounded_full()
        .justify_center()
        .hover(|s| s.bg(rgb(RAISED)))
        .child(icon(I::Info, 14., MUTED))
        .tooltip(move |w, cx| Tooltip::new(hint.clone()).build(w, cx))
}

fn rule() -> Div {
    div().w_full().h(px(1.)).flex_shrink_0().bg(rgb(LINE))
}
fn divider() -> Div {
    div().h(px(19.)).w(px(1.)).bg(rgb(LINE)).flex_shrink_0()
}
fn timer(s: u32) -> String {
    format!("{}:{:02}", s / 60, s % 60)
}
fn count(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1e6)
    } else if n >= 1000 {
        format!("{:.1}K", n as f64 / 1e3)
    } else {
        n.to_string()
    }
}
fn stars(v: f32) -> u32 {
    match v {
        n if n < 2. => 0x73b8ff,
        n if n < 3. => MINT,
        n if n < 4. => GOLD,
        n if n < 5.5 => 0xff9161,
        n if n < 6.5 => 0xff699a,
        _ => 0xbc97ff,
    }
}
fn status(map: &Set) -> Div {
    let hex = match map.approved {
        1 | 2 => MINT,
        3 => 0x80c6ff,
        4 => ACCENT,
        _ => GOLD,
    };
    row()
        .gap(px(5.))
        .bg(rgba(0x0c101bdc))
        .rounded(px(6.))
        .px(px(8.))
        .h(px(22.))
        .child(div().size(px(5.)).rounded_full().bg(rgb(hex)))
        .child(strong(map.status(), 11., hex))
}
fn installed_badge(id: &'static str, sid: u32) -> impl IntoElement {
    row()
        .id((id, sid as usize))
        .flex_shrink_0()
        .h(px(22.))
        .px(px(6.))
        .gap(px(3.))
        .rounded(px(6.))
        .bg(rgba(0x0a2927ee))
        .child(icon(I::CircleCheck, 13., MINT))
        .child(strong("已入库", 11., MINT))
        .tooltip(|w, cx| Tooltip::new("本机 osu!lazer 曲库中已有这个谱面集").build(w, cx))
        .test_support()
}

fn loading(msg: impl Into<SharedString>) -> Div {
    row()
        .size_full()
        .justify_center()
        .gap(px(10.))
        .child(Spinner::new().color(rgb(PINK).into()))
        .child(text(msg, 14., MUTED))
}
fn empty(i: I, title: &str, msg: &str) -> Div {
    col()
        .items_center()
        .justify_center()
        .gap(px(10.))
        .px(px(30.))
        .min_w_0()
        .child(
            row()
                .size(px(52.))
                .flex_shrink_0()
                .justify_center()
                .rounded(px(17.))
                .bg(linear_gradient(
                    135.,
                    linear_color_stop(rgb(SOFT), 0.),
                    linear_color_stop(rgb(CARD), 1.),
                ))
                .child(icon(i, 25., ACCENT)),
        )
        .child(strong(title.to_owned(), 17., INK))
        .child(
            text(msg.to_owned(), 13., MUTED)
                .max_w(px(480.))
                .text_center(),
        )
}
fn logo() -> Div {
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
    fn nav_width(&self, width: f32) -> f32 {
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

    fn sidebar(&self, width: f32, cx: &mut Context<Self>) -> Div {
        let compact = width < 100.;
        let active = self.library.jobs.iter().filter(|j| j.active()).count();
        let mut rail = col()
            .w(px(width))
            .flex_shrink_0()
            .min_h_0()
            .bg(rgb(PANEL))
            .border_r_1()
            .border_color(rgb(LINE))
            .px(px(if compact { 7. } else { 12. }))
            .py(px(16.))
            .gap(px(5.));
        let tabs = [
            (Tab::Discover, I::Compass, "发现谱面"),
            (Tab::Favorites, I::Heart, "我的收藏"),
            (Tab::Downloads, I::Download, "下载队列"),
            (Tab::Profile, I::UserRound, "个人数据"),
            (Tab::Speed, I::Keyboard, "手速测试"),
            (Tab::Cleanup, I::HardDrive, "曲库清理"),
            (Tab::Practice, I::Crosshair, "练习室"),
        ];
        for (index, (tab, i, label)) in tabs.into_iter().enumerate() {
            if index == 0 || index == 3 {
                if index == 3 {
                    rail = rail.child(rule().my(px(9.)));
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
            let count = if active > 99 {
                "99+".to_string()
            } else {
                active.to_string()
            };
            let entry = button(("tab", index))
                .relative()
                .w_full()
                .h(px(if compact { 54. } else { 44. }))
                .when(compact, |b| b.flex_col().gap(px(4.)))
                .when(!compact, |b| b.justify_start().gap(px(10.)).px(px(12.)))
                .child(motion::selection(on, SOFT))
                .child(icon(i, if compact { 20. } else { 18. }, color))
                .child(strong(label, if compact { 11.5 } else { 14. }, color))
                .when(tab == Tab::Downloads && active > 0, |b| {
                    b.when(!compact, |b| b.child(space())).child(
                        div()
                            .when(compact, |d| d.absolute().top(px(1.)).right(px(2.)))
                            .child(motion::enter(
                                ("queue-count", active),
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
        let hint = self.bulk.library_status.clone();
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
                })),
        )
    }

    fn header_search(&self, width: f32, cx: &mut Context<Self>) -> Div {
        if self.profile_search_visible() {
            return self.profile_search(width, cx);
        }
        let submitted_search = !matches!(self.tab, Tab::Cleanup | Tab::Music | Tab::Practice)
            && !self.query.text.is_empty();
        row()
            .occlude()
            .w(px((width * 0.34).clamp(280., 498.)))
            .h(px(36.))
            .rounded(px(10.))
            .bg(rgb(CARD))
            .border_1()
            .border_color(rgb(LINE))
            .px(px(12.))
            .gap(px(6.))
            .child(icon(I::Search, 16., MUTED))
            .when(
                matches!(self.tab, Tab::Cleanup | Tab::Music | Tab::Practice),
                |r| {
                    r.child(
                        strong("本机", 11., ACCENT)
                            .bg(rgb(SOFT))
                            .rounded(px(5.))
                            .px(px(5.))
                            .py(px(2.)),
                    )
                },
            )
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

    fn header(&self, width: f32, cx: &mut Context<Self>) -> impl IntoElement {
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
        if self.tab == Tab::Welcome || !self.library.settings.onboarded {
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
                    .when(!self.movies.jobs.is_empty(), |r| {
                        r.child(self.queue_badge(cx))
                    }),
            )
            .child(self.header_search(width, cx))
            .child(
                row()
                    .flex_1()
                    .justify_end()
                    .gap(px(8.))
                    .mr(px(12.))
                    .when(mini, |r| r.child(self.mini_player(width, cx)))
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
                    .child(divider()),
            )
    }

    fn cover(&self, sid: u32, class: SizeClass, online: bool, top: f32, bottom: f32) -> Div {
        let colors = [0x342042, 0x1b4457, 0x48334b, 0x25284e, 0x284050];
        div()
            .absolute()
            .inset_0()
            .rounded_t(px(top))
            .rounded_b(px(bottom))
            .overflow_hidden()
            .bg(linear_gradient(
                135.,
                linear_color_stop(rgb(colors[sid as usize % colors.len()]), 0.),
                linear_color_stop(rgb(CARD), 1.),
            ))
            .child(
                row()
                    .size_full()
                    .justify_center()
                    .child(icon(I::Music2, 32., FAINT)),
            )
            .when_some(self.images.cover(sid, class, online), |el, p| {
                el.child(fade(("art", sid as usize), cover_image(p, top, bottom)))
            })
    }

    fn packages(&self, cx: &mut Context<Self>) -> Div {
        row()
            .gap(px(4.))
            .rounded(px(9.))
            .p(px(4.))
            .bg(rgb(BG))
            .children(
                Package::OPTIONS
                    .into_iter()
                    .enumerate()
                    .map(|(index, kind)| {
                        let on = if self.tab == Tab::Downloads {
                            self.bulk.kind
                        } else {
                            self.library.kind
                        } == kind;
                        button(("package", index))
                            .flex_1()
                            .h(px(30.))
                            .child(motion::selection(on, SOFT))
                            .child(kind.title())
                            .text_color(rgb(if on { ACCENT } else { MUTED }))
                            .on_click(cx.listener(move |s, _, _, cx| {
                                if s.bulk.scan.is_some() {
                                    return;
                                }
                                s.bulk.summary = None;
                                s.bulk.kind = kind;
                                if s.tab != Tab::Downloads {
                                    s.library.kind = kind;
                                    s.save(cx)
                                }
                                s.show_options = false;
                                cx.notify();
                            }))
                            .test_support()
                    }),
            )
    }
}

impl Render for Studio {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // cx.notify() 通知 GPUI 状态已变化。真正构造界面时才清空上一帧的可见图片标记。
        self.images.begin_frame();
        let prefs = &self.library.settings;
        let animate = prefs.animations && !cx.reduce_motion();
        let old = LOOK.replace((prefs.palette, prefs.accent, animate));
        if old.0 != prefs.palette || old.1 != prefs.accent {
            let theme = gpui_kit::component::Theme::global_mut(cx);
            theme.primary = rgb(PINK).into();
            theme.ring = rgb(PINK).into();
            theme.background = rgb(BG).into();
        }
        let viewport = f32::from(window.viewport_size().width);
        let rail = self.nav_width(viewport);
        let width = viewport - rail;
        let height = f32::from(window.viewport_size().height);
        let visible = window.is_visible();
        self.music.animate(
            (self.tab == Tab::Music || self.music.clip.is_some())
                && !self.preview.is_open()
                && visible
                && animate,
        );
        // 拖动时滑块由用户控制，松开后才恢复用音频进度更新滑块，避免两个来源互相拉扯。
        if visible && !self.music.scrubbing && (self.tab == Tab::Music || self.music.clip.is_some())
        {
            let fraction = self
                .music
                .duration
                .filter(|d| !d.is_zero())
                .map_or(0., |d| {
                    (self.music.position.as_secs_f32() / d.as_secs_f32()).clamp(0., 1.)
                });
            if self.music.timeline.read(cx).value().end() != fraction {
                self.music
                    .timeline
                    .update(cx, |slider, cx| slider.set_value(fraction, window, cx));
            }
        }
        let pane = (width * 0.278).clamp(326., 408.);
        let body = if self.movies.show {
            self.movie_queue(width, cx)
        } else if let Some(editor) = self.preview.editor.as_ref() {
            self.movie_editor(editor, width, height, cx)
        } else if self.preview.is_open() {
            self.viewer(pane, cx)
        } else if self.tab == Tab::Welcome {
            self.guide(width, height, cx)
        } else if self.tab == Tab::Cleanup {
            self.cleanup_page(pane, width, cx)
        } else if self.tab == Tab::Practice {
            self.practice_page(width, height, cx)
        } else if self.tab == Tab::Settings {
            self.settings_center(width, height, cx)
        } else if self.tab == Tab::Downloads {
            self.queue(pane, width, cx)
        } else if self.tab == Tab::Profile {
            self.dashboard_view(width, height, cx)
        } else if self.tab == Tab::Music {
            self.music_page(width, height, cx)
        } else if self.tab == Tab::Speed {
            self.speed_view(width, height, window, cx)
        } else {
            self.library_view(width - pane, pane, height, cx)
        };
        col()
            .size_full()
            .relative()
            .bg(rgb(BG))
            .font(Font {
                fallbacks: Some(FontFallbacks::from_fonts(vec![
                    "Microsoft YaHei UI".into(),
                    "Yu Gothic UI".into(),
                ])),
                ..font("Segoe UI")
            })
            .text_size(px(14.))
            .line_height(px(20.))
            .text_color(rgb(INK))
            .track_focus(&self.focus)
            .on_drop(cx.listener(Self::drop_replay))
            .on_key_down(cx.listener(Self::on_key))
            .on_key_up(cx.listener(Self::on_key_up))
            .child(self.header(viewport, cx))
            .child(
                row()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .items_stretch()
                    .when(rail > 0., |r| r.child(self.sidebar(rail, cx)))
                    .child(motion::enter(
                        (
                            "page",
                            if self.preview.is_open() {
                                9
                            } else {
                                self.tab as usize
                            },
                        ),
                        body,
                        8.,
                        0,
                    )),
            )
            .when(self.cleanup.writing, |el| {
                el.child(
                    div()
                        .id("library-busy")
                        .absolute()
                        .inset_0()
                        .occlude()
                        .bg(rgba(0x060713dd))
                        .child(loading("正在验证并更新曲库，请勿启动游戏…")),
                )
            })
            .when_some(self.hub.confirmed, |el, confirm| {
                el.child(fade("confirm-dialog", self.settings_dialog(confirm, cx)))
            })
            .when_some(self.toast.clone(), |el, msg| {
                el.child(
                    row()
                        .absolute()
                        .bottom(px(48.))
                        .left_0()
                        .right_0()
                        .justify_center()
                        .child(motion::enter(
                            ("toast", self.toast_id),
                            row()
                                .gap(px(10.))
                                .px(px(18.))
                                .py(px(11.))
                                .rounded(px(12.))
                                .shadow_lg()
                                .bg(rgb(HOVER))
                                .border_1()
                                .border_color(rgb(0x494959))
                                .child(icon(I::Info, 16., ACCENT))
                                .child(text(msg, 13., INK).max_w(px(520.))),
                            12.,
                            0,
                        )),
                )
            })
    }
}
