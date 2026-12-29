//! 曲库和播放队列共享列表，但各自保留筛选与滚动位置。只为可见行请求封面。
use super::*;
use crate::studio::{MusicPanel, Section};
use gpui_kit::component::scroll::ScrollbarHandle;

impl Studio {
    fn track_row(&self, i: usize, index: usize, queued: bool, cx: &mut Context<Self>) -> Div {
        let track = &self.music.tracks()[index];
        let current = self.music.current == Some(index);
        let playing = current && !self.music.paused;
        let plays = self
            .music
            .popular
            .as_ref()
            .and_then(|p| p.get(&track.sid))
            .filter(|_| !queued);
        let sid = if let Some(n) = plays {
            format!("{n} 次")
        } else if track.sid == 0 {
            "本地".to_owned()
        } else {
            format!("#{}", track.sid)
        };
        let tip = format!("{}  ·  {}", track.title, track.artist);
        div().h(px(63.)).px(px(13.)).child(
            row()
                .id(("track", index))
                .h(px(59.))
                .relative()
                .cursor_pointer()
                .gap(px(12.))
                .px(px(12.))
                .rounded(px(12.))
                .when(current, |r| {
                    r.bg(linear_gradient(
                        105.,
                        linear_color_stop(rgb(PINK).opacity(0.23), 0.),
                        linear_color_stop(rgb(PINK).opacity(0.065), 1.),
                    ))
                    .child(
                        div()
                            .absolute()
                            .left_0()
                            .w(px(3.))
                            .h(px(23.))
                            .rounded_full()
                            .bg(rgb(ACCENT)),
                    )
                })
                .when(!current, |r| r.hover(|h| h.bg(rgba(0xffffff0b))))
                .child(
                    row()
                        .w(px(34.))
                        .justify_center()
                        .when(playing, |r| r.child(self.meter(ACCENT)))
                        .when(!playing, |r| {
                            r.child(text(
                                format!("{:02}", i + 1),
                                12.,
                                if current { ACCENT } else { FAINT },
                            ))
                        }),
                )
                .child(
                    row()
                        .relative()
                        .size(px(42.))
                        .flex_shrink_0()
                        .justify_center()
                        .rounded(px(8.))
                        .bg(rgba(0xffffff0e))
                        .child(icon(I::Music2, 16., FAINT))
                        .when_some(
                            self.music
                                .collection
                                .as_ref()
                                .and_then(|c| self.images.jacket(c, index)),
                            |el, art| el.child(fade(("cover-in", index), cover_image(art, 8., 8.))),
                        ),
                )
                .child(
                    col()
                        .min_w_0()
                        .flex_1()
                        .gap(px(2.))
                        .child(
                            strong(track.title.clone(), 15., if current { ACCENT } else { INK })
                                .truncate(),
                        )
                        .child(text(track.artist.clone(), 12.5, MUTED).truncate()),
                )
                .child(text(
                    sid,
                    12.,
                    if current || plays.is_some() {
                        ACCENT
                    } else {
                        FAINT
                    },
                ))
                .child(icon(
                    if playing { I::Pause } else { I::Play },
                    15.,
                    if current { ACCENT } else { MUTED },
                ))
                .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                .on_click(cx.listener(move |s, _, w, cx| {
                    w.focus(&s.focus, cx);
                    if current {
                        s.toggle_music(cx)
                    } else if queued {
                        s.play_queued(i, cx)
                    } else {
                        s.play_track(index, cx)
                    }
                }))
                .test_support(),
        )
    }

