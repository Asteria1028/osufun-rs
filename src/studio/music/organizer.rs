//! 歌单、喜欢和队列编辑。窗口里的临时选择与写盘数据分开，取消操作不会修改歌单。
use super::*;
use crate::{lazer::music::SongId, music::library::Shelf};
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum MusicDialog {
    Pick,
    Name(Option<usize>),
    Delete(usize),
    ClearQueue,
    ClearHistory,
}

pub(crate) struct Organizer {
    pub shelf: Shelf,
    pub rows: Vec<usize>,
    pub list: UniformListScrollHandle,
    pub folders: UniformListScrollHandle,
    pub dialog: Option<MusicDialog>,
    pub name: Entity<InputState>,
    pub copy_search: Entity<InputState>,
    pub copy_filter: String,
    pub selecting: bool,
    pub selected: HashSet<SongId>,
    pub pending: Vec<SongId>,
}

impl Organizer {
    pub(super) fn new(w: &mut Window, cx: &mut Context<Studio>) -> Self {
        let copy_search =
            cx.new(|cx| InputState::new(w, cx).placeholder("查找重复组 · 曲名、歌手或谱面集 ID"));
        cx.subscribe_in(
            &copy_search,
            w,
            |s, field, event: &InputEvent, win, cx| match event {
                InputEvent::Change => {
                    s.music.organizer.copy_filter = field.read(cx).value().trim().to_lowercase();
                    if s.music.shelf() == Shelf::Copies {
                        s.music.organizer.reset();
                        s.music.organizer.list = UniformListScrollHandle::new();
                        s.music.center_row.set(None);
                        s.refresh_shelf();
                        s.prepare_poster(cx);
                        cx.notify();
                    }
                }
                InputEvent::PressEnter { .. } => win.focus(&s.focus, cx),
                _ => {}
            },
        )
        .detach();
        let name = cx.new(|cx| InputState::new(w, cx).placeholder("歌单名称"));
        cx.subscribe_in(&name, w, |s, _, event: &InputEvent, win, cx| {
            if matches!(event, InputEvent::PressEnter { .. })
                && matches!(s.music.organizer.dialog, Some(MusicDialog::Name(_)))
            {
                s.confirm_music(win, cx);
            }
        })
        .detach();
        Self {
            shelf: Shelf::Home,
            rows: vec![],
            list: UniformListScrollHandle::new(),
            folders: UniformListScrollHandle::new(),
            dialog: None,
            name,
            copy_search,
            copy_filter: String::new(),
            selecting: false,
            selected: HashSet::new(),
            pending: vec![],
        }
    }

    pub(super) fn reset(&mut self) {
        self.dialog = None;
        self.pending = vec![];
        self.selecting = false;
        self.selected = HashSet::new();
    }
}

impl Music {
    pub(crate) fn shelf(&self) -> Shelf {
        if self.panel == MusicPanel::Playlists {
            self.organizer.shelf
        } else {
            Shelf::Home
        }
    }

    pub(crate) fn browsing(&self) -> &[usize] {
        if self.shelf() == Shelf::Home {
            &self.rows
        } else {
            &self.organizer.rows
        }
    }

    pub(crate) fn song_id(&self, index: usize) -> Option<SongId> {
        self.collection
            .as_ref()
            .filter(|c| index < c.tracks.len())
            .map(|c| c.key(index))
    }

    fn selected_songs(&self) -> Vec<SongId> {
        let Some(c) = &self.collection else {
            return vec![];
        };
        self.browsing()
            .iter()
            .map(|&i| c.key(i))
            .filter(|id| self.organizer.selected.contains(id))
            .collect()
    }
}

impl Studio {
    pub(crate) fn music_shelf(&mut self, shelf: Shelf, cx: &mut Context<Self>) {
        // 将切换前的列表置空，避免 music_panel 再次计算旧的智能歌单。
        self.music.organizer.shelf = Shelf::Home;
        self.music_panel(MusicPanel::Playlists, cx);
        self.music.organizer.reset();
        self.music.organizer.shelf = shelf;
        self.music.organizer.list = UniformListScrollHandle::new();
        self.music.center_row.set(None);
        self.refresh_shelf();
        self.prepare_poster(cx);
        cx.notify();
    }

