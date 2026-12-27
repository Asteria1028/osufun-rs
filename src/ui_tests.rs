//! GPUI 的内存窗口测试。用稳定的元素 ID 模拟输入，再检查状态和布局。
//! `cargo test --features ui-tests` 可以验证交互，真实显示器上的帧率需要单独测量。
use crate::{
    download::Library,
    studio::{Studio, Tab},
};
use gpui_kit::{AppContext, TestAppContext, base::Root, px, size, test::TestWindowExt};

mod cards;
mod dashboard;
mod library;
mod music;
mod practice;
mod preview;
mod replay;
mod settings;

/// 启动时就标记为已引导会自动打开「发现谱面」，其真实网络线程不可由测试时钟调度。
/// 需要静态页面的用例等 Studio 初始化完再切换，保持与线上环境、玩家数据隔离。
pub(crate) fn offline_page(
    tab: Tab,
    animations: bool,
    window: &mut gpui_kit::Window,
    cx: &mut gpui_kit::Context<Studio>,
) -> Studio {
    let mut library = Library {
        data_dir: Some("missing-test-library".into()),
        lazer: None,
        ..Default::default()
    };
    library.catalog.ignore_config = true;
    library.settings.animations = animations;
    let mut studio = Studio::from_library(window, cx, Ok(library), false);
    studio.images.isolate_cover_cache();
    studio.library.settings.onboarded = true;
    studio.tab = tab;
    studio
}
