//! 定时器和系统媒体键都交给主窗口串行处理，最小化或切到游戏页不影响控制。
//! 定时暂停不调用「清空队列」，也不改变下一次启动的播放设置。
use super::*;
use crate::{
    music::sound::Sound,
    platform::media::{Command, Session, Target, TrackInfo},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Sleep {
    #[default]
    Off,
    End,
    Minutes(u16),
}

#[derive(Default)]
pub(crate) struct SleepTimer {
    pub mode: Sleep,
    pub label: Option<String>,
    task: Option<Task<()>>,
}

pub(crate) struct Media {
    target: Target,
    active: Option<(Session, Task<()>)>,
    #[cfg(not(windows))]
    registered: bool,
    pub unavailable: bool,
}
impl Media {
    pub fn new(window: &Window) -> Self {
        Self {
            target: Target::new(window),
            active: None,
            #[cfg(not(windows))]
            registered: false,
            unavailable: false,
        }
    }
    pub fn close(&mut self) {
        self.active = None;
        #[cfg(not(windows))]
        {
            self.registered = false;
        }
        self.unavailable = false;
    }
    pub fn connected(&self) -> bool {
        #[cfg(not(windows))]
        if !self.registered {
            return false;
        }
        self.active.is_some()
    }
    fn update(&mut self, info: TrackInfo, cx: &mut Context<Studio>) -> anyhow::Result<()> {
        if self.active.is_none() {
            let (tx, rx) = async_channel::bounded(16);
            let session = Session::new(&self.target, tx, cx)?;
            let task = cx.spawn(async move |view, cx| {
                while let Ok(cmd) = rx.recv().await {
                    if view.update(cx, |s, cx| s.media_command(cmd, cx)).is_err() {
                        break;
                    }
                }
            });
            self.active = Some((session, task));
        }
        if let Some((session, _)) = &mut self.active {
            session.update(info)?;
        }
        Ok(())
    }
}

impl Studio {
    pub(crate) fn change_sound(&mut self, sound: Sound, cx: &mut Context<Self>) {
        self.preview_sound(sound, cx);
        self.save(cx);
    }
    pub(super) fn preview_sound(&mut self, mut sound: Sound, cx: &mut Context<Self>) {
        sound.clamp();
        if sound == self.library.player.sound {
            return;
        }
        self.library.player.sound = sound;
        if self.music.clip.is_none()
            && let Some(handle) = &self.music.handle
        {
            handle.send(Control::Sound(sound));
        }
        cx.notify();
    }
    pub(crate) fn toggle_media_keys(&mut self, cx: &mut Context<Self>) {
        self.library.player.media_keys_disabled = !self.library.player.media_keys_disabled;
        self.music.media.close();
        self.sync_media(cx);
        self.save(cx);
        cx.notify();
    }
    pub(super) fn sync_media(&mut self, cx: &mut Context<Self>) {
        let m = &mut self.music;
        if self.library.player.media_keys_disabled
            || self.preview.is_open()
            || m.current.is_none()
            || !m.ready
            || m.handle.is_none()
            || m.clip.is_some()
        {
            m.media.close();
            return;
        }
        // 测试调度器中的窗口不应占用桌面的真实媒体会话。
        if cfg!(test) || m.media.unavailable {
            return;
        }
        let Some(track) = m.track() else {
            return;
        };
        let info = TrackInfo {
            title: track.title.clone(),
            artist: track.artist.clone(),
            paused: m.paused,
            id: m.token,
        };
        if let Err(error) = m.media.update(info, cx) {
            eprintln!("系统媒体控制不可用：{error:#}");
            m.media.close();
            m.media.unavailable = true;
        }
    }
    pub(super) fn media_command(&mut self, command: Command, cx: &mut Context<Self>) {
        let ready = !self.library.player.media_keys_disabled
            && !self.preview.is_open()
            && self.music.current.is_some()
            && self.music.clip.is_none()
            && self.music.ready
            && self.music.handle.is_some();
        match command {
            #[cfg(not(windows))]
            Command::Connected => {
                self.music.media.registered = true;
                cx.notify();
            }
            #[cfg(not(windows))]
            Command::Unavailable => {
                self.music.media.close();
                self.music.media.unavailable = true;
                cx.notify();
            }
            _ if !ready => {}
            Command::Play if self.music.paused => self.toggle_music(cx),
            Command::Pause if !self.music.paused => self.toggle_music(cx),
            Command::Play | Command::Pause => {}
            #[cfg(not(windows))]
            Command::Toggle => self.toggle_music(cx),
            Command::Previous | Command::Next => self.skip_track(command == Command::Next, cx),
            Command::Stop => self.end_music_track(cx),
        }
    }

    pub(crate) fn set_sleep_timer(&mut self, mode: Sleep, cx: &mut Context<Self>) {
        // 丢弃旧 Task 会取消旧计时，防止重新设置后上一份任务提早暂停。
        let mut timer = SleepTimer {
            mode,
            ..Default::default()
        };
        match mode {
            Sleep::Off => {}
            Sleep::End => timer.label = Some("播完本首".to_owned()),
            Sleep::Minutes(minutes) => {
                let delay = Duration::from_secs(u64::from(minutes) * 60);
                let when = chrono::Local::now() + delay;
                timer.label = Some(format!("{} 暂停", when.format("%H:%M")));
                let alarm = cx.background_executor().timer(delay);
                timer.task = Some(cx.spawn(async move |view, cx| {
                    alarm.await;
                    let _ = view.update(cx, |s, cx| {
                        s.music.sleep = SleepTimer::default();
                        if s.music.current.is_some() && !s.music.paused {
                            s.music.pause(true);
                            s.remember_music(cx);
                            s.sync_media(cx);
                        }
                        cx.notify();
                    });
                }));
            }
        }
        self.music.sleep = timer;
        cx.notify();
    }

    // 系统停止键与「播完本首」回到当前曲目起点，保留原队列和顺序，释放音频设备。
    pub(super) fn end_music_track(&mut self, cx: &mut Context<Self>) {
        self.remember_music(cx);
        let m = &mut self.music;
        m.sleep = SleepTimer::default();
        m.media.close();
        m.token += 1;
        m.handle = None;
        m.paused = true;
        m.animated = false;
        m.scrubbing = false;
        m.position = Duration::ZERO;
        m.clock = VisualClock {
            tuning: m.tuning,
            ..Default::default()
        };
        m.words.cursor = None;
        m.levels.fill(0.);
        m.counted = false;
        self.remember_music(cx);
        cx.notify();
    }
}
