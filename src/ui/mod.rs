//! GPUI 视图入口。[`Studio`] 保存跨帧状态，`render` 根据当前页构造本帧的元素树。
//! 阅读按钮代码时可以从 `cx.listener` 跳到事件处理函数，再看哪些字段会影响下一次绘制。

mod cards;
mod charts;
mod cleanup;
mod cover;
mod dashboard;
mod detail;
mod library;
mod motion;
mod movie;
mod music;
mod navigation;
mod notice;
mod planner;
mod practice;
mod queue;
mod scroll;
mod settings;
mod speed;
mod viewer;

use crate::{
    api::{self, MODES, Set},
    display::{grouped, timer, timestamp},
    download::{Package, Status},
    studio::{SizeClass, Studio, Tab},
};
use cover::{CoverStyle, cover_image};
use gpui_kit::{
    assets::IconName as I,
    component::{
        Icon, InteractiveElementExt,
        input::{Input, Textarea},
        spinner::Spinner,
        tooltip::Tooltip,
    },
    prelude::FluentBuilder,
    *,
};
use navigation::logo;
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
// 读数和图例使用固定色，不能跟随强调色变成与命中、右键或按早相同的颜色。
const ROSE: u32 = 0xff81ad;
const CORAL: u32 = 0xf97d82;

// 主窗口、迷你播放器和桌面歌词共用配色。每次渲染都从同一份设置同步动效偏好。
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

fn space() -> Div {
    div().flex_1()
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
fn count(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1e6)
    } else if n >= 1000 {
        format!("{:.1}K", n as f64 / 1e3)
    } else {
        n.to_string()
    }
}
/// lazer 记录和官网的满分等级有不同写法，统一使用游戏里显示的字母。
fn grade_style(rank: &str) -> (&'static str, u32) {
    match rank {
        "F" => ("F", 0xf18083),
        "XH" | "SSH" => ("SS", 0xe0ecff),
        "SH" => ("S", 0xe0ecff),
        "X" | "SS" => ("SS", GOLD),
        "S" => ("S", GOLD),
        "A" => ("A", MINT),
        "B" => ("B", BLUE),
        "C" => ("C", LILAC),
        "D" => ("D", ROSE),
        _ => ("—", MUTED),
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
impl Studio {
    /// 顶层页面与编辑器共用入口动效，但使用不同的 ID，面板内刷新不会重播整页动画。
    fn active_page(
        &mut self,
        width: f32,
        height: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let pane = (width * 0.278).clamp(326., 408.);
        let (id, body): (ElementId, Div) = if self.movies.show {
            ("movie-queue-page".into(), self.movie_queue(width, cx))
        } else if let Some(editor) = self.preview.editor.as_ref() {
            (
                "movie-editor-page".into(),
                self.movie_editor(editor, width, height, cx),
            )
        } else if self.preview.is_open() {
            let id = if self.expanded_playback(cx) {
                "viewer-expanded"
            } else {
                "viewer-page"
            };
            (id.into(), self.viewer(pane, cx))
        } else {
            let body = match self.tab {
                Tab::Discover | Tab::Favorites => self.library_view(width - pane, pane, height, cx),
                Tab::Downloads => self.queue(pane, width, cx),
                Tab::Profile => self.dashboard_view(width, height, cx),
                Tab::Speed => self.speed_view(width, height, window, cx),
                Tab::Settings => self.settings_center(width, height, cx),
                Tab::Welcome => self.guide(width, height, cx),
                Tab::Cleanup => self.cleanup_page(pane, width, cx),
                Tab::Music => self.music_page(width, height, window, cx),
                Tab::Practice => self.practice_page(width, height, cx),
                Tab::Movies => self.movie_library(width, height, cx),
            };
            (("page", self.tab as usize).into(), body)
        };
        motion::enter(id, body, 8., 0)
    }
}

/// GPUI 的 viewport 包含窗口阴影。Root 的 WindowBorder 还在每条未贴边的边上画 1px 边框。
/// 平铺、最大化和恢复时各边会独立变化，页面断点和手绘预览都按同一块内容区计算。
fn content_size(window: &Window) -> Size<Pixels> {
    let outer = window.viewport_size();
    let Decorations::Client { tiling } = window.window_decorations() else {
        return outer;
    };
    let pad = gpui_kit::component::window_paddings(window);
    let border = |tiled| if tiled { px(0.) } else { px(1.) };
    size(
        (outer.width - pad.left - pad.right - border(tiling.left) - border(tiling.right))
            .max(px(0.)),
        (outer.height - pad.top - pad.bottom - border(tiling.top) - border(tiling.bottom))
            .max(px(0.)),
    )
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
        let content = content_size(window);
        let viewport = f32::from(content.width);
        let rail = if self.expanded_playback(cx) {
            0.
        } else {
            self.nav_width(viewport)
        };
        let width = viewport - rail;
        let height = f32::from(content.height);
        self.sync_music_controls(window, animate, cx);
        if self.cards.is_some() {
            self.resize_card(self.editor_pixels(window), cx);
        }
        let body = self.active_page(width, height, window, cx);
        col()
            .size_full()
            .relative()
            .bg(rgb(BG))
            .font(crate::platform::ui_font(cx))
            .text_size(px(14.))
            .line_height(px(20.))
            .text_color(rgb(INK))
            .track_focus(&self.focus)
            .on_drag_move(cx.listener(Self::track_file_drag))
            .on_file_drop_exit(cx.listener(|s, _, _, _| s.preview.pending_files = None))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::finish_file_drag))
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
                    .when(rail > 0., |r| r.child(self.sidebar(rail, height, cx)))
                    .child(body),
            )
            .when(self.preview.keys_open, |el| {
                el.when_some(self.visible_playback(), |el, view| {
                    el.child(self.player_keys(view.read(cx), cx))
                })
            })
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
            .when_some(self.toast.as_ref(), |el, note| {
                el.child(self.notice(note, cx))
            })
    }
}
