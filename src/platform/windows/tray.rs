//! Windows 通知区域只在主窗口隐藏期间保留图标，所有退出都交给 GPUI。
use super::hwnd;
use gpui_kit::Window;
use std::ptr;
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
    System::LibraryLoader::GetModuleHandleW,
    UI::{Shell::*, WindowsAndMessaging::*},
};

const TRAY: u32 = WM_APP + 0x345;
const SHOW: i32 = 1;
const QUIT: i32 = 2;

struct TrayMenu(HMENU);

impl TrayMenu {
    fn new() -> Option<Self> {
        // SAFETY: 使用静态宽字符串。构造中途失败、取消和选择后均由 Drop 释放菜单。
        unsafe {
            let menu = CreatePopupMenu();
            if menu.is_null() {
                return None;
            }
            let owned = Self(menu);
            let ready = AppendMenuW(
                menu,
                MF_STRING,
                SHOW as usize,
                windows_sys::w!("显示 osu!fun"),
            ) != 0
                && AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null()) != 0
                && AppendMenuW(
                    menu,
                    MF_STRING,
                    QUIT as usize,
                    windows_sys::w!("退出 osu!fun"),
                ) != 0;
            ready.then_some(owned)
        }
    }

    fn choose(&self, hwnd: HWND) -> i32 {
        let mut cursor = POINT::default();
        // SAFETY: 同步显示菜单并取回选项编号。设置前台窗口、返回后投递空消息，
        // 让系统在点击菜单外或按 Esc 时正常收起菜单，主窗口仍保持隐藏。
        unsafe {
            if GetCursorPos(&mut cursor) == 0 {
                return 0;
            }
            SetForegroundWindow(hwnd);
            let command = TrackPopupMenu(
                self.0,
                TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN,
                cursor.x,
                cursor.y,
                0,
                hwnd,
                ptr::null(),
            );
            PostMessageW(hwnd, WM_NULL, 0, 0);
            command
        }
    }
}

impl Drop for TrayMenu {
    fn drop(&mut self) {
        // SAFETY: 只有构造成功的菜单句柄会进入此处，且没有把所有权交给窗口。
        unsafe {
            DestroyMenu(self.0);
        }
    }
}

/// 只有左键或明确选择「显示」才恢复主窗。右键菜单取消时保留图标和回调。
fn should_restore(hwnd: HWND, event: u32, choose: impl FnOnce(&TrayMenu) -> i32) -> bool {
    match event {
        WM_LBUTTONUP => true,
        WM_RBUTTONUP | WM_CONTEXTMENU => match TrayMenu::new().as_ref().map(choose) {
            Some(SHOW) => true,
            Some(QUIT) => {
                // SAFETY: 消息投递给图标所属的主窗口，不传指针。菜单关闭后由 GPUI
                // 正常释放主窗口、写回播放进度并关闭小窗。
                unsafe {
                    PostMessageW(hwnd, WM_CLOSE, 0, 0);
                }
                false
            }
            _ => false,
        },
        _ => false,
    }
}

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
    // SAFETY: 参数来自 SetWindowSubclass 注册的回调，recreated 是消息编号。
    // 恢复、关闭或资源管理器重启时移除子类回调，其余消息交还原窗口过程。
    unsafe {
        let restore = msg == recreated as u32
            || (msg == TRAY && should_restore(hwnd, l as u32, |menu| menu.choose(hwnd)));
        // 从迷你播放器唤回也会收到 WM_SHOWWINDOW。移除托盘图标后仍要让
        // GPUI 收到该消息，恢复绘制和窗口可见性通知。
        if restore || msg == WM_NCDESTROY || (msg == WM_SHOWWINDOW && w != 0) {
            Shell_NotifyIconW(NIM_DELETE, &notify(hwnd));
            RemoveWindowSubclass(hwnd, Some(callback), id);
            if restore {
                ShowWindow(hwnd, SW_SHOW);
                SetForegroundWindow(hwnd);
                return 0;
            }
        }
        DefSubclassProc(hwnd, msg, w, l)
    }
}

pub fn to_tray(window: &Window, _: &gpui_kit::App) -> bool {
    let Some(hwnd) = hwnd(window) else {
        return false;
    };
    // SAFETY: 窗口句柄来自当前借用的 Window。注册时仅传入函数地址和整数，
    // 不把栈上 data 的地址留给后续回调。图标和回调都安装成功后才隐藏窗口。
    unsafe {
        // 托盘「退出」发来的 WM_CLOSE 必须继续执行关闭，不能再次隐藏同一个窗口。
        if IsWindowVisible(hwnd) == 0 {
            return false;
        }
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
            .zip("osu!fun · 左键显示，右键打开菜单".encode_utf16())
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_left_click_or_the_show_item_restores_the_window() {
        let unused = ptr::null_mut();
        assert!(should_restore(unused, WM_LBUTTONUP, |_| unreachable!()));
        assert!(!should_restore(unused, WM_MOUSEMOVE, |_| unreachable!()));
        assert!(!should_restore(unused, WM_RBUTTONUP, |_| 0));
        assert!(should_restore(unused, WM_RBUTTONUP, |menu| {
            // SAFETY: 在菜单的借用期间按位置读取真实的 Win32 菜单项。
            unsafe {
                assert_eq!(GetMenuItemCount(menu.0), 3);
                assert_eq!(GetMenuItemID(menu.0, 2), QUIT as u32);
                GetMenuItemID(menu.0, 0) as i32
            }
        }));
    }

    #[test]
    #[ignore = "在 Windows 桌面上单独运行，使用真实的隐藏 GPUI 窗口验证托盘退出"]
    fn quit_item_closes_the_hidden_window() {
        use gpui_kit::{AppContext, EmptyView, TaskExt, WindowOptions};
        use std::{cell::Cell, rc::Rc, time::Duration};

        let closed = Rc::new(Cell::new(false));
        let result = closed.clone();
        gpui_kit::application().run(move |cx| {
            cx.on_window_closed(move |cx, _| {
                result.set(true);
                cx.quit();
            })
            .detach();
            cx.spawn(async move |cx| {
                cx.background_executor().timer(Duration::from_secs(5)).await;
                cx.update(|cx| cx.quit());
            })
            .detach();
            cx.open_window(
                WindowOptions {
                    show: false,
                    focus: false,
                    ..Default::default()
                },
                |window, cx| {
                    window.on_window_should_close(cx, |w, cx| !to_tray(w, cx));
                    let handle = hwnd(window).unwrap();
                    // 模拟选中菜单末项，不操作系统托盘或发送鼠标输入。
                    should_restore(handle, WM_RBUTTONUP, |menu| {
                        // SAFETY: 仅读取本次菜单的退出项。
                        unsafe { GetMenuItemID(menu.0, 2) as i32 }
                    });
                    cx.new(|_| EmptyView)
                },
            )
            .detach_and_log_err(cx);
        });
        assert!(closed.get(), "选中退出后没有收到 GPUI 的窗口关闭回调");
    }
}
