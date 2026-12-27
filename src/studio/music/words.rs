//! 歌词页负责在线授权、候选选择和会话缓存。切歌、离开歌词页或切换来源都会取消旧请求。
use super::*;
use crate::lyrics::{Candidate, Lookup, Provider, Request as LyricRequest, Sheet, Song, Source};
use std::collections::VecDeque;

#[derive(Clone)]
struct Cached {
    song: Song,
    sheet: Arc<Sheet>,
    source: Option<Source>,
    different_length: bool,
}

#[derive(Default)]
pub struct Words {
    pub sheet: Option<Arc<Sheet>>,
    pub has_translation: bool,
    pub source: Option<Source>,
    pub different_length: bool,
    pub error: Option<String>,
    pub loading: bool,
    pub searching: bool,
    pub candidates: Vec<Candidate>,
    pub results: UniformListScrollHandle,
    pub offset: i64,
    pub cursor: Option<usize>,
    pub scroll: Option<ListState>,
    cache: VecDeque<Cached>,
    provider: Arc<Provider>,
    work: Latest,
    cancel: Arc<AtomicBool>,
}

impl Words {
    pub fn local(&self) -> bool {
        self.sheet.is_some() && self.source.is_none()
    }
    pub(super) fn cancel(&mut self) {
        self.cancel.store(true, Ordering::Release);
        self.loading = false;
    }
    pub(super) fn reset(&mut self) {
        self.cancel();
        self.sheet = None;
        self.has_translation = false;
        self.source = None;
        self.different_length = false;
        self.searching = false;
        self.candidates.clear();
        self.error = None;
        self.offset = 0;
        self.cursor = None;
        self.scroll = None;
    }
    fn display(&mut self, entry: Cached) {
        self.reset();
        self.has_translation = entry.sheet.has_translation();
        self.scroll = match entry.sheet.as_ref() {
            Sheet::Plain(lines) => Some(ListState::new(lines.len(), ListAlignment::Top, px(120.))),
            _ => None,
        };
        self.sheet = Some(entry.sheet);
        self.source = entry.source;
        self.different_length = entry.different_length;
    }
    fn remember(
        &mut self,
        song: Song,
        sheet: Sheet,
        source: Option<Source>,
        different_length: bool,
    ) {
        let entry = Cached {
            song,
            sheet: Arc::new(sheet),
            source,
            different_length,
        };
        self.cache.retain(|old| old.song != entry.song);
        self.cache.push_front(entry.clone());
        self.cache.truncate(12);
        self.display(entry);
    }
    fn clear_online(&mut self) {
        self.cache.retain(|entry| entry.source.is_none());
        if !self.local() {
            self.reset();
        }
    }

    /// 只替换同一版本的本地歌词。同步游标、手动偏移和播放器位置保持不变。
    fn replace_with_translation(&mut self, original: &Arc<Sheet>, merged: Sheet) -> bool {
        if !self.local()
            || self
                .sheet
                .as_ref()
                .is_none_or(|s| !Arc::ptr_eq(s, original))
        {
            return false;
        }
        let Some(cached) = self
            .cache
            .iter_mut()
            .find(|c| c.source.is_none() && Arc::ptr_eq(&c.sheet, original))
        else {
            return false;
        };
        cached.sheet = Arc::new(merged);
        self.sheet = Some(cached.sheet.clone());
        self.has_translation = true;
        true
    }
}

impl Drop for Words {
    fn drop(&mut self) {
        self.cancel()
    }
}

impl Music {
    fn song_key(&self) -> Option<Song> {
        if !self.ready {
            return None;
        }
        let track = self.track()?;
        Some(Song {
            sid: track.sid,
            title: track.lyric_title().to_owned(),
            native: track.native.clone(),
            artist: track.artist.clone(),
            seconds: self.duration.map_or(0, |d| d.as_secs_f64().round() as u64),
        })
    }
    pub fn lyric_time(&self, cx: &App) -> u64 {
        let position = if self.scrubbing {
            self.duration
                .unwrap_or_default()
                .mul_f32(self.timeline.read(cx).value().end())
        } else {
            self.position
        };
        (position.as_millis() as u64).saturating_add_signed(self.words.offset)
    }
    pub fn jump_line(&mut self, ms: u64) {
        if let Some(d) = self.duration.filter(|d| !d.is_zero()) {
            self.words.cursor = None;
            let seconds = ms.saturating_add_signed(-self.words.offset) as f32 / 1000.;
            self.seek(seconds / d.as_secs_f32());
        }
    }
}

impl Studio {
    pub fn toggle_lyric_translation(&mut self, cx: &mut Context<Self>) {
        let prefs = &mut self.library.settings;
        prefs.lyric_translation = !prefs.lyric_translation;
        if let Some(scroll) = &self.music.words.scroll {
            scroll.remeasure();
        }
        self.save(cx);
        cx.notify();
    }

