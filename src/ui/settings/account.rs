//! 玩家、成绩来源、表现分和官网连接。
use super::*;

impl Studio {
    pub(super) fn account_page(&self, cx: &mut Context<Self>) -> Div {
        let prefs = &self.library.settings;
        let account = &self.library.profile;
        let automatic = account.name.is_empty();
        let mode = account.mode.map_or(0, |m| m as usize + 1);
        let env = self.hub.environment.as_ref();
        let player = env
            .map(|e| e.player.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("未识别");
        let source = [Source::Combined, Source::Local, Source::Web];
        let intervals = [1000, 1500, 3000, 5000];
        let limits = [20, 50, 100];
        let engines = [Engine::Auto, Engine::Official, Engine::Rust];
        let api = &self.library.catalog;
        let api_configured = api.configured();
        let api_note = if self.hub.key_busy {
            "处理中…".into()
        } else if let Some(error) = &api.config_error {
            error.clone()
        } else if let Some(status) = self.hub.key_status.as_ref() {
            status.clone()
        } else if api.vault {
            "已保存到 系统凭据管理器".into()
        } else if let Some(path) = api.config_path() {
            format!("已关联 {}", path.display())
        } else {
            "未配置 · 可使用国内源浏览".into()
        };
        let identity = if automatic {
            format!("本机账号  ·  {player}")
        } else {
            format!("官网查询  ·  {}", account.name)
        };
        stack().child(block(I::UserRound,"玩家与游戏模式")
            .child(row().gap(px(10.)).child(chip(identity,if automatic{MINT}else{BLUE})).child(space())
                .child(button("detect-account").bg(rgb(RAISED)).px(px(12.)).child("使用本机账号")
                    .on_click(cx.listener(|s,_,w,cx|{
                        s.library.profile.name.clear();s.library.profile.mode=None;
                        s.dashboard.input.update(cx,|v,cx|v.set_value("",w,cx));w.focus(&s.focus,cx);s.account_changed(cx);
                    }))))
            .child(row().gap(px(8.)).child(div().min_w_0().flex_1().child(Input::new(&self.dashboard.input).cleanable(true)))
                .child(action("apply-profile",I::Check,"保存账号",false).on_click(cx.listener(|s,_,w,cx|s.apply_profile(w,cx)))))
            .child(text("手动填写用户名或 ID 后，仅查询该玩家的官网资料。清空后保存可恢复本机账号。",12.,FAINT))
            .child(rule())
            .child(setting("默认模式","可跟随客户端",choices("profile-mode-setting",&["跟随游戏","osu!","taiko","catch","mania"],mode,cx,|s,i,_,_|{
                s.library.profile.mode=i.checked_sub(1).map(|v|v as u8);s.invalidate_profile()
            })))
            .child(setting("本机账号的数据来源","合并会从官网补充公开成绩",choices("profile-source",&["合并","本机","官网"],source.iter().position(|v|*v==account.source).unwrap_or(0),cx,move|s,i,_,_|{
                s.library.profile.source=source[i];s.invalidate_profile()
            }))))
        .child(block(I::ChartColumn,"最近游玩")
            .child(toggle("auto-scores","自动刷新成绩","个人数据和练习室会检查本机成绩。合并视图还会每分钟检查官网。",prefs.live,cx,|s,on,_|{s.library.settings.live=on;s.invalidate_profile()}))
            .when(prefs.live,|el|el.child(setting("本机检查间隔","单位为秒",choices("poll",&["1","1.5","3","5"],intervals.iter().position(|v|*v==prefs.refresh_ms).unwrap_or(1),cx,move|s,i,_,_|{s.library.settings.refresh_ms=intervals[i];s.invalidate_profile()}))))
            .child(setting("显示记录上限","官网最多保留 50 条",choices("recent-limit",&["20","50","100"],limits.iter().position(|v|*v==prefs.recent).unwrap_or(2),cx,move|s,i,_,_|{s.library.settings.recent=limits[i];s.invalidate_profile()})))
            .child(toggle("fail-filter","显示未通过成绩","未通过的成绩按已完成部分估算",!prefs.passed_only,cx,|s,on,_|{s.library.settings.passed_only = !on;s.invalidate_profile()})))
        .child(block(I::TrendingUp,"表现分")
            .child(setting("PP 与星级计算方式","影响个人数据和谱面预览。自动模式在游戏组件不可用时仍会提供预估值。",choices("engine",&["自动","仅用游戏","仅用内置"],engines.iter().position(|v|*v==prefs.engine).unwrap_or(0),cx,move|s,i,_,_|{s.library.settings.engine=engines[i];s.invalidate_profile()})))
            .child(toggle("show-fc","显示 FC 预估","满连表现分与本局占比",prefs.fc,cx,|s,on,_|s.library.settings.fc=on))
            .child(toggle("show-ss","显示 SS 理论值","保留本局 Mods，按满分计算",prefs.ss,cx,|s,on,_|s.library.settings.ss=on)))
        .child(block(I::KeyRound,"osu! API v2")
            .child(text(api_note,13.,if api.config_error.is_some(){GOLD}else{MUTED}))
            .child(row().gap(px(8.)).child(div().w(px(122.)).child(Input::new(&self.hub.client_id)))
                .child(div().flex_1().min_w_0().child(Input::new(&self.hub.key_input)))
                .child(action("api-save",I::LockKeyhole,"保存到系统",true).on_click(cx.listener(|s,_,w,cx|s.change_key(true,w,cx)))))
            .child(text("官方搜图、按日期补图、BP、通过进度和常玩歌单使用公开读取权限。凭据仅发送给 osu! 官网。",12.,FAINT))
            .child(row().gap(px(8.))
                .child(action("api-create",I::ExternalLink,"管理 OAuth 应用",false)
                    .on_click(|_,_,cx|cx.open_url("https://osu.ppy.sh/home/account/edit#oauth")))
                .when(!api.vault,|r|r.child(action("api-link",I::FolderOpen,"关联 JSON",false)
                    .on_click(cx.listener(|s,_,_,cx|if !s.hub.key_busy{s.choose_bulk_path(true,cx)}))))
                .when(api_configured,|r|r.child(action("api-test",I::Activity,"测试配置",false)
                    .on_click(cx.listener(|s,_,_,cx|s.verify_key(cx)))))
                .child(space())
                .when(api_configured||api.config_path().is_some(),|r|r.child(button("forget-key").px(px(12.)).text_color(rgb(ACCENT))
                    .child(if api.vault{"清除凭据"}else{"解除关联"}).on_click(cx.listener(|s,_,w,cx|{w.focus(&s.focus,cx);s.confirm(Confirm::Forget,cx)}))))))
    }
}
