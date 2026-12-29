//! 键盘和播放器的操作面板共用同一组命令。设置里的播放键优先于固定键位。
use super::{Playback, Studio, ViewerLayout};
use crate::preferences::{NAV_KEYS, Preferences};
use gpui_kit::{Context, Focusable, KeyDownEvent, Window};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PlaybackCommand {
    Play,
    Back,
    Forward,
    Mute,
    Restart,
    Layout,
    PreviousFrame,
    NextFrame,
    PreviousEvent,
    NextEvent,
    MarkA,
    MarkB,
}

impl PlaybackCommand {
    pub const BASIC: [Self; 6] = [
        Self::Play,
        Self::Mute,
        Self::Back,
        Self::Forward,
        Self::Restart,
        Self::Layout,
    ];
    pub const REPLAY: [Self; 6] = [
        Self::PreviousFrame,
        Self::NextFrame,
        Self::PreviousEvent,
        Self::NextEvent,
        Self::MarkA,
        Self::MarkB,
    ];

    pub fn key(self, settings: &Preferences) -> Option<&str> {
        let configured = &settings.shortcuts[NAV_KEYS..];
        let key = match self {
            Self::Play => return Some(&configured[0]),
            Self::Back => return Some(&configured[1]),
            Self::Forward => return Some(&configured[2]),
            Self::Mute => return Some(&configured[3]),
            Self::Restart => "r",
            Self::Layout => "f",
            Self::PreviousFrame => ",",
            Self::NextFrame => ".",
            Self::PreviousEvent => "j",
            Self::NextEvent => "k",
            Self::MarkA => "[",
            Self::MarkB => "]",
        };
        settings.player_key_free(key).then_some(key)
    }

    fn from_key(key: &str, settings: &Preferences, replay: bool) -> Option<Self> {
        Self::BASIC
            .into_iter()
            .chain(Self::REPLAY.into_iter().filter(|_| replay))
            .find(|action| action.key(settings) == Some(key))
    }

    fn repeatable(self) -> bool {
        matches!(
            self,
            Self::Back
                | Self::Forward
                | Self::PreviousFrame
                | Self::NextFrame
                | Self::PreviousEvent
                | Self::NextEvent
        )
    }
}

#[derive(Clone, Copy)]
pub(crate) enum EventTarget {
    Mistake,
    Filtered,
    Difference,
}

impl Playback {
    /// 同一个 J/K 按键在普通回放、复盘和对比中有不同目标，提示也要遵循同一顺序。
    pub(crate) fn event_target(&self) -> EventTarget {
        if !self.options_open && self.comparison.is_some() {
            EventTarget::Difference
        } else if !self.options_open && self.review.active_aim() {
            EventTarget::Filtered
        } else {
            EventTarget::Mistake
        }
    }

    fn run_command(&mut self, action: PlaybackCommand, cx: &mut Context<Self>) {
        use PlaybackCommand::*;
        self.review.dragging = false;
        if let Some(ms) = self.scrub.take()
            && !matches!(action, Layout | Restart)
        {
            self.player.seek(ms);
        }
        match action {
            Play => self.player.toggle_play(),
            Back => self.player.seek_by(-5000.),
            Forward => self.player.seek_by(5000.),
            Mute => self.player.toggle_mute(),
            Restart => self.player.restart(),
            PreviousFrame | NextFrame => self.player.step_frame(action == NextFrame),
            MarkA => self.player.mark_a(),
            MarkB => self.player.mark_b(),
            PreviousEvent | NextEvent => {
                let forward = action == NextEvent;
                match self.event_target() {
                    EventTarget::Difference => {
                        self.jump_difference(forward, cx);
                        return;
                    }
                    EventTarget::Filtered => {
                        self.review.jump(&mut self.player, forward);
                        cx.notify();
                        return;
                    }
                    EventTarget::Mistake => self.review.jump_mistake(&mut self.player, forward),
                }
            }
            Layout => {
                // 还原时继续使用原先的筛选和视野，仅清除旧布局里的指针状态。
                self.layout = if self.expanded() {
                    ViewerLayout::Normal
                } else {
                    ViewerLayout::Expanded
                };
                self.review.hover = None;
                cx.notify();
                return;
            }
        }
        if !self.player.playing && self.review.open {
            self.review
                .center(self.player.position(), self.player.media.chart.duration);
        }
        cx.notify();
    }
}

