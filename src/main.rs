#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod api;
mod batch;
mod cache;
mod download;
mod lazer;
mod lyrics;
mod music;
mod network;
mod performance;
mod platform;
mod playfield;
mod preferences;
mod preview;
mod profile;
mod studio;
mod tapping;
mod ui;
#[cfg(all(test, feature = "ui-tests"))]
mod ui_tests;

use gpui_kit::{
    assets::AllAssets,
    component::{self, Theme, ThemeMode, TitleBar},
    *,
};

fn main() {
    gpui_kit::application().with_assets(AllAssets).run(|cx| {
        gpui_kit::init(cx);
        component::set_locale("zh-CN");
        Theme::change(ThemeMode::Dark, None, cx);
        let theme = Theme::global_mut(cx);
        theme.primary = rgb(ui::PINK).into();
        theme.ring = rgb(ui::PINK).into();
        theme.background = rgb(ui::BG).into();
        let screen = cx
            .primary_display()
            .map(|d| d.bounds().size)
            .unwrap_or(size(px(1440.), px(940.)));
        let initial = size(
            (screen.width - px(60.)).clamp(px(930.), px(1420.)),
            (screen.height - px(96.)).clamp(px(600.), px(908.)),
        );
        let bounds = Bounds::centered(None, initial, cx);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit()
            }
        })
        .detach();
        gpui_kit::open_window(
            WindowOptions {
                #[cfg(target_os = "linux")]
                app_id: Some("osufun".into()),
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(930.), px(600.))),
                // A visible preview can be on a second monitor. Let the display
                // pace it even without focus, keeping power and thermal limits.
                inactive_frame_interval: None,
                ..TitleBar::window_options()
            },
            cx,
            |window, cx| {
                window.set_window_title("osu!fun  ·  谱面浏览器");
                cx.new(|cx| studio::Studio::new(window, cx))
            },
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
    #[cfg(not(windows))]
    crate::platform::release_rules();
}