    pub(super) fn refresh_shelf(&mut self) {
        let org = &mut self.music.organizer;
        let copies = self.music.explore.copies.as_ref();
        if org.shelf == Shelf::Copies {
            org.rows = copies
                .zip(self.music.collection.as_ref())
                .map_or_else(Vec::new, |(d, c)| d.matching(c, &org.copy_filter));
            return;
        }
        org.rows = self
            .music
            .collection
            .as_ref()
            .map_or_else(Vec::new, |library| {
                self.library.player.rows(org.shelf, library)
            });
        if let Shelf::Smart(mix) = org.shelf {
            if self.library.player.collapse
                && let Some(copies) = copies
            {
                let mut seen = HashSet::new();
                let c = self.music.collection.as_ref();
                let data = &self.library.player;
                // 先按整组排除已听或已喜欢的版本，再做去重。榜单保留实际播放过的版本及其次数。
                org.rows.retain_mut(|i| {
                    let primary = copies.primary(*i);
                    if !seen.insert(primary) {
                        return false;
                    }
                    use crate::music::explore::Mix;
                    if matches!(mix, Mix::Unheard | Mix::Artists)
                        && let Some(c) = c
                        && let Some(group) = copies.group(*i)
                    {
                        let excluded = copies.groups[group].iter().any(|&j| match mix {
                            Mix::Unheard => data.history.contains_key(&c.key(j)),
                            _ => data.liked.contains_key(&c.key(j)),
                        });
                        if excluded {
                            return false;
                        }
                    }
                    if matches!(mix, Mix::Newest | Mix::Unheard) {
                        *i = primary;
                    }
                    true
                });
            }
            if mix.limited() {
                org.rows.truncate(100);
                // 去重后再截榜，释放为整个曲库预留的多余空间。
                org.rows.shrink_to_fit();
            }
        }
    }

    pub(crate) fn like_song(&mut self, id: SongId, cx: &mut Context<Self>) {
        self.library.player.toggle_like(id);
        if let (Some(copies), Some(c)) = (&mut self.music.explore.copies, &self.music.collection) {
            copies.refresh(c, &self.library.player);
            if self.library.player.collapse {
                self.update_music_rows(false, cx);
            }
        }
        if self.music.shelf() == Shelf::Likes {
            self.refresh_shelf();
            self.prepare_poster(cx);
        }
        self.save(cx);
        cx.notify();
    }

    pub(crate) fn select_songs(&mut self, all: bool, cx: &mut Context<Self>) {
        let selected = if all && self.music.organizer.selected.len() != self.music.browsing().len()
        {
            self.music
                .browsing()
                .iter()
                .filter_map(|&i| self.music.song_id(i))
                .collect()
        } else {
            HashSet::new()
        };
        let org = &mut self.music.organizer;
        org.selecting = all || !org.selecting;
        org.selected = selected;
        cx.notify();
    }

    pub(crate) fn music_dialog(
        &mut self,
        dialog: MusicDialog,
        win: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let org = &mut self.music.organizer;
        if let MusicDialog::Name(index) = dialog {
            let value = index
                .and_then(|i| self.library.player.playlists.get(i))
                .map(|p| p.name.clone())
                .unwrap_or_default();
            org.name.update(cx, |field, cx| {
                field.set_value(value, win, cx);
                field.focus(win, cx);
            });
        } else {
            win.focus(&self.focus, cx);
        }
        org.dialog = Some(dialog);
        org.folders = UniformListScrollHandle::new();
        cx.notify();
    }

    pub(crate) fn cancel_music_edit(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let org = &mut self.music.organizer;
        if org.dialog.take().is_some() {
            org.pending = vec![];
        } else if org.selecting {
            org.reset();
        } else if matches!(self.music.shelf(), Shelf::Smart(_) | Shelf::Copies) {
            self.music.organizer.shelf = Shelf::Home;
            self.music.organizer.rows.clear();
            self.music_panel(MusicPanel::Explore, cx);
        } else if self.music.shelf() != Shelf::Home {
            self.music_shelf(Shelf::Home, cx);
        }
        w.focus(&self.focus, cx);
        cx.notify();
    }

    pub(crate) fn save_queue_as_playlist(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.music.organizer.pending = self
            .music
            .queued()
            .iter()
            .filter_map(|&i| self.music.song_id(i))
            .collect();
        self.music_dialog(MusicDialog::Name(None), w, cx);
    }

    pub(crate) fn pick_playlist(
        &mut self,
        song: Option<SongId>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let songs = song.map_or_else(|| self.music.selected_songs(), |id| vec![id]);
        if songs.is_empty() {
            return;
        }
        self.music.organizer.pending = songs;
        let dialog = if self.library.player.playlists.is_empty() {
            MusicDialog::Name(None)
        } else {
            MusicDialog::Pick
        };
        self.music_dialog(dialog, w, cx);
    }

    pub(crate) fn add_to_playlist(&mut self, i: usize, w: &mut Window, cx: &mut Context<Self>) {
        let Some(list) = self.library.player.playlists.get_mut(i) else {
            return;
        };
        let count = list.add(&self.music.organizer.pending);
        let msg = if count == 0 {
            "歌曲已在歌单中".to_string()
        } else {
            format!("已添加 {count} 首到「{}」", list.name)
        };
        self.music.organizer.reset();
        self.refresh_shelf();
        w.focus(&self.focus, cx);
        self.message(msg, cx);
        self.save(cx);
        cx.notify();
    }

