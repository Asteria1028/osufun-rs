//! 检查本机缓存并在确认后清理。
use super::*;

impl Studio {
    pub(super) fn cache_page(&self, cx: &mut Context<Self>) -> Div {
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
}
