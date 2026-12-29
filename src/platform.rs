//! 平台适配入口。用 `#[cfg]` 选择参与编译的实现，再用 `pub use` 导出同名接口。
//! 上层可以统一调用 `platform::to_tray`，不用了解各系统如何创建托盘图标。
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::*;
#[cfg(not(windows))]
mod linux;
#[cfg(not(windows))]
pub use linux::*;

pub(crate) mod media;
mod typography;
pub(crate) use typography::ui_font;

use std::path::{Path, PathBuf};

/// 主窗、迷你播放器和桌面歌词使用同一套原生窗口外观。
pub(crate) fn init_window(window: &mut gpui_kit::Window, title: &str) {
    window.set_window_title(&format!("osu!fun  ·  {title}"));
    #[cfg(windows)]
    windows::hide_window_border(window);
}

pub(crate) fn bring_to_front(window: &gpui_kit::Window) {
    #[cfg(windows)]
    if windows::restore_if_hidden(window) {
        return;
    }
    window.activate_window();
}

pub fn data_roots(exe: Option<&Path>) -> Vec<PathBuf> {
    let mut roots = storage_paths(exe);
    if let Some(parent) = exe.and_then(Path::parent) {
        roots.extend([
            parent.to_owned(),
            parent.join("data"),
            parent.join("current"),
        ]);
    }
    roots
}

pub fn launch(exe: &Path, paths: &[PathBuf]) -> std::io::Result<()> {
    let mut child = import_command(exe, paths).spawn()?;
    // Report an immediate failure (e.g. a missing Flatpak portal or FUSE)
    // on the background import thread, without waiting for the game to exit.
    #[cfg(target_os = "linux")]
    for _ in 0..15 {
        if let Some(status) = child.try_wait()? {
            return if status.success() {
                Ok(())
            } else {
                Err(std::io::Error::other(format!("客户端启动失败 ({status})")))
            };
        }
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
    // Reap a launcher (or the game itself) off the import queue.
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

#[cfg(any(lazer_calculator, lazer_library))]
pub fn dotnet() -> anyhow::Result<std::process::Command> {
    use anyhow::Context;
    let mut command =
        std::process::Command::new(dotnet_root().context("找不到 .NET 10 运行时")?.join(DOTNET));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    command.env("DOTNET_CLI_TELEMETRY_OPTOUT", "1");
    Ok(command)
}
