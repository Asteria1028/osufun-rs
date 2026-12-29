//! Windows 平台集成。检测环境只读取信息，修改登录启动项等操作由用户触发。
use anyhow::{Result, ensure};
use gpui_kit::{Bounds, Pixels, Window};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{os::windows::ffi::OsStrExt, path::Path, ptr};
use windows_sys::Win32::{
    Foundation::{HWND, RECT},
    Graphics::Dwm::{
        DWMNCRP_DISABLED, DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE, DWMWA_NCRENDERING_POLICY,
        DwmSetWindowAttribute,
    },
    Storage::FileSystem::{
        GetFileVersionInfoSizeW, GetFileVersionInfoW, VS_FIXEDFILEINFO, VerQueryValueW,
    },
    UI::WindowsAndMessaging::*,
};
use winreg::{
    RegKey,
    enums::{HKEY_CURRENT_USER, KEY_SET_VALUE},
};

mod tray;
pub use tray::to_tray;

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const NAME: &str = "osuFun";
fn command() -> Result<String> {
    let exe = std::env::current_exe()?;
    Ok(format!("\"{}\"", exe.display()))
}
pub fn login_enabled() -> bool {
    let value = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(RUN)
        .and_then(|run| run.get_value::<String, _>(NAME));
    matches!((value,command()),(Ok(a),Ok(b)) if a==b)
}
pub fn set_login(on: bool) -> Result<()> {
    let root = RegKey::predef(HKEY_CURRENT_USER);
    if on {
        let cmd = command()?;
        ensure!(
            cmd.encode_utf16().count() < 260,
            "程序路径过长，无法设置登录启动"
        );
        root.create_subkey(RUN)?.0.set_value(NAME, &cmd)?;
    } else if login_enabled() {
        root.open_subkey_with_flags(RUN, KEY_SET_VALUE)?
            .delete_value(NAME)?;
    }
    Ok(())
}

pub fn file_version(path: &Path) -> Option<String> {
    let path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: path 以零结尾，data 按 Win32 返回的字节数向上取整分配。
    // info 指向 data 内部，检查返回值和长度后，在 data 释放之前复制版本信息。
    unsafe {
        let len = GetFileVersionInfoSizeW(path.as_ptr(), ptr::null_mut());
        if len == 0 || len > 4 * 1024 * 1024 {
            return None;
        }
        let mut data = vec![0u32; (len as usize).div_ceil(4)];
        if GetFileVersionInfoW(path.as_ptr(), 0, len, data.as_mut_ptr().cast()) == 0 {
            return None;
        }
        let mut info = ptr::null_mut();
        let mut size = 0;
        if VerQueryValueW(
            data.as_ptr().cast(),
            [92u16, 0].as_ptr(),
            &mut info,
            &mut size,
        ) == 0
            || info.is_null()
            || (size as usize) < size_of::<VS_FIXEDFILEINFO>()
        {
            return None;
        }
        let f = info.cast::<VS_FIXEDFILEINFO>().read_unaligned();
        let (a, b) = (f.dwFileVersionMS, f.dwFileVersionLS);
        Some(format!("{}.{}.{}", a >> 16, a & 65535, b >> 16))
    }
}

fn hwnd(window: &Window) -> Option<HWND> {
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get() as HWND),
        _ => None,
    }
}

pub(super) fn hide_window_border(window: &Window) {
    let Some(hwnd) = hwnd(window) else { return };
    // Windows 11 会随焦点变化给自绘标题栏的窗口加上描边。只关闭这层描边，
    // 保留系统阴影、圆角和缩放热区。旧版 Windows 不支持该属性，沿用系统外观。
    let color = DWMWA_COLOR_NONE;
    // SAFETY: HWND 来自当前窗口，DWM 在调用期间读取一个 COLORREF。
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR as u32,
            (&raw const color).cast(),
            std::mem::size_of_val(&color) as u32,
        );
    }
}

pub(crate) fn hide_lyrics_frame(window: &Window) {
    let Some(hwnd) = hwnd(window) else { return };
    // 透明区域不应该投下整块矩形的阴影。只对歌词关闭系统非客户区的绘制，
    // 主窗和迷你播放器仍保留 Windows 原生窗口效果。
    let policy = DWMNCRP_DISABLED;
    // SAFETY: 句柄来自当前窗口，policy 在调用期间有效。
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_NCRENDERING_POLICY as u32,
            (&raw const policy).cast(),
            std::mem::size_of_val(&policy) as u32,
        );
    }
}

fn restore_command(minimized: bool, visible: bool) -> Option<SHOW_WINDOW_CMD> {
    match (minimized, visible) {
        (true, _) => Some(SW_RESTORE),
        // 托盘用 SW_HIDE 隐藏，SW_SHOW 会保留隐藏前的最大化状态。
        (false, false) => Some(SW_SHOW),
        (false, true) => None,
    }
}

pub(super) fn restore_if_hidden(window: &Window) -> bool {
    let Some(hwnd) = hwnd(window) else {
        return false;
    };
    // SAFETY: 只操作借用中的窗口。异步显示避免在 GPUI 处理点击时同步重入
    // 窗口的尺寸和焦点回调。两条显示命令都会激活窗口，无需再发一次激活请求。
    unsafe {
        restore_command(IsIconic(hwnd) != 0, IsWindowVisible(hwnd) != 0)
            .is_some_and(|command| ShowWindowAsync(hwnd, command) != 0)
    }
}

