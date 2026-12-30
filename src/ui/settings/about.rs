//! 版本、公开链接和不含账号信息的诊断摘要。
use super::*;

impl Studio {
    pub(super) fn about_page(&self, cx: &mut Context<Self>) -> Div {
        let env = self.hub.environment.as_ref();
        let diagnostics = format!(
            "osu!fun v{VERSION} · {} {} \nosu!lazer {} · .NET {} · 曲库 {} · PP 组件 {}",
            std::env::consts::OS,
            std::env::consts::ARCH,
            env.and_then(|e| e.version.as_deref()).unwrap_or("未识别"),
            env.and_then(|e| e.runtime.as_deref()).unwrap_or("未识别"),
            if self.bulk.count().is_some() {
                "已识别"
            } else {
                "未就绪"
            },
            if env.is_some_and(|e| e.ready()) {
                "检测通过"
            } else {
                "未就绪"
            }
        );
        let update = action(
            "check-update",
            I::RefreshCw,
            if self.hub.updating {
                "检查中…"
            } else {
                "检查更新"
            },
            false,
        )
        .on_click(cx.listener(|s, _, _, cx| s.check_updates(cx)))
        .test_support();
        let links = row()
            .gap(px(8.))
            .flex_wrap()
            .child(external("repo", "GitHub", env!("CARGO_PKG_REPOSITORY")))
            .child(external(
                "updates",
                "发布版本",
                concat!(env!("CARGO_PKG_REPOSITORY"), "/releases"),
            ))
            .child(external(
                "issues",
                "反馈问题",
                concat!(env!("CARGO_PKG_REPOSITORY"), "/issues"),
            ))
            .child(
                external(
                    "project-license",
                    "MITNC-1.1",
                    "https://github.com/the-shop/mitnc/blob/v1.1/LICENSE",
                )
                .test_support(),
            );
        let intro = panel()
            .p(px(21.))
            .gap(px(14.))
            .bg(linear_gradient(
                120.,
                linear_color_stop(rgb(SOFT), 0.),
                linear_color_stop(rgb(PANEL), 1.),
            ))
            .child(
                row()
                    .gap(px(12.))
                    .child(logo())
                    .child(chip(format!("v{VERSION}"), MINT))
                    .child(space())
                    .child(update),
            )
            .when_some(self.hub.update_status.clone(), |el, msg| {
                el.child(text(msg, 13., INK))
            })
            .child(text(
                "面向 osu!lazer 的第三方工具，提供谱面管理、成绩复盘和本地音乐播放。",
                13.,
                INK,
            ))
            .child(links);
        let locations = if cfg!(target_os = "linux") {
            "默认设置目录 ~/.config/osuFun，缓存目录 ~/.cache/osuFun/cache。可通过 XDG 目录更改。"
        } else {
            r"默认设置目录 %APPDATA%\osuFun，缓存目录 %LOCALAPPDATA%\osuFun\cache。"
        };
        let privacy = block(I::ShieldCheck, "数据与隐私")
            .child(text("查重和成绩分析只读取本机曲库。清理和撤销需要你确认后才会写入。", 13., MUTED))
            .child(text("官网查询只读取公开数据。应用不会上传你的游戏成绩。", 13., MUTED))
            .child(text("谱面数据默认来自 Sayobot，支持 osu! 官方源。谱面文件由 Sayobot 或 osu.direct 提供。", 13., MUTED))
            .child(text(locations, 12., MUTED));
        let copy = action("copy-diag", I::Copy, "复制诊断", false)
            .on_click(cx.listener(move |s, _, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(diagnostics.clone()));
                s.message("已复制诊断信息", cx)
            }))
            .test_support();
        let diag = panel().p(px(19.)).child(setting(
            "运行诊断",
            "仅复制版本与环境信息，不包含用户名、路径、密钥或成绩。",
            copy,
        ));
        let licenses = row()
            .gap(px(8.))
            .child(external(
                "gpui-license",
                "GPUI Kit",
                "https://crates.io/crates/gpui-kit",
            ))
            .child(external(
                "rosu-license",
                "rosu-pp",
                "https://crates.io/crates/rosu-pp-gemini",
            ))
            .child(external(
                "lucide",
                "Lucide 许可",
                "https://lucide.dev/license",
            ));
        stack()
            .child(intro)
            .child(privacy)
            .child(diag)
            .child(block(I::BookOpen, "开源组件").child(licenses))
    }
}
