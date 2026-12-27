//! 原生双局只比较 A/B 内完整落下的相同物件。不能用两份累计准度相减，
//! 也不能按按键时刻切录像，否则同一个音符会因为一边按早、一边按晚被拆开。
use super::{Chart, Event, Grade, Judgements, Part, Replay, Totals, scoring_end};

#[derive(Default, Debug, PartialEq)]
pub(crate) struct Stats {
    pub grades: [u32; 4],
    pub accuracy: f32,
    pub lost_ticks: u32,
    pub lost_tails: u32,
    pub mean_ms: Option<f32>,
    pub ur: Option<f32>,
}

#[derive(Default, Debug, PartialEq)]
pub(crate) struct Segment {
    pub range: (f32, f32),
    pub total: u32,
    pub shared: u32,
    pub timed: u32,
    pub has_sliders: bool,
    pub cut_short: bool,
    pub different_rules: bool,
    pub verified: bool,
    pub left: Stats,
    pub right: Stats,
}

#[derive(Default)]
struct Side {
    totals: Totals,
    tails: u32,
}

impl Side {
    fn add(&mut self, event: &Event, j: &Judgements) {
        self.totals.apply(event, j.classic, j.strict, true, None);
        if event.part == Part::Tail && event.result == Grade::Drop {
            self.tails += 1;
        }
    }

    fn result(self) -> Stats {
        let totals = self.totals;
        let s = totals.state;
        Stats {
            grades: [s.great, s.ok, s.meh, s.miss],
            accuracy: s.accuracy,
            lost_ticks: totals.large_miss,
            lost_tails: self.tails,
            mean_ms: (totals.timing.count > 0).then_some(totals.timing.mean as f32),
            ur: totals.timing.ur(),
        }
    }
}

fn primary(j: &Judgements, index: usize) -> Option<&Event> {
    j.events.get((*j.objects.get(index)?)?)
}

fn offset(replay: &Replay, j: &Judgements, index: usize, start: f32) -> Option<f32> {
    let event = j.first_event(index)?;
    event.offset_ms?;
    // 只对比同一枚圆圈或滑条头，分别按两次游玩的实际时钟换算。
    let delta = replay.real_time(event.ms.into()) - replay.real_time(start.into());
    delta.is_finite().then_some(delta as f32)
}

impl Segment {
    pub(crate) fn build(
        chart: &Chart,
        (a, first): (&Replay, &Judgements),
        (b, second): (&Replay, &Judgements),
        range: (f32, f32),
    ) -> Self {
        let (start, end) = range;
        let through = scoring_end(a).min(scoring_end(b));
        let mut result = Self {
            range,
            different_rules: first.classic != second.classic || first.strict != second.strict,
            verified: first.aligned && second.aligned,
            ..Default::default()
        };
        let start_idx = chart.notes.partition_point(|n| n.start < start);
        let end_idx = chart.notes.partition_point(|n| n.start < end);
        let indices = start_idx..end_idx;
        let mut left = Side::default();
        let mut right = Side::default();
        for i in indices.clone() {
            let note = &chart.notes[i];
            if note.end > end {
                continue;
            }
            result.total += 1;
            // 通过后的空白尾帧长度也会因游玩而不同。仅当区间里确有未打到的
            // 物件时才标记提前结束，不把片尾长度差当成失败，也不补 Miss。
            if note.end > through {
                result.cut_short = true;
                continue;
            }
            let (Some(x), Some(y)) = (primary(first, i), primary(second, i)) else {
                continue;
            };
            result.shared += 1;
            result.has_sliders |= !note.path.is_empty();
            left.add(x, first);
            right.add(y, second);
            if let (Some(l), Some(r)) = (
                offset(a, first, i, note.start),
                offset(b, second, i, note.start),
            ) {
                left.totals.timing.add(l);
                right.totals.timing.add(r);
                result.timed += 1;
            }
        }
        if result.has_sliders {
            // 滑条头、折返、漏点、掉尾使用和回放相同的准度权重。按物件归属选取，
            // 即使尾判提前或叠打导致事件顺序改变，也不借用相邻物件的节点。
            for (side, j) in [(&mut left, first), (&mut right, second)] {
                for e in &j.events {
                    if !indices.contains(&e.object) || !matches!(e.result, Grade::Hit | Grade::Drop)
                    {
                        continue;
                    }
                    let note = &chart.notes[e.object];
                    if note.end <= end.min(through)
                        && primary(first, e.object).is_some()
                        && primary(second, e.object).is_some()
                    {
                        side.add(e, j);
                    }
                }
            }
        }
        result.left = left.result();
        result.right = right.result();
        result
    }
}
