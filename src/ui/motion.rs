//! 元素的局部过渡。GPUI 根据元素 ID 在相邻帧之间延续动画状态。
//! 列表重排时应使用谱面集 ID 等稳定标识，避免让新卡片接着播放旧卡片的动画。
use super::*;

pub(super) fn enabled() -> bool {
    LOOK.get().2
}

pub(super) fn spring<T: IntoElement + 'static>(
    id: impl Into<ElementId>,
    element: T,
    target: f32,
    start: Option<f32>,
    draw: impl FnOnce(T, f32) -> T + 'static,
) -> AnyElement {
    if !enabled() {
        return draw(element, target).into_any_element();
    }
    let mut animation = SpringAnimation::new(SpringConfig::new(620., 49., 1.))
        .to(target)
        .with_epsilon(0.002);
    if let Some(start) = start {
        animation = animation.from(start);
    }
    element.with_spring(id, animation, draw).into_any_element()
}

pub(super) fn enter<T: IntoElement + Styled + 'static>(
    id: impl Into<ElementId>,
    element: T,
    distance: f32,
    delay_ms: u64,
) -> AnyElement {
    if !enabled() {
        return element.into_any_element();
    }
    let total = 210 + delay_ms;
    element
        .with_animation(
            id,
            Animation::new(Duration::from_millis(total)),
            move |el, t| {
                let p = ((t * total as f32 - delay_ms as f32) / 210.).clamp(0., 1.);
                let rest = (1. - p).powi(3);
                el.top(px(rest * distance)).opacity(1. - rest * 0.64)
            },
        )
        .into_any_element()
}

pub(super) fn fill_bar(id: impl Into<ElementId>, value: f32, color: u32) -> AnyElement {
    spring(
        id,
        div().h_full().rounded_full().bg(rgb(color)),
        value.clamp(0., 1.),
        Some(0.),
        |bar, v| bar.w(relative(v.clamp(0., 1.))),
    )
}

/// 父按钮提供稳定 ID 和完整点击范围，只有滑块和底色参与动画。
pub(super) fn toggle(on: bool) -> AnyElement {
    spring(
        "toggle-position",
        div()
            .relative()
            .w(px(32.))
            .h(px(18.))
            .flex_shrink_0()
            .rounded_full()
            .bg(rgb(FAINT)),
        if on { 1. } else { 0. },
        None,
        |track, t| {
            let t = t.clamp(0., 1.);
            track
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .rounded_full()
                        .bg(rgb(MINT).opacity(t)),
                )
                .child(
                    div()
                        .absolute()
                        .left(px(3. + 14. * t))
                        .top(px(3.))
                        .size(px(12.))
                        .rounded_full()
                        .bg(rgb(BG)),
                )
        },
    )
}

pub(super) fn selection(on: bool, color: u32) -> AnyElement {
    spring(
        "selection-fill",
        div().absolute().inset_0().rounded(px(8.)).bg(rgb(color)),
        if on { 1. } else { 0. },
        None,
        |el, t| {
            let p = t.clamp(0., 1.);
            el.opacity(p).mx(px(5. * (1. - p)))
        },
    )
}

// Mounted inside the button so it shares the parent's stable ID and hit area.
// Only the translucent overlay changes, never the size of the click target.
#[derive(IntoElement)]
pub(super) struct Hover {
    pub radius: Pixels,
}

impl RenderOnce for Hover {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let hover = window.use_keyed_state("hovered", cx, |_, _| false);
        let target = if *hover.read(cx) { 1. } else { 0. };
        let layer = div()
            .id("highlight")
            .absolute()
            .inset_0()
            .rounded(self.radius)
            .bg(rgba(0xffffff12))
            .on_hover(move |on, window, cx| {
                hover.update(cx, |v, _| *v = *on);
                window.refresh();
            });
        spring("hover-transition", layer, target, None, |el, p| {
            el.opacity(p.clamp(0., 1.))
        })
    }
}
