//! 两局共用的时间图画布。轨迹和按住区间的采样跟随各自的录像，横轴按本局时钟换算。
use super::*;
use crate::replay::Frame;

pub(super) fn tone(mode: u8, i: usize, n: usize) -> u32 {
    match mode {
        0 if i == 0 => ROSE,
        0 => BLUE,
        1 if matches!(i, 0 | 3) => BLUE,
        1 => ROSE,
        2 => MINT,
        _ => [BLUE, ROSE, LILAC, MINT, GOLD][i.min(n - 1 - i) % 5],
    }
}

pub(super) fn lane_height(input: &Inputs) -> f32 {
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
pub(super) fn position(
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

pub(super) fn max_gap(input: &Inputs, data: &Replay) -> f32 {
    if input.input_only {
        250. * data.clock_rate
    } else {
        f32::INFINITY
    }
}

pub(super) fn intervals(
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
                        let z = if target.missed { CORAL } else { MINT };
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
                                rgb(CORAL).opacity(0.19)
                            } else {
                                rgb(INK).opacity(0.04)
                            },
                            px(if missed { 2. } else { 1. }),
                            if missed {
                                rgb(CORAL).opacity(0.97)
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
                            w.paint_quad(fill(mark, rgb(CORAL)));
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
