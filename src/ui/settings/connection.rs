//! 谱面下载与网络来源。
use super::*;

impl Studio {
    pub(super) fn download_page(&self, cx: &mut Context<Self>) -> Div {
        let lib = &self.library;
        let p = &lib.settings;
        let speed = [0, 1, 5, 10, 20];
        stack()
            .child(
                block(I::FolderDown, "文件与导入")
                    .child(path_picker(false, Some(&lib.dir), cx))
                    .child(setting(
                        "默认下载规格",
                        "批量下载可在队列中单独选择",
                        div().w(px(276.)).child(self.packages(cx)),
                    ))
                    .child(rule())
                    .child(toggle(
                        "auto-import",
                        "下载完成后自动导入 osu!lazer",
                        if lib.lazer.is_none() {
                            "请先在 osu!lazer 页面选择程序路径"
                        } else {
                            "可能启动游戏。单张即时导入，批量每 50 张一组，结束时提交剩余谱面。"
                        },
                        lib.auto_import,
                        cx,
                        |s, v, _| s.library.set_auto_import(v),
                    ))
                    .child(toggle(
                        "skip-installed",
                        "批量下载跳过已有谱面",
                        "关闭后无需读取曲库，可能重复下载。单张下载不受影响。",
                        p.skip_installed,
                        cx,
                        |s, v, cx| {
                            if s.bulk.scan.is_some() {
                                s.message("检查结束后可修改查重方式", cx);
                                return;
                            }
                            s.library.settings.skip_installed = v;
                            s.bulk.summary = None
                        },
                    )),
            )
            .child(
                block(I::Globe, "下载源与速度")
                    .child(setting(
                        "主下载源",
                        "下载谱面包时优先使用",
                        choices(
                            "primary",
                            &["Sayobot", "osu.direct"],
                            usize::from(p.direct_first),
                            cx,
                            |s, i, _, _| s.library.settings.direct_first = i == 1,
                        ),
                    ))
                    .child(toggle(
                        "backup",
                        "下载备用源",
                        "单张、批量和预览下载失败时尝试另一个镜像。",
                        lib.fallback,
                        cx,
                        |s, on, _| s.library.fallback = on,
                    ))
                    .child(rule())
                    .child(setting(
                        "并行任务数",
                        "降低并发可减少对游戏网络的影响",
                        choices(
                            "concurrency",
                            &["1", "2", "3", "4", "5"],
                            lib.concurrency - 1,
                            cx,
                            |s, i, _, cx| {
                                s.library.concurrency = i + 1;
                                s.pump(cx)
                            },
                        ),
                    ))
                    .child(setting(
                        "下载限速",
                        "新启动的下载任务共享带宽上限，单位为 MiB/s",
                        choices(
                            "rate",
                            &["不限", "1", "5", "10", "20"],
                            speed
                                .iter()
                                .position(|v| *v == p.speed_mib)
                                .unwrap_or_default(),
                            cx,
                            move |s, i, _, _| s.library.settings.speed_mib = speed[i],
                        ),
                    ))
                    .child(setting(
                        "失败自动重试",
                        "网络超时或服务器错误时，按间隔从头重试",
                        choices(
                            "retries",
                            &["关闭", "1 次", "2 次", "3 次"],
                            p.retries as usize,
                            cx,
                            |s, i, _, _| s.library.settings.retries = i as u8,
                        ),
                    )),
            )
            .child(block(I::Bell, "通知").child(toggle(
                "download-toast",
                "下载完成提示",
                "队列完成时在应用内提示，下载失败始终提示。",
                p.notify,
                cx,
                |s, on, _| s.library.settings.notify = on,
            )))
    }