    pub(crate) fn confirm_music(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        match self.music.organizer.dialog {
            Some(MusicDialog::Name(edit)) => {
                let value = self.music.organizer.name.read(cx).value();
                match self.library.player.name(edit, &value) {
                    Ok(i) if !self.music.organizer.pending.is_empty() => {
                        return self.add_to_playlist(i, w, cx);
                    }
                    Ok(i) => self.music_shelf(Shelf::List(i), cx),
                    Err(msg) => return self.message(msg, cx),
                }
            }
            Some(MusicDialog::Delete(i)) if i < self.library.player.playlists.len() => {
                self.library.player.playlists.remove(i);
                self.music_shelf(Shelf::Home, cx);
            }
            Some(MusicDialog::ClearQueue) => self.stop_music(cx),
            Some(MusicDialog::ClearHistory) => {
                self.library.player.history = Default::default();
                self.library.player.daily.clear();
                self.music.explore.stats.take();
                self.music.listened = Duration::ZERO;
                self.music.counted = false;
                self.refresh_shelf();
            }
            _ => return,
        }
        self.music.organizer.reset();
        w.focus(&self.focus, cx);
        self.save(cx);
        cx.notify();
    }

    pub(crate) fn remove_from_list(&mut self, id: Option<SongId>, cx: &mut Context<Self>) {
        let Shelf::List(i) = self.music.shelf() else {
            return;
        };
        let Some(list) = self.library.player.playlists.get_mut(i) else {
            return;
        };
        if let Some(id) = id {
            list.remove(&HashSet::from([id]));
        } else {
            list.remove(&self.music.organizer.selected);
        }
        self.music.organizer.reset();
        self.refresh_shelf();
        self.prepare_poster(cx);
        self.save(cx);
        cx.notify();
    }

    pub(crate) fn enqueue_songs(
        &mut self,
        song: Option<SongId>,
        next: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(c) = &self.music.collection else {
            return;
        };
        let songs = song.map_or_else(|| self.music.selected_songs(), |id| vec![id]);
        let indices: Vec<_> = songs
            .iter()
            .filter_map(|&id| c.find(id))
            .filter(|&i| Some(i) != self.music.current)
            .collect();
        if indices.is_empty() {
            return;
        }
        self.music.queue.enqueue(&indices, self.music.current, next);
        self.music.organizer.reset();
        if self.music.current.is_none() {
            self.cue_track(indices[0], cx);
        }
        self.remember_music(cx);
        self.message(
            format!(
                "已将 {} 首歌{}",
                indices.len(),
                if next {
                    "排在下一首"
                } else {
                    "加入队尾"
                }
            ),
            cx,
        );
        cx.notify();
    }

    // 空队列第一次添加，或暂停时移除当前项，不应突然占用音频设备。
    pub(super) fn cue_track(&mut self, index: usize, cx: &mut Context<Self>) {
        self.music.stop();
        self.music.restore(music::Resume {
            index,
            position: Duration::ZERO,
            duration: None,
            art: None,
        });
        let token = self.music.token;
        cx.spawn(async move |view, cx| {
            // 连续移除当前项时，只为最后停下的那首打开文件。
            cx.background_executor()
                .timer(Duration::from_millis(140))
                .await;
            let idle = move |m: &Music| m.token == token && m.handle.is_none() && m.ready;
            let Ok(Some((track, root))) = view.update(cx, |s, _| {
                let m = &s.music;
                if !idle(m) {
                    return None;
                }
                Some((m.track()?.clone(), m.collection.as_ref()?.root.clone()))
            }) else {
                return;
            };
            let meta = cx
                .background_executor()
                .spawn(async move { track.cue(&root, index) })
                .await;
            let _ = view.update(cx, |s, cx| {
                if !idle(&s.music) {
                    return;
                }
                if let Some(info) = meta {
                    s.music.duration = info.duration;
                    s.music.art = info.art;
                }
                s.sync_lyrics(cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn remove_queued(&mut self, id: SongId, cx: &mut Context<Self>) {
        let Some(index) = self.music.collection.as_ref().and_then(|c| c.find(id)) else {
            return;
        };
        let active = self.music.current == Some(index);
        self.music.queue.remove(index);
        if active {
            self.remember_music(cx);
            let Some(&next) = self.music.queue.rows.get(self.music.queue.cursor) else {
                self.stop_music(cx);
                return;
            };
            if self.music.paused {
                self.cue_track(next, cx);
            } else {
                self.open_track(next, None, cx);
            }
        }
        self.music.center_row.set(None);
        self.remember_music(cx);
        cx.notify();
    }

    pub(crate) fn move_song(&mut self, from: SongId, to: SongId, cx: &mut Context<Self>) {
        if from == to {
            return;
        }
        if self.music.panel == MusicPanel::Queue {
            let position = |key| {
                self.music
                    .queued()
                    .iter()
                    .position(|&i| self.music.song_id(i) == Some(key))
            };
            if let (Some(a), Some(b), Some(current)) =
                (position(from), position(to), self.music.current)
            {
                self.music.queue.move_song(a, b, current);
                self.remember_music(cx);
            }
        } else if let Shelf::List(i) = self.music.shelf()
            && let Some(list) = self.library.player.playlists.get_mut(i)
        {
            list.move_song(from, to);
            self.refresh_shelf();
            self.prepare_poster(cx);
            self.save(cx);
        }
        cx.notify();
    }
}
