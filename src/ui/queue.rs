//! 只构造可见的下载任务。摘要和侧栏共用下载队列的统计。
mod batch;
mod filters;
mod sources;

use super::*;
use crate::download::import::{ImportRequest, ImportState};
use crate::studio::QueueAction;
use gpui_kit::component::{Disableable, date_picker::DatePicker};
use std::ops::Range;

fn mb(n: u64) -> String {
    format!("{:.1} MB", n as f64 / 1048576.)
}

impl Studio {
    fn job_row(&self, index: usize, narrow: bool, cx: &mut Context<Self>) -> Div {
        let job = &self.library.jobs[index];
        let (state, hex) = match &job.status {
            Status::Queued => ("等待中".to_string(), FAINT),
            Status::Running => (
                if job.total > 0 {
                    format!("{} / {}", mb(job.bytes), mb(job.total))
                } else {
                    format!("下载中  {}", mb(job.bytes))
                },
                ACCENT,
            ),
            Status::Done => match &job.import {
                ImportState::Idle => (format!("已完成  {}", mb(job.bytes)), MINT),
                ImportState::Pending => ("已下载 · 等待批量导入".to_owned(), GOLD),
                ImportState::Sending => ("正在提交给 osu!lazer".to_owned(), ACCENT),
                ImportState::Sent => ("已下载 · 已交给 lazer".to_owned(), MINT),
                ImportState::Checking => ("下载包已移走 · 待核对曲库".to_owned(), MUTED),
                ImportState::InLibrary => ("已入库 · osu!lazer".to_owned(), MINT),
                ImportState::Failed(e) => (format!("已下载 · 导入失败 · {e}"), GOLD),
            },
            Status::Canceled => ("已取消".to_owned(), MUTED),
            Status::Installed => ("lazer 已有 · 已跳过".to_owned(), MINT),
            Status::Failed(e) => (format!("失败 · {e}"), 0xff878a),
        };
        let mut item = row()
            .gap(px(14.))
            .px(px(14.))
            .h(px(84.))
            .rounded(px(12.))
            .bg(rgb(CARD));
        let sid = job.map.sid;
        item = item.child(
            div()
                .relative()
                .h(px(54.))
                .w(px(76.))
                .rounded(px(8.))
                .overflow_hidden()
                .flex_shrink_0()
                .child(self.cover(sid, CoverStyle::Queue, true)),
        );
        let frac = if job.total > 0 {
            job.bytes as f32 / job.total as f32
        } else {
            0.
        };
        let hint = state.clone();
        let status = text(state, 12., hex)
            .min_w_0()
            .line_height(px(17.))
            .truncate()
            .id(("error", index))
            .tooltip(move |w, cx| Tooltip::new(hint.clone()).build(w, cx))
            .test_support();
        let package = text(format!("#{sid}  ·  {}", job.kind.title()), 12., MUTED)
            .line_height(px(17.))
            .flex_shrink_0();
        let info = if narrow {
            col().w_full().child(package).child(status)
        } else {
            row().gap(px(9.)).child(package).child(status)
        };
        item = item.child(
            col()
                .flex_1()
                .min_w_0()
                .gap(px(if narrow { 3. } else { 5. }))
                .child(
                    strong(job.map.title.clone(), 15., INK)
                        .truncate()
                        .id(("open-map", index))
                        .cursor_pointer()
                        .hover(|s| s.text_color(rgb(ACCENT)))
                        .tooltip(|w, cx| Tooltip::new("查看谱面详情").build(w, cx))
                        .on_click(cx.listener(move |s, _, w, cx| {
                            w.focus(&s.focus, cx);
                            s.tab = Tab::Discover;
                            s.query.text = sid.to_string();
                            s.query.mode = None;
                            s.search
                                .update(cx, |state, cx| state.set_value(sid.to_string(), w, cx));
                            s.refresh(cx);
                        })),
                )
                .child(info)
                .when(job.active(), |el| {
                    let ready = job.status == Status::Running;
                    el.child(motion::task_bar(
                        ("transfer", index),
                        if !ready {
                            Some(0.)
                        } else {
                            (job.total > 0).then_some(frac)
                        },
                        PINK,
                        !self.images.hidden,
                    ))
                }),
        );
        if job.has_package() {
            let path = job.path.clone();
            let sending = job.import == ImportState::Sending;
            let label = match job.import {
                ImportState::Sending => "提交中…",
                ImportState::Failed(_) => "重试导入",
                ImportState::Sent => "再次导入",
                _ => "导入 lazer",
            };
            item = item
                .child(
                    action(("import", index), I::ExternalLink, label, false)
                        .when(sending, |btn| btn.opacity(0.5))
                        .when(!sending, |btn| {
                            btn.on_click(cx.listener(move |s, _, _, cx| {
                                s.send_to_lazer(ImportRequest::One(index), cx)
                            }))
                        }),
                )
                .child(
                    tool(("reveal", index), I::FolderOpen, "在文件夹中显示")
                        .on_click(move |_, _, cx| cx.reveal_path(&path)),
                );
        } else if job.active() {
            item = item.child(
                tool(("stop", index), I::X, "取消下载").on_click(cx.listener(
                    move |s, _, _, cx| {
                        s.queue_action(QueueAction::Cancel(index), cx);
                    },
                )),
            );
        } else if matches!(job.status, Status::Canceled | Status::Failed(_)) {
            item = item.child(
                action(("retry", index), I::RotateCw, "重试", false).on_click(cx.listener(
                    move |s, _, _, cx| {
                        s.queue_action(QueueAction::Retry(index), cx);
                    },
                )),
            );
        }
        div().h(px(96.)).px(px(23.)).child(motion::enter(
            ("job", index),
            item.id(("queue-job", index)).test_support(),
            5.,
            0,
        ))
    }

