//! 歌单页与添加选择器共用虚拟列表。编辑和二次确认只占用右栏，左侧播放控制保持可用。
use super::*;
use crate::{lazer::music::SongId, music::library::Shelf, studio::MusicDialog};

impl Studio {
    pub(super) fn like_button(
        &self,
        id: impl Into<ElementId>,
        song: SongId,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let liked = self.library.player.liked.contains_key(&song);
        tool(id, I::Heart, if liked { "取消喜欢" } else { "我喜欢" })
            .size(px(30.))
            .when(liked, |r| {
                r.text_color(rgb(ACCENT)).bg(rgb(PINK).opacity(0.16))
            })
            .on_click(cx.listener(move |s, _, _, cx| {
                cx.stop_propagation();
                s.like_song(song, cx);
            }))
            .test_support()
            .into_any_element()
    }

    pub(super) fn add_song_button(
        &self,
        id: impl Into<ElementId>,
        song: SongId,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        tool(id, I::ListPlus, "添加到歌单")
            .size(px(30.))
            .on_click(cx.listener(move |s, _, w, cx| {
                cx.stop_propagation();
                s.pick_playlist(Some(song), w, cx);
            }))
            .test_support()
            .into_any_element()
    }

    fn playlist_shortcut(&self, shelf: Shelf, cx: &mut Context<Self>) -> AnyElement {
        let data = &self.library.player;
        let (id, glyph, tint, count) = if shelf == Shelf::Likes {
            ("liked-songs", I::Heart, ACCENT, data.liked.len())
        } else {
            ("music-history", I::Clock3, MINT, data.history.len())
        };
        button_base(id)
            .flex_1()
            .min_w_0()
            .h(px(76.))
            .rounded(px(14.))
            .justify_start()
            .px(px(15.))
            .gap(px(12.))
            .bg(linear_gradient(
                120.,
                linear_color_stop(rgb(tint).opacity(0.2), 0.),
                linear_color_stop(rgb(tint).opacity(0.05), 1.),
            ))
            .border_1()
            .border_color(rgb(tint).opacity(0.16))
            .hover(move |r| r.border_color(rgb(tint).opacity(0.5)))
            .child(
                row()
                    .size(px(36.))
                    .rounded_full()
                    .justify_center()
                    .bg(rgb(tint).opacity(0.14))
                    .child(icon(glyph, 19., tint)),
            )
            .child(
                col()
                    .gap(px(3.))
                    .child(strong(data.title(shelf).to_owned(), 15., INK))
                    .child(text(format!("{count} 首"), 12., tint)),
            )
            .on_click(cx.listener(move |s, _, _, cx| s.music_shelf(shelf, cx)))
            .test_support()
            .into_any_element()
    }

    fn playlist_row(&self, i: usize, picking: bool, cx: &mut Context<Self>) -> Div {
        let list = &self.library.player.playlists[i];
        let cover = self.music.collection.as_ref().and_then(|library| {
            let index = library.find(*list.songs.first()?)?;
            self.images.jacket(library, index)
        });
        let tint = [ACCENT, MINT, 0xffcc7b, 0x9ebcff][i % 4];
        div().h(px(62.)).pl(px(12.)).pr(px(scroll::GUTTER)).child(
            row()
                .id(("playlist", i))
                .h(px(58.))
                .rounded(px(11.))
                .px(px(11.))
                .gap(px(12.))
                .cursor_pointer()
                .hover(|r| r.bg(rgba(0xffffff10)))
                .child(
                    row()
                        .relative()
                        .size(px(42.))
                        .rounded(px(9.))
                        .justify_center()
                        .bg(rgb(tint).opacity(0.15))
                        .child(icon(I::ListMusic, 19., tint))
                        .when_some(cover, |el, art| el.child(cover_image(art, 9., 9.))),
                )
                .child(
                    strong(list.name.clone(), 15., INK)
                        .truncate()
                        .min_w_0()
                        .flex_1(),
                )
                .child(text(format!("{} 首", list.songs.len()), 12., MUTED))
                .child(icon(
                    if picking { I::Plus } else { I::ChevronRight },
                    16.,
                    MUTED,
                ))
                .on_click(cx.listener(move |s, _, w, cx| {
                    if picking {
                        s.add_to_playlist(i, w, cx);
                    } else {
                        s.music_shelf(Shelf::List(i), cx);
                    }
                }))
                .test_support(),
        )
    }

