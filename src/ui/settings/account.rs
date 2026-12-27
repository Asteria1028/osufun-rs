//! 玩家身份、成绩来源、表现分与可选的官网连接。
use super::*;
use crate::{preferences::Engine, profile::Source};

impl Studio {
    pub(super) fn account_page(&self, cx: &mut Context<Self>) -> Div {
        stack()
            .child(self.player_settings(cx))
            .child(self.recent_settings(cx))
            .child(self.performance_settings(cx))
            .child(self.official_settings(cx))
    }

    fn player_settings(&self, cx: &mut Context<Self>) -> Div {
        let account = &self.library.profile;
        let automatic = account.name.is_empty();
        let mode = account.mode.map_or(0, |m| m as usize + 1);
        let player = self
            .hub
            .environment
            .as_ref()
            .map(|e| e.player.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("未识别");
        let identity = if automatic {
            format!("本机账号  ·  {player}")
        } else {
            format!("官网查询  ·  {}", account.name)
        };
        let reset = button("detect-account")
            .bg(rgb(RAISED))
            .px(px(12.))
            .child("使用本机账号")
            .on_click(cx.listener(|s, _, w, cx| {
                s.library.profile.name.clear();
                s.library.profile.mode = None;
                s.dashboard.input.update(cx, |v, cx| v.set_value("", w, cx));
                w.focus(&s.focus, cx);
                s.account_changed(cx);
            }));
        let name = row()
            .gap(px(8.))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .child(Input::new(&self.dashboard.input).cleanable(true)),
            )
            .child(
                action("apply-profile", I::Check, "保存账号", false)
                    .on_click(cx.listener(|s, _, w, cx| s.apply_profile(w, cx))),
            );
        let mode = choices(
            "profile-mode-setting",
            &["跟随游戏", "osu!", "taiko", "catch", "mania"],
            mode,
            cx,
            |s, i, _, _| {
                s.library.profile.mode = i.checked_sub(1).map(|v| v as u8);
                s.invalidate_profile();
            },
        );
        let sources = [Source::Combined, Source::Local, Source::Web];
        let source = choices(
            "profile-source",
            &["合并", "本机", "官网"],
            sources
                .iter()
                .position(|v| *v == account.source)
                .unwrap_or(0),
            cx,
            move |s, i, _, _| {
                s.library.profile.source = sources[i];
                s.invalidate_profile();
            },
        );
        block(I::UserRound, "玩家与游戏模式")
            .child(
                row()
                    .gap(px(10.))
                    .child(chip(identity, if automatic { MINT } else { BLUE }))
                    .child(space())
                    .child(reset),
            )
            .child(name)
            .child(text(
                "填写用户名或 ID 可查询其他玩家的官网资料。留空保存可恢复本机账号。",
                12.,
                MUTED,
            ))
            .child(rule())
            .child(setting("默认模式", "可跟随 osu!lazer", mode))
            .child(setting(
                "本机账号的成绩来源",
                "合并会从官网补充公开成绩",
                source,
            ))
    }

    fn recent_settings(&self, cx: &mut Context<Self>) -> Div {
        let prefs = &self.library.settings;
        let intervals = [1000, 1500, 3000, 5000];
        let limits = [20, 50, 100];
        let limit = choices(
            "recent-limit",
            &["20", "50", "100"],
            limits.iter().position(|v| *v == prefs.recent).unwrap_or(2),
            cx,
            move |s, i, _, _| {
                s.library.settings.recent = limits[i];
                s.invalidate_profile()
            },
        );
        block(I::ChartColumn, "最近游玩")
            .child(toggle(
                "auto-scores",
                "自动刷新成绩",
                "自动检查本机新成绩。合并视图每分钟补查官网。",
                prefs.live,
                cx,
                |s, on, _| {
                    s.library.settings.live = on;
                    s.invalidate_profile()
                },
            ))
            .when(prefs.live, |el| {
                let interval = choices(
                    "poll",
                    &["1", "1.5", "3", "5"],
                    intervals
                        .iter()
                        .position(|v| *v == prefs.refresh_ms)
                        .unwrap_or(1),
                    cx,
                    move |s, i, _, _| {
                        s.library.settings.refresh_ms = intervals[i];
                        s.invalidate_profile()
                    },
                );
                el.child(setting("本机检查间隔", "单位为秒", interval))
            })
            .child(setting("显示记录上限", "官网最多返回 50 条", limit))
            .child(toggle(
                "fail-filter",
                "显示未通过成绩",
                "根据已完成的部分估算 PP",
                !prefs.passed_only,
                cx,
                |s, on, _| {
                    s.library.settings.passed_only = !on;
                    s.invalidate_profile()
                },
            ))
    }