    fn songs(&self, queued: bool, cx: &mut Context<Self>) -> Div {
        let m = &self.music;
        if m.scanning {
            return loading("正在读取本机音乐…").flex_1();
        }
        if m.tracks().is_empty() {
            let issue = m.error.as_ref();
            let (title, hint) = if issue.is_some() {
                ("无法读取 osu!lazer 曲库", "检查曲库位置，或重新扫描。")
            } else {
                ("本机曲库暂无歌曲", "在 osu!lazer 中导入谱面后重新扫描。")
            };
            return empty(I::Library, title, hint).flex_1().child(
                row()
                    .gap(px(8.))
                    .child(
                        action(
                            "music-library-path",
                            I::FolderOpen,
                            "曲库设置",
                            issue.is_some(),
                        )
                        .on_click(cx.listener(|s, _, _, cx| s.settings_page(Section::Lazer, cx)))
                        .test_support(),
                    )
                    .child(
                        action(
                            "music-library-scan",
                            I::RefreshCw,
                            "重新扫描",
                            issue.is_none(),
                        )
                        .on_click(cx.listener(|s, _, _, cx| {
                            if !s.music.scanning {
                                s.scan_music(cx);
                            }
                        }))
                        .test_support(),
                    )
                    .when_some(issue, |r, reason| {
                        r.child(info_tip("music-error", reason.clone()))
                    }),
            );
        }
        let (count, list) = if queued {
            (m.queued().len(), &m.queue_list)
        } else {
            (m.rows.len(), &m.list)
        };
        if queued && count == 0 {
            return empty(
                I::ListMusic,
                "队列为空",
                "从曲库选择一首歌，当前列表会加入播放队列。",
            )
            .flex_1()
            .child(
                action("browse-music", I::Library, "打开曲库", false)
                    .on_click(cx.listener(|s, _, _, cx| s.music_panel(MusicPanel::Library, cx))),
            );
        }
        if count == 0 {
            let (title, hint) = if !m.search.read(cx).value().trim().is_empty() {
                ("没有匹配的歌曲", "试试其他曲名、歌手或谱面集 ID。")
            } else if m.popular.is_some() {
                ("暂无匹配的常玩歌曲", "常玩歌单仅显示已在本机曲库中的歌曲。")
            } else {
                (
                    "收藏中暂无本机歌曲",
                    "在「发现谱面」收藏歌曲并导入 osu!lazer 后即可播放。",
                )
            };
            return empty(I::Music2, title, hint).flex_1().child(
                action("music-clear-filters", I::ListMusic, "查看全部歌曲", false)
                    .on_click(cx.listener(|s, _, w, cx| s.show_music_library(w, cx)))
                    .test_support(),
            );
        }
        // 由虚拟列表已测量的行高计算居中位置。只消费一次定位请求，后续帧和中断交给滚动容器。
        let destination = m.center_row.take().map(|i| {
            let row_height = f32::from(list.content_size().height) / count as f32;
            px(f32::from(list.viewport_bounds().size.height) / 2. - (i as f32 + 0.5) * row_height)
        });
        let mut scroll = self.library.settings.scroll;
        if destination.is_some() {
            scroll.smooth &= self.library.settings.animations;
            scroll.duration_ms = (scroll.duration_ms * 2).min(480);
        }
        scroll::frame(
            if queued {
                "play-queue-scroll"
            } else {
                "tracks-scroll"
            },
            list,
            uniform_list(
                if queued { "play-queue" } else { "music-tracks" },
                count,
                cx.processor(move |s, range: Range<usize>, _, cx| {
                    let rows = if queued {
                        s.music.queued()
                    } else {
                        &s.music.rows
                    };
                    range
                        .filter_map(|i| rows.get(i).map(|&index| s.track_row(i, index, queued, cx)))
                        .collect()
                }),
            )
            .track_scroll(list)
            .size_full(),
            scroll,
            destination,
        )
    }

