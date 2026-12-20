use super::*;
use crate::download::import::{ImportRequest, ImportState};
use gpui_kit::component::{Disableable, date_picker::DatePicker};
use std::ops::Range;

fn mb(n: u64) -> String {
    format!("{:.1} MB", n as f64 / 1048576.)
}

impl Studio {
    fn job_row(&self, index: usize, cx: &mut Context<Self>) -> Div {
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
                .child(self.cover(sid, SizeClass::Thumb, true, 8., 8.)),
        );
        let frac = if job.total > 0 {
            job.bytes as f32 / job.total as f32
        } else {
            0.
        };
        let hint = state.clone();
        item = item.child(
            col()
                .flex_1()
                .min_w_0()
                .gap(px(5.))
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
                .child(
                    row()
                        .gap(px(9.))
                        .child(text(format!("#{sid}  ·  {}", job.kind.title()), 12., MUTED))
                        .child(
                            text(state, 12., hex)
                                .flex_1()
                                .truncate()
                                .id(("error", index))
                                .tooltip(move |w, cx| Tooltip::new(hint.clone()).build(w, cx)),
                        ),
                )
                .when(job.active(), |el| {
                    el.child(
                        div()
                            .bg(rgb(HOVER))
                            .w_full()
                            .h(px(4.))
                            .rounded_full()
                            .child(motion::fill_bar(("transfer", index), frac, PINK)),
                    )
                }),
        );
        let path = job.path.clone();
        if job.has_package() {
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
                        if let Some(j) = s.library.jobs.get_mut(index) {
                            j.cancel();
                        }
                        s.save(cx);
                        s.pump(cx);
                    },
                )),
            );
        } else if matches!(job.status, Status::Canceled | Status::Failed(_)) {
            item = item.child(
                action(("retry", index), I::RotateCw, "重试", false).on_click(cx.listener(
                    move |s, _, _, cx| {
                        if let Some(j) = s.library.jobs.get_mut(index) {
                            j.reset();
                        }
                        s.save(cx);
                        s.pump(cx);
                    },
                )),
            );
        }
        div()
            .h(px(96.))
            .px(px(23.))
            .child(motion::enter(("job", index), item, 5., 0))
    }

    fn manual_settings(&self, cx: &mut Context<Self>) -> Div {
        col()
            .gap(px(12.))
            .child(text(
                "支持谱面集 ID 和 osu! 链接，用空格、逗号或换行分隔。重复项会自动跳过。",
                13.,
                MUTED,
            ))
            .child(Textarea::new(&self.batch).h(px(128.)))
            .child(self.packages(cx))
            .child(
                action("batch-add", I::Plus, "加入下载队列", true)
                    .h(px(40.))
                    .on_click(cx.listener(|s, _, w, cx| {
                        if s.library.settings.skip_installed && s.bulk.count().is_none() {
                            s.settings_page(crate::studio::Section::Lazer, cx);
                            s.message("请先核对 lazer 数据目录", cx);
                            return;
                        }
                        let (ids, invalid) = api::parse_batch(&s.batch.read(cx).value());
                        if ids.is_empty() {
                            s.message("请先输入有效的谱面集 ID 或链接", cx);
                            return;
                        }
                        let maps = ids
                            .into_iter()
                            .map(|id| {
                                s.feed
                                    .items
                                    .iter()
                                    .chain(s.library.favorites.iter())
                                    .find(|m| m.sid == id)
                                    .cloned()
                                    .unwrap_or_else(|| Set::from_id(id))
                            })
                            .collect();
                        s.enqueue_batch(maps, cx);
                        if invalid == 0 {
                            s.batch.update(cx, |b, cx| b.set_value("", w, cx));
                        } else {
                            s.message(format!("已处理有效条目，另有 {invalid} 项无法识别"), cx)
                        }
                    })),
            )
    }

    fn date_settings(&self, cx: &mut Context<Self>) -> Div {
        let options = &self.library.catalog;
        let busy = self.bulk.scan.is_some();
        let configured = options.configured();
        let mut form = col()
            .gap(px(11.))
            .child(
                row()
                    .gap(px(5.))
                    .children(MODES.into_iter().enumerate().map(|(i, mode)| {
                        let selected = i == options.mode as usize;
                        button(("batch-mode", i))
                            .flex_1()
                            .h(px(31.))
                            .bg(rgb(CARD))
                            .child(motion::selection(selected, SOFT))
                            .text_color(rgb(if selected { ACCENT } else { MUTED }))
                            .child(mode)
                            .when(!busy, |el| {
                                el.on_click(cx.listener(move |s, _, _, cx| {
                                    s.library.catalog.mode = i as u8;
                                    s.checkpoint_status(cx);
                                    s.bulk.summary = None;
                                    s.save(cx);
                                    cx.notify();
                                }))
                            })
                    })),
            )
            .child(
                row()
                    .gap(px(10.))
                    .child(text("起始日期", 13., MUTED))
                    .child(
                        div()
                            .flex_1()
                            .child(DatePicker::new(&self.bulk.date).w_full().disabled(busy)),
                    )
                    .child(text("至今 · UTC", 12., FAINT)),
            )
            .child(
                row().gap(px(6.)).children(
                    [(false, "全部上架"), (true, "Ranked / Approved")]
                        .into_iter()
                        .map(|(strict, label)| {
                            let selected = options.ranked_only == strict;
                            button(("scope", strict as usize))
                                .flex_1()
                                .h(px(31.))
                                .bg(rgb(CARD))
                                .child(motion::selection(selected, RAISED))
                                .child(label)
                                .text_color(rgb(if selected { INK } else { FAINT }))
                                .tooltip(move |w, cx| {
                                    Tooltip::new(if strict {
                                        "仅 Ranked 和 Approved"
                                    } else {
                                        "包括 Ranked、Approved、Qualified 和 Loved"
                                    })
                                    .build(w, cx)
                                })
                                .when(!busy, |el| {
                                    el.on_click(cx.listener(move |s, _, _, cx| {
                                        s.library.catalog.ranked_only = strict;
                                        s.checkpoint_status(cx);
                                        s.bulk.summary = None;
                                        s.save(cx);
                                        cx.notify();
                                    }))
                                })
                        }),
                ),
            )
            .child(self.packages(cx))
            .child(
                button("config-path")
                    .w_full()
                    .gap(px(7.))
                    .px(px(10.))
                    .bg(rgb(CARD))
                    .child(icon(I::KeyRound, 15., if configured { MINT } else { GOLD }))
                    .child(
                        text(
                            if configured {
                                "osu! API v2 · 已关联配置"
                            } else if options.config_error.is_some() {
                                "更新 API v2 凭据"
                            } else {
                                "前往设置配置 API v2"
                            },
                            12.5,
                            INK,
                        )
                        .flex_1()
                        .truncate(),
                    )
                    .child(icon(I::FolderOpen, 15., MUTED))
                    .tooltip(|w, cx| Tooltip::new("在账号与数据中管理 OAuth 凭据").build(w, cx))
                    .on_click(cx.listener(|s, _, w, cx| {
                        w.focus(&s.focus, cx);
                        s.settings_page(crate::studio::Section::Account, cx)
                    })),
            );
        if let Some(label) = self.bulk.checkpoint.clone() {
            form = form.child(
                row()
                    .gap(px(5.))
                    .child(text(label, 12., MUTED).flex_1())
                    .when(!busy, |r| {
                        r.child(
                            tool("rescan-all", I::RefreshCw, "重新全量检查，不添加下载任务")
                                .on_click(cx.listener(|s, _, _, cx| s.start_scan(false, true, cx))),
                        )
                    }),
            );
        }
        if busy {
            form = form.child(
                action("scan-cancel", I::X, "停止检查", false)
                    .h(px(39.))
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.bulk.stop();
                        s.save(cx);
                        s.checkpoint_status(cx);
                        cx.notify();
                    })),
            );
        } else {
            form = form.child(
                row()
                    .gap(px(8.))
                    .child(
                        action("scan-only", I::Search, "仅检查", false)
                            .flex_1()
                            .h(px(39.))
                            .on_click(cx.listener(|s, _, _, cx| s.start_scan(false, false, cx))),
                    )
                    .child(
                        action("auto-download", I::Download, "开始下载", true)
                            .flex_1()
                            .h(px(39.))
                            .on_click(cx.listener(|s, _, _, cx| s.start_scan(true, false, cx))),
                    ),
            );
        }
        form.when_some(self.bulk.summary.clone(), |el, summary| {
            el.child(
                row()
                    .gap(px(7.))
                    .when(busy, |r| r.child(Spinner::new().color(rgb(PINK).into())))
                    .child(text(summary, 12.5, MUTED).flex_1()),
            )
        })
    }

    pub(super) fn storage_settings(&self, cx: &mut Context<Self>) -> Div {
        let auto = self.library.data_dir.is_none();
        let path = self
            .bulk
            .path
            .as_ref()
            .or(self.library.data_dir.as_ref())
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "选择数据目录".into());
        let hint = path.clone();
        col()
            .gap(px(5.))
            .child(
                row()
                    .gap(px(7.))
                    .child(strong("lazer 数据目录", 13., MUTED))
                    .child(space())
                    .child(
                        tool("edit-path", I::Pencil, "手动输入路径")
                            .size(px(25.))
                            .on_click(cx.listener(|s, _, w, cx| {
                                if s.bulk.scan.is_some() {
                                    return;
                                }
                                let initial = s
                                    .library
                                    .data_dir
                                    .as_ref()
                                    .or(s.bulk.path.as_ref())
                                    .map(|p| p.display().to_string())
                                    .unwrap_or_default();
                                s.bulk.editing_directory = true;
                                s.bulk.directory_input.update(cx, |input, cx| {
                                    input.set_value(initial, w, cx);
                                    input.focus(w, cx);
                                });
                                cx.notify();
                            })),
                    )
                    .child(
                        button("auto-dir")
                            .px(px(7.))
                            .h(px(24.))
                            .text_color(rgb(if auto { MINT } else { ACCENT }))
                            .child(if auto { "自动检测" } else { "恢复自动" })
                            .on_click(cx.listener(|s, _, _, cx| {
                                if s.bulk.scan.is_none() {
                                    s.bulk.editing_directory = false;
                                    s.library.data_dir = None;
                                    s.bulk.summary = None;
                                    s.save(cx);
                                    s.refresh_index(cx);
                                }
                            })),
                    )
                    .child(
                        tool("reindex", I::RefreshCw, "重新读取曲库")
                            .size(px(25.))
                            .on_click(cx.listener(|s, _, _, cx| {
                                if s.bulk.scan.is_none() {
                                    s.refresh_index(cx)
                                }
                            })),
                    ),
            )
            .when(self.bulk.editing_directory, |el| {
                el.child(
                    row()
                        .gap(px(4.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(Input::new(&self.bulk.directory_input)),
                        )
                        .child(
                            tool("apply-dir", I::Check, "保存目录")
                                .text_color(rgb(MINT))
                                .on_click(cx.listener(|s, _, w, cx| s.apply_directory(w, cx))),
                        )
                        .child(tool("cancel-dir", I::X, "取消编辑").on_click(cx.listener(
                            |s, _, w, cx| {
                                s.bulk.editing_directory = false;
                                w.focus(&s.focus, cx);
                                cx.notify();
                            },
                        ))),
                )
            })
            .when(!self.bulk.editing_directory, |el| {
                el.child(
                    button("data-path")
                        .w_full()
                        .px(px(10.))
                        .h(px(36.))
                        .bg(rgb(CARD))
                        .child(text(path, 12.5, INK).truncate().flex_1())
                        .child(icon(I::FolderOpen, 16., MUTED))
                        .tooltip(move |w, cx| Tooltip::new(hint.clone()).build(w, cx))
                        .on_click(cx.listener(|s, _, _, cx| s.choose_bulk_path(false, cx))),
                )
            })
            .child(text(
                self.bulk.library_status.clone(),
                12.,
                if self.bulk.count().is_some() {
                    MINT
                } else {
                    GOLD
                },
            ))
    }

    fn queue_settings(&self, pane: f32, cx: &mut Context<Self>) -> Div {
        let settings = col()
            .gap(px(13.))
            .px(px(20.))
            .py(px(20.))
            .child(
                row()
                    .gap(px(9.))
                    .child(icon(I::ListPlus, 20., PINK))
                    .child(strong("批量下载", 18., INK))
                    .child(space())
                    .child(text(
                        if self.library.settings.skip_installed {
                            "自动跳过已有谱面"
                        } else {
                            "未启用曲库查重"
                        },
                        12.,
                        MUTED,
                    )),
            )
            .child(
                row()
                    .gap(px(4.))
                    .rounded(px(10.))
                    .bg(rgb(BG))
                    .p(px(4.))
                    .children(
                        [(false, "按上架日期"), (true, "ID / 链接")]
                            .into_iter()
                            .map(|(manual, label)| {
                                button(("source", manual as usize))
                                    .flex_1()
                                    .h(px(31.))
                                    .child(motion::selection(manual == self.bulk.manual, RAISED))
                                    .child(label)
                                    .when(manual != self.bulk.manual, |b| b.text_color(rgb(FAINT)))
                                    .on_click(cx.listener(move |s, _, _, cx| {
                                        if s.bulk.scan.is_none() {
                                            s.bulk.manual = manual;
                                            cx.notify();
                                        }
                                    }))
                            }),
                    ),
            )
            .child(motion::enter(
                ("batch-form", self.bulk.manual as usize),
                if self.bulk.manual {
                    self.manual_settings(cx)
                } else {
                    self.date_settings(cx)
                },
                6.,
                0,
            ))
            .child(rule())
            .child(
                button("queue-library")
                    .bg(rgb(CARD))
                    .w_full()
                    .h(px(42.))
                    .px(px(11.))
                    .child(icon(
                        I::Database,
                        16.,
                        if self.bulk.count().is_some() {
                            MINT
                        } else {
                            GOLD
                        },
                    ))
                    .child(
                        text(self.bulk.library_status.clone(), 12., MUTED)
                            .flex_1()
                            .truncate(),
                    )
                    .child(icon(I::ChevronRight, 15., FAINT))
                    .on_click(cx.listener(|s, _, w, cx| {
                        w.focus(&s.focus, cx);
                        s.settings_page(crate::studio::Section::Lazer, cx)
                    })),
            )
            .child(
                button("queue-settings-link")
                    .bg(rgb(CARD))
                    .w_full()
                    .h(px(46.))
                    .px(px(11.))
                    .child(icon(I::Settings, 16., ACCENT))
                    .child(strong("下载设置", 13., INK))
                    .child(space())
                    .child(text(
                        format!(
                            "{} 并行 · {}",
                            self.library.concurrency,
                            if self.library.auto_import {
                                "自动导入"
                            } else {
                                "手动导入"
                            }
                        ),
                        12.,
                        MUTED,
                    ))
                    .child(icon(I::ChevronRight, 15., FAINT))
                    .on_click(cx.listener(|s, _, w, cx| {
                        w.focus(&s.focus, cx);
                        s.settings_page(crate::studio::Section::Downloads, cx)
                    }))
                    .test_support(),
            );
        col()
            .w(px(pane))
            .flex_shrink_0()
            .bg(rgb(PANEL))
            .border_l_1()
            .border_color(rgb(LINE))
            .child(
                self.scroll_frame(
                    "settings-bar",
                    &self.settings_scroll,
                    col()
                        .id("queue-settings")
                        .size_full()
                        .overflow_y_scroll()
                        .lock_scroll_axis()
                        .track_scroll(&self.settings_scroll)
                        .child(settings.flex_shrink_0()),
                ),
            )
    }

    pub(super) fn queue(&self, pane: f32, width: f32, cx: &mut Context<Self>) -> Div {
        let jobs = &self.library.jobs;
        let done = jobs.iter().filter(|j| j.status == Status::Done).count();
        let can_import = jobs
            .iter()
            .any(|j| j.has_package() && j.import != ImportState::Sending);
        let skipped = jobs
            .iter()
            .filter(|j| j.status == Status::Installed)
            .count();
        let failed = jobs
            .iter()
            .filter(|j| matches!(j.status, Status::Failed(_) | Status::Canceled))
            .count();
        let mut list = col().flex_1().min_w_0().child(
            row()
                .h(px(82.))
                .px(px(24.))
                .gap(px(10.))
                .flex_shrink_0()
                .child(
                    row()
                        .min_w_0()
                        .flex_1()
                        .gap(px(10.))
                        .when(width - pane < 650., |r| {
                            r.flex_col().items_start().gap(px(2.))
                        })
                        .child(strong("下载队列", 21., INK).flex_shrink_0())
                        .child(
                            text(
                                if skipped > 0 {
                                    format!("已完成 {done} · 已跳过 {skipped}")
                                } else {
                                    format!("{done} / {} 已完成", jobs.len())
                                },
                                13.,
                                MUTED,
                            )
                            .min_w_0()
                            .truncate(),
                        ),
                )
                .when(failed > 0, |bar| {
                    bar.child(
                        action("retry-all", I::RotateCw, "全部重试", false).on_click(cx.listener(
                            |s, _, _, cx| {
                                for j in &mut s.library.jobs {
                                    if matches!(j.status, Status::Failed(_) | Status::Canceled) {
                                        j.reset()
                                    }
                                }
                                s.paused = false;
                                s.save(cx);
                                s.pump(cx);
                            },
                        )),
                    )
                })
                .when(jobs.iter().any(|j| j.active()) || self.paused, |bar| {
                    bar.child(
                        action(
                            "pause",
                            if self.paused { I::Play } else { I::Pause },
                            if self.paused {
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
                            s.paused = !s.paused;
                            s.pump(cx);
                        })),
                    )
                })
                .child(
                    tool("dir", I::FolderOpen, "打开下载目录")
                        .bg(rgb(CARD))
                        .on_click(cx.listener(|s, _, _, cx| {
                            if let Err(e) = std::fs::create_dir_all(&s.library.dir) {
                                s.message(format!("无法打开目录：{e}"), cx);
                            } else {
                                cx.open_with_system(&s.library.dir)
                            }
                        })),
                ),
        );
        if jobs.is_empty() {
            list = list.child(
                empty(
                    I::Download,
                    "还没有下载任务",
                    "选择模式和起始日期，检查曲库中缺少的谱面，或直接开始下载。",
                )
                .flex_1()
                .child(
                    action("discover", I::Compass, "发现谱面", false)
                        .on_click(cx.listener(|s, _, _, cx| s.navigate(Tab::Discover, cx))),
                ),
            );
        } else {
            list = list
                .child(
                    self.scroll_frame(
                        "jobs-bar",
                        &self.jobs_scroll,
                        uniform_list(
                            "jobs",
                            jobs.len(),
                            cx.processor(|s, range: Range<usize>, _, cx| {
                                range
                                    .map(|i| s.job_row(s.library.jobs.len() - 1 - i, cx))
                                    .collect()
                            }),
                        )
                        .track_scroll(&self.jobs_scroll)
                        .size_full(),
                    ),
                )
                .child(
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
                                .px(px(10.))
                                .text_color(rgb(MUTED))
                                .child("清除已结束记录")
                                .tooltip(|w, cx| Tooltip::new("保留本地 .osz 文件").build(w, cx))
                                .on_click(cx.listener(|s, _, _, cx| {
                                    s.library.clear_inactive();
                                    s.save(cx);
                                    cx.notify();
                                })),
                        )
                        .child(space())
                        .child(
                            action("import-all", I::ExternalLink, "批量导入 osu!lazer", true)
                                .h(px(38.))
                                .when(!can_import, |b| b.opacity(0.45))
                                .when(can_import, |b| {
                                    b.on_click(cx.listener(|s, _, _, cx| {
                                        s.send_to_lazer(ImportRequest::All, cx);
                                    }))
                                }),
                        ),
                );
        }
        row()
            .flex_1()
            .min_h_0()
            .items_stretch()
            .child(list)
            .child(self.queue_settings(pane, cx))
    }
}
