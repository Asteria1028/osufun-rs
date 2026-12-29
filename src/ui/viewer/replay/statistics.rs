//! 右侧的实时判定、按键和间隔图。只遍历最近一小段输入。
use super::*;

impl Playback {
    pub(super) fn replay_panel(
        &self,
        track: &ReplayTrack,
        sample: Sample,
        width: f32,
        short: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let data = &track.data;
        let position = sample.ms;
        let stats = track.judgements.at(position);
        // 面板宽度和窗口高度会独立变化。先给最长的 100.00% 留足空间，
        // 剩下的宽度分给连击与 UR，避免狭长窗口里的读数随判定反复截断。
        let size = if short {
            18.
        } else {
            (width / 15.).clamp(18., 22.)
        };
        let total = |label: &'static str, value: String, minimum: f32| {
            let font = if minimum == 0. && value.chars().count() > 5 {
                size - 3.
            } else {
                size
            };
            col()
                .flex_1()
                .min_w(px(minimum))
                .child(text(label, 12., MUTED))
                .child(strong(value, font, INK).truncate())
        };
        let totals = row()
            .gap(px(if width < 320. { 6. } else { 9. }))
            .flex_shrink_0()
            .child(total("当前连击", format!("{}×", stats.combo), 0.))
            .child(divider().h(px(28.)))
            .child(
                total(
                    "准确率",
                    format!("{:.2}%", stats.accuracy * 100.),
                    size * 4.8,
                )
                .id("replay-accuracy")
                .test_support(),
            )
            .child(divider().h(px(28.)))
            .child(total(
                "UR",
                track
                    .judgements
                    .ur(position)
                    .map_or("—".into(), |v| format!("{v:.1}")),
                0.,
            ));
        let stats_row = row().justify_between().children(
            [
                ("300", stats.great, BLUE),
                ("100", stats.ok, MINT),
                ("50", stats.meh, GOLD),
                ("Miss", stats.miss, CORAL),
            ]
            .into_iter()
            .map(|(label, n, color)| {
                row()
                    .gap(px(4.))
                    .child(text(label, 11., color))
                    .child(strong(n.to_string(), 13., INK))
            }),
        );
        let original = format!("原局  {} 分  ·  {}×", data.score, data.max_combo);
        let counts = &data.recorded;
        let end = track.judgements.at(data.last_ms);
        let judgements = Arc::downgrade(&track.judgements);
        let original_grades = [counts.great, counts.ok, counts.meh, counts.miss];
        let original_combo = data.max_combo;
        let same_grades = original_grades == [end.great, end.ok, end.meh, end.miss];
        let awards = track.score.spinner_totals();
        let original_awards = data
            .has_statistics
            .then_some([counts.small_bonus, counts.large_bonus]);
        let different_spins = awards.zip(original_awards).is_some_and(|(a, b)| a != b);
        let check = track.judgements.aligned && !different_spins;
        let boundary = track.judgements.next_boundary(position);
        let detail = row()
            .gap(px(4.))
            .child(text(original, 11., MUTED).truncate().flex_1().min_w_0())
            .child(strong(
                if check {
                    "统计吻合"
                } else if !same_grades {
                    "判定有差异"
                } else if end.max_combo != data.max_combo {
                    "连击有差异"
                } else if track.judgements.sliders_aligned() == Some(false) {
                    "滑条有差异"
                } else if different_spins {
                    "转盘有差异"
                } else {
                    "结果仅供参考"
                },
                11.,
                if check { MINT } else { GOLD },
            ))
            .id("replay-alignment")
            .when_some(boundary, |row, (at, _)| {
                row.cursor_pointer()
                    .child(icon(I::Crosshair, 13., GOLD))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        w.focus(&s.focus, cx);
                        s.inspect_ms(at, cx);
                    }))
            })
            .tooltip(move |w, cx| {
                // 只在悬停时拼接结算明细，避免回放期间逐帧分配多行字符串。
                let [great, ok, meh, miss] = original_grades;
                let mut details = format!(
                    "300 / 100 / 50 / Miss  ·  最高连击\n原局  {great} / {ok} / {meh} / {miss}  ·  {original_combo}×\n回放  {} / {} / {} / {}  ·  {}×",
                    end.great, end.ok, end.meh, end.miss, end.max_combo
                );
                let judgements = judgements.upgrade();
                match judgements.as_ref().and_then(|j| j.slider_differences.as_deref()) {
                    Some([]) => details.push_str("\n滑条明细吻合"),
                    None => details.push_str("\n录像未提供滑条明细"),
                    Some(rows) => {
                        details.push_str("\n滑条差异 · 原局 / 回放");
                        for (name, original, computed) in rows {
                            details.push_str(&format!("\n{name}  {original} / {computed}"));
                        }
                    }
                }
                if let Some([small, large]) = awards
                    && (small + large > 0 || different_spins)
                {
                    details.push_str("\n转盘奖励 · 小加分 / 大加分");
                    if let Some([s, l]) = original_awards {
                        details.push_str(&format!("\n原局  {s} / {l}"));
                    } else {
                        details.push_str("\n原局未提供奖励明细");
                    }
                    details.push_str(&format!("\n回放  {small} / {large}"));
                }
                if let Some((_, count)) = boundary {
                    details.push_str(&format!("\n有 {count} 处击打接近判定边界，毫秒取整可能影响结果。\n点击可暂停并查看下一处临界击打。"));
                }
                details.push_str("\nUR 为命中时间标准差的 10 倍。");
                Tooltip::new(details).build(w, cx)
            })
            .test_support();
        // 按键动效跟随录像时间。单独的弹簧动画会在连打时每次垂直同步都要求整局重绘，
        // 也会在暂停或逐帧查看时继续移动。
        let depth = |left: bool| {
            if !motion::enabled() {
                return 0.;
            }
            data.presses()[..sample.press_count()]
                .iter()
                .rev()
                .take(16)
                .take_while(|p| position - p.ms < 140.)
                .find(|p| p.left == left)
                .map_or(0., |p| 2. * (1. - (position - p.ms) / 140.).powi(2))
        };
        let left = keycap(
            "replay-left-total",
            "左键",
            sample.left,
            sample.key_counts.0,
            ROSE,
            short,
            depth(true),
        );
        let right = keycap(
            "replay-right-total",
            "右键",
            sample.right,
            sample.key_counts.1,
            BLUE,
            short,
            depth(false),
        );
        let keys = col()
            .gap(px(if short { 5. } else { 9. }))
            .flex_shrink_0()
            .child(
                row()
                    .gap(px(6.))
                    .child(caption(I::Keyboard, "实时按键"))
                    .child(space())
                    .child(
                        strong(sample.kps.to_string(), if short { 21. } else { 25. }, MINT)
                            .id("replay-kps")
                            .test_support(),
                    )
                    .child(strong("KPS", 12., MUTED)),
            )
            .child(
                row()
                    .id("replay-keys")
                    .gap(px(9.))
                    .child(left)
                    .child(right)
                    .tooltip(|w, cx| {
                        Tooltip::new("数字是截至此刻的累计按下次数。KPS 只统计原局最近一秒。左右操作不区分鼠标和键盘。").build(w, cx)
                    })
                    .test_support(),
            );
        col()
            .w(px(width))
            .flex_shrink_0()
            .min_h_0()
            .px(px(if short { 14. } else { 18. }))
            .py(px(if short { 8. } else { 17. }))
            .gap(px(if short { 5. } else { 12. }))
            .bg(rgb(PANEL))
            .border_l_1()
            .border_color(rgb(LINE))
            .child(
                col()
                    .flex_shrink_0()
                    .gap(px(4.))
                    .child(totals)
                    .child(stats_row)
                    .child(detail),
            )
            .child(rule())
            .child(keys)
            .child(interval_card(data, sample.press_count()))
            .children(nearby::mistakes(
                track,
                self.review.mistake_count(track, position),
                window,
                cx,
            ))
            .child(rule())
            .child(self.replay_rates(data.rate_at(position), cx))
            .child(self.replay_loop(cx))
    }
}