    fn performance_settings(&self, cx: &mut Context<Self>) -> Div {
        let prefs = &self.library.settings;
        let engines = [Engine::Auto, Engine::Official, Engine::Rust];
        let selector = choices(
            "engine",
            &["自动", "仅用游戏", "仅用内置"],
            engines.iter().position(|v| *v == prefs.engine).unwrap_or(0),
            cx,
            move |s, i, _, _| {
                s.library.settings.engine = engines[i];
                s.invalidate_profile();
            },
        );
        block(I::TrendingUp, "表现分")
            .child(setting(
                "PP 与星级计算方式",
                "自动模式优先使用游戏组件，缺少组件时提供预估值。",
                selector,
            ))
            .child(toggle(
                "show-fc",
                "显示 FC 预估",
                "满连表现分与本局占比",
                prefs.fc,
                cx,
                |s, on, _| s.library.settings.fc = on,
            ))
            .child(toggle(
                "show-ss",
                "显示 SS 理论值",
                "保留本局 Mods，按满分计算",
                prefs.ss,
                cx,
                |s, on, _| s.library.settings.ss = on,
            ))
    }

    fn official_settings(&self, cx: &mut Context<Self>) -> Div {
        let api = &self.library.catalog;
        let configured = api.configured();
        let note = if self.hub.key_busy {
            "处理中…".into()
        } else if let Some(error) = &api.config_error {
            error.clone()
        } else if let Some(status) = self.hub.key_status.as_ref() {
            status.clone()
        } else if api.vault {
            "已保存到系统凭据管理器".into()
        } else if let Some(path) = api.config_path() {
            format!("已关联 {}", path.display())
        } else {
            "可选。使用国内源和查看本机成绩无需填写。".into()
        };
        let tone = if api.config_error.is_some() {
            GOLD
        } else {
            MUTED
        };
        let inputs = row()
            .gap(px(8.))
            .child(div().w(px(122.)).child(Input::new(&self.hub.client_id)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(Input::new(&self.hub.key_input)),
            )
            .child(
                action("api-save", I::LockKeyhole, "保存到系统", true)
                    .on_click(cx.listener(|s, _, w, cx| s.change_key(true, w, cx)))
                    .test_support(),
            );
        let actions = row()
            .gap(px(8.))
            .child(
                action("api-create", I::ExternalLink, "管理 OAuth 应用", false)
                    .on_click(|_, _, cx| cx.open_url("https://osu.ppy.sh/home/account/edit#oauth"))
                    .test_support(),
            )
            .when(!api.vault, |r| {
                r.child(
                    action("api-link", I::FolderOpen, "关联 JSON", false).on_click(cx.listener(
                        |s, _, _, cx| {
                            if !s.hub.key_busy {
                                s.choose_bulk_path(true, cx)
                            }
                        },
                    )),
                )
            })
            .when(configured, |r| {
                r.child(
                    action("api-test", I::Activity, "测试连接", false)
                        .on_click(cx.listener(|s, _, _, cx| s.verify_key(cx))),
                )
            })
            .child(space())
            .when(configured || api.config_path().is_some(), |r| {
                r.child(
                    button("forget-key")
                        .px(px(12.))
                        .text_color(rgb(ACCENT))
                        .child(if api.vault {
                            "清除凭据"
                        } else {
                            "解除关联"
                        })
                        .on_click(cx.listener(|s, _, w, cx| {
                            w.focus(&s.focus, cx);
                            s.confirm(Confirm::Forget, cx);
                        })),
                )
            });
        let hint = "官网搜图、按日期补图、最佳成绩和通过进度等功能需要公开读取权限。凭据仅发送给 osu! 官网。";
        block(I::KeyRound, "官网连接 · osu! API v2")
            .child(text(note, 13., tone))
            .child(inputs)
            .child(text(hint, 12., MUTED))
            .child(actions)
    }
}
