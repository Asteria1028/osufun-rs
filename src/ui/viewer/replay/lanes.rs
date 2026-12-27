//! 操作回放使用独立的横向时间图。彩条是原局真实按住区间，中央白线为当前时刻。
use super::*;
mod dual;
use crate::preview::recording::lanes::Inputs;
use crate::replay::Frame;

fn tone(mode: u8, i: usize, n: usize) -> u32 {
    match mode {
        0 if i == 0 => ACCENT,
        0 => MINT,
        1 if matches!(i, 0 | 3) => BLUE,
        1 => ACCENT,
        2 => MINT,
        _ => [BLUE, ACCENT, LILAC, MINT, GOLD][i.min(n - 1 - i) % 5],
    }
}

fn lane_height(input: &Inputs) -> f32 {
    match input.mode {
        0 => 0.16,
        2 => 0.19,
        _ => 1. / input.lanes.len().max(1) as f32,
    }
}

fn valid_position(f: &Frame, standard: bool) -> bool {
    (0. ..=512.).contains(&f.x) && (!standard || (0. ..=384.).contains(&f.y))
}

fn can_join(frames: &[Frame], from: usize, to: usize, standard: bool) -> bool {
    frames.get(from..to).is_some_and(|between| {
        between.len() <= 16 && between.iter().all(|f| valid_position(f, standard))
    })
}

// 只在两条有效录帧间插值。场外坐标、录制空档与首尾之外都没有可展示的位置。
fn position(
    frames: &[Frame],
    end: usize,
    ms: f32,
    standard: bool,
    max_gap: f32,
) -> Option<(f32, f32)> {
    let a = frames.get(end.checked_sub(1)?)?;
    if !valid_position(a, standard) {
        return None;
    }
    if ms == a.ms {
        return Some((a.x, a.y));
    }
    let b = frames.get(end)?;
    if !valid_position(b, standard) || b.ms - a.ms > max_gap {
        return None;
    }
    let t = (ms - a.ms) / (b.ms - a.ms);
    Some((a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t))
}

fn max_gap(input: &Inputs, data: &Replay) -> f32 {
    if input.input_only {
        250. * data.clock_rate
    } else {
        f32::INFINITY
    }
}