fn keycap(
    id: &'static str,
    label: &'static str,
    held: bool,
    count: usize,
    tint: u32,
    short: bool,
    depth: f32,
) -> impl IntoElement {
    let c = rgb(tint);
    row()
        .top(px(depth))
        .h(px(if short { 37. } else { 49. }))
        .min_w_0()
        .flex_1()
        .justify_center()
        .gap(px(6.))
        .rounded(px(10.))
        .border_1()
        .border_color(c.opacity(if held { 1. } else { 0.35 }))
        .bg(c.opacity(if held { 1. } else { 0.08 }))
        .child(
            div()
                .size(px(6.))
                .rounded_full()
                .bg(rgb(if held { BG } else { tint })),
        )
        .child(strong(label, 13., if held { BG } else { tint }).flex_shrink_0())
        .child(
            strong(
                count.to_string(),
                if count > 99_999 { 13. } else { 16. },
                if held { BG } else { INK },
            )
            .id(id)
            .flex_shrink_0()
            .test_support(),
        )
}

const INTERVALS: usize = 32;

fn interval_card(data: &Arc<Replay>, end: usize) -> Div {
    let latest = data.presses()[..end].last().and_then(|p| p.interval_ms);
    let hint = "相邻两次按下的真实间隔，图中超过 250 ms 的间隔显示在顶端。点的颜色对应左右键。";
    let plot =
        div()
            .min_h_0()
            .flex_1()
            .rounded(px(8.))
            .bg(rgb(BG))
            .p(px(6.))
            .id("replay-intervals")
            .relative()
            .child(interval_plot(data.clone(), end))
            .when(end < 2, |r| {
                r.child(row().absolute().inset_0().justify_center().child(text(
                    "等待按键",
                    12.,
                    FAINT,
                )))
            })
            .tooltip(move |w, cx| Tooltip::new(hint).build(w, cx))
            .test_support();
    col()
        .min_h_0()
        .flex_1()
        .gap(px(5.))
        .child(
            row()
                .child(caption(I::ChartLine, "按键间隔"))
                .child(space())
                .child(strong(
                    latest.map_or_else(|| "—".into(), |n| format!("{n:.0} ms")),
                    13.,
                    INK,
                )),
        )
        .child(plot)
        .child(
            row()
                .child(text(
                    if end > INTERVALS {
                        format!("最近 {INTERVALS} 次 · 0–250 ms")
                    } else {
                        "0–250 ms".into()
                    },
                    11.,
                    FAINT,
                ))
                .child(space())
                .child(text(format!("累计 {end} 次"), 11., MUTED)),
        )
}

