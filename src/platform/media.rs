//! 向系统媒体会话发布当前曲名、歌手和播放状态。仅响应系统发给本播放器的指令，
//! 不注册全局键盘钩子，不在后台轮询按键或读取其他程序的播放数据。
use async_channel::Sender;
use gpui_kit::{App, Window};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Command {
    Play,
    Pause,
    #[cfg(not(windows))]
    Toggle,
    Previous,
    Next,
    Stop,
    #[cfg(not(windows))]
    Connected,
    #[cfg(not(windows))]
    Unavailable,
}

pub(crate) struct TrackInfo {
    pub title: String,
    pub artist: String,
    pub paused: bool,
    pub id: u64,
}

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub(crate) use windows::{Session, Target};
#[cfg(not(windows))]
mod linux;
#[cfg(not(windows))]
pub(crate) use linux::{Session, Target};
