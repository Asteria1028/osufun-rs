//! 首次启动和本机游戏环境。
use super::*;

impl Studio {
    fn health_card(&self, compact: bool, cx: &mut Context<Self>) -> Div {
        let env = self.hub.environment.as_ref();
        let detected = env.is_some();
        let client = env.is_some_and(|p| p.client);
        let runtime = env.and_then(|p| p.runtime.clone());
        let api = self.library.catalog.configured();
        let ready = env.is_some_and(|p| p.ready());
        let metrics = [
            (
                I::Gamepad2,
                "osu!lazer",
                client,
                env.and_then(|p| p.version.clone()).unwrap_or_else(|| {
                    if client {
                        "已找到".into()
                    } else {
                        "未找到客户端".into()
                    }
                }),
            ),
            (
                I::Database,
                "游戏曲库",
                self.bulk.count().is_some(),
                self.bulk.count().map_or_else(
                    || {
                        if self.bulk.library_status.starts_with("正在") {
                            "正在检测…".into()
                        } else {
                            "请检查数据目录".into()
                        }
                    },
                    |n| format!("{n} 个谱面集"),
                ),
            ),
            (
                I::Cpu,
                "可选运行组件",
                runtime.is_some(),
                if runtime.is_some() {
                    "已安装"
                } else {
                    "未安装"
                }
                .into(),
            ),
            (
                I::Activity,
                "PP 计算",
                ready,
                if ready {
                    "已就绪".into()
                } else {
                    "可使用预估值".into()
                },
            ),
            (
                I::KeyRound,
                "API v2",
                api,
                if api {
                    "已配置 · 可测试".into()
                } else {
                    "未配置 · 仅按日期补图需要".into()
                },
            ),
        ];
        panel()
            .flex_1()
            .px(px(if compact { 18. } else { 23. }))
            .py(px(16.))
            .gap(px(if compact { 7. } else { 11. }))
            .child(
                row()
                    .gap(px(9.))
                    .child(caption(I::ScanLine, "环境检测"))
                    .child(space())
                    .when(!detected, |r| {
                        r.child(Spinner::new().color(rgb(ACCENT).into()))
                    })
                    .child(
                        button("env-refresh")
                            .gap(px(6.))
                            .px(px(10.))
                            .h(px(29.))
                            .bg(rgb(CARD))
                            .child(icon(I::RefreshCw, 14., MUTED))
                            .child(text("重新检测", 12., INK))
                            .on_click(cx.listener(|s, _, _, cx| {
                                if s.bulk.scan.is_none() {
                                    s.refresh_index(cx)
                                } else {
                                    s.message("批量检查中，请稍后重试", cx)
                                }
                            })),
                    ),
            )
            .child(rule())
            .children(
                metrics
                    .into_iter()
                    .enumerate()
                    .map(|(idx, (i, title, ok, value))| {
                        let pending = (!detected && idx != 4)
                            || (idx == 1 && self.bulk.library_status.starts_with("正在"));
                        let color = if pending {
                            FAINT
                        } else if ok {
                            MINT
                        } else if idx < 2 {
                            GOLD
                        } else {
                            MUTED
                        };
                        row()
                            .gap(px(10.))
                            .h(px(if compact { 32. } else { 37. }))
                            .child(icon(i, 16., MUTED))
                            .child(text(title, 13., INK).whitespace_nowrap())
                            .child(
                                text(
                                    if pending {
                                        "检测中…".into()
                                    } else {
                                        value
                                    },
                                    12.,
                                    color,
                                )
                                .flex_1()
                                .truncate()
                                .text_right(),
                            )
                            .child(icon(
                                if ok { I::CircleCheck } else { I::CircleMinus },
                                15.,
                                color,
                            ))
                    }),
            )
    }

