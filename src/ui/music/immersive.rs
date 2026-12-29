//! 沉浸模式保留曲库和队列的滚动状态。唱片、主控和歌词复用正常播放页的实体。
use super::*;

impl Studio {
    pub(super) fn immersive_music(
        &self,
        width: f32,
        height: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let art = self.music_art();
        let available = height - 58. - 110.;
        let pad = (width * 0.043).round();
        let left = (width * 0.435).round();
        let right = width - left - pad * 2.;
        let gap = (available * 0.038).round();
        let middle = available - gap * 2.;
        let m = &self.music;
        let content = if let Some(dialog) = m.organizer.dialog {
            col()
                .flex_1()
                .min_h_0()
                .rounded(px(18.))
                .bg(rgba(0x090912a6))
                .child(
                    row().h(px(44.)).px(px(12.)).justify_end().child(
                        tool("close-immersive-dialog", I::X, "取消")
                            .on_click(cx.listener(|s, _, w, cx| s.cancel_music_edit(w, cx)))
                            .test_support(),
                    ),
                )
                .child(self.music_form(dialog, cx))
        } else if m.words.searching || !m.words.candidates.is_empty() {
            self.lyric_view(right, middle, cx)
        } else {
            self.lyric_content(right, middle, cx)
        };
        col()
            .relative()
            .min_w_0()
            .min_h_0()
            .flex_1()
            .overflow_hidden()
            .child(self.music_backdrop(art.as_deref(), width, height, window, cx))
            .child(div().absolute().inset_0().bg(linear_gradient(
                112.,
                linear_color_stop(rgba(0x0b0d170f), 0.),
                linear_color_stop(rgba(0x08091787), 1.),
            )))
            .child(
                row()
                    .relative()
                    .px(px(pad))
                    .h(px(available))
                    .flex_shrink_0()
                    .child(motion::enter(
                        "immersive-jacket",
                        self.jacket(art, left, available, cx),
                        16.,
                        0,
                    ))
                    .child(motion::enter(
                        "immersive-words",
                        col()
                            .id("immersive-lyrics")
                            .w(px(right))
                            .h(px(middle))
                            .min_h_0()
                            .min_w_0()
                            .overflow_hidden()
                            .child(content)
                            .test_support(),
                        12.,
                        40,
                    )),
            )
            .child(self.transport(width, cx))
            .when(self.music.effects.panel, |el| {
                el.child(self.effects_panel(width, cx))
            })
    }
}
