use gpui_kit::{App, Window};
use ksni::{blocking::TrayMethods, menu::StandardItem};
use std::sync::atomic::{AtomicBool, Ordering};

struct Tray(async_channel::Sender<bool>);

impl ksni::Tray for Tray {
    fn id(&self) -> String {
        "osufun".into()
    }
    fn title(&self) -> String {
        "osu!fun".into()
    }
    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        let Ok(icon) = image::load_from_memory(include_bytes!("../../../assets/osufun.png")) else {
            return vec![];
        };
        let mut data = icon.thumbnail(32, 32).into_rgba8().into_raw();
        for pixel in data.as_chunks_mut::<4>().0 {
            pixel.rotate_right(1);
        }
        vec![ksni::Icon {
            width: 32,
            height: 32,
            data,
        }]
    }
    fn activate(&mut self, _: i32, _: i32, _: Option<String>) {
        let _ = self.0.try_send(false);
    }
    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        [("显示 osu!fun", false), ("退出", true)]
            .into_iter()
            .map(|(label, quit)| {
                StandardItem {
                    label: label.into(),
                    activate: Box::new(move |tray: &mut Self, _| {
                        let _ = tray.0.try_send(quit);
                    }),
                    ..Default::default()
                }
                .into()
            })
            .collect()
    }
}

// Some GNOME and WSL desktops have no StatusNotifierWatcher. Keep the
// taskbar entry usable even when registration is unavailable.
pub fn to_tray(window: &Window, cx: &App) -> bool {
    static ACTIVE: AtomicBool = AtomicBool::new(false);
    if !window.window_controls().minimize {
        return false;
    }
    window.minimize_window();
    if ACTIVE.swap(true, Ordering::Relaxed) {
        return true;
    }
    let (tx, rx) = async_channel::bounded(1);
    let service = cx
        .background_executor()
        .spawn(async move { Tray(tx).spawn() });
    window
        .spawn(cx, async move |cx| {
            if let Ok(handle) = service.await {
                if let Ok(quit) = rx.recv().await {
                    let _ = cx.update(|w, cx| {
                        if quit {
                            w.remove_window();
                        } else {
                            cx.activate(true);
                            w.activate_window();
                        }
                    });
                }
                handle.shutdown();
            }
            ACTIVE.store(false, Ordering::Relaxed);
        })
        .detach();
    true
}