fn intervals(
    input: Arc<Inputs>,
    data: Arc<Replay>,
    at: f32,
    held: u32,
    axis: Option<Arc<Replay>>,
) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |b, _, w, _| {
            // 只替换绘图横轴。两局各自的 KPS、输入和计分仍按原局速率计算。
            let clock = axis.as_deref().unwrap_or(&data);
            let start = clock.advance(at, -2000.);
            let end = clock.advance(at, 2000.);
            let now = clock.real_ms(at);
            let x = |ms: f32| {
                b.left() + b.size.width * ((clock.real_ms(ms) - now + 2000.) / 4000.).clamp(0., 1.)
            };
            let height = b.size.height * lane_height(&input);
            for i in 0..=16 {
                let left = b.left() + b.size.width * (i as f32 / 16.);
                w.paint_quad(fill(
                    Bounds::new(point(left, b.top()), size(px(1.), b.size.height)),
                    rgb(if i % 4 == 0 { RAISED } else { CARD }),
                ));
            }
            if input.mode == 1 {
                // 只绘制交叠的区间，刻度再密也不会展开为大量绘制命令。
                for s in input.drums.visible(start, end).iter().take(96) {
                    let from = x(s.start);
                    let width = (x(s.end) - from).max(px(1.));
                    let color = if s.swell() { LILAC } else { GOLD };
                    w.paint_quad(fill(
                        Bounds::new(point(from, b.top()), size(width, b.size.height)),
                        rgb(color).opacity(0.105),
                    ));
                    w.paint_quad(fill(
                        Bounds::new(point(from, b.top()), size(width, px(3.))),
                        rgb(color).opacity(0.85),
                    ));
                }
            }
            if matches!(input.mode, 0 | 2) {
                let standard = input.mode == 0;
                let top = b.top() + height * input.lanes.len() as f32 + px(10.);
                let h = (b.bottom() - top - px(5.)).max(px(1.));
                let mut traces = [
                    Some(PathBuilder::stroke(px(2.))),
                    standard.then(|| PathBuilder::stroke(px(2.))),
                ];
                let all = data.frames();
                let first = all.partition_point(|f| f.ms < start).saturating_sub(1);
                let last = (all.partition_point(|f| f.ms <= end) + 1).min(all.len());
                let frames = &all[first..last];
                let gap = max_gap(&input, &data);
                let mut previous = 0;
                let mut connected = false;
                // 两轴共用 257 个时刻和一次查找。两个采样点间夹着无效位置时也要断线，
                // 极密集的输入只检查固定数量，避免逐帧遍历整局。
                for i in 0..=256 {
                    let fraction = i as f32 / 256.;
                    let t = clock.advance(at, (fraction - 0.5) * 4000.);
                    let index = frames.partition_point(|f| f.ms <= t);
                    connected = connected && can_join(frames, previous, index, standard);
                    previous = index;
                    let Some((horizontal, vertical)) = position(frames, index, t, standard, gap)
                    else {
                        connected = false;
                        continue;
                    };
                    for (path, unit) in traces.iter_mut().zip([horizontal / 512., vertical / 384.])
                    {
                        let Some(path) = path else { continue };
                        let p = point(b.left() + b.size.width * fraction, top + h * unit);
                        if connected {
                            path.line_to(p)
                        } else {
                            path.move_to(p)
                        }
                    }
                    connected = true;
                }
                for (path, ink) in traces.into_iter().zip([BLUE, GOLD]) {
                    if let Some(path) = path.and_then(|p| p.build().ok()) {
                        w.paint_path(path, rgb(ink));
                    }
                }
                if input.mode == 2 && !input.input_only {
                    // 只标记核对过的香蕉。限制每帧绘制量，避免重叠的香蕉雨拖慢回放。
                    for &(at, pos) in input
                        .bananas_between(start, end)
                        .unwrap_or_default()
                        .iter()
                        .take(256)
                    {
                        let dot = Bounds::new(
                            point(x(at) - px(3.), top + h * (pos / 512.) - px(3.)),
                            size(px(6.), px(6.)),
                        );
                        w.paint_quad(quad(
                            dot,
                            px(3.),
                            rgb(GOLD),
                            px(1.),
                            rgb(BG),
                            BorderStyle::default(),
                        ));
                    }
                    let first = input.targets.partition_point(|n| n.at < start);
                    for target in input.targets[first..]
                        .iter()
                        .take_while(|n| n.at <= end)
                        .take(512)
                    {
                        let r = px(if target.droplet { 3. } else { 5. });
                        let z = if target.missed { ACCENT } else { MINT };
                        let dot = Bounds::new(
                            point(x(target.at) - r, top + h * (target.x / 512.) - r),
                            size(r * 2., r * 2.),
                        );
                        w.paint_quad(quad(
                            dot,
                            r,
                            rgb(z),
                            px(1.),
                            rgb(BG),
                            BorderStyle::default(),
                        ));
                    }
                }
            }
            for (i, lane) in input.lanes.iter().enumerate() {
                let top = b.top() + height * i as f32;
                let ink = tone(input.mode, i, input.lanes.len());
                let active = held & (1 << i) != 0;
                w.paint_quad(fill(
                    Bounds::new(
                        point(b.left(), top),
                        size(b.size.width, (height - px(2.)).max(px(1.))),
                    ),
                    rgb(ink).opacity(if active { 0.135 } else { 0.04 }),
                ));
                if let Some(reference) = input.reference.as_ref().filter(|_| !input.input_only) {
                    let expected = &reference.columns[i];
                    let index = expected.partition_point(|s| s.to < start);
                    for note in expected[index..]
                        .iter()
                        .take_while(|s| s.from <= end)
                        .take(256)
                    {
                        let left = x(note.from);
                        let missed = input.missed_at(i, note.from);
                        let span = (x(note.to) - left).max(px(if missed { 4. } else { 2. }));
                        let rect = Bounds::new(
                            point(left, top + height * 0.12),
                            size(span, height * 0.76),
                        );
                        w.paint_quad(quad(
                            rect,
                            px(2.),
                            if missed {
                                rgb(ACCENT).opacity(0.19)
                            } else {
                                rgb(INK).opacity(0.04)
                            },
                            px(if missed { 2. } else { 1. }),
                            if missed {
                                rgb(ACCENT).opacity(0.97)
                            } else {
                                rgb(INK).opacity(0.47)
                            },
                            BorderStyle::default(),
                        ));
                        if note.to > note.from
                            && input.missed_at(i, note.to)
                            && (start..=end).contains(&note.to)
                        {
                            let mark = Bounds::new(
                                point(x(note.to) - px(2.), top + height * 0.09),
                                size(px(4.), height * 0.82),
                            );
                            w.paint_quad(fill(mark, rgb(ACCENT)));
                        }
                    }
                }
                // 恶意稠密输入仅限绘制数，统计仍然使用完整索引。
                for hit in lane.visible(start, end).iter().take(256) {
                    let left = x(hit.from);
                    let width = (x(hit.to) - left).max(px(1.5));
                    let area =
                        Bounds::new(point(left, top + height * 0.23), size(width, height * 0.54));
                    w.paint_quad(quad(
                        area,
                        px(3.),
                        rgb(ink).opacity(if hit.from <= at && hit.to > at {
                            1.
                        } else {
                            0.67
                        }),
                        px(0.),
                        transparent_black(),
                        BorderStyle::default(),
                    ));
                }
            }
            // 只查询屏幕里能看到的断按或临界击打，长谱回拖也无需逐条扫描。
            let marks = if !input.borders.is_empty() {
                &*input.borders
            } else {
                input.early_releases()
            };
            let first = marks.partition_point(|item| item.0 < start);
            for &(when, column) in marks[first..]
                .iter()
                .take_while(|item| item.0 <= end)
                .take(256)
            {
                let top = b.top() + height * f32::from(column);
                let left = x(when);
                w.paint_quad(fill(
                    Bounds::new(
                        point(left - px(1.5), top + height * 0.08),
                        size(px(3.), height * 0.84),
                    ),
                    rgb(GOLD),
                ));
                w.paint_quad(fill(
                    Bounds::new(
                        point(left - px(4.), top + height * 0.08),
                        size(px(8.), px(3.)),
                    ),
                    rgb(GOLD),
                ));
            }
            if let Some(until) = input.end_marker().filter(|&t| t <= end) {
                let left = x(until);
                w.paint_quad(fill(
                    Bounds::new(
                        point(left, b.top()),
                        size((b.right() - left).max(px(0.)), b.size.height),
                    ),
                    rgb(BG).opacity(0.52),
                ));
                if until >= start {
                    w.paint_quad(fill(
                        Bounds::new(point(left - px(1.), b.top()), size(px(2.), b.size.height)),
                        rgb(MINT),
                    ));
                }
            }
            w.paint_quad(fill(
                Bounds::new(
                    point(b.center().x - px(1.), b.top()),
                    size(px(2.), b.size.height),
                ),
                rgb(if input.end_marker() == Some(at) {
                    MINT
                } else {
                    INK
                }),
            ));
        },
    )
    .size_full()
}