    pub fn enable_lyrics(&mut self, cx: &mut Context<Self>) {
        let prefs = &mut self.library.settings;
        prefs.lyric_source = Some(prefs.lyric_mode());
        prefs.online_lyrics = !prefs.online_lyrics;
        if !prefs.online_lyrics {
            self.music.words.clear_online();
        }
        self.save(cx);
        self.sync_lyrics(cx);
        cx.notify();
    }

    pub fn lyric_source(&mut self, source: Source, cx: &mut Context<Self>) {
        let prefs = &mut self.library.settings;
        if !prefs.online_lyrics || prefs.lyric_mode() == source {
            return;
        }
        prefs.lyric_source = Some(source);
        let editing = self.music.words.searching;
        self.music.words.clear_online();
        self.save(cx);
        if editing {
            self.music.words.searching = true;
            let text = self.music.lyric_query.read(cx).value().to_string();
            self.search_lyrics(text, cx);
        } else {
            self.sync_lyrics(cx);
        }
        cx.notify();
    }

    pub(in crate::studio) fn sync_lyrics(&mut self, cx: &mut Context<Self>) {
        if self.tab != Tab::Music || self.music.panel != MusicPanel::Lyrics {
            self.music.words.cancel();
            return;
        }
        let Some(song) = self.music.song_key() else {
            return;
        };
        let words = &mut self.music.words;
        if words.sheet.is_some() || words.loading || words.searching || !words.candidates.is_empty()
        {
            return;
        }
        let online = self.library.settings.online_lyrics;
        if let Some(entry) = words
            .cache
            .iter()
            .find(|old| old.song == song && (online || old.source.is_none()))
            .cloned()
        {
            words.display(entry);
            return;
        }
        if online {
            self.lookup_lyrics(song, LyricRequest::Match, cx);
        }
    }