    pub(in crate::ui) fn guide(&self, width: f32, height: f32, cx: &mut Context<Self>) -> Div {
        let short = height < 725.;
        let guide=col().flex_shrink_0().w(px((width-72.).min(970.))).gap(px(18.))
            .child(row().gap(px(18.)).items_stretch()
                .child(col().relative().overflow_hidden().rounded(px(17.)).p(px(if short{23.}else{31.})).w(relative(0.437))
                    .gap(px(13.)).bg(linear_gradient(132.,linear_color_stop(rgb(SOFT),0.),linear_color_stop(rgb(0x20203a),1.)))
                    .child(div().absolute().top(px(-178.)).right(px(-105.)).size(px(350.)).rounded_full().border_color(rgba(0xffffff0d)).border(px(43.)))
                    .child(row().relative().gap(px(8.)).child(icon(I::Sparkles,18.,ACCENT)).child(strong(format!("osu!fun    /    v{VERSION}"),14.,ACCENT)))
                    .child(space())
                    .child(strong("欢迎使用 osu!fun",if short{26.}else{30.},INK))
                    .child(text("先看看本机的游戏环境。识别成功后，就能跳过已安装的谱面，查看离线成绩。",14.,INK))
                    .child(row().gap(px(3.)).h(px(if short{45.}else{76.})).children((0..44).map(|i|{
                        let t=i as f32;
                        let wave=(0.42+(t*0.28).sin()*0.22+(t*1.147).sin()*0.26).abs();
                        div().flex_1().rounded_full().h(px(5.+wave*if short{38.}else{63.}))
                            .bg(rgb(if i%11<6{ACCENT}else{LILAC})).opacity(0.55+wave*0.44)
                    })))
                    .child(row().gap(px(7.)).child(icon(I::ShieldCheck,15.,MINT)).child(text("清理前需确认 · 无需游戏密码",12.,MINT))))
                .child(self.health_card(short,cx)))
            .child(row().gap(px(10.)).child(text("缺少可选组件也能开始。稍后可在设置中补充。",13.,MUTED).flex_1())
                .child(action("guide-settings",I::SlidersHorizontal,"修改配置",false).h(px(42.))
                    .on_click(cx.listener(|s,_,w,cx|{w.focus(&s.focus,cx);s.settings_page(Section::Lazer,cx)})).test_support())
                .child(action("guide-start",I::ArrowRight,"开始使用",true).h(px(42.)).px(px(21.))
                    .on_click(cx.listener(|s,_,w,cx|{w.focus(&s.focus,cx);s.finish_guide(cx)})).test_support()));
        self.scroll_frame(
            "guide-scroll-bar",
            &self.hub.guide_scroll,
            col()
                .id("guide-viewport")
                .size_full()
                .overflow_y_scroll()
                .track_scroll(&self.hub.guide_scroll)
                .items_center()
                .child(space())
                .child(guide.py(px(18.)))
                .child(space()),
        )
    }

    pub(super) fn lazer_page(&self, cx: &mut Context<Self>) -> Div {
        let env = self.hub.environment.as_ref();
        let player = env.map_or("", |e| e.player.as_str());
        let result = self.hub.calculation.as_ref();
        let note = match result {
            Some(Ok(msg)) | Some(Err(msg)) => msg.clone(),
            None => "使用内置样例测试，无需启动游戏".into(),
        };
        stack().child(self.health_card(true,cx).flex_none())
        .child(block(I::FolderOpen,"客户端与数据")
            .child(path_picker(true,self.library.lazer.as_deref(),cx))
            .child(row().gap(px(12.)).child(text(if player.is_empty(){"暂未识别本机账号".to_owned()}else{format!("本机账号   {player}")},12.,MUTED))
                .child(space())
                .map(|row| {
                    #[cfg(target_os="linux")]
                    let row = row.child(button("flatpak-client").px(px(10.)).bg(rgb(CARD)).child("使用 Flatpak")
                        .on_click(cx.listener(|s,_,_,cx|{
                            if s.bulk.scan.is_some(){return}
                            if let Some(path)=crate::platform::flatpak_client(){
                                s.library.lazer=Some(path);s.save(cx);s.refresh_index(cx);
                            }else{s.message("未找到 Flatpak 版 sh.ppy.osu",cx)}
                        })));
                    row
                })
                .child(button("client-default").px(px(10.)).bg(rgb(CARD)).child("查找默认客户端")
                .on_click(cx.listener(|s,_,_,cx|{
                    if s.bulk.scan.is_some(){return}
                    if let Some(path)=crate::preferences::environment::default_client(){
                        s.library.lazer=Some(path);s.save(cx);s.refresh_index(cx);
                    }else{s.message("未找到默认客户端，请手动选择",cx)}
                }))))
            .child(rule()).child(self.storage_settings(cx))
            .child(text("选择同时包含 client.realm 和 files 的文件夹。移动曲库后可重新检测，或手动指定新目录。",12.,FAINT)))
        .child(block(I::Activity,"游戏组件")
            .child(setting("测试 PP 计算",note,
                action("pp-test",I::Play,if self.hub.testing{"计算中…"}else{"测试计算"},false)
                    .on_click(cx.listener(|s,_,_,cx|s.test_calculator(cx)))))
            .child(rule())
            .child(setting("安装可选组件","使用游戏组件计算 PP、星级和回放分数需要 .NET 10。未安装时仍可使用自动模式。",
                external("dotnet","微软下载页","https://dotnet.microsoft.com/zh-cn/download/dotnet/10.0"))))
    }
}
