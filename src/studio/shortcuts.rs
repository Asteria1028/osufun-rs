//! 窗口级快捷键先处理当前输入焦点，再交给活动页面，避免打字时误触播放器。
use super::*;
impl Studio {
    fn press_tap(&mut self, key: usize, cx: &mut Context<Self>) {
        let running = self.tap.running();
        self.tap
            .press(key, false, std::time::Instant::now(), &self.library.tapping);
        if running || !self.tap.running() {
            return;
        }
        // 只在第一击启动一轮计时。按键沿用事件时间，图表每 100 ms 采样，
        // 倒计时不需要跟随高刷显示器每帧重绘。新一轮会取消旧的计时任务。
        self.speed_scroll.set_offset(Default::default());
        self.tap_timer = Some(cx.spawn(async move |view, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(33))
                    .await;
                if !view
                    .update(cx, |s, cx| {
                        if !s.tap.running() {
                            return false;
                        }
                        let done = s
                            .tap
                            .tick(std::time::Instant::now(), &mut s.library.tapping);
                        if done {
                            s.save(cx);
                        }
                        cx.notify();
                        !done
                    })
                    .unwrap_or(false)
                {
                    break;
                }
            }
        }));
    }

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
        if self.tab == Tab::Practice
            && !self.preview.is_open()
            && !self.movies.show
            && (self.practice.clips.is_some()
                || self.practice.analyzing
                || self.practice.skills.is_some())
            && key == "escape"
        {
            if self.practice.clips.is_some() {
                self.close_practice_clips(cx);
            } else {
                self.close_practice_skills(cx);
            }
            win.focus(&self.focus, cx);
            cx.stop_propagation();
            return;
        }
        if self.movies.show || self.preview.editor.is_some() {
            if key == "escape" && !ev.is_held {
                if self.movies.show {
                    self.movies.show = false;
                } else {
                    self.preview.close_editor(cx);
                }
                win.focus(&self.focus, cx);
                cx.notify();
            }
            cx.stop_propagation();
            return;
        }
        if self.hub.confirmed.is_some() {
            if key == "escape" {
                self.hub.confirmed = None;
                cx.notify()
            }
            cx.stop_propagation();
            return;
        }
        if self.visible_playback().is_some()
            && ((key == "escape" && self.expanded_playback(cx))
                || (key == "f"
                    && !mods.control
                    && !mods.alt
                    && !mods.platform
                    && !mods.shift
                    && self.focus.is_focused(win)
                    && self.library.settings.player_key_free(key)))
        {
            if !ev.is_held {
                win.focus(&self.focus, cx);
                self.toggle_player_layout(cx);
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
        if self.tab == Tab::Profile && !self.preview.is_open() && self.cards.is_some() {
            if key == "escape" {
                if !ev.is_held {
                    self.back_from_cards(cx);
                    win.focus(&self.focus, cx);
                }
                cx.stop_propagation();
                return;
            }
            // 全局搜索框选中文字时，Ctrl+C 仍交给输入框。
            if self.focus.is_focused(win)
                && mods.control
                && !mods.shift
                && !mods.alt
                && matches!(key, "c" | "s")
            {
                if !ev.is_held {
                    if key == "c" {
                        self.copy_card(cx);
                    } else {
                        self.save_card(cx);
                    }
                }
                cx.stop_propagation();
                return;
            }
        }
        if !self.preview.is_open() && self.planner_open() && key == "escape" {
            self.close_planner(win, cx);
            cx.stop_propagation();
            return;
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
                self.press_tap(i, cx);
            } else {
                return;
            }
            cx.stop_propagation();
        } else if self.preview.is_open() {
            if key == "escape" {
                if ev.is_held {
                    cx.stop_propagation();
                    return;
                }
                win.focus(&self.focus, cx);
                if let Some(view) = self.preview.playback().filter(|v| v.read(cx).clips_open()) {
                    view.update(cx, |v, cx| v.toggle_clips(cx));
                } else {
                    self.close_preview(cx);
                }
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
                    v.review.dragging = false;
                    if let Some(ms) = v.scrub.take() {
                        v.player.seek(ms);
                    }
                    if action.is_none()
                        && matches!(key, "j" | "k")
                        && v.comparison.is_some()
                        && !v.options_open
                    {
                        v.jump_difference(key == "k", cx);
                        return;
                    }
                    if action.is_none()
                        && matches!(key, "j" | "k")
                        && v.review.active_aim()
                        && !v.options_open
                    {
                        v.review.jump(&mut v.player, key == "k");
                        cx.notify();
                        return;
                    }
                    let p = &mut v.player;
                    match action {
                        Some(0) if !ev.is_held => p.toggle_play(),
                        Some(1) => p.seek_by(-5000.),
                        Some(2) => p.seek_by(5000.),
                        Some(3) if !ev.is_held => p.toggle_mute(),
                        None if key == "j" || key == "k" => v.review.jump_mistake(p, key == "k"),
                        None if key == "," => p.step_frame(false),
                        None if key == "." => p.step_frame(true),
                        None if key == "[" && !ev.is_held => p.mark_a(),
                        None if key == "]" && !ev.is_held => p.mark_b(),
                        _ => return,
                    }
                    if !p.playing && v.review.open {
                        v.review.center(p.position(), p.media.chart.duration);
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
            self.set_selection_mode(false);
            self.show_options = false;
            win.focus(&self.focus, cx);
        }
        cx.notify();
    }
}