fn summary(
    input: &Inputs,
    r: &Replay,
    short: bool,
    through: bool,
    ms: f32,
    cx: &mut Context<Playback>,
) -> Div {
    let verified = input.checked && !input.input_only;
    let partial = if through && verified {
        input.progress(ms)
    } else {
        None
    };
    let current = partial.is_some();
    let s = &r.recorded;
    let catch = crate::preview::recording::lanes::catch_statistics(r);
    let only_bonus = input.mode == 1 && verified && input.reference.is_none();
    let drum_bonus = if current {
        input.drums.through(ms)
    } else if r.is_lazer && (s.small_bonus != 0 || s.large_bonus != 0) {
        Some((s.small_bonus, s.large_bonus))
    } else {
        None
    };
    let [perfect, great, good, ok, meh, miss] = partial.map_or(
        [s.perfect, s.great, s.good, s.ok, s.meh, s.miss],
        |(counts, _)| counts,
    );
    let mut catch_marks;
    let marks: &[(&str, u32, u32)] = match input.mode {
        0 => &[
            ("300", great, BLUE),
            ("100", ok, MINT),
            ("50", meh, GOLD),
            ("Miss", miss, ACCENT),
        ],
        1 if only_bonus && let Some((ticks, large)) = drum_bonus => {
            &[("连打点", ticks, GOLD), ("大加分", large, LILAC)]
        }
        1 if let Some((ticks, large)) = drum_bonus => &[
            ("300", great, BLUE),
            ("150", ok, MINT),
            ("Miss", miss, ACCENT),
            ("连打点", ticks, GOLD),
            ("大加分", large, LILAC),
        ],
        1 => &[
            ("300", great, BLUE),
            ("150", ok, MINT),
            ("Miss", miss, ACCENT),
        ],
        2 => {
            let (fruits, droplets, tiny, missed, tiny_missed) = if current {
                (great, ok, meh, miss, good)
            } else {
                (
                    catch.fruits,
                    catch.droplets,
                    catch.tiny,
                    catch.missed,
                    catch.tiny_missed,
                )
            };
            catch_marks = [
                ("水果", fruits, BLUE),
                ("水滴", droplets, MINT),
                ("漏接", missed, ACCENT),
                ("小水滴", tiny, GOLD),
                ("小水滴漏接", tiny_missed, MUTED),
                ("", 0, GOLD),
            ];
            let mut len = if !current || input.tiny_verified() {
                5
            } else {
                3
            };
            // 原局可直接读总数。「截至此处」只使用能核对的落点，缺失时不显示零。
            let bananas = if current {
                input
                    .bananas_between(f32::NEG_INFINITY, ms)
                    .map(|v| v.len() as u32)
            } else {
                (r.is_lazer && r.has_statistics && s.large_bonus > 0).then_some(s.large_bonus)
            };
            if let Some(n) = bananas {
                catch_marks[len] = ("香蕉", n, GOLD);
                len += 1;
            }
            &catch_marks[..len]
        }
        _ => &[
            ("MAX", perfect, LILAC),
            ("300", great, BLUE),
            ("200", good, MINT),
            ("100", ok, GOLD),
            ("50", meh, 0xff9a6e),
            ("Miss", miss, ACCENT),
        ],
    };
    let live_score = input.score_at(ms);
    let verified_combo = input.verified_combo(ms);
    let hint = match input.mode {
        3 if r.is_lazer && live_score.is_some() => {
            "分数与连击按操作帧更新。长按头尾分别判定，中途断按会清空连击。"
        }
        3 if live_score.is_some() => {
            "按谱面时刻统计判定。分数与连击按操作帧更新，长按刻度会加连击。"
        }
        1 if only_bonus => "这局只有连打或转盘。按击打时刻分别累计连打点和大加分。",
        1 if live_score.is_some() => {
            "分数和连击按击打时刻更新。双手强击、连打和转盘奖励只加分，不增加连击。"
        }
        1 if verified_combo.is_some() => {
            "当前连击已与原局最高连击核对。奖励分数无法确认，可切回原局结算查看总分。"
        }
        1 => "按鼓点时刻统计。奖励不计入判定总数，能核对时另列连打点和大加分。",
        2 if live_score.is_some() => {
            "水果和水滴影响连击。小水滴计入准确率，香蕉只加分，漏接这两种都不会断连。"
        }
        2 if verified_combo.is_some() => {
            "当前连击已核对。只计入水果和水滴，原局总分请切回结算查看。"
        }
        2 if input.tiny_verified() => "按接取时刻统计水果、水滴和小水滴。小水滴漏接不计入 Miss。",
        2 => "只统计当前时刻之前的水果与水滴，含漏接。小水滴仅显示在原局结算中。",
        _ => "按谱面时刻统计。长按只有一个判定时在尾部计入，分开判定时分别计入头尾。",
    };
    let title = row()
        .h(px(23.))
        .justify_between()
        .child(if current && input.partial {
            caption(I::ChartLine, "已游玩部分")
        } else if current {
            caption(I::ChartLine, "截至此处")
        } else {
            caption(I::Trophy, "原局结算")
        })
        .when_some(
            partial.and_then(|(counts, _)| input.accuracy(counts)),
            |row, acc| {
                row.child(
                    strong(format!("{:.2}%", acc * 100.), 13., MINT)
                        .id("input-accuracy")
                        .tooltip(|w, cx| {
                            Tooltip::new("按已到达的物件判定计算的累计准确率").build(w, cx)
                        })
                        .test_support(),
                )
            },
        )
        .when(verified, |row| {
            row.child(
                button("input-progress")
                    .h(px(23.))
                    .px(px(8.))
                    .bg(rgb(CARD))
                    .child(text(
                        if current {
                            "查看原局"
                        } else {
                            "截至此处"
                        },
                        12.,
                        ACCENT,
                    ))
                    .tooltip(move |w, cx| {
                        Tooltip::new(if current {
                            "切回已保存的整局成绩"
                        } else {
                            hint
                        })
                        .build(w, cx)
                    })
                    .on_click(cx.listener(|s, _, w, cx| {
                        w.focus(&s.focus, cx);
                        s.input_progress = !s.input_progress;
                        cx.notify();
                    }))
                    .test_support(),
            )
        });
    let size = if short { 17. } else { 20. };
    let score = row().justify_between();
    let score = match partial {
        Some((counts, total))
            if total > 0
                && let Some((combo, points)) = live_score =>
        {
            score
                .child(strong(format!("{points} 分"), size, INK))
                .child(strong(format!("{combo}×"), 15., MINT))
                .child(
                    text(
                        format!("{} / {total}", counts.iter().sum::<u32>()),
                        12.,
                        MUTED,
                    )
                    .min_w_0()
                    .truncate(),
                )
        }
        Some((counts, total)) if let Some(combo) = verified_combo => score
            .child(strong(format!("{combo}×"), size, MINT))
            .child(text("当前连击", 12., MUTED))
            .child(
                text(
                    format!("{} / {total}", counts.iter().sum::<u32>()),
                    12.,
                    INK,
                )
                .min_w_0()
                .truncate(),
            ),
        Some(_) if only_bonus && let Some((ticks, large)) = drum_bonus => score
            .child(strong(
                format!(
                    "{} / {}",
                    ticks + large,
                    s.small_bonus.saturating_add(s.large_bonus)
                ),
                size,
                INK,
            ))
            .child(text("累计奖励", 12., MINT)),
        Some((counts, total)) => score
            .child(strong(
                format!("{} / {total}", counts.iter().sum::<u32>()),
                size,
                INK,
            ))
            .child(text(
                if input.mode == 2 && !input.tiny_verified() {
                    "水果与水滴"
                } else {
                    "累计判定"
                },
                12.,
                MINT,
            )),
        None => score
            .child(strong(format!("{} 分", r.score), size, INK))
            .child(strong(format!("{}×", r.max_combo), 16., MINT)),
    };
    let mut content = col().flex_shrink_0().gap(px(6.)).child(title).child(score);
    for chunk in marks.chunks(if input.mode == 0 { 2 } else { 3 }) {
        content = content.child(row().gap(px(5.)).children(chunk.iter().map(
            |&(title, value, color)| {
                col()
                    .flex_1()
                    .min_w_0()
                    .bg(rgb(CARD))
                    .rounded(px(7.))
                    .px(px(8.))
                    .py(px(5.))
                    .child(text(title, 11., color))
                    .child(strong(value.to_string(), 14., INK))
            },
        )))
    }
    content
}

