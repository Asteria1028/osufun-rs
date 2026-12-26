//! 窗口级快捷键先处理当前输入焦点，再交给活动页面，避免打字时误触播放器。
use super::*;
impl Studio {
    pub fn on_key_up(&mut self, ev: &KeyUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.tab == Tab::Speed
            && let Some(i) = self
                .library
                .tapping
                .keys
                .iter()
                .position(|k| k == &ev.keystroke.key)
        {
            self.tap.held[i] = false;
            cx.notify();
        }
    }
    pub fn on_key(&mut self, ev: &KeyDownEvent, win: &mut Window, cx: &mut Context<Self>) {
        if self.cleanup.writing {
            cx.stop_propagation();
            return;
        }
        let key = ev.keystroke.key.as_str();
        let mods = ev.keystroke.modifiers;
        if self.hub.confirmed.is_some() {
            if key == "escape" {
                self.hub.confirmed = None;
                cx.notify()
            }
            cx.stop_propagation();
            return;
        }
        if self.tab == Tab::Welcome && !self.preview.is_open() {
            if !ev.is_held && matches!(key, "escape" | "enter") {
                self.finish_guide(cx)
            }
            return;
        }
        if self.tab == Tab::Settings {
            if let Some(binding) = self.hub.binding {
                if key == "escape" {
                    self.hub.binding = None;
                    cx.notify()
                } else if !ev.is_held && !mods.alt && !mods.platform {
                    self.assign_shortcut(binding, key, cx)
                }
                cx.stop_propagation();
                return;
            }
            if key == "escape" {
                if self.bulk.editing_directory || !self.focus.is_focused(win) {
                    self.bulk.editing_directory = false;
                    win.focus(&self.focus, cx);
                    cx.notify()
                } else {
                    self.leave_settings(cx)
                }
                cx.stop_propagation();
                return;
            }
        }
        if mods.control
            && !mods.alt
            && !mods.shift
            && !ev.is_held
            && self.library.settings.onboarded
            && self.nav_key(key, win, cx)
        {
            cx.stop_propagation();
            return;
        }
        if (self.tab == Tab::Profile || self.preview.is_replay())
            && mods.control
            && !mods.shift
            && !mods.alt
            && key == "o"
            && !ev.is_held
        {
            win.focus(&self.focus, cx);
            self.pick_replay(false, cx);
            cx.stop_propagation();
            return;
        }
        if self.tab == Tab::Speed && !self.preview.is_open() && self.focus.is_focused(win) {
            let mods = ev.keystroke.modifiers;
            if mods.control || mods.alt || mods.platform || ev.is_held {
                return;
            }
            if key == "escape" {
                self.tap.reset();
            } else if let Some(i) = self.tap.binding {
                if self.library.tapping.assign(i, key) {
                    self.tap.reset();
                    self.save(cx);
                } else {
                    self.message("请选不同的字母、数字、符号、方向键或空格", cx);
                }
            } else if key == "enter" && self.tap.finished {
                self.tap.reset();
            } else if let Some(i) = self.library.tapping.keys.iter().position(|k| k == key) {
                self.tap.press(
                    i,
                    ev.is_held,
                    std::time::Instant::now(),
                    &self.library.tapping,
                );
            } else {
                return;
            }
            cx.stop_propagation();
        } else if self.preview.is_open() {
            if key == "escape" {
                win.focus(&self.focus, cx);
                self.close_preview(cx);
            } else if let Some(view) = self.preview.playback() {
                if mods.control || mods.alt || mods.platform || !self.focus.is_focused(win) {
                    return;
                }
                let action = self.library.settings.shortcuts[crate::preferences::NAV_KEYS..]
                    .iter()
                    .position(|k| k == key);
                if action.is_none()
                    && !(self.preview.is_replay()
                        && matches!(key, "," | "." | "[" | "]" | "j" | "k"))
                {
                    return;
                }
                view.update(cx, |v, cx| {
                    if let Some(ms) = v.scrub.take() {
                        v.player.seek(ms);
                    }
                    let p = &mut v.player;
                    match action {
                        Some(0) if !ev.is_held => p.toggle_play(),
                        Some(1) => p.seek(p.position - 5000.),
                        Some(2) => p.seek(p.position + 5000.),
                        Some(3) if !ev.is_held => p.toggle_mute(),
                        None if key == "j" || key == "k" => p.jump_mistake(key == "k"),
                        None if key == "," => p.step_frame(false),
                        None if key == "." => p.step_frame(true),
                        None if key == "[" && !ev.is_held => p.mark_a(),
                        None if key == "]" && !ev.is_held => p.mark_b(),
                        _ => return,
                    }
                    cx.notify();
                });
                cx.stop_propagation();
                return;
            }
        } else if self.tab == Tab::Music
            && self.focus.is_focused(win)
            && !ev.is_held
            && !mods.control
            && !mods.alt
            && !mods.platform
            && !mods.shift
            && matches!(key, "space" | "left" | "right")
        {
            if key == "space" {
                self.toggle_music(cx)
            } else {
                self.skip_track(key == "right", cx);
            }
            cx.stop_propagation();
        } else if key == "escape" {
            if self.tab == Tab::Music
                && self.music.panel == MusicPanel::Lyrics
                && self.music.words.searching
            {
                self.toggle_lyric_search(win, cx);
                return;
            }
            if self.music.clip.is_some() {
                self.music.stop();
            }
            self.bulk.editing_directory = false;
            self.selecting = false;
            self.feed.selecting_range = None;
            self.selection.clear();
            self.show_options = false;
            win.focus(&self.focus, cx);
        }
        cx.notify();
    }
}