    pub(super) fn queue(&mut self, pane: f32, width: f32, cx: &mut Context<Self>) -> Div {
        let jobs = &self.library.jobs;
        self.downloads.filter.update(jobs);
        let filter = &self.downloads.filter;
        let filtered = filter.active();
        let retry = filter.retry_count();
        let count = filter.len();
        let crate::download::QueueStats {
            active, can_import, ..
        } = jobs.stats();
        let mut list = col().flex_1().min_w_0().child(
            row()
                .h(px(if jobs.is_empty() { 82. } else { 66. }))
                .px(px(24.))
                .gap(px(10.))
                .flex_shrink_0()
                .child(
                    row()
                        .flex_1()
                        .min_w_0()
                        .gap(px(9.))
                        .child(icon(I::Download, 21., ACCENT))
                        .child(strong("下载队列", 21., INK).flex_shrink_0()),
                )
                .when(retry > 0, |bar| {
                    bar.child(
                        action(
                            "retry-all",
                            I::RotateCw,
                            if filtered {
                                "重试所列"
                            } else {
                                "全部重试"
                            },
                            false,
                        )
                        .tooltip(move |w, cx| {
                            Tooltip::new(format!("重试当前列表中 {retry} 个失败或已取消的下载"))
                                .build(w, cx)
                        })
                        .on_click(
                            cx.listener(|s, _, _, cx| s.queue_action(QueueAction::RetryAll, cx)),
                        )
                        .test_support(),
                    )
                })
                .when(active > 0 || self.downloads.paused(), |bar| {
                    bar.child(
                        action(
                            "pause",
                            if self.downloads.paused() {
                                I::Play
                            } else {
                                I::Pause
                            },
                            if self.downloads.paused() {
                                "继续队列"
                            } else {
                                "暂停排队"
                            },
                            false,
                        )
                        .tooltip(|w, cx| {
                            Tooltip::new("暂停新任务，已开始的下载会继续").build(w, cx)
                        })
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.queue_action(QueueAction::TogglePause, cx);
                        })),
                    )
                })
                .child(
                    tool("dir", I::FolderOpen, "打开下载目录")
                        .bg(rgb(CARD))
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.open_directory(s.library.dir.clone(), cx);
                        })),
                ),
        );
        if !jobs.is_empty() {
            list = list.child(self.queue_tabs(width - pane, cx));
        }
        if filtered && count == 0 {
            list = list.child(
                empty(I::Search, "没有匹配的任务", "试试其他关键词或任务状态。")
                    .flex_1()
                    .child(self.show_all_jobs(cx)),
            );
        } else if jobs.is_empty() {
            list = list.child(
                empty(
                    I::Download,
                    "还没有下载任务",
                    if self.bulk.manual {
                        "在右侧粘贴谱面集 ID 或链接，即可批量添加。"
                    } else if self.bulk.scan.is_some() {
                        "正在检查曲库，匹配的下载任务会出现在这里。"
                    } else {
                        "从发现页选择谱面，或在右侧按上架日期批量补图。"
                    },
                )
                .flex_1()
                .child(
                    action("discover", I::Compass, "发现谱面", false)
                        .mt(px(6.))
                        .on_click(cx.listener(|s, _, _, cx| s.navigate(Tab::Discover, cx))),
                ),
            );
        } else {
            list = list
                .child(
                    self.scroll_frame(
                        "jobs-bar",
                        &self.downloads.scroll,
                        uniform_list(
                            "jobs",
                            count,
                            cx.processor(move |s, range: Range<usize>, _, cx| {
                                range
                                    .filter_map(|row| s.downloads.filter.index(row))
                                    .filter(|&i| i < s.library.jobs.len())
                                    .map(|i| s.job_row(i, width - pane < 625., cx))
                                    .collect()
                            }),
                        )
                        .track_scroll(&self.downloads.scroll)
                        .size_full(),
                    ),
                )
                .when(filtered, |list| list.child(self.queue_filter_footer(cx)))
                .when(!filtered, |list| {
                    list.child(
                        row()
                            .gap(px(10.))
                            .h(px(68.))
                            .flex_shrink_0()
                            .px(px(22.))
                            .bg(rgb(PANEL))
                            .border_t_1()
                            .border_color(rgb(LINE))
                            .child(
                                button("clear-jobs")
                                    .test_support()
                                    .px(px(10.))
                                    .text_color(rgb(MUTED))
                                    .child("清除已结束记录")
                                    .tooltip(|w, cx| {
                                        Tooltip::new("保留本地 .osz 文件").build(w, cx)
                                    })
                                    .on_click(cx.listener(|s, _, _, cx| {
                                        s.queue_action(QueueAction::ClearFinished, cx);
                                    })),
                            )
                            .child(space())
                            .child(
                                action("import-all", I::ExternalLink, "批量导入 osu!lazer", true)
                                    .test_support()
                                    .h(px(38.))
                                    .when(!can_import, |b| b.opacity(0.45))
                                    .when(can_import, |b| {
                                        b.on_click(cx.listener(|s, _, _, cx| {
                                            s.send_to_lazer(ImportRequest::All, cx);
                                        }))
                                    }),
                            ),
                    )
                });
        }
        row()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .items_stretch()
            .child(list)
            .child(self.queue_settings(pane, cx))
    }
}