impl Playback {
    pub(super) fn input_view(
        &self,
        t: &ReplayTrack,
        width: f32,
        short: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let input = t.lanes.as_ref().unwrap();
        let data = &t.data;
        let map_clock = input.map_clock();
        let ms = self.scrub.unwrap_or(self.player.position());
        let focus = self.focus.clone();
        let owner = self.owner.clone();
        let view = if input.input_only {
            "仅查看操作"
        } else {
            "操作回放"
        };
        let header = row()
            .flex_shrink_0()
            .gap(px(10.))
            .px(px(13.))
            .h(px(if short { 54. } else { 64. }))
            .child(
                action("replay-back", I::ArrowLeft, "返回", false)
                    .on_click(move |_, w, cx| {
                        w.focus(&focus, cx);
                        let _ = owner.update(cx, |s, cx| {
                            s.close_preview(cx);
                            cx.notify()
                        });
                    })
                    .test_support(),
            )
            .child(strong(format!("{}  ·  {view}", input.title()), 15., ACCENT).flex_shrink_0())
            .child(divider())
            .child(
                col()
                    .min_w_0()
                    .flex_1()
                    .child(strong(t.title.clone(), 15., INK).truncate())
                    .when(!input.input_only, |c| {
                        c.child(
                            text(format!("{}  ·  [{}]", t.artist, t.version), 12., MUTED)
                                .truncate(),
                        )
                    }),
            )
            .child(
                text(t.mods_label.clone(), 12., BLUE)
                    .max_w(px(116.))
                    .truncate(),
            )
            .child(
                strong(data.player.clone(), 13., INK)
                    .max_w(px(155.))
                    .truncate(),
            )
            .when(t.clip_key.is_some(), |r| r.child(self.compare_button(cx)))
            .when(input.input_only, |r| {
                let owner = self.owner.clone();
                let focus = self.focus.clone();
                r.child(
                    button("input-map")
                        .px(px(10.))
                        .bg(rgb(SOFT))
                        .child(icon(I::FolderOpen, 15., ACCENT))
                        .child(strong("补原谱", 13., ACCENT))
                        .tooltip(|w, cx| {
                            Tooltip::new("选择游玩时的原始 .osz 或 .osu 文件").build(w, cx)
                        })
                        .on_click(move |_, w, cx| {
                            w.focus(&focus, cx);
                            let _ = owner.update(cx, |s, cx| s.pick_replay(true, cx));
                        })
                        .test_support(),
                )
            });
        let pane = if self.comparison.is_some() {
            (width * 0.28).clamp(324., 386.)
        } else {
            (width * 0.25).clamp(284., 352.)
        };
        if let Some(pair) = self.comparison.as_ref().and_then(|c| c.lanes()) {
            let info = self.dual_stage(t, pair, ms, short);
            let side = if self.clips_open() {
                motion::enter("input-clips", self.clips_panel(pane, cx), 8., 0).into_any_element()
            } else {
                motion::enter(
                    "input-comparison",
                    self.comparison_panel(t, pane, short, ms, cx),
                    8.,
                    0,
                )
                .into_any_element()
            };
            return self.input_layout(header, info, side, short, ms, cx);
        }
        let second = data.advance(ms, -1000.);
        let mut counts = [0usize; crate::replay::MAX_COLUMNS];
        let (mut held, mut count, mut now) = (0u32, 0, 0);
        for (i, lane) in input.lanes.iter().enumerate() {
            let (on, n, s) = lane.at(ms, second);
            held |= u32::from(on) << i;
            counts[i] = n;
            count += n;
            now += s;
        }
        let down = held.count_ones();
        let cursor = if matches!(input.mode, 0 | 2) {
            let frames = data.frames();
            let index = frames.partition_point(|f| f.ms <= ms);
            position(frames, index, ms, input.mode == 0, max_gap(input, data))
        } else {
            None
        };
        let compact = short && input.lanes.len() > 12;
        let steps = counts[..input.lanes.len()]
            .iter()
            .enumerate()
            .map(|(i, n)| {
                let on = held & (1 << i) != 0;
                let c = tone(input.mode, i, input.lanes.len());
                row()
                    .flex_1()
                    .min_h_0()
                    .gap(px(if compact { 2. } else { 4. }))
                    .rounded(px(6.))
                    .px(px(if compact { 4. } else { 6. }))
                    .bg(rgb(c).opacity(if on { 0.92 } else { 0.08 }))
                    .child(strong(
                        input.name(i),
                        if compact { 11. } else { 12. },
                        if on { BG } else { c },
                    ))
                    .child(space())
                    .child(
                        text(
                            n.to_string(),
                            if compact { 10. } else { 11. },
                            if on { BG } else { MUTED },
                        )
                        .truncate(),
                    )
            });
        let mut labels = col().w(px(85.)).gap(px(2.)).flex_shrink_0().children(steps);
        if input.mode == 0 {
            let axis = |label: &'static str, value: Option<f32>, max: u16, ink| {
                let value = value.map_or_else(|| "—".to_owned(), |v| format!("{v:.0}"));
                row()
                    .gap(px(4.))
                    .child(div().rounded_full().size(px(6.)).bg(rgb(ink)))
                    .child(strong(label, 12., ink))
                    .child(text(format!("{value}/{max}"), 11., MUTED))
            };
            labels = labels.child(
                col()
                    .flex_shrink_0()
                    .h(relative(1. - 2. * lane_height(input)))
                    .py(px(6.))
                    .justify_between()
                    .child(text("左 / 上", 11., FAINT))
                    .child(
                        col()
                            .gap(px(5.))
                            .child(axis("X", cursor.map(|p| p.0), 512, BLUE))
                            .child(axis("Y", cursor.map(|p| p.1), 384, GOLD)),
                    )
                    .child(text("右 / 下", 11., FAINT)),
            );
        } else if input.mode == 2 {
            labels = labels.child(
                col()
                    .flex_grow(1.)
                    .flex_shrink_0()
                    .h(relative(1. - lane_height(input)))
                    .justify_between()
                    .child(text("左侧", 12., BLUE))
                    .child(text("位置", 12., FAINT))
                    .child(text("右侧", 12., BLUE)),
            );
        }
        let section = input.drums.at(ms);
        let (edge_label, edge_tip) = if input.mode == 3 {
            (
                "临界松键",
                "暂停并查看下一次临界松键。录像只保留整数毫秒，取整可能改变长按尾判。",
            )
        } else {
            (
                "临界击打",
                "暂停并查看下一次接近判定边界的击打。毫秒取整可能改变这一拍的判定。",
            )
        };
        let info = col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .p(px(14.))
            .gap(px(10.))
            .child(
                row()
                    .gap(px(8.))
                    .child(strong(
                        match input.mode {
                            0 => "按键与光标",
                            1 if section.is_some_and(|s| s.swell()) => "转盘",
                            1 if section.is_some() => "连打",
                            2 => "移动与冲刺",
                            _ => "按键时间图",
                        },
                        16.,
                        INK,
                    ))
                    .when(input.estimated_rate,|r|r.child(text("AS 倍速估算",12.,GOLD).flex_shrink_0()))
                    .when_some(input.next_banana(ms), |r, at| r.child(
                        button("input-banana")
                            .h(px(22.)).px(px(7.)).bg(rgb(CARD))
                            .child(icon(I::Crosshair, 13., GOLD))
                            .child(text("下一颗香蕉",12.,GOLD))
                            .tooltip(|w,cx| Tooltip::new("暂停并定位下一颗接住的香蕉。金点只计入奖励分。").build(w,cx))
                            .on_click(cx.listener(move |s,_,w,cx|{
                                w.focus(&s.focus,cx);
                                s.inspect_ms(at,cx);
                            })).test_support()
                    ))
                    .when_some(input.next_border(ms), |r, at| r.child(
                        button("input-border")
                            .h(px(22.)).px(px(7.)).bg(rgb(CARD))
                            .child(icon(I::Crosshair, 13., GOLD))
                            .child(text(format!("{edge_label} {}",input.borders.len()),12.,GOLD))
                            .tooltip(move |w,cx| Tooltip::new(edge_tip).build(w,cx))
                            .on_click(cx.listener(move |s,_,w,cx|{
                                w.focus(&s.focus,cx);
                                s.inspect_ms(at,cx);
                            })).test_support()
                    ))
                    .when_some(input.next_release(ms),|r,at|r.child(
                        button("input-early-release")
                            .h(px(22.)).px(px(7.)).bg(rgb(CARD))
                            .child(text(format!("断按 {}",input.early_releases().len()),12.,GOLD))
                            .tooltip(|w,cx| Tooltip::new("定位下一次长按中途松键。黄色短线表示首次断按，不额外计 Miss。").build(w,cx))
                            .on_click(cx.listener(move |s,_,w,cx|{
                                w.focus(&s.focus,cx);
                                s.player.seek(at);
                                cx.notify();
                            })).test_support()))
                    .when_some(input.end_marker(),|r,end|r.child(
                        button("input-play-end")
                            .h(px(22.)).px(px(7.)).bg(rgb(CARD))
                            .child(text(format!("计分至 {}",timestamp(end)),12.,MINT))
                            .tooltip(|w,cx| Tooltip::new("定位到计分结束处。绿色竖线之后仍可查看原始操作。").build(w,cx))
                            .on_click(cx.listener(move |s,_,w,cx|{
                                w.focus(&s.focus,cx);
                                s.player.seek(end);
                                cx.notify();
                            })).test_support()))
                    .child(space())
                    .child(strong(
                        if input.mode == 2 {
                            cursor.map_or_else(|| "X —".into(), |(x, _)| format!("X {x:.0}"))
                        } else if map_clock {
                            "谱面时间".into()
                        } else {
                            format!("{now} KPS")
                        },
                        14.,
                        MINT,
                    ))
                    .child(
                        text(
                            if input.mode == 2 {
                                format!(
                                    "冲刺 {count}/{}  ·  {}",
                                    input.total,
                                    if down > 0 {
                                        "冲刺中"
                                    } else {
                                        "普通移动"
                                    }
                                )
                            } else if let Some(s) = section {
                                let presses = input
                                    .lanes
                                    .iter()
                                    .map(|lane| lane.presses_between(s.start, ms))
                                    .sum::<usize>();
                                format!("区间已按 {presses} 次  ·  按住 {down}")
                            } else if map_clock {
                                format!("已按 {count}/{}  ·  按住 {down}", input.total)
                            } else {
                                format!(
                                    "峰值 {}  ·  已按 {count}/{}  ·  按住 {down}",
                                    input.peak, input.total
                                )
                            },
                            12.,
                            MUTED,
                        )
                        .truncate(),
                    ),
            )
            .child(
                row()
                    .flex_1()
                    .min_h_0()
                    .items_stretch()
                    .gap(px(6.))
                    .child(labels)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .rounded(px(8.))
                            .id("input-history")
                            .child(intervals(input.clone(), data.clone(), ms, held, None))
                            .test_support(),
                    ),
            )
            .child(
                row()
                    .pl(px(91.))
                    .justify_between()
                    .child(text(
                        if map_clock { "−2000 ms" } else { "−2 秒" },
                        12.,
                        FAINT,
                    ))
                    .child(strong(timestamp(ms), 12., INK))
                    .child(text(
                        if map_clock { "+2000 ms" } else { "+2 秒" },
                        12.,
                        FAINT,
                    )),
            );
        let note = if input.input_only {
            let mut note = String::from(match input.mode {
                0 => "彩条表示按住，曲线显示光标位置。",
                1 => "彩条表示鼓面和鼓边的按住时段。",
                2 => "蓝线是移动路径，彩条表示冲刺。",
                _ => "彩条只显示录像里按过的键。",
            });
            if map_clock {
                note.push_str("\n原局变速未知，按谱面时间回放。");
            } else {
                note.push_str("\n补原谱后可对照谱面回看。");
            }
            note
        } else if map_clock {
            "原局变速未知，按谱面时间回放。仅展示原始操作和结算。".into()
        } else if input.mode == 2 && input.checked {
            let mut info = String::from("绿点表示接住的水果和水滴。");
            if input
                .bananas_between(f32::NEG_INFINITY, f32::INFINITY)
                .is_some_and(|v| !v.is_empty())
            {
                info.push_str("\n金点表示接住的香蕉，只加分，不影响连击和准确率。");
            }
            if !input.missed.is_empty() {
                info.push_str("\n粉点为推算的 Miss，J / K 跳转。");
            }
            info
        } else if input.mode == 1 && input.checked && input.reference.is_none() {
            "连打点与大加分已核对。\n黄色是连打，紫色是转盘。".into()
        } else if input.checked {
            let mut info = format!(
                "{}{}吻合  ·  整局按下偏差 {}",
                if input.converted { "转谱" } else { "原谱" },
                if input.mode == 1 { "三档" } else { "六档" },
                input.mean.map_or("—".into(), |v| format!("{v:+.1} ms"))
            );
            if input.mode == 1 {
                if input.drums.has_sections() {
                    info.push_str("\n白线是鼓点，黄色连打，紫色转盘。");
                } else {
                    info.push_str("\n白线标记可用的左右鼓键。");
                }
            }
            if let Some(pct) = input.reference.as_ref().and_then(|r| r.coverage) {
                info.push_str(&format!("\n整局长按覆盖率 {pct:.1}%"));
            }
            if !input.missed.is_empty() {
                info.push_str("\n粉色标记为推算的 Miss，J / K 跳转。");
            }
            info
        } else if input.mode == 3 && !input.borders.is_empty() {
            "黄色短线标出临界松键。判定数与原局不同，暂不显示过程分数和准确率。".into()
        } else if let Some(r) = &input.reference
            && let Some(coverage) = r.coverage
        {
            format!(
                "白框为原谱，彩条为操作。{} 个完整长按的按住覆盖率为 {coverage:.1}%，仅用于对照时长。",
                r.holds
            )
        } else if input.mode == 1 && !input.borders.is_empty() {
            "白线为原谱鼓点，黄色短线标出临界击打。\n判定数与原局不同，暂不显示过程分数和准确率。"
                .into()
        } else if input.mode == 1 && input.drums.has_sections() {
            "黄色是连打，紫色是转盘。区间内统计实际按键，未核对逐点判定。".into()
        } else if input.mode == 2 {
            "蓝线表示移动路径，彩条表示冲刺。当前只展示原始操作和结算。".into()
        } else if input.converted {
            "转谱记录 · 仅展示保存的操作和结算，未重建转谱判定。".into()
        } else {
            "横轴为原局时间。仅展示保存的操作和结算，未核对逐物件判定。".into()
        };
        let side = if self.clips_open() {
            motion::enter("input-clips", self.clips_panel(pane, cx), 8., 0).into_any_element()
        } else if self.comparison.is_some() {
            motion::enter(
                "input-comparison",
                self.comparison_panel(t, pane, short, ms, cx),
                8.,
                0,
            )
            .into_any_element()
        } else {
            col()
                .w(px(pane))
                .flex_shrink_0()
                .min_h_0()
                .bg(rgb(PANEL))
                .gap(px(if short { 8. } else { 15. }))
                .p(px(if short { 12. } else { 16. }))
                .child(summary(input, data, short, self.input_progress, ms, cx))
                .when_some(
                    input
                        .verified_combo(ms)
                        .filter(|_| !input.checked && !input.borders.is_empty()),
                    |side, combo| {
                        side.child(
                            row()
                                .id("input-current-combo")
                                .justify_between()
                                .child(text("当前连击", 12., MUTED))
                                .child(strong(format!("{combo}×"), 15., MINT))
                                .test_support(),
                        )
                    },
                )
                .child(text(note, 12., if input.checked { MINT } else { MUTED }))
                .when_some(
                    input
                        .reference
                        .as_ref()
                        .filter(|_| !input.input_only)
                        .and_then(|r| r.largest),
                    |r, (lane, at, gap)| {
                        r.child(
                            button("longest-gap")
                                .h(px(29.))
                                .bg(rgb(CARD))
                                .px(px(8.))
                                .child(icon(I::Repeat, 13., ACCENT))
                                .child(text(
                                    format!("K{} 最多未按 {:.0} ms", lane + 1, gap),
                                    12.,
                                    INK,
                                ))
                                .tooltip(|w, cx| {
                                    Tooltip::new(
                                        "回看该长按的起始位置。此数值为整个长按未按住的总时长。",
                                    )
                                    .build(w, cx)
                                })
                                .on_click(cx.listener(move |s, _, w, cx| {
                                    w.focus(&s.focus, cx);
                                    s.player.review_at(at);
                                    cx.notify()
                                }))
                                .test_support(),
                        )
                    },
                )
                .child(space())
                .child(self.replay_rates(data.rate_at(ms), cx))
                .child(self.replay_loop(cx))
                .into_any_element()
        };
        self.input_layout(header, info, side, short, ms, cx)
    }

    fn input_layout(
        &self,
        header: Div,
        info: Div,
        side: AnyElement,
        short: bool,
        ms: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .child(header)
            .child(rule())
            .child(
                row()
                    .flex_1()
                    .min_h_0()
                    .items_stretch()
                    .child(info)
                    .child(side),
            )
            .child(self.replay_controls(short, ms, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::{Frame, can_join, position};

    #[test]
    fn input_graph_respects_missing_samples_and_repeated_timestamps() {
        let at = |ms, x, y| Frame {
            ms,
            x,
            y,
            buttons: 0,
            raw_actions: 0,
        };
        let frames = [
            at(10., 0., 0.),
            at(20., 512., 384.),
            at(23., 300., -500.),
            at(24., 200., 180.),
            at(24., 240., 160.),
            at(500., 250., 170.),
        ];
        let sample = |ms, standard| {
            let end = frames.partition_point(|f| f.ms <= ms);
            position(&frames, end, ms, standard, 250.)
        };
        assert_eq!(sample(0., true), None);
        assert_eq!(sample(15., true), Some((256., 192.)));
        assert_eq!(sample(21., true), None);
        assert_eq!(sample(24., true), Some((240., 160.)));
        assert_eq!(sample(200., true), None);
        assert_eq!(sample(501., true), None);
        // 采样时刻刚好落在无效帧两侧也不能跨接；接水果只看横坐标。
        assert!(!can_join(&frames, 2, 5, true));
        assert!(can_join(&frames, 2, 5, false));
        assert!(!can_join(&[frames[0]; 17], 0, 17, true));
    }
}
