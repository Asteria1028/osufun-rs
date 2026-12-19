//! User-initiated Windows integration. No system changes occur during detection.
use anyhow::{Result, ensure};
use gpui_kit::Window;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{os::windows::ffi::OsStrExt, path::Path, ptr};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    Storage::FileSystem::{
        GetFileVersionInfoSizeW, GetFileVersionInfoW, VS_FIXEDFILEINFO, VerQueryValueW,
    },
    System::LibraryLoader::GetModuleHandleW,
    UI::{Shell::*, WindowsAndMessaging::*},
};
use winreg::{
    RegKey,
    enums::{HKEY_CURRENT_USER, KEY_SET_VALUE},
};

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
    // Read the file's version resource without loading game assemblies.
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

const TRAY: u32 = WM_APP + 0x345;
fn notify(hwnd: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        ..Default::default()
    }
}
unsafe extern "system" fn callback(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    recreated: usize,
) -> LRESULT {
    // No Rust pointers are retained by Windows. Remove the shim on restore,
    // close, or shell restart so the user always has a way back.
    unsafe {
        if msg == WM_NCDESTROY
            || msg == recreated as u32
            || (msg == TRAY && matches!(l as u32, WM_LBUTTONUP | WM_RBUTTONUP))
        {
            Shell_NotifyIconW(NIM_DELETE, &notify(hwnd));
            RemoveWindowSubclass(hwnd, Some(callback), id);
            if msg != WM_NCDESTROY {
                ShowWindow(hwnd, SW_SHOW);
                SetForegroundWindow(hwnd);
                return 0;
            }
        }
        DefSubclassProc(hwnd, msg, w, l)
    }
}

pub fn to_tray(window: &Window, _: &gpui_kit::App) -> bool {
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return false;
    };
    let RawWindowHandle::Win32(h) = handle.as_raw() else {
        return false;
    };
    let hwnd = h.hwnd.get() as HWND;
    // Never hide unless both the icon and its callback are installed.
    unsafe {
        let mut data = notify(hwnd);
        data.uFlags = NIF_MESSAGE | NIF_TIP | NIF_ICON;
        data.uCallbackMessage = TRAY;
        // MAKEINTRESOURCEW(1) matches assets/app.rc.
        data.hIcon = LoadIconW(GetModuleHandleW(ptr::null()), ptr::without_provenance(1));
        if data.hIcon.is_null() {
            return false;
        }
        for (dst, ch) in data
            .szTip
            .iter_mut()
            .zip("osu!fun · 点击恢复窗口".encode_utf16())
        {
            *dst = ch
        }
        let msg = RegisterWindowMessageW(windows_sys::w!("TaskbarCreated"));
        if msg == 0 || SetWindowSubclass(hwnd, Some(callback), TRAY as usize, msg as usize) == 0 {
            return false;
        }
        if Shell_NotifyIconW(NIM_ADD, &data) == 0 {
            RemoveWindowSubclass(hwnd, Some(callback), TRAY as usize);
            return false;
        }
        ShowWindow(hwnd, SW_HIDE);
        true
    }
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
