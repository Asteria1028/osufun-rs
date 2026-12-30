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
        if self.tab == Tab::Music && !self.preview.is_open() && !self.movies.show {
            if self.music.effects.panel && key == "escape" && !ev.is_held {
                self.music.effects.panel = false;
                win.focus(&self.focus, cx);
                cx.notify();
                cx.stop_propagation();
                return;
            }
            if key == "f11" && !mods.control && !mods.alt && !ev.is_held {
                self.music_fullscreen(win, cx);
                cx.stop_propagation();
                return;
            }
            if self.music.immersive && key == "escape" && !ev.is_held {
                if self.music.organizer.dialog.is_some() {
                    self.cancel_music_edit(win, cx);
                } else {
                    self.immersive_mode(false, win, cx);
                }
                cx.stop_propagation();
                return;
            }
        }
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
            if !self.movies.show && !mods.control && !mods.alt && !mods.platform && !mods.shift {
                match key {
                    "space" if !ev.is_held => self.toggle_movie_preview(cx),
                    "left" | "right" => self.movie_step(key == "right", cx),
                    _ => {}
                }
            }
            if key == "escape" && !ev.is_held {
                if self.movies.show {
                    self.movies.show = false;
                } else if self
                    .preview
                    .editor
                    .as_ref()
                    .is_some_and(|e| matches!(e.page, movie::Page::Adjust(_)))
                {
                    self.movie_page(movie::Page::Profile, cx);
                } else {
                    self.exit_movie(cx);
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
        if self.preview.is_open() && self.player_key(ev, win, cx) {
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
        if self.tab == Tab::Music
            && key == "escape"
            && (self.music.organizer.dialog.is_some()
                || self.music.organizer.selecting
                || self.music.shelf() != crate::music::library::Shelf::Home)
        {
            self.cancel_music_edit(win, cx);
            cx.stop_propagation();
            return;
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
        if self.tab == Tab::Movies
            && !self.preview.is_open()
            && self.footage.choosing
            && key == "escape"
        {
            self.footage.choosing = false;
            win.focus(&self.focus, cx);
            cx.notify();
            cx.stop_propagation();
            return;
        }
        if (matches!(self.tab, Tab::Profile | Tab::Movies) || self.preview.is_replay())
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
            return;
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