    pub(super) fn music_browser(&self, width: f32, height: f32, cx: &mut Context<Self>) -> Div {
        let m = &self.music;
        let size = if width < 490. { 63. } else { 79. };
        let lyrics = m.panel == MusicPanel::Lyrics;
        let mut tabs = row()
            .relative()
            .h(px(56.))
            .flex_shrink_0()
            .px(px(14.))
            .child(motion::spring(
                "music-panel-line",
                div()
                    .absolute()
                    .bottom_0()
                    .w(px(24.))
                    .h(px(3.))
                    .rounded_full()
                    .bg(rgb(PINK)),
                m.panel as u8 as f32,
                None,
                move |el, v| el.left(px(14. + size * (v + 0.5) - 12.)),
            ));
        for (id, panel, label) in [
            ("library-tab", MusicPanel::Library, "曲库"),
            ("queue-tab", MusicPanel::Queue, "队列"),
            ("lyrics-tab", MusicPanel::Lyrics, "歌词"),
        ] {
            let selected = m.panel == panel;
            tabs = tabs.child(
                button_base(id)
                    .w(px(size))
                    .h(px(36.))
                    .child(strong(
                        label,
                        if selected { 17. } else { 15. },
                        if selected { INK } else { MUTED },
                    ))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        w.focus(&s.focus, cx);
                        s.music_panel(panel, cx)
                    }))
                    .test_support(),
            );
        }
        tabs = tabs.child(space());
        if lyrics {
            tabs = tabs.child(self.lyric_tools(cx));
        } else {
            if m.panel == MusicPanel::Library {
                tabs = tabs.child(
                    tool("music-favorites", I::Heart, "仅显示收藏中已入库的歌曲")
                        .when(m.favorites_only, |b| {
                            b.bg(rgb(SOFT)).text_color(rgb(ACCENT))
                        })
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.music.favorites_only = !s.music.favorites_only;
                            s.filter_music(cx)
                        }))
                        .test_support(),
                );
            }
            tabs = tabs.child(
                tool("music-locate", I::LocateFixed, "定位正在播放的歌曲")
                    .when(m.current.is_none(), |b| b.opacity(0.48))
                    .on_click(cx.listener(|s, _, w, cx| {
                        w.focus(&s.focus, cx);
                        s.locate_song(cx);
                    }))
                    .test_support(),
            );
            if m.panel == MusicPanel::Library {
                tabs = tabs.child(
                    tool("refresh-music", I::RefreshCw, "停止播放并重新读取本机曲库")
                        .when(m.scanning, |b| b.opacity(0.42))
                        .on_click(cx.listener(|s, _, _, cx| {
                            if !s.music.scanning {
                                s.scan_music(cx)
                            }
                        }))
                        .test_support(),
                );
            }
        }
        let queued = m.panel == MusicPanel::Queue;
        let body = if lyrics {
            self.lyric_view(width, height - 58., cx)
        } else {
            let info = if queued {
                format!("当前队列  ·  {} 首", m.queued().len())
            } else if m.popular.is_some() {
                format!(
                    "常玩{}  ·  {} 首",
                    if m.favorites_only { "收藏" } else { "歌单" },
                    m.rows.len()
                )
            } else if m.favorites_only {
                format!("我的收藏  ·  {} 首", m.rows.len())
            } else if m.rows.len() != m.tracks().len() {
                format!("找到 {} 首  /  共 {} 首", m.rows.len(), m.tracks().len())
            } else {
                format!("本机曲库  ·  {} 首", m.rows.len())
            };
            col()
                .flex_1()
                .min_h_0()
                .pb(px(12.))
                .child(
                    row()
                        .px(px(24.))
                        .h(px(42.))
                        .flex_shrink_0()
                        .child(text(info, 12., MUTED))
                        .child(space())
                        .when(queued, |r| {
                            r.child(text("谱面集 ID", 12., FAINT).mr(px(27.)))
                        })
                        .when(!queued, |r| {
                            r.child(
                                button("music-popular").h(px(28.)).px(px(9.)).gap(px(5.)).mr(px(5.))
                                    .when(m.popular.is_some(),|r|r.bg(rgb(SOFT)))
                                    .child(icon(I::Flame,14.,if m.popular.is_some(){ACCENT}else{MUTED}))
                                    .child(text(if m.popular_pending{"取消"}else{"常玩"},12.,if m.popular.is_some(){ACCENT}else{MUTED}))
                                    .tooltip(|w,cx|Tooltip::new("用官网前 100 个常玩难度生成本机歌单，同一谱面集次数合并。再次点击退出。").build(w,cx))
                                    .on_click(cx.listener(|s,_,_,cx|s.toggle_popular(cx))).test_support()
                            ).when(m.popular.is_none(),|r|r.child(
                                button("music-sort")
                                    .px(px(9.))
                                    .h(px(28.))
                                    .child(icon(
                                        if m.newest_first {
                                            I::Clock3
                                        } else {
                                            I::ListOrdered
                                        },
                                        14.,
                                        MUTED,
                                    ))
                                    .child(text(
                                        if m.newest_first {
                                            "最近入库"
                                        } else {
                                            "按曲名"
                                        },
                                        12.,
                                        MUTED,
                                    ))
                                    .tooltip(|w, cx| {
                                        Tooltip::new("切换曲名排序与最近入库").build(w, cx)
                                    })
                                    .on_click(cx.listener(|s, _, _, cx| {
                                        s.music.newest_first = !s.music.newest_first;
                                        s.filter_music(cx);
                                    }))
                                    .test_support(),
                            ))
                        }),
                )
                .child(self.songs(queued, cx))
        };
        col()
            .h(px(height))
            .w(px(width))
            .min_w_0()
            .overflow_hidden()
            .rounded(px(23.))
            .bg(if lyrics {
                rgba(0x0d0c1a42)
            } else {
                rgba(0x0d0d1aa6)
            })
            .border_1()
            .border_color(rgba(0xffffff19))
            .child(tabs)
            .child(div().h(px(1.)).bg(rgba(0xffffff13)).flex_shrink_0())
            .child(motion::enter(
                ("music-panel", m.panel as usize),
                body,
                9.,
                0,
            ))
    }
}
