//! 回放画布的图层顺序。计分、血量等紧凑读数放在标题栏，画布只叠加回放相关操作。
use super::*;

impl Playback {
    pub(super) fn replay_stage(
        &self,
        track: &ReplayTrack,
        sample: Sample,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = &self.player;
        let position = sample.ms;
        let visible = track.options.background_visible();
        let story = track
            .storyboard
            .as_ref()
            .filter(|s| track.options.storyboard && s.has_visuals());
        // 拖动时预览物件，松开后只提交最后一次视频定位，避免每个鼠标事件重启解码。
        let movie = track
            .video
            .as_ref()
            .filter(|_| track.options.video_visible());
        let video = movie
            .filter(|_| self.scrub.is_none())
            .and_then(|movie| movie.layer(position, p.playing, window, cx));
        // 视频自带不透明底色。全暗时只保留游戏层上方的故事板和音效。
        let bg = p
            .media
            .background
            .as_ref()
            .filter(|_| visible && video.is_none())
            .and_then(|bg| self.owner.upgrade()?.read(cx).images.preview(bg));
        // 视频或故事板的降级原因留在对应设置中，避免逐帧加锁、拼接文字并遮住 HUD。
        let notice = track.warning.as_ref();
        let dim = !visible || bg.is_some() || story.is_some() || video.is_some();
        let animated = story.is_some() || video.is_some();
        let shade = track
            .options
            .dim
            .map_or(if animated { 0.47 } else { 0.8 }, |v| {
                v.min(100) as f32 / 100.
            });
        let status = if self.scrub.is_some() {
            "拖动预览"
        } else if p.playing {
            "正在回放"
        } else if p.position() >= p.media.chart.duration {
            "回放结束"
        } else {
            "已暂停"
        };
        let status_color = if p.playing { MINT } else { GOLD };
        div()
            .id("replay-field")
            .relative()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .bg(linear_gradient(
                145.,
                linear_color_stop(rgb(PANEL), 0.),
                linear_color_stop(rgb(BG), 1.),
            ))
            .when_some(bg, |el, image| {
                el.child(
                    img(image)
                        .absolute()
                        .inset_0()
                        .size_full()
                        .object_fit(ObjectFit::Cover),
                )
            })
            .when_some(video, |el, layer| {
                el.child(div().absolute().inset_0().bg(rgb(0x05060b)).child(layer))
            })
            .when_some(story.filter(|_| visible), |el, story| {
                el.child(div().absolute().inset_0().child(crate::storyboard::layer(
                    story.clone(),
                    position,
                    false,
                )))
            })
            .when(dim, |el| {
                el.child(div().absolute().inset_0().bg(rgb(0x090b18).opacity(shade)))
            })
            .child(div().absolute().inset_0().child(playfield::replay_field(
                p.media.chart.clone(),
                sample,
                p.mods,
                track,
                self.comparison.as_ref().and_then(|c| c.spectators()),
            )))
            .when_some(story, |el, story| {
                el.child(div().absolute().inset_0().child(crate::storyboard::layer(
                    story.clone(),
                    position,
                    true,
                )))
            })
            .child(
                row()
                    .absolute()
                    .top(px(12.))
                    .left(px(14.))
                    .right(px(14.))
                    .gap(px(9.))
                    .when(
                        !self.expanded() && (!p.playing || self.scrub.is_some() || !p.has_audio()),
                        |r| {
                            r.child(
                                row()
                                    .flex_shrink_0()
                                    .gap(px(7.))
                                    .px(px(10.))
                                    .py(px(5.))
                                    .rounded(px(8.))
                                    .bg(rgba(0x090b18aa))
                                    .child(div().size(px(7.)).rounded_full().bg(rgb(status_color)))
                                    .child(strong(status, 12., INK))
                                    .when(!p.has_audio(), |row| {
                                        row.child(text("无音频", 12., GOLD))
                                    }),
                            )
                        },
                    )
                    .when_some(track.end_marker().filter(|_| !self.expanded()), |r, end| {
                        let label = if track.data.health().is_empty() {
                            "计分约至"
                        } else {
                            "计分至"
                        };
                        r.child(
                            button("replay-counted-until")
                                .h(px(28.))
                                .px(px(9.))
                                .gap(px(4.))
                                .bg(rgba(0x090b18aa))
                                .child(icon(I::Clock, 13., MINT))
                                .child(strong(format!("{label} {}", timestamp(end)), 12., MINT))
                                .tooltip(|w, cx| {
                                    Tooltip::new("暂停并定位到计分结束处。后面的录像仍可查看操作。")
                                        .build(w, cx)
                                })
                                .on_click(cx.listener(move |s, _, w, cx| {
                                    cx.stop_propagation();
                                    w.focus(&s.focus, cx);
                                    s.inspect_ms(end, cx);
                                }))
                                .test_support(),
                        )
                    })
                    .when_some(notice, |r, msg| {
                        let tip = msg.clone();
                        r.child(
                            row()
                                .id("replay-note")
                                .gap(px(5.))
                                .min_w_0()
                                .px(px(9.))
                                .py(px(4.))
                                .bg(rgba(0x090b18a0))
                                .rounded(px(7.))
                                .child(icon(I::TriangleAlert, 14., GOLD))
                                .child(text(msg.clone(), 12., GOLD).min_w_0().truncate())
                                .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx)),
                        )
                    }),
            )
            .when(
                !self.expanded()
                    && (!self.review.open || self.options_open)
                    && self.comparison.is_none(),
                |e| e.child(self.mistake_controls(track, position, cx)),
            )
            .when(self.review.active_aim() && !self.options_open, |e| {
                e.when_some(self.aim_overlay(track, position), |e, layer| e.child(layer))
            })
            .when(self.frames.settings.monitor, |e| {
                e.child(self.frame_monitor())
            })
            .on_click(cx.listener(|s, _, w, cx| {
                w.focus(&s.focus, cx);
                s.player.toggle_play();
                cx.notify();
            }))
    }
}
