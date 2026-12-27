//! 每次打开面板固定一个参考时刻，播放中查看列表时，待收藏区间不会跟着移动。
use super::Playback;
use crate::preview::{
    Player,
    recording::clips::{ChartKey, Clip, Clips},
};
use gpui_kit::{Context, UniformListScrollHandle};

pub(crate) struct ClipPanel {
    key: ChartKey,
    clips: Clips,
    pub scroll: UniformListScrollHandle,
    pub opened_at: Option<f32>,
    pub error: Option<&'static str>,
}

impl ClipPanel {
    pub fn new(player: &Player, clips: &Clips) -> Option<Box<Self>> {
        let track = player.replay.as_ref()?;
        let key = track.clip_key?;
        Some(Box::new(Self {
            key,
            clips: clips.clone(),
            scroll: UniformListScrollHandle::new(),
            opened_at: None,
            error: None,
        }))
    }

    pub fn entries(&self) -> &[Clip] {
        self.clips.for_chart(self.key)
    }
    pub fn contains(&self, clip: Clip) -> bool {
        self.clips.contains(clip)
    }
    pub fn close(&mut self) {
        self.opened_at = None;
        self.error = None;
    }
}

impl Playback {
    /// 从练习室打开时只在这局完整覆盖唯一收藏的情况下直达循环。
    /// 其余情况保留选择权。隐藏窗口打开的回放也不会在后台播放。
    pub(crate) fn start_saved_clips(&mut self, cx: &mut Context<Self>) {
        let Some(panel) = &self.clips else {
            self.player.pause_replay();
            return;
        };
        if let &[clip] = panel.entries()
            && let Some(track) = &self.player.replay
            && let Some((a, b)) = clip.within(track.played_until)
        {
            self.player.loop_start = Some(a);
            self.player.loop_end = Some(b);
            self.player.seek(a);
            cx.notify();
        } else {
            self.player.pause_replay();
            self.toggle_clips(cx);
        }
    }

    pub(crate) fn clips_open(&self) -> bool {
        self.clips.as_ref().is_some_and(|c| c.opened_at.is_some())
    }

    pub(crate) fn close_clips(&mut self) {
        if let Some(panel) = self.clips.as_mut() {
            panel.close();
        }
    }

    pub(crate) fn toggle_clips(&mut self, cx: &mut Context<Self>) {
        let Some(panel) = &mut self.clips else { return };
        if panel.opened_at.is_some() {
            panel.close();
        } else {
            panel.opened_at = Some(self.scrub.unwrap_or(self.player.position()));
            self.options_open = false;
            self.review.hover = None;
            self.review.dragging = false;
            self.scrub = None;
        }
        cx.notify();
    }

    pub(crate) fn loop_clip(&self) -> Option<Clip> {
        Clip::new(
            self.clips.as_ref()?.key,
            self.player.loop_start?,
            self.player.loop_end?,
        )
    }

    pub(crate) fn nearby_clip(&self, at: f32) -> Option<Clip> {
        let key = self.clips.as_ref()?.key;
        let (start, end) = self.player.review_range(at)?;
        Clip::new(key, start, end)
    }

    pub(crate) fn set_clip(&mut self, clip: Clip, keep: bool, cx: &mut Context<Self>) {
        let Some(panel) = self.clips.as_mut().filter(|c| c.key == clip.chart) else {
            return;
        };
        // 用稳定的时间和谱面标识执行操作，列表重排后仍然作用于原来的片段。
        let _ = self.owner.update(cx, |studio, cx| {
            let clips = &mut studio.library.clips;
            let was_empty = clips.for_chart(clip.chart).is_empty();
            let result = if keep {
                clips.add(clip)
            } else {
                Ok(clips.remove(clip))
            };
            panel.clips = clips.clone();
            panel.error = result.err();
            if panel.error.is_some() {
                panel.opened_at.get_or_insert(clip.start);
            }
            if result == Ok(true) {
                let changed = was_empty != clips.for_chart(clip.chart).is_empty();
                studio.save(cx);
                if changed && studio.practice.filter.with_clips() {
                    studio.query_practice(false, cx);
                }
            }
        });
        cx.notify();
    }

    pub(crate) fn play_clip(&mut self, clip: Clip, cx: &mut Context<Self>) {
        if !self
            .clips
            .as_ref()
            .is_some_and(|c| c.key == clip.chart && c.contains(clip))
        {
            return;
        }
        let duration = self.player.media.chart.duration;
        let Some((a, b)) = clip.within(duration) else {
            return;
        };
        self.scrub = None;
        self.review.dragging = false;
        self.review.center((a + b) * 0.5, duration);
        self.player.play_range(a, b);
        self.close_clips();
        cx.notify();
    }
}
