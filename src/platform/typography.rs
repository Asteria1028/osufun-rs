//! GPUI 的文本与手绘画布共用同一字体。皮肤自带的数字贴图仍然优先使用。
use gpui_kit::{App, Font, font};
use std::sync::OnceLock;

pub(crate) fn ui_font(cx: &App) -> Font {
    // 应用启动后不再注册新字体。只查询一次本机字体，避免每帧重建回退表。
    static FONT: OnceLock<Font> = OnceLock::new();
    FONT.get_or_init(|| system_font(cx)).clone()
}

#[cfg(not(target_os = "linux"))]
fn system_font(_: &App) -> Font {
    Font {
        fallbacks: Some(gpui_kit::FontFallbacks::from_fonts(vec![
            "Microsoft YaHei UI".into(),
            "Yu Gothic UI".into(),
        ])),
        ..font("Segoe UI")
    }
}

#[cfg(target_os = "linux")]
fn system_font(cx: &App) -> Font {
    linux_family(&cx.text_system().all_font_names())
        .map(font)
        .unwrap_or_default()
}

// 直接选已安装的中日韩字体，避免 GPUI 找不到主字体时回退到常规字重。
#[cfg(any(target_os = "linux", test))]
fn linux_family(installed: &[String]) -> Option<&'static str> {
    [
        "Noto Sans CJK SC",
        "Source Han Sans SC",
        "Source Han Sans CN",
        "Noto Sans SC",
        "WenQuanYi Micro Hei",
        "Noto Sans CJK JP",
        "Noto Sans",
        "Ubuntu Sans",
        "DejaVu Sans",
        "Liberation Sans",
    ]
    .into_iter()
    .find(|name| installed.iter().any(|family| family == name))
}

#[test]
fn linux_prefers_cjk_and_leaves_unknown_systems_to_gpui() {
    let names = ["DejaVu Sans", "Noto Sans CJK JP", "Noto Sans CJK SC"].map(String::from);
    assert_eq!(linux_family(&names), Some("Noto Sans CJK SC"));
    assert_eq!(linux_family(&names[..1]), Some("DejaVu Sans"));
    assert_eq!(linux_family(&[]), None);
}
