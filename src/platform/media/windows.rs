//! 桌面窗口通过 WinRT 的 HWND 互操作接口拥有自己的媒体会话。
use super::*;
use ::windows::{
    Foundation::TypedEventHandler,
    Media::{
        MediaPlaybackStatus as Status, MediaPlaybackType, SystemMediaTransportControls as Controls,
        SystemMediaTransportControlsButton as Button,
        SystemMediaTransportControlsButtonPressedEventArgs as Args,
    },
    Win32::{Foundation::HWND, System::WinRT::ISystemMediaTransportControlsInterop},
    core::{HSTRING, factory},
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

pub(crate) struct Target(Option<isize>);
impl Target {
    pub fn new(window: &Window) -> Self {
        if cfg!(test) {
            return Self(None);
        }
        let handle = HasWindowHandle::window_handle(window)
            .ok()
            .and_then(|w| match w.as_raw() {
                RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
                _ => None,
            });
        Self(handle)
    }
}

fn command(button: Button) -> Option<Command> {
    match button {
        Button::Play => Some(Command::Play),
        Button::Pause => Some(Command::Pause),
        Button::Stop => Some(Command::Stop),
        Button::Previous => Some(Command::Previous),
        Button::Next => Some(Command::Next),
        _ => None,
    }
}

pub(crate) struct Session {
    controls: Controls,
    token: i64,
    song: Option<u64>,
}

impl Session {
    pub fn new(target: &Target, tx: Sender<Command>, _: &App) -> anyhow::Result<Self> {
        let hwnd = target
            .0
            .ok_or_else(|| anyhow::anyhow!("没有可用的主窗口"))?;
        let interop = factory::<Controls, ISystemMediaTransportControlsInterop>()?;
        // SAFETY: 句柄来自当前 GPUI 主窗口。仅在该窗口所属的界面线程创建会话，
        // 窗口释放时同步注销回调。WinRT 回调只持有命令通道的发送端。
        let controls: Controls = unsafe { interop.GetForWindow(HWND(hwnd as _))? };
        let handler = TypedEventHandler::<Controls, Args>::new(move |_, args| {
            if let Some(args) = args.as_ref()
                && let Some(cmd) = command(args.Button()?)
            {
                let _ = tx.try_send(cmd);
            }
            Ok(())
        });
        let token = controls.ButtonPressed(&handler)?;
        let session = Self {
            controls,
            token,
            song: None,
        };
        let controls = &session.controls;
        controls.SetIsPlayEnabled(true)?;
        controls.SetIsPauseEnabled(true)?;
        controls.SetIsStopEnabled(true)?;
        controls.SetIsPreviousEnabled(true)?;
        controls.SetIsNextEnabled(true)?;
        controls.SetIsEnabled(true)?;
        anyhow::ensure!(controls.IsEnabled()?, "系统未启用媒体会话");
        Ok(session)
    }
    pub fn update(&mut self, track: TrackInfo) -> anyhow::Result<()> {
        if self.song != Some(track.id) {
            let updater = self.controls.DisplayUpdater()?;
            updater.SetType(MediaPlaybackType::Music)?;
            let props = updater.MusicProperties()?;
            props.SetTitle(&HSTRING::from(track.title.as_str()))?;
            props.SetArtist(&HSTRING::from(track.artist.as_str()))?;
            updater.Update()?;
            self.song = Some(track.id);
        }
        self.controls.SetPlaybackStatus(if track.paused {
            Status::Paused
        } else {
            Status::Playing
        })?;
        Ok(())
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.controls.RemoveButtonPressed(self.token);
        let _ = self.controls.SetPlaybackStatus(Status::Closed);
        let _ = self.controls.SetIsEnabled(false);
        if let Ok(updater) = self.controls.DisplayUpdater() {
            let _ = updater.ClearAll();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn maps_only_supported_transport_buttons() {
        assert_eq!(command(Button::Play), Some(Command::Play));
        assert_eq!(command(Button::Pause), Some(Command::Pause));
        assert_eq!(command(Button::Previous), Some(Command::Previous));
        assert_eq!(command(Button::Next), Some(Command::Next));
        assert_eq!(command(Button::Stop), Some(Command::Stop));
        assert_eq!(command(Button::ChannelUp), None);
    }
}