fn interval_plot(data: Arc<Replay>, end: usize) -> impl IntoElement {
    // 每帧只访问游标之前的有限窗口，长谱面和频繁跳转也不需要重扫回放。
    canvas(
        |_, _, _| (),
        move |b, _, w, _| {
            for frac in [0.25, 0.5, 0.75] {
                w.paint_quad(fill(
                    Bounds::new(
                        point(b.left(), b.top() + b.size.height * frac),
                        size(b.size.width, px(1.)),
                    ),
                    rgba(0xffffff13),
                ));
            }
            let mut stroke = PathBuilder::stroke(px(1.7));
            let mut count = 0;
            let points = || {
                data.presses()[end.saturating_sub(INTERVALS)..end]
                    .iter()
                    .rev()
                    .enumerate()
                    .filter_map(|(i, press)| {
                        let ms = press.interval_ms?;
                        let x = b.right()
                            - px(3.)
                            - (b.size.width - px(6.)) * (i as f32 / (INTERVALS - 1) as f32);
                        let y = b.bottom()
                            - px(3.)
                            - (b.size.height - px(6.)) * (ms / 250.).clamp(0., 1.);
                        Some((point(x, y), if press.left { ROSE } else { BLUE }))
                    })
            };
            for (pt, _) in points() {
                if count == 0 {
                    stroke.move_to(pt)
                } else {
                    stroke.line_to(pt)
                }
                count += 1;
            }
            if count >= 2
                && let Ok(path) = stroke.build()
            {
                w.paint_path(path, rgba(0xd4cbee99));
            }
            for (i, (pt, tint)) in points().enumerate() {
                let r = if i == 0 { px(3.) } else { px(2.) };
                w.paint_quad(quad(
                    Bounds::new(pt - point(r, r), size(r * 2., r * 2.)),
                    r,
                    rgb(tint),
                    px(0.),
                    transparent_black(),
                    BorderStyle::default(),
                ));
            }
        },
    )
    .size_full()
}

// 拖动时更新预览位置，松开鼠标才实际跳转一次，避免连续重建音频解码器。
