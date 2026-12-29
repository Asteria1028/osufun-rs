//! 曲库、歌单和队列各自保留滚动位置，只为可见行请求封面。
use super::*;
use crate::{
    lazer::music::SongId,
    music::library::Shelf,
    studio::{MusicDialog, MusicPanel, Section},
};
use gpui_kit::component::scroll::ScrollbarHandle;

#[derive(Clone)]
struct DragSong {
    key: SongId,
    title: String,
}

impl Render for DragSong {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        row()
            .rounded(px(10.))
            .bg(rgb(SOFT))
            .p(px(10.))
            .gap(px(8.))
            .max_w(px(255.))
            .child(icon(I::GripVertical, 15., ACCENT))
            .child(strong(self.title.clone(), 14., INK).truncate())
    }
}

impl Studio {
    fn track_row(&self, i: usize, index: usize, queued: bool, cx: &mut Context<Self>) -> Div {
        let m = &self.music;
        let track = &m.tracks()[index];
        let key = m.collection.as_ref().unwrap().key(index);
        let current = m.current == Some(index);
        let playing = current && !m.paused;
        let selecting = m.organizer.selecting;
        let selected = selecting && m.organizer.selected.contains(&key);
        let list = matches!(m.shelf(), Shelf::List(_));
        let reorder = (queued || list) && !selecting;
        let sid = if track.sid == 0 {
            "本地".to_owned()
        } else {
            format!("#{}", track.sid)
        };
        let tip = format!("{}  ·  {}  ·  {sid}", track.title, track.artist);
        let duplicate = m.shelf() == Shelf::Copies;
        let detail = if duplicate
            && let Some(group) = m.explore.copies.as_ref().and_then(|d| d.group(index))
        {
            format!("第 {} 组  ·  {sid}  ·  {}", group + 1, track.artist)
        } else if matches!(m.shelf(), Shelf::History | Shelf::Smart(_))
            && let Some(stat) = self.library.player.history.get(&key)
        {
            let ms = stat
                .millis
                .saturating_add(if current { m.pending_millis() } else { 0 });
            format!(
                "{} 次 · {}  ·  {}",
                stat.plays,
                timer((ms / 1000) as u32),
                track.artist
            )
        } else if m.panel == MusicPanel::Library
            && let Some(plays) = m.popular.as_ref().and_then(|p| p.get(&track.sid))
        {
            format!("{plays} 次  ·  {}", track.artist)
        } else {
            format!("{}  ·  {sid}", track.artist)
        };
        let number = row()
            .w(px(31.))
            .h(px(42.))
            .flex_shrink_0()
            .justify_center()
            .when(selecting, |r| {
                r.child(icon(
                    if selected { I::SquareCheck } else { I::Square },
                    17.,
                    if selected { ACCENT } else { MUTED },
                ))
            })
            .when(!selecting && !reorder && playing, |r| {
                r.child(self.meter(ACCENT))
            })
            .when(!selecting && !reorder && !playing, |r| {
                r.child(text(
                    format!("{:02}", i + 1),
                    12.,
                    if current { ACCENT } else { FAINT },
                ))
            })
            .when(reorder, |r| {
                r.child(
                    row()
                        .id(("drag-song", index))
                        .size_full()
                        .justify_center()
                        .cursor_grab()
                        .child(icon(
                            I::GripVertical,
                            17.,
                            if current { ACCENT } else { MUTED },
                        ))
                        .on_drag(
                            DragSong {
                                key,
                                title: track.title.clone(),
                            },
                            |song, _, _, cx| cx.new(|_| song.clone()),
                        )
                        .tooltip(|w, cx| Tooltip::new("拖动排序").build(w, cx))
                        .test_support(),
                )
            });
        let item = row()
            .id(("track", index))
            .group("music-row")
            .h(px(59.))
            .relative()
            .cursor_pointer()
            .gap(px(10.))
            .pl(px(6.))
            .pr(px(9.))
            .rounded(px(12.))
            .when(current || selected, |r| {
                r.bg(linear_gradient(
                    105.,
                    linear_color_stop(rgb(PINK).opacity(0.23), 0.),
                    linear_color_stop(rgb(PINK).opacity(0.065), 1.),
                ))
            })
            .when(current, |r| {
                r.child(
                    div()
                        .absolute()
                        .left_0()
                        .w(px(3.))
                        .h(px(23.))
                        .rounded_full()
                        .bg(rgb(ACCENT)),
                )
            })
            .when(!current && !selected, |r| {
                r.hover(|h| h.bg(rgba(0xffffff0b)))
            })
            .when(reorder, |r| {
                r.drag_over::<DragSong>(|h, _, _, _| {
                    h.bg(rgb(SOFT)).border_1().border_color(rgb(PINK))
                })
                .on_drop(
                    cx.listener(move |s, drag: &DragSong, _, cx| s.move_song(drag.key, key, cx)),
                )
            })
            .child(number)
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
                        m.collection
                            .as_ref()
                            .and_then(|c| self.images.jacket(c, index)),
                        |el, art| el.child(fade(("cover-in", index), cover_image(art, 8., 8.))),
                    )
                    .when(!selecting, |el| {
                        el.child(
                            row()
                                .absolute()
                                .inset_0()
                                .rounded(px(8.))
                                .bg(rgba(0x09081699))
                                .justify_center()
                                .opacity(0.)
                                .group_hover("music-row", |r| r.opacity(1.))
                                .child(icon(if playing { I::Pause } else { I::Play }, 16., INK)),
                        )
                    }),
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
                    .child(text(detail, 12.5, MUTED).truncate()),
            )
            .when(!selecting, |r| {
                r.child(
                    row()
                        .gap(px(2.))
                        .flex_shrink_0()
                        .when(duplicate, |r| {
                            let chosen = m
                                .explore
                                .copies
                                .as_ref()
                                .is_some_and(|d| d.primary(index) == index);
                            r.child(
                                button(("choose-audio", index))
                                    .h(px(27.))
                                    .px(px(8.))
                                    .bg(rgb(if chosen { SOFT } else { CARD }))
                                    .child(strong(
                                        if chosen { "首选" } else { "设为首选" },
                                        12.,
                                        if chosen { ACCENT } else { MUTED },
                                    ))
                                    .on_click(cx.listener(move |s, _, _, cx| {
                                        cx.stop_propagation();
                                        s.prefer_song(index, cx);
                                    }))
                                    .test_support(),
                            )
                        })
                        .when(!current && !duplicate, |r| {
                            r.child(
                                row()
                                    .opacity(0.)
                                    .group_hover("music-row", |h| h.opacity(1.))
                                    .child(
                                        tool(("song-next", index), I::ListStart, "下一首播放")
                                            .size(px(29.))
                                            .on_click(cx.listener(move |s, _, _, cx| {
                                                cx.stop_propagation();
                                                s.enqueue_songs(Some(key), true, cx)
                                            }))
                                            .test_support(),
                                    )
                                    .when(!queued, |r| {
                                        r.child(
                                            tool(("song-end", index), I::ListEnd, "加入队尾")
                                                .size(px(29.))
                                                .on_click(cx.listener(move |s, _, _, cx| {
                                                    cx.stop_propagation();
                                                    s.enqueue_songs(Some(key), false, cx)
                                                }))
                                                .test_support(),
                                        )
                                    }),
                            )
                        })
                        .child(self.like_button(("like-song", index), key, cx))
                        .child(self.add_song_button(("add-song", index), key, cx))
                        .when(queued || list, |r| {
                            r.child(
                                tool(
                                    ("remove-song", index),
                                    I::X,
                                    if queued {
                                        "从队列移除"
                                    } else {
                                        "从歌单移除"
                                    },
                                )
                                .size(px(29.))
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    cx.stop_propagation();
                                    if queued {
                                        s.remove_queued(key, cx)
                                    } else {
                                        s.remove_from_list(Some(key), cx)
                                    }
                                }))
                                .test_support(),
                            )
                        }),
                )
            })
            .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
            .on_click(cx.listener(move |s, _, w, cx| {
                w.focus(&s.focus, cx);
                if selecting {
                    let ids = &mut s.music.organizer.selected;
                    if !ids.remove(&key) {
                        ids.insert(key);
                    }
                    cx.notify();
                } else if current {
                    s.toggle_music(cx)
                } else if queued {
                    s.play_queued(i, cx)
                } else {
                    s.play_track(index, cx)
                }
            }))
            .test_support();
        div()
            .h(px(63.))
            .pl(px(12.))
            .pr(px(scroll::GUTTER))
            .child(item)
    }

    fn songs(&self, queued: bool, cx: &mut Context<Self>) -> Div {
        let m = &self.music;
        if m.scanning && m.collection.is_none() {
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
        } else if m.panel == MusicPanel::Playlists {
            (m.organizer.rows.len(), &m.organizer.list)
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
        if count == 0 && m.panel == MusicPanel::Playlists {
            let (title, hint) = match m.shelf() {
                Shelf::Likes => ("还没有喜欢的歌曲", "点击歌曲旁的心形即可收藏音乐。"),
                Shelf::History => ("还没有播放记录", "播放过的本机歌曲会出现在这里。"),
                Shelf::Smart(mix) => ("暂无符合条件的歌曲", mix.hint()),
                Shelf::Copies if !m.organizer.copy_filter.is_empty() => (
                    "未找到匹配的重复组",
                    "清空顶部搜索框，或试试其他谱面集 ID。",
                ),
                Shelf::Copies => ("没有重复音轨", "已检查本机音频文件关联。"),
                _ => ("没有可播放的歌曲", "从曲库添加歌曲，或检查本机曲库位置。"),
            };
            return empty(I::ListMusic, title, hint).flex_1().child(
                action("shelf-browse", I::Library, "打开曲库", false)
                    .on_click(cx.listener(|s, _, w, cx| s.show_music_library(w, cx)))
                    .test_support(),
            );
        }
        if count == 0 {
            let (title, hint) = if !m.search.read(cx).value().trim().is_empty() {
                ("没有匹配的歌曲", "试试其他曲名、歌手或谱面集 ID。")
            } else if m.popular.is_some() {
                ("暂无匹配的常玩歌曲", "常玩歌单仅显示已在本机曲库中的歌曲。")
            } else {
                (
                    "收藏的谱面中暂无本机歌曲",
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
            } else if m.panel == MusicPanel::Playlists {
                "shelf-scroll"
            } else {
                "tracks-scroll"
            },
            list,
            uniform_list(
                if queued {
                    "play-queue"
                } else if m.panel == MusicPanel::Playlists {
                    "shelf-songs"
                } else {
                    "music-tracks"
                },
                count,
                cx.processor(move |s, range: Range<usize>, _, cx| {
                    let rows = if queued {
                        s.music.queued()
                    } else {
                        s.music.browsing()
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

    fn songs_bar(&self, queued: bool, cx: &mut Context<Self>) -> Div {
        let m = &self.music;
        if m.organizer.selecting {
            return self.song_selection_bar(cx);
        }
        if m.panel == MusicPanel::Playlists {
            return self.shelf_bar(cx);
        }
        let info = if queued {
            format!("当前队列  ·  {} 首", m.queued().len())
        } else if m.popular.is_some() {
            format!(
                "常玩{}  ·  {} 首",
                if m.favorites_only { "收藏" } else { "歌单" },
                m.rows.len()
            )
        } else if m.favorites_only {
            format!("谱面收藏  ·  {} 首", m.rows.len())
        } else if self.library.player.collapse && m.search.read(cx).value().trim().is_empty() {
            if m.explore.copies.is_some() {
                format!("合并后  ·  {} 首", m.rows.len())
            } else if m.explore.pending.is_some() {
                "正在合并重复音轨…".to_string()
            } else {
                format!("本机曲库  ·  {} 首", m.rows.len())
            }
        } else if m.rows.len() != m.tracks().len() {
            format!("找到 {} 首  /  共 {} 首", m.rows.len(), m.tracks().len())
        } else {
            format!("本机曲库  ·  {} 首", m.rows.len())
        };
        let bar = row()
            .px(px(21.))
            .h(px(42.))
            .flex_shrink_0()
            .child(text(info, 12., MUTED).min_w_0().truncate())
            .child(space());
        if queued {
            return bar.when(!m.queued().is_empty(), |r| {
                r.child(
                    button("queue-save")
                        .px(px(8.))
                        .h(px(29.))
                        .child(icon(I::ListPlus, 15., MUTED))
                        .child(text("存为歌单", 12., MUTED))
                        .on_click(cx.listener(|s, _, w, cx| s.save_queue_as_playlist(w, cx)))
                        .test_support(),
                )
                .child(
                    tool("queue-clear", I::Trash, "清空队列")
                        .size(px(30.))
                        .on_click(
                            cx.listener(|s, _, w, cx| {
                                s.music_dialog(MusicDialog::ClearQueue, w, cx)
                            }),
                        )
                        .test_support(),
                )
            });
        }
        let color = if m.popular.is_some() { ACCENT } else { MUTED };
        bar.child(
            button("music-popular")
                .h(px(28.))
                .px(px(9.))
                .gap(px(5.))
                .mr(px(5.))
                .when(m.popular.is_some(), |r| r.bg(rgb(SOFT)))
                .child(icon(I::Flame, 14., color))
                .child(text(
                    if m.popular_pending {
                        "取消"
                    } else {
                        "常玩"
                    },
                    12.,
                    color,
                ))
                .tooltip(|w, cx| {
                    Tooltip::new(
                        "用官网前 100 个常玩难度生成本机歌单，同一谱面集次数合并。再次点击退出。",
                    )
                    .build(w, cx)
                })
                .on_click(cx.listener(|s, _, _, cx| s.toggle_popular(cx)))
                .test_support(),
        )
        .when(m.popular.is_none(), |r| {
            r.child(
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
                    .tooltip(|w, cx| Tooltip::new("切换曲名排序与最近入库").build(w, cx))
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.music.newest_first = !s.music.newest_first;
                        s.filter_music(cx);
                    }))
                    .test_support(),
            )
        })
    }

    pub(super) fn music_browser(&self, width: f32, height: f32, cx: &mut Context<Self>) -> Div {
        let m = &self.music;
        let size = ((width - 169.) / 5.).clamp(45., 79.);
        let from_explore = matches!(m.shelf(), Shelf::Smart(_) | Shelf::Copies);
        let active = if from_explore {
            MusicPanel::Explore
        } else {
            m.panel
        };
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
                active as u8 as f32,
                None,
                move |el, v| el.left(px(14. + size * (v + 0.5) - 12.)),
            ));
        for (id, panel, label) in [
            ("library-tab", MusicPanel::Library, "曲库"),
            ("playlists-tab", MusicPanel::Playlists, "歌单"),
            ("queue-tab", MusicPanel::Queue, "队列"),
            ("lyrics-tab", MusicPanel::Lyrics, "歌词"),
            ("explore-tab", MusicPanel::Explore, "探索"),
        ] {
            let selected = active == panel;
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
                        if panel == MusicPanel::Explore {
                            s.explore_song(w, cx)
                        } else if panel == MusicPanel::Playlists
                            && (s.music.panel == panel
                                || matches!(
                                    s.music.organizer.shelf,
                                    Shelf::Smart(_) | Shelf::Copies
                                ))
                        {
                            s.music_shelf(Shelf::Home, cx)
                        } else {
                            s.music_panel(panel, cx)
                        }
                    }))
                    .test_support(),
            );
        }
        tabs = tabs.child(space());
        let home = m.panel == MusicPanel::Playlists && m.shelf() == Shelf::Home;
        let queued = m.panel == MusicPanel::Queue;
        if m.organizer.dialog.is_some() {
            tabs = tabs.child(
                tool("close-music-dialog", I::X, "取消")
                    .on_click(cx.listener(|s, _, w, cx| s.cancel_music_edit(w, cx)))
                    .test_support(),
            );
        } else if lyrics {
            tabs = tabs.child(self.lyric_tools(cx));
        } else if m.panel == MusicPanel::Explore {
            tabs = tabs.child(
                button("music-stats")
                    .px(px(9.))
                    .h(px(30.))
                    .bg(rgb(if m.explore.show_stats { SOFT } else { CARD }))
                    .child(icon(
                        if m.explore.show_stats {
                            I::ArrowLeft
                        } else {
                            I::ChartColumn
                        },
                        14.,
                        ACCENT,
                    ))
                    .child(strong(
                        if m.explore.show_stats {
                            "返回探索"
                        } else {
                            "听歌统计"
                        },
                        12.,
                        INK,
                    ))
                    .on_click(cx.listener(|s, _, _, cx| s.toggle_music_stats(cx)))
                    .test_support(),
            );
        } else if !home {
            if !queued && !m.browsing().is_empty() {
                tabs = tabs.child(
                    tool(
                        "music-select",
                        I::ListChecks,
                        if m.organizer.selecting {
                            "退出多选"
                        } else {
                            "批量选择歌曲"
                        },
                    )
                    .when(m.organizer.selecting, |b| {
                        b.bg(rgb(SOFT)).text_color(rgb(ACCENT))
                    })
                    .on_click(cx.listener(|s, _, _, cx| s.select_songs(false, cx)))
                    .test_support(),
                );
            }
            if m.panel == MusicPanel::Library {
                tabs = tabs.child(
                    tool(
                        "music-favorites",
                        I::Bookmark,
                        "仅显示收藏的谱面中已入库的歌曲",
                    )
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
                    tool("refresh-music", I::RefreshCw, "刷新本机曲库")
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
        let body = if let Some(dialog) = m.organizer.dialog {
            self.music_form(dialog, cx)
        } else if home {
            self.playlists(false, cx)
        } else if lyrics {
            self.lyric_view(width, height - 58., cx)
        } else if m.panel == MusicPanel::Explore {
            self.explore_music(width, cx)
        } else {
            col()
                .flex_1()
                .min_h_0()
                .pb(px(12.))
                .child(self.songs_bar(queued, cx))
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