    pub(super) fn playlists(&self, picking: bool, cx: &mut Context<Self>) -> Div {
        let org = &self.music.organizer;
        let count = self.library.player.playlists.len();
        let caption = if picking {
            format!("添加 {} 首到歌单", org.pending.len())
        } else {
            format!("我的歌单  ·  {count}")
        };
        col()
            .flex_1()
            .min_h_0()
            .pb(px(12.))
            .when(!picking, |el| {
                el.child(
                    row()
                        .px(px(18.))
                        .gap(px(10.))
                        .pt(px(17.))
                        .flex_shrink_0()
                        .child(self.playlist_shortcut(Shelf::Likes, cx))
                        .child(self.playlist_shortcut(Shelf::History, cx)),
                )
            })
            .child(
                row()
                    .px(px(21.))
                    .h(px(58.))
                    .flex_shrink_0()
                    .when(picking, |el| el.child(self.music_back(cx)))
                    .child(strong(caption, 14., INK))
                    .child(space())
                    .child(
                        button("playlist-new")
                            .px(px(11.))
                            .h(px(31.))
                            .bg(rgb(SOFT))
                            .child(icon(I::Plus, 15., ACCENT))
                            .child(strong("新建歌单", 13., ACCENT))
                            .on_click(cx.listener(|s, _, w, cx| {
                                s.music_dialog(MusicDialog::Name(None), w, cx)
                            }))
                            .test_support(),
                    ),
            )
            .when(count == 0, |el| {
                el.child(
                    row()
                        .flex_1()
                        .justify_center()
                        .gap(px(8.))
                        .child(icon(I::ListMusic, 18., MUTED))
                        .child(text("在歌曲旁点「＋」就能添加到歌单", 13., MUTED)),
                )
            })
            .when(count != 0, |el| {
                el.child(
                    self.scroll_frame(
                        "playlist-scroll",
                        &org.folders,
                        uniform_list(
                            "playlist-list",
                            count,
                            cx.processor(move |s, range: Range<usize>, _, cx| {
                                range
                                    .filter(|&i| i < s.library.player.playlists.len())
                                    .map(|i| s.playlist_row(i, picking, cx))
                                    .collect()
                            }),
                        )
                        .track_scroll(&org.folders)
                        .size_full(),
                    ),
                )
            })
    }

    pub(super) fn music_form(&self, dialog: MusicDialog, cx: &mut Context<Self>) -> Div {
        let org = &self.music.organizer;
        let (title, detail, confirm) = match dialog {
            MusicDialog::Pick => return self.playlists(true, cx),
            MusicDialog::Name(edit) => {
                let (title, confirm) = if edit.is_some() {
                    ("重命名歌单", "保存")
                } else if org.pending.is_empty() {
                    ("新建歌单", "创建")
                } else {
                    ("新建歌单", "创建并添加")
                };
                (title, String::new(), confirm)
            }
            MusicDialog::Delete(i) => (
                "删除歌单？",
                format!(
                    "仅删除「{}」，保留本机歌曲。",
                    self.library.player.title(Shelf::List(i))
                ),
                "删除歌单",
            ),
            MusicDialog::ClearQueue => (
                "清空队列？",
                "将停止播放并清除续播位置。".to_string(),
                "清空队列",
            ),
            MusicDialog::ClearHistory => (
                "清空最近播放？",
                "将删除听歌次数与累计时长。".to_string(),
                "清空记录",
            ),
        };
        let naming = matches!(dialog, MusicDialog::Name(_));
        col()
            .flex_1()
            .min_h_0()
            .items_center()
            .justify_center()
            .px(px(27.))
            .child(
                col()
                    .w_full()
                    .max_w(px(340.))
                    .gap(px(18.))
                    .child(strong(title, 20., INK))
                    .when(naming, |el| el.child(Input::new(&org.name).cleanable(true)))
                    .when(!naming, |el| el.child(text(detail, 14., MUTED).truncate()))
                    .child(
                        row()
                            .gap(px(10.))
                            .justify_end()
                            .child(
                                button("music-cancel")
                                    .px(px(15.))
                                    .child("取消")
                                    .on_click(cx.listener(|s, _, w, cx| s.cancel_music_edit(w, cx)))
                                    .test_support(),
                            )
                            .child(
                                action(
                                    "music-confirm",
                                    if naming { I::Check } else { I::Trash },
                                    confirm,
                                    true,
                                )
                                .on_click(cx.listener(|s, _, w, cx| s.confirm_music(w, cx)))
                                .test_support(),
                            ),
                    ),
            )
    }

