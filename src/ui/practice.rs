//! 本机练习室。筛选行保留当前选择，展开一组条件时不让长列表挤占工作区。
use super::*;
mod clips;
mod details;
mod filters;
mod growth;
mod lists;
mod records;
mod results;
mod skills;
mod stats;
use crate::{
    display::grouped as number,
    lazer::practice::{
        compare::Attempt,
        query::{self, Entry, Page},
    },
    studio::{ReplayStart, practice::Menu},
};
use std::ops::Range;

fn stat(label: &str, value: impl Into<SharedString>, color: u32) -> Div {
    col()
        .flex_1()
        .min_w_0()
        .child(text(label.to_string(), 11., MUTED))
        .child(strong(value, 16., color).truncate())
}
fn tag(label: impl Into<SharedString>, color: u32) -> Div {
    strong(label, 11.5, color)
        .rounded(px(6.))
        .px(px(7.))
        .py(px(3.))
        .bg(rgb(color).opacity(0.10))
        .truncate()
}

/// 练习室的筛选与排序来自曲库索引。成绩附带的 Mods 不会改变原谱星级。
fn map_rating(stars: f64, show_source: bool) -> String {
    if !stars.is_finite() || stars <= 0. {
        return "★ —".into();
    }
    let prefix = if show_source { "原谱 " } else { "" };
    format!("{prefix}★ {stars:.2}")
}

