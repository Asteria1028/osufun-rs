//! 仅在打开面板时构造键帽。键盘和鼠标均调用同一组播放器命令。
use super::*;
use crate::preferences::PlaybackDisplay;
use crate::studio::{EventTarget, PlaybackCommand as Command};

fn label(command: Command, view: &Playback) -> &'static str {
    use Command::*;
    match command {
        Play => "播放 / 暂停",
        Back => "后退 5 秒",
        Forward => "前进 5 秒",
        Mute => "切换静音",
        Restart => "从头播放",
        Layout if view.expanded() => "还原布局",
        Layout => "大画面",
        PreviousFrame => "上一帧",
        NextFrame => "下一帧",
        PreviousEvent | NextEvent => match (view.event_target(), command == NextEvent) {
            (EventTarget::Difference, false) => "上一处差异",
            (EventTarget::Difference, true) => "下一处差异",
            (EventTarget::Filtered, false) => "上一处失分",
            (EventTarget::Filtered, true) => "下一处失分",
            (EventTarget::Mistake, false) => "上一处失误",
            (EventTarget::Mistake, true) => "下一处失误",
        },
        MarkA => "设为循环起点",
        MarkB => "设为循环终点",
    }
}

impl Studio {
    pub(in crate::ui) fn keys_button(
        &self,
        labeled: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        tool("viewer-keys", I::Keyboard, "播放快捷操作  F1")
            .occlude()
            .when(labeled, |b| b.w(px(98.)).child("快捷操作"))
            .on_click(cx.listener(|s, _, w, cx| s.toggle_player_keys(w, cx)))
            .test_support()
    }

    pub(in crate::ui) fn player_keys(
        &self,
        view: &Playback,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let replay = view.player.replay.is_some();
        let group = |title, commands: &[Command]| {
            col()
                .flex_1()
                .gap(px(5.))
                .child(strong(title, 12., MUTED).px(px(10.)).mb(px(3.)))
                .children(commands.iter().copied().map(|action| {
                    let key = action.key(&self.library.settings);
                    button(("viewer-command", action as usize))
                        .w_full()
                        .h(px(38.))
                        .px(px(10.))
                        .bg(rgb(CARD))
                        .child(text(label(action, view), 13., INK))
                        .child(space())
                        .when_some(key, |r, key| {
                            r.child(
                                row()
                                    .id(("viewer-keycap", action as usize))
                                    .min_w(px(30.))
                                    .px(px(8.))
                                    .h(px(23.))
                                    .justify_center()
                                    .rounded(px(6.))
                                    .bg(rgb(RAISED))
                                    .child(strong(speed::key_label(key), 12., INK))
                                    .test_support(),
                            )
                        })
                        .when(key.is_none(), |r| {
                            r.child(icon(I::MousePointer2, 15., MUTED))
                        })
                        .on_click(cx.listener(move |s, _, w, cx| {
                            cx.stop_propagation();
                            s.player_command(action, w, cx)
                        }))
                        .test_support()
                }))
        };
        let display = view.frames.settings;
        let tint = if display.monitor { MINT } else { MUTED };
        let content = panel()
            .w(px(if replay { 550. } else { 396. }))
            .p(px(19.))
            .gap(px(16.))
            .shadow_lg()
            .child(
                row()
                    .gap(px(10.))
                    .child(icon(I::Keyboard, 20., ACCENT))
                    .child(strong("播放快捷操作", 17., INK))
                    .child(space())
                    .child(text("Esc 收起", 12., MUTED))
                    .child(
                        tool("viewer-keys-close", I::X, "收起  Esc")
                            .on_click(cx.listener(|s, _, w, cx| {
                                cx.stop_propagation();
                                s.toggle_player_keys(w, cx);
                            }))
                            .test_support(),
                    ),
            )
            .child(
                row()
                    .items_start()
                    .gap(px(18.))
                    .child(group("播放与画面", &Command::BASIC))
                    .when(replay, |r| r.child(group("定位与循环", &Command::REPLAY))),
            )
            .child(rule())
            .child(
                col()
                    .gap(px(8.))
                    .child(
                        row()
                            .child(strong("帧率上限", 13., INK))
                            .child(space())
                            .child(
                                button("viewer-fps-toggle")
                                    .h(px(28.))
                                    .px(px(9.))
                                    .bg(rgb(CARD))
                                    .child(icon(I::Gauge, 15., tint))
                                    .child(strong("性能监视器 · F2", 12., tint))
                                    .on_click(cx.listener(|s, _, _, cx| {
                                        cx.stop_propagation();
                                        s.change_playback_display(|p| p.monitor = !p.monitor, cx);
                                    }))
                                    .test_support(),
                            ),
                    )
                    .child(
                        row()
                            .rounded(px(9.))
                            .bg(rgb(BG))
                            .p(px(3.))
                            .gap(px(2.))
                            .children(PlaybackDisplay::LABELS.iter().enumerate().map(
                                |(i, &name)| {
                                    let active = display.index() == i;
                                    button(("viewer-limit", i))
                                        .h(px(30.))
                                        .flex_1()
                                        .min_w(px(if i == 0 { 72. } else { 34. }))
                                        .child(motion::selection(active, SOFT))
                                        .child(strong(
                                            name,
                                            12.,
                                            if active { ACCENT } else { MUTED },
                                        ))
                                        .on_click(cx.listener(move |s, _, _, cx| {
                                            cx.stop_propagation();
                                            s.change_playback_display(
                                                |p| p.limit = PlaybackDisplay::RATES[i],
                                                cx,
                                            );
                                        }))
                                        .test_support()
                                },
                            )),
                    ),
            )
            .id("viewer-command-panel")
            .occlude()
            .on_click(|_, _, cx| cx.stop_propagation())
            .test_support();
        row()
            .id("viewer-commands")
            .absolute()
            .inset_0()
            .justify_center()
            .occlude()
            .bg(rgba(0x060713ab))
            .on_click(cx.listener(|s, _, w, cx| s.toggle_player_keys(w, cx)))
            .child(motion::enter("viewer-command-entry", content, 8., 0))
            .test_support()
    }
}
