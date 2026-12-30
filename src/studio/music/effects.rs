//! 只为前台播放器准备当前歌曲的节拍和画面。切歌或隐藏时取消工作，
//! 等短暂的连按结束才去读取谱面和解码素材。
use super::*;
use crate::{
    lazer::music::SongId,
    music::effects::{self, Beat, Presentation, Visuals},
};

#[derive(Default)]
pub(crate) struct Effects {
    pub panel: bool,
    pub page: crate::music::effects::Page,
    pub data: Option<Presentation>,
    pub marks: Arc<Vec<(f32, f32)>>,
    pub error: Option<String>,
    pub loading: bool,
    key: Option<(SongId, bool, bool)>,
    cancel: Arc<AtomicBool>,
    work: Latest<1>,
}

impl Effects {
    pub(crate) fn clear(&mut self, cx: &mut App) {
        self.cancel.store(true, Ordering::Release);
        self.key = None;
        self.loading = false;
        self.error = None;
        if let Some(data) = self.data.take() {
            if let Some(video) = data.video {
                video.release(cx);
            }
            if let Some(story) = data.story {
                story.release(cx);
            }
            self.marks = Arc::default();
        }
    }
}

impl Drop for Effects {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

impl Music {
    pub(crate) fn beat(&self) -> Option<Beat> {
        self.effects
            .data
            .as_ref()?
            .rhythm
            .beat(self.position.as_secs_f64() * 1000., self.tuning.rate())
    }

    pub(crate) fn next_kiai(&self) -> Option<f64> {
        self.effects.data.as_ref()?.rhythm.next_kiai(
            self.position.as_secs_f64() * 1000.,
            self.duration?.as_secs_f64() * 1000.,
        )
    }
}

impl Studio {
    pub(crate) fn jump_to_kiai(&mut self, cx: &mut Context<Self>) {
        let m = &mut self.music;
        if let Some(ms) = m.next_kiai() {
            m.seek_to(Duration::from_secs_f64(ms / 1000.) + Duration::from_nanos(1));
            self.remember_music(cx);
            cx.notify();
        }
    }

    pub(crate) fn change_visuals(&mut self, visuals: Visuals, cx: &mut Context<Self>) {
        self.library.player.visuals = visuals;
        self.save(cx);
        cx.notify();
    }

    pub(crate) fn sync_music_effects(&mut self, visible: bool, cx: &mut Context<Self>) {
        let m = &mut self.music;
        let mut options = self.library.player.visuals;
        let key = m
            .current_id()
            .filter(|_| visible && m.ready)
            .map(|id| (id, options.video, options.storyboard));
        if m.effects.key == key {
            return;
        }
        let Some((id, ..)) = key else {
            m.effects.clear(cx);
            return;
        };
        // 在同一首歌上切换画面时保留节拍和另一图层。关闭一层只需释放它，
        // 无需为了关闭视频再次解析故事板，或让播放中的视频重新定位。
        if m.effects.key.is_some_and(|(prev, ..)| prev == id)
            && let Some(data) = &mut m.effects.data
        {
            m.effects.cancel.store(true, Ordering::Release);
            if !options.video
                && let Some(video) = data.video.take()
            {
                video.release(cx);
            }
            if !options.storyboard
                && let Some(story) = data.story.take()
            {
                story.release(cx);
            }
            options.video &= data.video.is_none();
            options.storyboard &= data.story.is_none();
            if !options.video && !options.storyboard {
                m.effects.key = key;
                m.effects.loading = false;
                m.effects.error = None;
                data.issue = None;
                return;
            }
        } else {
            m.effects.clear(cx);
        }
        m.effects.key = key;
        m.effects.loading = true;
        m.effects.cancel = Arc::default();
        let cancel = m.effects.cancel.clone();
        cx.spawn(async move |view, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(220))
                .await;
            let Ok(Some(pending)) = view.update(cx, |s, _| {
                let m = &mut s.music;
                if cancel.load(Ordering::Acquire) || m.current_id() != Some(id) {
                    return None;
                }
                let root = m.collection.as_ref()?.root.clone();
                let track = m.track()?.clone();
                let flag = cancel.clone();
                Some(
                    m.effects
                        .work
                        .start(move || effects::load(&track, &root, options, &flag)),
                )
            }) else {
                return;
            };
            let Ok(result) = pending.recv().await else {
                return;
            };
            let _ = view.update(cx, |s, cx| {
                let m = &mut s.music;
                if cancel.load(Ordering::Acquire) || m.current_id() != Some(id) {
                    return;
                }
                m.effects.loading = false;
                match result {
                    Ok(mut data) => {
                        if let Some(previous) = m.effects.data.take() {
                            data.video = data.video.or(previous.video);
                            data.story = data.story.or(previous.story);
                        }
                        m.effects.error = None;
                        if let Some(duration) = m.duration {
                            m.effects.marks =
                                Arc::new(data.rhythm.marks(duration.as_secs_f64() * 1000.));
                        }
                        m.effects.data = Some(data);
                    }
                    Err(e) => m.effects.error = Some(e.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }
}
