//! 大窗口中直接定位相邻失分。列表只保存屏内的判定快照和播放器弱引用。
use super::*;

const ROW: f32 = 34.;
const MAX_ROWS: usize = 12;

fn visible_range(height: f32, total: usize, selected: usize) -> Option<std::ops::Range<usize>> {
    // 先给顶部读数与下方直方图留足空间，避免在常用小窗引入第二个滚动区。
    let capacity = ((height - 770.) / ROW).floor() as usize;
    if capacity < 3 || total < 2 || selected >= total {
        return None;
    }
    let count = capacity.min(MAX_ROWS).min(total);
    let first = selected.saturating_sub(count / 2).min(total - count);
    Some(first..first + count)
}

#[derive(Clone, PartialEq)]
struct Selection {
    filter: Filter,
    range: std::ops::Range<usize>,
    current: usize,
    total: usize,
    look: (usize, usize, bool),
}

struct Nearby {
    player: WeakEntity<Playback>,
    selection: Selection,
    events: Vec<Event>,
    hovering: bool,
}

pub(super) fn panel(
    track: &ReplayTrack,
    filter: Filter,
    indices: &[usize],
    current: usize,
    window: &mut Window,
    cx: &mut Context<Playback>,
) -> Option<impl IntoElement + use<>> {
    let range = visible_range(
        f32::from(window.viewport_size().height),
        indices.len(),
        current,
    )?;
    let height = 26. + ROW * range.len() as f32;
    let mut selection = Selection {
        filter,
        range,
        current,
        total: indices.len(),
        look: LOOK.get(),
    };
    let player = cx.weak_entity();
    let events_in = |range: std::ops::Range<usize>| {
        indices[range]
            .iter()
            .map(|&id| track.judgements.events[id])
            .collect::<Vec<_>>()
    };
    // 播放时每帧重绘画布，但选中事件未变化时复用整块列表。视图离开后由 GPUI 释放。
    let view = window.use_keyed_state("review-nearby-state", cx, |_, _| Nearby {
        player: player.clone(),
        events: events_in(selection.range.clone()),
        selection: selection.clone(),
        hovering: false,
    });
    let old = view.read(cx);
    let changed = old.player.entity_id() != player.entity_id()
        || old.selection.filter != filter
        || old.selection.total != indices.len();
    // 鼠标在列表内时只更新选中态，锁住各行的点击目标。移出后再跟随时间轴。
    if old.hovering && !changed && old.selection.range.len() == selection.range.len() {
        selection.range = old.selection.range.clone();
    }
    if changed || old.selection != selection {
        view.update(cx, |state, cx| {
            if changed || state.selection.range != selection.range {
                state.events = events_in(selection.range.clone());
            }
            state.player = player;
            state.selection = selection;
            cx.notify();
        });
    }
    let hover = view.clone();
    Some(
        div()
            .id("review-nearby")
            .w_full()
            .h(px(height))
            .flex_shrink_0()
            .on_hover(move |on, _, cx| {
                hover.update(cx, |s, cx| {
                    s.hovering = *on;
                    if !on {
                        cx.notify();
                    }
                });
            })
            .child(view.cached(StyleRefinement::default().size_full()))
            .test_support(),
    )
}

impl Render for Nearby {
    fn render(&mut self, _w: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let s = &self.selection;
        let filter = s.filter;
        let heading = row()
            .h(px(22.))
            .justify_between()
            .child(caption(I::ListOrdered, "附近失分"))
            .child(text(
                format!("{}–{} / {}", s.range.start + 1, s.range.end, s.total),
                11.,
                MUTED,
            ));
        col().size_full().gap(px(4.)).child(heading).children(
            s.range.clone().zip(&self.events).map(|(i, event)| {
                let (grade, color) = category(Filter::classify(event).unwrap_or(filter));
                let player = self.player.clone();
                let selected = s.current == i;
                button(("review-jump", i))
                    .w_full()
                    .h(px(30.))
                    .px(px(9.))
                    .gap(px(8.))
                    .bg(rgb(if selected { SOFT } else { CARD }))
                    .child(
                        strong(timestamp(event.ms), 12., if selected { INK } else { MUTED })
                            .min_w(px(64.)),
                    )
                    .child(
                        text(
                            format!("#{}  ·  {}", event.object + 1, part(event)),
                            12.,
                            INK,
                        )
                        .min_w_0()
                        .flex_1()
                        .truncate(),
                    )
                    .child(strong(grade, 12., color))
                    .child(icon(
                        I::Crosshair,
                        13.,
                        if selected { ACCENT } else { FAINT },
                    ))
                    .on_click(move |_, w, cx| {
                        let _ = player.update(cx, |p, cx| {
                            if p.review.active_aim() && p.review.filter == filter {
                                p.locate_review_event(i, w, cx);
                            }
                        });
                    })
                    .test_support()
            }),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{MAX_ROWS, visible_range};

    #[test]
    fn adjacent_losses_are_bounded_and_track_both_ends() {
        assert_eq!(visible_range(850., 100, 2), None);
        assert_eq!(visible_range(1440., 0, 0), None);
        assert_eq!(visible_range(908., 20, 0), Some(0..4));
        assert_eq!(visible_range(908., 20, 19), Some(16..20));
        assert_eq!(visible_range(2000., 2, 1), Some(0..2));
        let huge = visible_range(2160., 500_000, 499_999).unwrap();
        assert_eq!(huge.len(), MAX_ROWS);
        assert_eq!(huge.end, 500_000);
    }
}