    pub(super) fn music_back(&self, cx: &mut Context<Self>) -> AnyElement {
        tool("playlist-back", I::ArrowLeft, "返回")
            .mr(px(5.))
            .on_click(cx.listener(|s, _, w, cx| s.cancel_music_edit(w, cx)))
            .test_support()
            .into_any_element()
    }

    pub(super) fn song_selection_bar(&self, cx: &mut Context<Self>) -> Div {
        let count = self.music.organizer.selected.len();
        let all = self.music.browsing().len() == count;
        row()
            .px(px(16.))
            .h(px(44.))
            .flex_shrink_0()
            .gap(px(4.))
            .child(
                button("music-all")
                    .px(px(8.))
                    .child(icon(
                        if all { I::SquareCheck } else { I::Square },
                        15.,
                        ACCENT,
                    ))
                    .child(if all { "取消全选" } else { "全选" })
                    .on_click(cx.listener(|s, _, _, cx| s.select_songs(true, cx)))
                    .test_support(),
            )
            .child(text(format!("已选 {count}"), 12., MUTED))
            .child(space())
            .when(matches!(self.music.shelf(), Shelf::List(_)), |r| {
                r.child(
                    tool("remove-selected", I::ListMinus, "从歌单移除选中歌曲")
                        .when(count == 0, |b| b.opacity(0.4))
                        .on_click(cx.listener(move |s, _, _, cx| {
                            if count != 0 {
                                s.remove_from_list(None, cx)
                            }
                        }))
                        .test_support(),
                )
            })
            .child(
                tool("enqueue-selected", I::ListEnd, "将选中歌曲加入队尾")
                    .when(count == 0, |b| b.opacity(0.4))
                    .on_click(cx.listener(|s, _, _, cx| s.enqueue_songs(None, false, cx)))
                    .test_support(),
            )
            .child(
                action("add-selected", I::ListPlus, "加入歌单", true)
                    .h(px(30.))
                    .px(px(9.))
                    .when(count == 0, |b| b.opacity(0.4))
                    .on_click(cx.listener(|s, _, w, cx| s.pick_playlist(None, w, cx)))
                    .test_support(),
            )
    }

    pub(super) fn shelf_bar(&self, cx: &mut Context<Self>) -> Div {
        let m = &self.music;
        let shelf = m.shelf();
        let data = &self.library.player;
        let total = match shelf {
            Shelf::List(i) => data.playlists.get(i).map_or(0, |p| p.songs.len()),
            Shelf::History => data.history.len(),
            Shelf::Likes => data.liked.len(),
            Shelf::Smart(_) | Shelf::Copies => m.organizer.rows.len(),
            Shelf::Home => 0,
        };
        let available = m.organizer.rows.len();
        let count = if available == total {
            format!("{total} 首")
        } else {
            format!("{available}/{total} 首可用")
        };
        row()
            .h(px(48.))
            .px(px(14.))
            .flex_shrink_0()
            .gap(px(5.))
            .child(self.music_back(cx))
            .child(
                strong(data.title(shelf).to_owned(), 15., INK)
                    .min_w_0()
                    .truncate(),
            )
            .child(text(count, 12., MUTED).ml(px(6.)).flex_shrink_0())
            .child(space())
            .when(shelf == Shelf::Copies, |r| {
                r.child(self.collapse_button(cx))
            })
            .when(available != 0, |r| {
                r.child(
                    tool("playlist-play", I::Play, "播放全部")
                        .on_click(cx.listener(|s, _, _, cx| {
                            if let Some(&i) = s.music.browsing().first() {
                                s.play_track(i, cx)
                            }
                        }))
                        .test_support(),
                )
            })
            .when(shelf == Shelf::History && total != 0, |r| {
                r.child(
                    tool("history-clear", I::Trash, "清空最近播放")
                        .on_click(cx.listener(|s, _, w, cx| {
                            s.music_dialog(MusicDialog::ClearHistory, w, cx)
                        }))
                        .test_support(),
                )
            })
            .map(|r| {
                if let Shelf::List(i) = shelf {
                    r.child(
                        tool("playlist-rename", I::Pencil, "重命名歌单")
                            .on_click(cx.listener(move |s, _, w, cx| {
                                s.music_dialog(MusicDialog::Name(Some(i)), w, cx)
                            }))
                            .test_support(),
                    )
                    .child(
                        tool("playlist-delete", I::Trash, "删除歌单")
                            .on_click(cx.listener(move |s, _, w, cx| {
                                s.music_dialog(MusicDialog::Delete(i), w, cx)
                            }))
                            .test_support(),
                    )
                } else {
                    r
                }
            })
    }
}
