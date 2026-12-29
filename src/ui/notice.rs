//! 短通知只给操作反馈。需要调整配置时保留可点击的设置入口。
use super::*;
use crate::studio::{NoticeLink, Section, Toast};

impl Studio {
    pub(super) fn notice(&self, note: &Toast, cx: &mut Context<Self>) -> Div {
        let link = note
            .link
            .filter(|_| !self.cleanup.writing && self.hub.confirmed.is_none());
        let panel = row()
            .gap(px(10.))
            .px(px(16.))
            .py(px(if link.is_some() { 7. } else { 11. }))
            .rounded(px(12.))
            .shadow_lg()
            .bg(rgb(HOVER))
            .border_1()
            .border_color(rgb(0x494959))
            .child(icon(I::Info, 16., ACCENT))
            .child(text(note.text.clone(), 13., INK).max_w(px(520.)))
            .when_some(link, |panel, link| {
                let label = match link {
                    NoticeLink::Account => "账号设置",
                    NoticeLink::Official => "官网连接",
                };
                panel
                    .occlude()
                    .pr(px(8.))
                    .child(
                        button_base("notice-action")
                            .bg(rgb(SOFT))
                            .hover(|s| s.bg(rgb(BG)))
                            .px(px(10.))
                            .text_color(rgb(ACCENT))
                            .child(label)
                            .child(icon(I::ArrowRight, 14., ACCENT))
                            .on_click(cx.listener(move |s, _, w, cx| {
                                s.toast = None;
                                w.focus(&s.focus, cx);
                                match link {
                                    NoticeLink::Account => s.settings_page(Section::Account, cx),
                                    NoticeLink::Official => s.official_settings_page(cx),
                                }
                            }))
                            .test_support(),
                    )
                    .child(
                        tool("notice-close", I::X, "关闭提示")
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.toast = None;
                                cx.notify();
                            }))
                            .test_support(),
                    )
            });
        row()
            .absolute()
            // 音乐页底部是常驻进度条和播放按钮，提示放在控制栏上方。
            .bottom(px(if self.tab == Tab::Music { 116. } else { 48. }))
            .left_0()
            .right_0()
            .justify_center()
            .child(motion::enter(("toast", self.toast_id), panel, 12., 0))
    }
}
