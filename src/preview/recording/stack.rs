//! 回放需要还原叠打位置，不能把原始谱面里坐标相同的物件全部画在同一点。
//! 规则参照 ppy/osu 的 OsuBeatmapProcessor 和 OsuHitObject.StackOffset。
//! 只在加载时计算一次。操作帧不参与变换。
use super::{AtomicBool, Layout, Ordering, Result, ensure};
use crate::preview::{Chart, Note, Point2};

fn overlaps(a: Point2, b: Point2) -> bool {
    let dx = a.0 - b.0;
    let dy = a.1 - b.1;
    dx * dx + dy * dy < 9.
}

fn tail(note: &Note) -> Point2 {
    if note.spans % 2 == 0 {
        note.pos
    } else {
        note.path.last().copied().unwrap_or(note.pos)
    }
}

pub(super) fn apply(
    chart: &mut Chart,
    layout: &Layout,
    version: i32,
    leniency: f32,
    cancel: &AtomicBool,
) -> Result<()> {
    let notes = &chart.notes;
    let threshold = layout.mods.approach(chart.ar).trunc() * leniency;
    let mut levels = vec![0i32; notes.len()];
    // 同一毫秒塞入大量物件的异常谱面会让邻域查找退化成全量两两比较。
    let mut checks = 0usize;
    let mut check = || -> Result<()> {
        checks += 1;
        ensure!(checks <= 16_000_000, "谱面物件过于密集，无法还原叠打位置");
        ensure!(!cancel.load(Ordering::Relaxed), "已取消");
        Ok(())
    };
    if version >= 6 {
        // 从后往前连接重叠的物件。滑条末尾的圆圈向右下方错开。
        for end in (1..notes.len()).rev() {
            if notes[end].spinner || levels[end] != 0 {
                continue;
            }
            let circle = notes[end].path.is_empty();
            let mut anchor = end;
            for prev in (0..end).rev() {
                check()?;
                let note = &notes[prev];
                if note.spinner {
                    continue;
                }
                let dt = if circle {
                    notes[anchor].start.trunc() - note.end.trunc()
                } else {
                    notes[anchor].start - note.start
                };
                if dt > threshold {
                    break;
                }
                let pos = notes[anchor].pos;
                if circle && !note.path.is_empty() && overlaps(pos, tail(note)) {
                    let shift = levels[anchor] - levels[prev] + 1;
                    for i in prev + 1..=end {
                        check()?;
                        if overlaps(notes[i].pos, tail(note)) {
                            levels[i] -= shift;
                        }
                    }
                    break;
                }
                if overlaps(pos, if circle { note.pos } else { tail(note) }) {
                    levels[prev] = levels[anchor] + 1;
                    anchor = prev;
                }
            }
        }
    } else {
        // 旧格式从前向后叠放，使用滑条路径尾端，不随折返次数改变。
        for (i, note) in notes.iter().enumerate() {
            if levels[i] != 0 && note.path.is_empty() {
                continue;
            }
            let mut time = note.end;
            let mut below = 0;
            for j in i + 1..notes.len() {
                check()?;
                let next = &notes[j];
                if next.start - time > threshold {
                    break;
                }
                if overlaps(note.pos, next.pos) {
                    levels[i] += 1;
                } else if note.path.last().is_some_and(|&end| overlaps(end, next.pos)) {
                    below += 1;
                    levels[j] -= below;
                } else {
                    continue;
                }
                time = next.start;
            }
        }
    }
    for (note, level) in chart.notes.iter_mut().zip(levels) {
        note.positive_stack = level > 0;
        if level == 0 && !layout.vertical {
            continue;
        }
        check()?;
        // 画布还要应用 HR 与水平镜像，所以预先抵消偏移的方向变化。
        note.reflected_y = layout.vertical;
        let delta = -0.1 * layout.mods.radius(chart.cs) * 1.00041 * level as f32;
        for pt in std::iter::once(&mut note.pos).chain(note.path.iter_mut()) {
            if layout.vertical {
                pt.1 = 384. - pt.1;
            }
            pt.0 += if layout.mods.mirror { -delta } else { delta };
            pt.1 += if layout.mods.hard { -delta } else { delta };
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::preview::Mods;
    #[test]
    fn circles_stack_in_screen_space_and_slider_tails_stack_down() {
        let cancel = AtomicBool::new(false);
        let mut map="osu file format v14\n[Difficulty]\nCircleSize:5\nApproachRate:5\nSliderMultiplier:1\n[TimingPoints]\n0,500,4,2,0,100,1,0\n[HitObjects]\n100,100,1000,1,0\n100,100,1100,1,0\n100,100,1200,1,0\n100,100,3000,2,0,L|300:100,1,200\n300,100,4050,1,0\n".parse().unwrap();
        let mut chart = Chart::new(&mut map, None, &cancel).unwrap();
        let mods = Mods {
            hard: true,
            ..Default::default()
        };
        let layout = Layout {
            mods,
            vertical: false,
            label: "HR".into(),
            warning: None,
        };
        apply(&mut chart, &layout, 14, 0.7, &cancel).unwrap();
        assert!(chart.notes[0].positive_stack && chart.notes[1].positive_stack);
        assert!(!chart.notes[2].positive_stack && !chart.notes[4].positive_stack);
        let visible = |i: usize| chart.notes[i].pos.flip(mods);
        assert!(visible(0).0 < visible(1).0 && visible(1).0 < visible(2).0);
        assert!(visible(0).1 < visible(1).1 && visible(1).1 < visible(2).1);
        assert_eq!(visible(2), Point2(100., 284.));
        assert!(visible(4).0 > 300. && visible(4).1 > 284.);
    }
}