/// 使用普通可缩放窗口，置顶时不激活窗口，也不抢走主窗口的输入焦点。
pub(crate) fn pin_player(window: &Window, pinned: bool) -> bool {
    let Some(hwnd) = hwnd(window) else {
        return false;
    };
    // SAFETY: HWND 只在当前窗口借用期间使用。标志排除了位置、大小和激活更改。
    unsafe {
        SetWindowPos(
            hwnd,
            if pinned { HWND_TOPMOST } else { HWND_NOTOPMOST },
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        ) != 0
    }
}

/// Windows 可能先在主屏创建窗口，再按目标屏的 DPI 二次缩放。此时 GPUI
/// 请求的尺寸已经按目标屏换算过了。只在开窗时校正一次，之后由用户自由拖动。
pub(crate) fn place_companion(window: &mut Window, target: Bounds<Pixels>, cx: &mut gpui_kit::App) {
    let Some(hwnd) = hwnd(window) else { return };
    let mut outer = RECT::default();
    // SAFETY: 仅在创建窗口的线程中借用当前窗口的句柄。outer 是可写的栈上矩形。
    if unsafe { GetWindowRect(hwnd, &mut outer) } == 0 {
        return;
    }
    let Some([x, y, width, height]) =
        companion_rect(outer, window.bounds(), target, window.scale_factor())
    else {
        return;
    };
    // SAFETY: 不改变窗口层级、焦点和可见性。只修正这个小窗的外框。
    let moved = unsafe {
        SetWindowPos(
            hwnd,
            ptr::null_mut(),
            x,
            y,
            width,
            height,
            SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER,
        ) != 0
    };
    if moved {
        // 构建 Root 时窗口尚未注册，无法通过 WM_SIZE 回调更新布局。
        // 在首帧之前同步视口，未激活的透明歌词也能立即居中。
        window.bounds_changed(cx);
    }
}

fn companion_rect(
    outer: RECT,
    client: Bounds<Pixels>,
    target: Bounds<Pixels>,
    scale: f32,
) -> Option<[i32; 4]> {
    // 先各自对齐到物理像素，再算差值。保留实际的非客户区，兼容透明歌词和普通小窗。
    let client = client.to_device_pixels(scale);
    let target = target.to_device_pixels(scale);
    (client != target).then(|| {
        [
            outer.left + (target.origin.x - client.origin.x).0,
            outer.top + (target.origin.y - client.origin.y).0,
            outer.right - outer.left + (target.size.width - client.size.width).0,
            outer.bottom - outer.top + (target.size.height - client.size.height).0,
        ]
    })
}

use std::{path::PathBuf, process::Command};
pub const CLIENT_PICKER: &str = "选择 osu!lazer 的 osu!.exe";
pub const CLIENT_HINT: &str = "请选择已安装的 osu!.exe";
pub const DOTNET: &str = "dotnet.exe";
pub const CORECLR: &str = "coreclr.dll";
pub const CLIENT_NAME: &str = "osu!.exe";

pub fn valid_client(path: &Path) -> bool {
    path.is_absolute()
        && path.is_file()
        && path
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case(CLIENT_NAME))
}

pub fn default_client() -> Option<PathBuf> {
    let parent = dirs::data_local_dir()?.join("osulazer");
    [
        parent.join(CLIENT_NAME),
        parent.join("current").join(CLIENT_NAME),
    ]
    .into_iter()
    .find(|p| valid_client(p))
}

pub(super) fn storage_paths(_: Option<&Path>) -> Vec<PathBuf> {
    dirs::config_dir()
        .map(|root| root.join("osu"))
        .into_iter()
        .collect()
}

pub fn rules_root(exe: &Path) -> Option<PathBuf> {
    if !valid_client(exe) {
        return None;
    }
    let parent = exe.parent()?;
    [parent.join("current"), parent.to_owned()]
        .into_iter()
        .find(|p| p.join(CLIENT_NAME).is_file() && p.join("osu.Game.dll").is_file())
}

pub fn dotnet_root() -> Option<PathBuf> {
    std::env::var_os("ProgramFiles").map(|dir| PathBuf::from(dir).join("dotnet"))
}

pub(super) fn import_command(exe: &Path, paths: &[PathBuf]) -> Command {
    let mut cmd = Command::new(exe);
    cmd.args(paths);
    cmd
}

#[test]
fn restoring_a_window_preserves_its_placement_unless_minimized() {
    assert_eq!(restore_command(true, true), Some(SW_RESTORE));
    assert_eq!(restore_command(true, false), Some(SW_RESTORE));
    assert_eq!(restore_command(false, false), Some(SW_SHOW));
    assert_eq!(restore_command(false, true), None);
}

#[test]
fn companion_restores_client_pixels_on_lower_dpi_display_to_the_left() {
    use gpui_kit::{point, px, size};
    // 150% 主屏创建、125% 副屏显示。客户区有 10px 左右边框和 10px 底边。
    let outer = RECT {
        left: -1548,
        top: 568,
        right: -1100,
        bottom: 795,
    };
    let client = Bounds::new(point(px(-1230.4), px(454.4)), size(px(342.4), px(173.6)));
    let target = Bounds::new(point(px(-1229.), px(458.)), size(px(410.), px(188.)));
    assert_eq!(
        companion_rect(outer, client, target, 1.25),
        Some([-1546, 573, 533, 245])
    );
    // 512.5 个物理像素取整到 513，读回是 410.4 逻辑像素，无需再次调整。
    let restored = Bounds::new(point(px(-1228.8), px(458.4)), size(px(410.4), px(188.)));
    assert_eq!(companion_rect(outer, restored, target, 1.25), None);
}
