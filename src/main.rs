#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

//! osu!fun 桌面程序入口。第一次读源码，可以沿一次搜索跟踪状态变化。
//!
//! 1. 从 [`studio::Studio`] 的初始化找到搜索框订阅。
//! 2. 在 `studio/discovery.rs` 跟踪查询、分页和结果去重。
//! 3. 回到 [`ui`] 看 GPUI 如何把更新后的状态绘制成卡片。
//!
//! ## 跟踪一帧回放
//!
//! - [`studio::Playback`] 是窗口里的独立 GPUI 实体，持有播放器和复盘选择。
//! - [`preview::Player`] 管理时钟。播放时按原局倍率推进，拖动时可以单独预览某个时刻。
//! - [`replay::Replay::sample`] 按时间查询输入。光标、按键栏和皮肤 HUD 共用这次查询。
//! - [`playfield::FieldTransform`] 把谱面坐标转换成画布坐标，物件与复盘标记共用它。
//! - [`preview::export`] 按输出帧率选取时间点，离线绘制同一局回放，交给 FFmpeg 编码。
//!
//! 成绩卡使用另一条绘制路径。[`scorecard::Card`] 准备单张卡片的数据，
//! [`scorecard`] 在后台生成图片，编辑器只显示完成的结果。

mod api;
mod batch;
mod beatmap;
mod cache;
mod diagnostics;
mod display;
mod download;
mod graphics;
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
mod replay;
mod scorecard;
mod skin;
mod storyboard;
mod studio;
mod tapping;
#[cfg(test)]
mod test_audio;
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
        // 提示框等元素由外层 Root 绘制，也要和正文使用同一主字体。
        let family = platform::ui_font(cx).family;
        let theme = Theme::global_mut(cx);
        theme.font_family = family;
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
        // 配置文件可能包含数万条历史任务。在后台读完以后才回到主线程创建 GPUI 实体。
        cx.spawn(async move |cx| {
            let startup = cx
                .background_executor()
                .spawn(async { studio::Startup::load() })
                .await;
            cx.update(move |cx| open_studio(cx, bounds, startup));
        })
        .detach();
    });
    studio::movie::shutdown();
    preview::video::shutdown();
    #[cfg(not(windows))]
    crate::platform::release_rules();
}

fn open_studio(cx: &mut App, bounds: Bounds<Pixels>, startup: studio::Startup) {
    gpui_kit::open_window(
        WindowOptions {
            #[cfg(target_os = "linux")]
            app_id: Some("osufun".into()),
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(930.), px(600.))),
            // 副屏上的预览可能失去焦点却仍然可见。这里只解除失焦限帧，
            // 保留低功耗和过热保护。是否继续请求帧由 Studio::render 决定。
            inactive_frame_interval: None,
            ..TitleBar::window_options()
        },
        cx,
        move |window, cx| {
            platform::init_window(window, "谱面浏览器");
            // 外层 cx 是应用上下文，cx.new 的闭包拿到 Context<Studio>。
            // 返回的 Entity<Studio> 是可跨帧持有的句柄，GPUI Kit 会为它包一层 Root。
            cx.new(|cx| {
                let mut studio = studio::Studio::new(window, cx, startup);
                // 允许用文件管理器的「打开方式」直接查看 .osr，不修改系统文件关联。
                let paths = std::env::args_os()
                    .skip(1)
                    .take(5)
                    .map(std::path::PathBuf::from)
                    .collect::<Vec<_>>();
                if paths.iter().any(|p| {
                    p.extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("osr"))
                }) {
                    studio.open_replay_files(&paths, cx);
                }
                studio
            })
        },
    )
    // 开窗是异步任务。这里不等待窗口句柄，但要让任务继续执行并记录失败。
    .detach_and_log_err(cx);
    cx.activate(true);
}