    pub fn toggle_lyric_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(song) = self.music.song_key() else {
            return;
        };
        if !self.library.settings.online_lyrics || self.music.words.local() {
            return;
        }
        let words = &mut self.music.words;
        words.cancel();
        words.error = None;
        words.searching = !words.searching;
        if words.searching {
            let query = song.keywords().into_iter().next().unwrap_or_default();
            self.music.lyric_query.update(cx, |field, cx| {
                field.set_value(query, window, cx);
                field.focus(window, cx);
            });
        } else {
            window.focus(&self.focus, cx);
            words.candidates.clear();
            self.sync_lyrics(cx);
        }
        cx.notify();
    }

    pub fn search_lyrics(&mut self, query: String, cx: &mut Context<Self>) {
        if let Some(song) = self.music.song_key()
            && self.music.words.searching
        {
            self.music.words.candidates.clear();
            self.lookup_lyrics(song, LyricRequest::Search(query), cx);
        }
    }

    pub fn choose_lyric(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(song) = self.music.song_key()
            && let Some(row) = self.music.words.candidates.get(index).cloned()
        {
            self.lookup_lyrics(song, LyricRequest::Select(row), cx);
        }
    }

    fn lookup_lyrics(&mut self, song: Song, request: LyricRequest, cx: &mut Context<Self>) {
        if self.tab != Tab::Music
            || self.music.panel != MusicPanel::Lyrics
            || !self.library.settings.online_lyrics
            || self.music.words.local()
        {
            return;
        }
        let mode = self.library.settings.lyric_mode();
        let words = &mut self.music.words;
        words.cancel();
        words.loading = true;
        words.error = None;
        words.cancel = Default::default();
        let cancel = words.cancel.clone();
        let provider = words.provider.clone();
        let api = self.dl.api.clone();
        let automatic = matches!(request, LyricRequest::Match);
        cx.spawn(async move |view, cx| {
            // 连续切歌时只查询停留的那首。手动搜索和点选候选无需等待。
            if automatic {
                cx.background_executor()
                    .timer(Duration::from_millis(500))
                    .await;
            }
            if cancel.load(Ordering::Acquire) {
                return;
            }
            let flag = cancel.clone();
            let track = song.clone();
            let Ok(pending) = view.update(cx, |s, _| {
                s.music
                    .words
                    .work
                    .start(move || provider.lookup(&api, &track, mode, request, &flag))
            }) else {
                return;
            };
            let Ok(result) = pending.recv().await else {
                return;
            };
            let _ = view.update(cx, |s, cx| {
                if cancel.load(Ordering::Acquire) || s.music.song_key().as_ref() != Some(&song) {
                    return;
                }
                let words = &mut s.music.words;
                words.loading = false;
                match result {
                    Ok(Lookup::Found {
                        sheet,
                        source,
                        different_length,
                    }) => words.remember(song, sheet, Some(source), different_length),
                    Ok(Lookup::Choices(rows)) => {
                        words.candidates = rows;
                        words.results = UniformListScrollHandle::new();
                    }
                    Ok(Lookup::Missing) => {
                        if words.searching {
                            words.error = Some("没有匹配结果，试试原文曲名或其他歌手名。".into());
                        }
                    }
                    Err(error) => words.error = Some(error.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn rematch_lyrics(&mut self, cx: &mut Context<Self>) {
        let Some(song) = self.music.song_key() else {
            return;
        };
        self.music.words.cache.retain(|old| old.song != song);
        self.music.words.reset();
        self.sync_lyrics(cx);
        cx.notify();
    }

    pub fn import_lyrics(&mut self, cx: &mut Context<Self>) {
        self.choose_lyric_file(false, cx);
    }

    pub fn import_translation(&mut self, cx: &mut Context<Self>) {
        self.choose_lyric_file(true, cx);
    }

    fn choose_lyric_file(&mut self, translation: bool, cx: &mut Context<Self>) {
        let Some(song) = self.music.song_key() else {
            return self.message("请先播放一首本机歌曲", cx);
        };
        let original = if translation {
            let words = &self.music.words;
            if !words.local()
                || words.has_translation
                || !matches!(words.sheet.as_deref(), Some(Sheet::Synced(_)))
            {
                return;
            }
            words.sheet.clone()
        } else {
            None
        };
        let token = self.music.token;
        let pick = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(
                if translation {
                    "选择同一版本的 LRC 译文"
                } else {
                    "选择 LRC 或 TXT 歌词"
                }
                .into(),
            ),
        });
        cx.spawn(async move |view, cx| {
            let Ok(Ok(Some(paths))) = pick.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let source = original.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    if let Some(sheet) = source {
                        return sheet.with_translation(&path);
                    }
                    if !path.extension().and_then(|s| s.to_str()).is_some_and(|s| {
                        s.eq_ignore_ascii_case("lrc") || s.eq_ignore_ascii_case("txt")
                    }) {
                        anyhow::bail!("请选择 .lrc 或 .txt 文件")
                    }
                    Sheet::local(&path)
                })
                .await;
            let _ = view.update(cx, |s, cx| {
                if s.music.token != token || s.music.song_key().as_ref() != Some(&song) {
                    return s.message("歌曲已切换，未载入歌词", cx);
                }
                if let Some(original) = original {
                    match result {
                        Ok(merged) => {
                            if !s.music.words.replace_with_translation(&original, merged) {
                                return s.message("原文已更换，未载入译文", cx);
                            }
                            if !s.library.settings.lyric_translation {
                                s.message("已载入译文，点击「译」可显示", cx);
                            }
                            cx.notify();
                        }
                        Err(e) => s.message(e.to_string(), cx),
                    }
                    return;
                }
                match result {
                    Ok(sheet) => s.music.words.remember(song, sheet, None, false),
                    Err(e) => s.message(e.to_string(), cx),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::{Ordering, Sheet, Song, Source, Words};

    #[test]
    fn local_translation_updates_one_cache_entry_and_rejects_stale_content() {
        let song = Song {
            sid: 10,
            title: "x".into(),
            artist: "y".into(),
            native: None,
            seconds: 100,
        };
        let mut words = Words::default();
        let text = || Sheet::parse("[00:01]A").unwrap();
        let merged = || Sheet::parse("[00:01]A\n[00:01]甲").unwrap();
        words.remember(song.clone(), text(), None, false);
        let prev = words.sheet.clone().unwrap();
        words.remember(song, text(), None, false);
        assert!(!words.replace_with_translation(&prev, merged()));
        let original = words.sheet.clone().unwrap();
        let released = std::sync::Arc::downgrade(&original);
        words.cursor = Some(0);
        words.offset = -500;
        assert!(words.replace_with_translation(&original, merged()));
        drop(original);
        assert!(released.upgrade().is_none());
        assert_eq!((words.offset, words.cursor), (-500, Some(0)));
        assert_eq!(words.cache.len(), 1);
        words.clear_online();
        assert!(words.cache[0].sheet.has_translation() && words.local());
    }

    #[test]
    fn offline_keeps_local_words_and_discards_online_state() {
        let mut words = Words::default();
        let song = |sid| Song {
            sid,
            title: "t".into(),
            artist: "a".into(),
            native: None,
            seconds: 120,
        };
        for i in 0..20 {
            words.remember(song(i), Sheet::Instrumental, Some(Source::Kugou), false);
        }
        assert_eq!(words.cache.len(), 12);
        words.remember(song(21), Sheet::Plain(vec!["local".into()]), None, false);
        words.remember(
            song(22),
            Sheet::Plain(vec!["online".into()]),
            Some(Source::Lrclib),
            true,
        );
        words.cancel = Default::default();
        let previous = words.cancel.clone();
        words.loading = true;
        words.searching = true;
        words.clear_online();
        assert!(previous.load(Ordering::Acquire));
        assert!(!words.loading && !words.searching && words.sheet.is_none());
        assert_eq!(words.cache.len(), 1);
        words.display(words.cache[0].clone());
        words.clear_online();
        assert!(words.local() && words.scroll.is_some());
    }
}
