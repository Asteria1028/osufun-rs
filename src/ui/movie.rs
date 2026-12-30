//! 导出编辑页。拖动 HUD 和时间轴只更新选区，松开鼠标后再绘制一帧预览。
mod adjust;
mod layout;
mod library;
mod output;
mod profile;
mod queue;
mod trim;

use super::*;
use crate::{
    preview::export::{
        Codec, Encoder, FPS, Glow, HEIGHTS, Renderer, SAMPLES,
        layout::{Item, Layout},
    },
    studio::movie::{Editor, Job, Page, Section, Status},
};
use std::{cell::Cell, rc::Rc, sync::atomic::Ordering};

fn group(title: impl Into<SharedString>) -> Div {
    col()
        .flex_shrink_0()
        .gap(px(7.))
        .child(strong(title, 13., INK))
}
fn option(id: impl Into<ElementId>, label: impl Into<SharedString>, on: bool) -> Stateful<Div> {
    button(id)
        .flex_1()
        .min_w_0()
        .h(px(30.))
        .relative()
        .bg(rgb(CARD))
        .child(motion::selection(on, SOFT))
        .child(strong(label, 12., if on { ACCENT } else { MUTED }).truncate())
}

fn cycle<T: Copy + Eq>(all: &[T], value: T) -> T {
    let i = all.iter().position(|v| *v == value).unwrap_or_default();
    all[(i + 1) % all.len()]
}

impl Studio {
    pub(super) fn movie_editor(
        &self,
        e: &Editor,
        width: f32,
        height: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let menu = if width < 970. { 284. } else { 322. };
        let w = (width - menu - 81.)
            .min((height - 291.) * 16. / 9.)
            .max(318.);
        let h = w * 9. / 16.;
        let ready = e.ready();
        let back = if self.preview.direct_edit {
            "返回录像库"
        } else {
            "返回回放"
        };
        let top = row()
            .gap(px(9.))
            .flex_shrink_0()
            .child(
                action("exit-movie", I::ArrowLeft, back, false)
                    .tooltip({
                        let detail = matches!(e.page, Page::Adjust(_));
                        move |w, cx| {
                            Tooltip::new(if detail {
                                back.to_string()
                            } else {
                                format!("{back}  Esc")
                            })
                            .build(w, cx)
                        }
                    })
                    .bg(rgb(CARD))
                    .on_click(cx.listener(|s, _, w, cx| {
                        w.focus(&s.focus, cx);
                        s.exit_movie(cx)
                    }))
                    .test_support(),
            )
            .child(divider())
            .child(strong("导出视频", 19., INK))
            .child(
                text(e.input.track.title.clone(), 13., MUTED)
                    .min_w_0()
                    .truncate(),
            )
            .child(space())
            .when(e.rendering, |r| {
                r.child(Spinner::new().color(rgb(PINK).into()))
            })
            .when(!self.movies.jobs.is_empty(), |r| {
                r.child(
                    button("show-movies")
                        .px(px(9.))
                        .bg(rgb(CARD))
                        .child(text(
                            match self.movies.active() {
                                0 => "导出队列".to_owned(),
                                n => format!("队列  {n}"),
                            },
                            12.,
                            MUTED,
                        ))
                        .on_click(cx.listener(|s, _, _, cx| {
                            if let Some(e) = s.preview.editor.as_mut() {
                                e.pause();
                            }
                            s.movies.show = true;
                            cx.notify()
                        }))
                        .test_support(),
                )
            })
            .when(e.preparing || e.ffmpeg_available, |r| {
                r.child(
                    action("movie-save", I::Download, "导出 MP4", true)
                        .when(!ready, |button| button.opacity(0.45).cursor_default())
                        .when(ready, |r| {
                            r.on_click(cx.listener(|s, _, _, cx| s.save_movie(cx)))
                        })
                        .test_support(),
                )
            })
            .when(!e.preparing && !e.ffmpeg_available, |r| {
                r.child(text("缺少 FFmpeg", 12., GOLD).flex_shrink_0())
                    .child(
                        action("retry-ffmpeg", I::RefreshCw, "重新检测", false)
                            .when(e.loading, |b| b.opacity(0.55).cursor_default())
                            .when(!e.loading, |b| {
                                b.on_click(cx.listener(|s, _, _, cx| s.retry_ffmpeg(cx)))
                            })
                            .test_support(),
                    )
            });
        let preview = panel()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .gap(px(10.))
            .items_center()
            .justify_center()
            .child(self.movie_frame(e, w, h, cx))
            .child(self.movie_region(e, w, cx));
        let tabs = row().px(px(10.)).gap(px(5.)).flex_shrink_0().children(
            [
                (Page::Output, "输出"),
                (Page::Highlights, "片段"),
                (Page::Visuals, "画面"),
                (Page::Hud, "HUD"),
                (Page::Profile, "方案"),
            ]
            .into_iter()
            .enumerate()
            .map(|(i, (page, title))| {
                option(
                    ("movie-tab", i),
                    title,
                    page == e.page || (page == Page::Profile && matches!(e.page, Page::Adjust(_))),
                )
                .on_click(cx.listener(move |s, _, _, cx| s.movie_page(page, cx)))
                .test_support()
            }),
        );
        let (index, fields) = match e.page {
            Page::Output => (0, self.movie_output(e, cx)),
            Page::Highlights => (1, self.movie_suggestions(e, cx)),
            Page::Visuals => (2, self.movie_visuals(e, cx)),
            Page::Hud => (3, self.movie_hud(e, cx)),
            Page::Profile => (4, self.movie_profiles(cx)),
            Page::Adjust(section) => (5 + section as usize, self.movie_section(section, e, cx)),
        };
        let settings = panel()
            .w(px(menu))
            .flex_shrink_0()
            .min_h_0()
            .py(px(12.))
            .gap(px(13.))
            .child(tabs)
            .map(|panel| match e.page {
                Page::Adjust(section) => panel.child(self.movie_section_bar(section, cx)),
                _ => panel,
            })
            .child(
                self.scroll_frame(
                    "movie-scrollbar",
                    &e.scroll,
                    col()
                        .id("movie-settings")
                        .size_full()
                        .overflow_y_scroll()
                        .lock_scroll_axis()
                        .track_scroll(&e.scroll)
                        .pl(px(13.))
                        .pr(px(17.))
                        .child(motion::enter(("movie-fields", index), fields, 6., 0)),
                ),
            );
        col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .p(px(14.))
            .gap(px(13.))
            .child(top)
            .child(
                row()
                    .items_stretch()
                    .min_h_0()
                    .flex_1()
                    .gap(px(14.))
                    .child(preview)
                    .child(settings),
            )
    }
}