    pub(super) fn network_page(&self, cx: &mut Context<Self>) -> Div {
        use crate::network::{Preference, ProxyMode, Service, Settings};
        let p = &self.library.settings.network;
        let pending = self.hub.probes > 0;
        let custom = self.hub.edit_proxy;
        let configured = self.library.catalog.configured();
        stack()
            .child(
                block(I::Globe, "谱面数据")
                    .child(setting(
                        "优先来源",
                        "自动模式根据近期响应速度选择，首次优先国内。",
                        choices(
                            "source-order",
                            &["国内优先", "自动", "官方优先"],
                            p.preference as usize,
                            cx,
                            |s, i, _, cx| {
                                let mut p = s.library.settings.network.clone();
                                p.preference =
                                    [Preference::Domestic, Preference::Auto, Preference::Official]
                                        [i];
                                s.apply_network(p, cx)
                            },
                        ),
                    ))
                    .child(toggle(
                        "data-fallback",
                        "自动切换备用源",
                        "搜索、详情和封面加载失败时尝试另一个来源。",
                        p.fallback,
                        cx,
                        |s, on, cx| {
                            let mut p = s.library.settings.network.clone();
                            p.fallback = on;
                            s.apply_network(p, cx)
                        },
                    ))
                    .child(
                        row()
                            .gap(px(10.))
                            .child(
                                text(
                                    if configured {
                                        "已配置官网凭据。按日期补图使用官方上架记录。"
                                    } else {
                                        "当前使用 Sayobot。连接官网后可用官方搜索和谱面详情。"
                                    },
                                    12.,
                                    MUTED,
                                )
                                .flex_1(),
                            )
                            .child(
                                action("network-account", I::KeyRound, "官网连接", false)
                                    .on_click(cx.listener(|s, _, w, cx| {
                                        w.focus(&s.focus, cx);
                                        s.official_settings_page(cx)
                                    }))
                                    .test_support(),
                            ),
                    )
                    .child(setting(
                        "谱面文件",
                        "单张、批量和预览共用镜像设置，官网不提供第三方直连下载。",
                        action("network-download", I::Download, "下载设置", false).on_click(
                            cx.listener(|s, _, _, cx| s.settings_page(Section::Downloads, cx)),
                        ),
                    )),
            )
            .child(
                block(I::SlidersHorizontal, "连接策略")
                    .child(setting(
                        "连接超时",
                        "仅限制连接建立时间",
                        choices(
                            "net-timeout",
                            &["3 秒", "5 秒", "10 秒", "15 秒"],
                            Settings::TIMEOUTS
                                .iter()
                                .position(|v| *v == p.timeout)
                                .unwrap_or_default(),
                            cx,
                            |s, i, _, cx| {
                                let mut p = s.library.settings.network.clone();
                                p.timeout = Settings::TIMEOUTS[i];
                                s.apply_network(p, cx)
                            },
                        ),
                    ))
                    .child(setting(
                        "数据请求重试",
                        "连续失败的服务会暂时跳过，30 秒后自动检测。",
                        choices(
                            "net-retries",
                            &["关闭", "1 次", "2 次", "3 次"],
                            p.retries as usize,
                            cx,
                            |s, i, _, cx| {
                                let mut p = s.library.settings.network.clone();
                                p.retries = i as u8;
                                s.apply_network(p, cx)
                            },
                        ),
                    ))
                    .child(rule())
                    .child(setting(
                        "代理",
                        "新请求使用当前代理，下载中的任务不受影响。",
                        choices(
                            "net-proxy",
                            &["跟随系统", "直连", "自定义"],
                            if custom { 2 } else { p.proxy as usize },
                            cx,
                            |s, i, _, cx| {
                                s.hub.edit_proxy = i == 2;
                                if i != 2 {
                                    let mut p = s.library.settings.network.clone();
                                    p.proxy = if i == 0 {
                                        ProxyMode::System
                                    } else {
                                        ProxyMode::Direct
                                    };
                                    s.apply_network(p, cx)
                                }
                            },
                        ),
                    ))
                    .when(custom, |b| {
                        b.child(
                            row()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .child(Input::new(&self.hub.proxy_input)),
                                )
                                .child(
                                    action("apply-proxy", I::Check, "应用代理", true)
                                        .on_click(cx.listener(|s, _, _, cx| s.apply_proxy(cx)))
                                        .test_support(),
                                ),
                        )
                        .child(text(
                            if p.proxy == ProxyMode::Custom {
                                format!("当前代理  {}", p.address)
                            } else {
                                "填写地址后点击应用，支持 HTTP(S) 和 SOCKS5(H) 无密码代理。".into()
                            },
                            12.,
                            MUTED,
                        ))
                    })
                    .when(self.bulk.scan.is_some(), |b| {
                        b.child(text(
                            "扫描中的任务沿用开始时的连接设置，下次启动扫描时生效。",
                            12.,
                            GOLD,
                        ))
                    }),
            )
            .child(
                block(I::Activity, "服务连接")
                    .child(setting(
                        "连接测试",
                        "只检查各站点的 HTTP 响应，不验证账号或下载谱面。",
                        action(
                            "probe-network",
                            I::Activity,
                            if pending {
                                "检测中…"
                            } else {
                                "开始检测"
                            },
                            false,
                        )
                        .on_click(cx.listener(|s, _, _, cx| s.probe_network(cx)))
                        .test_support(),
                    ))
                    .children(Service::ALL.into_iter().map(|service| {
                        let status = self.hub.network_status[service as usize].clone();
                        let (label, color) = match status {
                            Some(v) if v.contains("失败") || v.contains("HTTP") => (v, GOLD),
                            Some(v) => (v, MINT),
                            None if pending => ("检测中…".into(), MUTED),
                            None => ("未检测".into(), FAINT),
                        };
                        row()
                            .child(text(service.label(), 13., INK))
                            .child(space())
                            .child(chip(label, color))
                    })),
            )
    }
}