impl Studio {
    pub(crate) fn toggle_player_keys(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.visible_playback().is_some() {
            self.preview.keys_open = !self.preview.keys_open;
            w.focus(&self.focus, cx);
            cx.notify();
        }
    }

    pub(crate) fn player_command(
        &mut self,
        action: PlaybackCommand,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.preview.keys_open {
            self.toggle_player_keys(w, cx);
        }
        if let Some(view) = self.visible_playback() {
            view.update(cx, |v, cx| v.run_command(action, cx));
            if action == PlaybackCommand::Layout {
                cx.notify();
            }
        }
    }

    /// 返回键逐层退出。长按 Esc 不会连续关闭多个面板或误关播放器。
    fn back_from_player(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let searching = self.search_field().read(cx).focus_handle(cx).is_focused(w);
        w.focus(&self.focus, cx);
        if searching {
            return;
        }
        if self.preview.keys_open {
            self.toggle_player_keys(w, cx);
        } else if let Some(view) = self.visible_playback().filter(|v| v.read(cx).tools_open()) {
            view.update(cx, |v, cx| v.toggle_tools(cx));
        } else if self.expanded_playback(cx) {
            self.player_command(PlaybackCommand::Layout, w, cx);
        } else if let Some(view) = self.preview.playback().filter(|v| v.read(cx).clips_open()) {
            view.update(cx, |v, cx| v.toggle_clips(cx));
        } else {
            self.close_preview(cx);
            cx.notify();
        }
    }

    pub(in crate::studio) fn player_key(
        &mut self,
        ev: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = ev.keystroke.key.as_str();
        let mods = ev.keystroke.modifiers;
        if key == "escape" {
            if !ev.is_held {
                self.back_from_player(w, cx);
            }
            return true;
        }
        if self.visible_playback().is_none() {
            return false;
        }
        if mods.control || mods.alt || mods.platform {
            return self.preview.keys_open;
        }
        if key == "f1" && !mods.shift {
            if !ev.is_held {
                self.toggle_player_keys(w, cx);
            }
            return true;
        }
        if key == "f2" && !mods.shift {
            if !ev.is_held {
                self.change_playback_display(|p| p.monitor = !p.monitor, cx);
            }
            return true;
        }
        if !self.focus.is_focused(w) {
            return false;
        }
        let Some(action) =
            PlaybackCommand::from_key(key, &self.library.settings, self.preview.is_replay())
        else {
            return self.preview.keys_open;
        };
        if matches!(action, PlaybackCommand::Layout | PlaybackCommand::Restart) && mods.shift {
            return false;
        }
        if !ev.is_held || action.repeatable() {
            self.player_command(action, w, cx);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::{NAV_KEYS, PlaybackCommand as Command, Preferences};

    #[test]
    fn every_keycap_triggers_its_command_even_when_remapped() {
        let mut settings = Preferences::default();
        for forward in ["right", "r", "f", "j", "k", "[", "]", ",", "."] {
            settings.shortcuts[NAV_KEYS + 2] = forward.into();
            for action in Command::BASIC.into_iter().chain(Command::REPLAY) {
                if let Some(key) = action.key(&settings) {
                    assert_eq!(Command::from_key(key, &settings, true), Some(action));
                    let preview = Command::BASIC.contains(&action).then_some(action);
                    assert_eq!(Command::from_key(key, &settings, false), preview);
                } else {
                    assert_eq!(action.key(&Preferences::default()), Some(forward));
                }
            }
        }
    }
}
