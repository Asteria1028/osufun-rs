use super::*;
use crate::lyrics::{Provider, Sheet, Song};
use std::collections::VecDeque;

#[derive(Default)]
pub struct Words {
    pub sheet: Option<Arc<Sheet>>,
    pub local: bool,
    pub error: Option<String>,
    pub loading: bool,
    pub offset: i64,
    pub cursor: Option<usize>,
    pub scroll: Option<ListState>,
    cache: VecDeque<(Song, Arc<Sheet>, bool)>,
    provider: Arc<Provider>,
    cancel: Arc<AtomicBool>,
}

impl Words {
    pub(super) fn cancel(&mut self) {
        self.cancel.store(true, Ordering::Release);
        self.loading = false;
    }
    pub(super) fn reset(&mut self) {
        self.cancel();
        self.sheet = None;
        self.local = false;
        self.error = None;
        self.offset = 0;
        self.cursor = None;
        self.scroll = None;
    }
    fn display(&mut self, sheet: Arc<Sheet>, local: bool) {
        self.scroll = match sheet.as_ref() {
            Sheet::Plain(lines) => Some(ListState::new(lines.len(), ListAlignment::Top, px(120.))),
            _ => None,
        };
        self.sheet = Some(sheet);
        self.local = local;
    }
    fn remember(&mut self, song: Song, sheet: Sheet, local: bool) {
        self.reset();
        let sheet = Arc::new(sheet);
        self.cache.retain(|(key, _, _)| key != &song);
        self.cache.push_front((song, sheet.clone(), local));
        self.cache.truncate(12);
        self.display(sheet, local);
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
            title: track.title.clone(),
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
    pub fn enable_lyrics(&mut self, cx: &mut Context<Self>) {
        let enabled = !self.library.settings.online_lyrics;
        self.library.settings.online_lyrics = enabled;
        if !enabled {
            self.music.words.cache.retain(|(_, _, local)| *local);
            if !self.music.words.local {
                self.music.words.reset();
            }
        }
        self.save(cx);
        self.sync_lyrics(cx);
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
        if words.sheet.is_some() || words.loading {
            return;
        }
        if let Some((_, sheet, local)) = words.cache.iter().find(|(key, _, _)| key == &song) {
            words.display(sheet.clone(), *local);
            return;
        }
        if !self.library.settings.online_lyrics {
            return;
        }
        words.reset();
        words.loading = true;
        words.cancel = Default::default();
        let (cancel, provider, api) = (
            words.cancel.clone(),
            words.provider.clone(),
            self.dl.api.clone(),
        );
        cx.spawn(async move |view, cx| {
            // Skip intermediate tracks when the user taps next several times.
            cx.background_executor()
                .timer(Duration::from_millis(500))
                .await;
            if cancel.load(Ordering::Acquire) {
                return;
            }
            let query = song.clone();
            let flag = cancel.clone();
            let result = cx
                .background_executor()
                .spawn(async move { provider.fetch(&api, &query, &flag) })
                .await;
            let _ = view.update(cx, |s, cx| {
                if cancel.load(Ordering::Acquire) || s.music.song_key().as_ref() != Some(&song) {
                    return;
                }
                let words = &mut s.music.words;
                words.loading = false;
                match result {
                    Ok(sheet) => words.remember(song, sheet, false),
                    Err(e) => words.error = Some(e.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn rematch_lyrics(&mut self, cx: &mut Context<Self>) {
        let Some(song) = self.music.song_key() else {
            return;
        };
        self.music.words.cache.retain(|(key, _, _)| key != &song);
        self.music.words.reset();
        self.sync_lyrics(cx);
        cx.notify();
    }

    pub fn import_lyrics(&mut self, cx: &mut Context<Self>) {
        let Some(song) = self.music.song_key() else {
            return self.message("请先播放一首本机歌曲", cx);
        };
        let token = self.music.token;
        let pick = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("选择 LRC 或 TXT 歌词".into()),
        });
        cx.spawn(async move |view, cx| {
            let Ok(Ok(Some(paths))) = pick.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let result = cx
                .background_executor()
                .spawn(async move {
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
                match result {
                    Ok(sheet) => s.music.words.remember(song, sheet, true),
                    Err(e) => s.message(e.to_string(), cx),
                }
                cx.notify();
            });
        })
        .detach();
    }
}
