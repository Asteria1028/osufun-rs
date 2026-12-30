//! 导出队列只展示工作进度。关闭面板不会取消任务。
use super::*;

impl Studio {
    pub(in crate::ui) fn queue_badge(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let active = self.movies.active();
        tool("movie-badge", I::Film, "视频导出队列")
            .size(px(27.))
            .occlude()
            .bg(rgb(if active == 0 { CARD } else { SOFT }))
            .text_color(rgb(if active == 0 { MUTED } else { PINK }))
            .on_click(cx.listener(|s, _, w, cx| {
                w.focus(&s.focus, cx);
                s.movies.show = !s.movies.show;
                cx.notify()
            }))
            .test_support()
    }

    fn movie_job(&self, j: &Job, cx: &Context<Self>) -> Div {
        let (label, tint, pct) = match &j.status {
            Status::Running => {
                let (stage, pct) = j.progress.status();
                if j.progress.cancel.load(Ordering::Acquire) {
                    ("正在取消".to_owned(), GOLD, pct)
                } else {
                    (
                        if pct > 0. {
                            format!("{stage}  {:.1}%", pct * 100.)
                        } else {
                            stage.to_owned()
                        },
                        BLUE,
                        pct,
                    )
                }
            }
            Status::Waiting => ("等待导出".to_owned(), MUTED, 0.),
            Status::Done => ("已完成".to_owned(), MINT, 1.),
            Status::Failed(_) => ("未能导出".to_owned(), PINK, 0.),
            Status::Cancelled => ("已取消".to_owned(), MUTED, 0.),
        };
        let id = j.id;
        let path = j.path.clone();
        let filename = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        panel()
            .flex_shrink_0()
            .p(px(15.))
            .gap(px(8.))
            .child(
                row()
                    .gap(px(9.))
                    .child(icon(I::Film, 17., tint))
                    .child(strong(j.name.clone(), 16., INK).min_w_0().truncate())
                    .child(space())
                    .child(strong(label, 13., tint).flex_shrink_0())
                    .when(j.active(), |r| {
                        r.child(
                            tool(("cancel-movie", id), I::X, "取消并移除未完成文件")
                                .on_click(cx.listener(move |s, _, _, cx| s.cancel_movie(id, cx)))
                                .test_support(),
                        )
                    })
                    .when(matches!(j.status, Status::Done), |r| {
                        r.child(
                            tool(("show-movie", id), I::FolderOpen, "在文件管理器中显示")
                                .on_click(move |_, _, cx| cx.reveal_path(&path)),
                        )
                    }),
            )
            .child(text(format!("{}   ·   {filename}", j.detail), 12., MUTED).truncate())
            .when(matches!(j.status, Status::Running), |r| {
                r.child(motion::task_bar(
                    ("movie-progress", id),
                    (pct > 0.).then_some(pct),
                    tint,
                    !self.images.hidden && !j.progress.cancel.load(Ordering::Acquire),
                ))
            })
            .when_some(
                match &j.status {
                    Status::Failed(err) => Some(err.clone()),
                    _ => None,
                },
                |r, e| r.child(text(e, 12., GOLD)),
            )
    }

    pub(in crate::ui) fn movie_queue(&self, width: f32, cx: &mut Context<Self>) -> Div {
        let tasks = &self.movies.jobs;
        if tasks.is_empty() {
            return empty(
                I::Film,
                "暂时没有导出任务",
                "选择一局录像，在编辑器中点击「导出 MP4」。",
            )
            .flex_1()
            .child(
                action("leave-movies", I::ArrowLeft, "返回", false)
                    .on_click(cx.listener(|s, _, w, cx| {
                        s.movies.show = false;
                        w.focus(&s.focus, cx);
                        cx.notify();
                    }))
                    .test_support(),
            );
        }
        let bar = row()
            .gap(px(10.))
            .flex_shrink_0()
            .pr(px(18.))
            .child(
                tool("leave-movies", I::ArrowLeft, "返回  Esc")
                    .bg(rgb(CARD))
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.movies.show = false;
                        cx.notify()
                    }))
                    .test_support(),
            )
            .child(strong("视频导出", 20., INK))
            .child(text(
                format!("{} 项待完成", self.movies.active()),
                13.,
                MUTED,
            ))
            .child(space())
            .child(
                action("clear-movies", I::Eraser, "清除已结束记录", false)
                    .tooltip(|w, cx| Tooltip::new("保留已保存的视频文件").build(w, cx))
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.movies.jobs.retain(Job::active);
                        if s.movies.jobs.is_empty() {
                            s.movies.show = false;
                        }
                        cx.notify();
                    }))
                    .test_support(),
            );
        col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .pl(px(if width > 950. { 23. } else { 14. }))
            .py(px(16.))
            .gap(px(11.))
            .child(bar)
            .child(text(
                "可以返回继续浏览。退出应用会停止未完成的导出。",
                12.,
                MUTED,
            ))
            .child(
                self.scroll_frame(
                    "movie-queue-bar",
                    &self.movies.scroll,
                    col()
                        .id("movie-queue")
                        .size_full()
                        .overflow_y_scroll()
                        .track_scroll(&self.movies.scroll)
                        .lock_scroll_axis()
                        .pr(px(17.))
                        .gap(px(10.))
                        .children(tasks.iter().rev().map(|j| self.movie_job(j, cx))),
                ),
            )
    }
}
