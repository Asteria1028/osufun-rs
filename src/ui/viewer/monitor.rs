//! 只在用户主动打开时构造。帧耗时曲线使用单个画布，不为每个采样点创建控件。
use super::*;

impl Playback {
    pub(super) fn frame_monitor(&self) -> impl IntoElement + use<> {
        let frames = &self.frames;
        let report = frames.report();
        let graph = report.map(|r| r.graph);
        let mut screen = frames
            .screen
            .map_or_else(|| "当前屏幕".to_owned(), |(w, h)| format!("{w}×{h}"));
        if let Some(hz) = frames.hz {
            screen.push_str(&format!(" · {hz:.0} Hz"));
        }
        let limit = frames.settings.limit;
        let mode = if !self.player.playing {
            "已暂停".into()
        } else if limit == 0 {
            "跟随屏幕".into()
        } else {
            format!("上限 {limit}")
        };
        let fps = report.map_or_else(|| "—".into(), |r| format!("{:.0}", r.fps));
        let ms = report.map_or_else(
            || {
                if self.player.playing {
                    "采样中"
                } else {
                    "— ms"
                }
                .into()
            },
            |r| format!("{:.2} ms", r.mean_ms),
        );
        let low = report
            .and_then(|r| r.low)
            .map_or_else(|| "—".into(), |v| format!("{v:.0}"));
        let actual = report
            .and_then(|r| r.speed)
            .map_or_else(|| "—".into(), |v| format!("{v:.2}×"));
        let expected = self.player.playback_rate();
        let budget = frames.target_ms();
        let owner = self.owner.clone();
        col()
            .id("playback-monitor")
            .absolute()
            .left(px(14.))
            .top(px(49.))
            .w(px(228.))
            .p(px(11.))
            .gap(px(5.))
            .rounded(px(11.))
            .bg(rgba(0x090b18e8))
            .border_1()
            .border_color(rgba(0xffffff19))
            .cursor_pointer()
            .occlude()
            .child(
                row()
                    .child(text(screen, 11., MUTED))
                    .child(space())
                    .child(strong(mode, 11., MUTED)),
            )
            .child(
                row()
                    .gap(px(5.))
                    .child(strong(fps, 21., MINT))
                    .child(strong("FPS", 11., MINT))
                    .child(space())
                    .child(text(ms, 11., INK))
                    .child(text("1% Low", 10., MUTED))
                    .child(strong(low, 12., INK)),
            )
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, w, _| {
                        let Some(graph) = graph else {
                            return;
                        };
                        let step = bounds.size.width / graph.len() as f32;
                        for (i, ms) in graph.iter().copied().enumerate() {
                            if ms <= 0. {
                                continue;
                            }
                            let ratio = ms / budget;
                            let h = bounds.size.height * (ratio / 3.).clamp(0.05, 1.);
                            let bar = Bounds::new(
                                point(bounds.left() + step * i as f32, bounds.bottom() - h),
                                size(step, h),
                            );
                            let color = if ratio > 2.5 {
                                CORAL
                            } else if ratio > 1.5 {
                                GOLD
                            } else {
                                MINT
                            };
                            w.paint_quad(fill(bar, rgb(color).opacity(0.78)));
                        }
                    },
                )
                .w_full()
                .h(px(22.))
                .bg(rgba(0xffffff0a)),
            )
            .child(
                row()
                    .gap(px(6.))
                    .child(text("谱面速度", 11., MUTED))
                    .child(strong(actual, 12., INK))
                    .child(space())
                    .child(text(format!("目标 {expected:.2}×"), 11., MUTED)),
            )
            .on_click(move |_, w, cx| {
                cx.stop_propagation();
                let _ = owner.update(cx, |s, cx| s.toggle_player_keys(w, cx));
            })
            .test_support()
    }
}