impl Studio {
    pub(super) fn practice_page(&self, width: f32, height: f32, cx: &mut Context<Self>) -> Div {
        let p = &self.practice;
        if let Some(panel) = &p.clips {
            return col().min_w_0().min_h_0().flex_1().child(motion::enter(
                "clip-manager",
                self.practice_clip_manager(panel, width, cx),
                6.,
                0,
            ));
        }
        if p.analyzing {
            return col()
                .flex_1()
                .min_w_0()
                .items_center()
                .justify_center()
                .gap(px(10.))
                .child(loading("正在分析本机谱面…").h(px(38.)))
                .child(
                    action("cancel-skills", I::X, "取消", false)
                        .on_click(cx.listener(|s, _, _, cx| s.close_practice_skills(cx))),
                );
        }
        if p.skills.is_some() {
            return col().min_w_0().min_h_0().flex_1().child(motion::enter(
                "skills",
                self.practice_skills(width, height, cx),
                6.,
                0,
            ));
        }
        let narrow = width < 1020.;
        let pane = (width * 0.30).clamp(268., 358.);
        let mut content = col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .px(px(if narrow { 15. } else { 22. }))
            .py(px(if height < 700. { 11. } else { 18. }))
            .gap(px(if height < 700. { 8. } else { 13. }))
            .child(self.practice_top(width, cx));
        if p.scanning {
            return content.child(
                col()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap(px(14.))
                    .child(
                        row()
                            .gap(px(9.))
                            .child(Spinner::new().color(rgb(PINK).into()))
                            .child(strong("正在核对本机成绩与谱面", 16., INK)),
                    )
                    .child(text("首次整理可能需要一些时间。", 13., MUTED))
                    .child(
                        button("practice-cancel")
                            .px(px(14.))
                            .bg(rgb(CARD))
                            .child("取消")
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.practice.cancel();
                                cx.notify();
                            }))
                            .test_support(),
                    ),
            );
        }
        if p.canceled || p.db.is_none() {
            let reason = if p.canceled {
                "已取消，原有记录已保留。"
            } else {
                p.error
                    .as_deref()
                    .unwrap_or("请在设置中心确认 osu!lazer 数据目录。")
            };
            return content.child(
                empty(I::Database, "本机练习数据", reason).flex_1().child(
                    row()
                        .gap(px(10.))
                        .child(
                            action("practice-retry", I::RefreshCw, "重新读取", true)
                                .on_click(cx.listener(|s, _, _, cx| s.refresh_practice(false, cx))),
                        )
                        .child(
                            action("practice-settings", I::Settings, "曲库设置", false).on_click(
                                cx.listener(|s, _, _, cx| {
                                    s.settings_page(crate::studio::Section::Lazer, cx)
                                }),
                            ),
                        ),
                ),
            );
        }
        if p.filter.page == Page::Lists {
            return content
                .when(!p.missing.is_empty(), |r| {
                    r.child(
                        row()
                            .gap(px(6.))
                            .flex_shrink_0()
                            .child(strong(
                                format!("缺少 {} 套谱面", p.missing.len()),
                                13.,
                                GOLD,
                            ))
                            .child(space())
                            .child(
                                action(
                                    "practice-confirm-missing",
                                    I::Download,
                                    "填入 ID 列表",
                                    true,
                                )
                                .on_click(cx.listener(|s, _, w, cx| s.fill_missing_batch(w, cx)))
                                .test_support(),
                            )
                            .child(
                                button("practice-dismiss-missing")
                                    .px(px(10.))
                                    .child("取消")
                                    .on_click(cx.listener(|s, _, _, cx| {
                                        s.practice.missing.clear();
                                        cx.notify();
                                    })),
                            ),
                    )
                })
                .child(self.practice_lists_page(width, height, cx));
        }
        if p.filter.page == Page::Growth {
            return content
                .when_some(p.menu, |r, menu| {
                    r.child(self.practice_menu(menu, width, cx))
                })
                .child(self.practice_growth(width, height, cx));
        }
        if p.filter.page == Page::Stats {
            return content
                .when_some(p.menu, |r, menu| {
                    r.child(self.practice_menu(menu, width, cx))
                })
                .child(self.practice_statistics(width, height, cx));
        }
        content = content
            .when_some(p.filter.song.as_ref(), |c, song| {
                c.child(
                    row()
                        .h(px(31.))
                        .gap(px(8.))
                        .flex_shrink_0()
                        .child(icon(I::Music2, 15., MINT))
                        .child(strong(song.title.clone(), 13., INK).min_w_0().truncate())
                        .child(
                            text(format!("{} 个关联难度", song.hashes.len()), 12., MUTED)
                                .flex_shrink_0(),
                        )
                        .child(space())
                        .child(
                            button("clear-song-filter")
                                .px(px(8.))
                                .h(px(26.))
                                .bg(rgb(RAISED))
                                .child(icon(I::X, 13., MUTED))
                                .child("取消限定")
                                .on_click(cx.listener(|s, _, _, cx| {
                                    s.practice.filter.song = None;
                                    s.query_practice(false, cx);
                                }))
                                .test_support(),
                        ),
                )
            })
            .child(self.practice_filters(cx))
            .when_some(p.menu, |e, menu| {
                e.child(self.practice_menu(menu, width, cx))
            });
        if let Some(err) = &p.error {
            content = content.child(empty(I::CircleAlert, "无法读取记录", err).flex_1());
        } else {
            content = content.child(
                row()
                    .flex_1()
                    .min_h_0()
                    .items_stretch()
                    .gap(px(6.))
                    .child(self.practice_list(width - pane > 660., cx))
                    .when_some(p.selected.as_ref(), |r, e| {
                        r.child(self.practice_details(e, pane, height, cx))
                    }),
            );
        }
        let total = if p.filter.page == Page::Library {
            "个难度"
        } else {
            "局"
        };
        let mut footer = row()
            .flex_shrink_0()
            .gap(px(9.))
            .child(strong(
                format!("{} {total}", number(p.rows.total as u64)),
                12.,
                ACCENT,
            ))
            .child(divider());
        if let Some(info) = &p.inventory {
            let note = format!(
                "{} 条成绩  ·  {} 个本机难度",
                number(info.scores as u64),
                number(info.maps as u64)
            );
            let hint = format!(
                "本次更新 {} 页成绩，跳过 {} 条异常数据。重建不会修改游戏文件。",
                info.updated, info.skipped
            );
            footer = footer.child(
                div()
                    .id("practice-index")
                    .child(text(note, 12., MUTED))
                    .tooltip(move |w, cx| Tooltip::new(hint.clone()).build(w, cx))
                    .test_support(),
            );
        }
        content.child(
            footer.child(space())
                .when(p.filter.mode==0 && !p.filter.actor.is_empty() && !p.searching,|r|
                    r.child(button("practice-complete")
                        .h(px(26.)).px(px(7.)).child(icon(I::CircleCheck,13.,MINT))
                        .child(text("补全连击",12.,MUTED))
                        .tooltip(|w,cx| {
                            Tooltip::new("核对早期 0 Miss 成绩的最大连击，便于识别已满连的谱面。只读游戏文件。").build(w,cx)
                        })
                        .on_click(cx.listener(|s,_,_,cx|s.complete_practice_combos(cx))).test_support()))
                .child(
                    button("practice-rebuild").h(px(26.)).px(px(7.))
                        .child(icon(I::Database,13.,FAINT))
                        .child(text("重新扫描",12.,MUTED))
                        .tooltip(|w,cx|Tooltip::new("重新整理全部本机成绩和谱面。平时使用右上角刷新即可。").build(w,cx))
                        .on_click(cx.listener(|s, _, _, cx| s.refresh_practice(true, cx)))
                        .test_support(),
                ),
        )
    }
}
