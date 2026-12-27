//! 旧版 mania ScoreV1 的连击与分数。基础分和奖励计算参考 osu!mania
//! [ScoreV1 说明](https://osu.ppy.sh/wiki/en/Gameplay/Score/ScoreV1/osu%21mania)
//! 及 [mania-judge 的逐帧记录](https://github.com/zzzzv/mania-judge/blob/main/doc/osu-v1.md)。
//! 构建器只接受谱面、Mods 和操作，
//! 六档计数、最高连击及原局分数统一交给外层做独立核对。
use super::{Beatmap, Held, MISS, Replay};
use crate::replay::Frame;
use rosu_map::section::hit_objects::HitObjectKind;
use std::sync::atomic::{AtomicBool, Ordering};

use super::super::scoring::{MAX_STEPS, Point, Timeline};
const TICK: f32 = 100.;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Change {
    Tick,
    Break,
    Judge(u8),
}

struct Step {
    frame: u32,
    start: i32,
    order: u32,
    change: Change,
}

/// 标准谱使用转谱器原本会选的列数计算 Key Mods 倍率，不需要再生成一份转谱。
fn normal_columns(map: &Beatmap) -> i32 {
    let od = map.overall_difficulty.round_ties_even() as i32;
    let paths = map
        .hit_objects
        .iter()
        .filter(|h| matches!(h.kind, HitObjectKind::Slider(_) | HitObjectKind::Spinner(_)))
        .count();
    let ratio = paths as f64 / map.hit_objects.len().max(1) as f64;
    if ratio < 0.2 {
        7
    } else if ratio < 0.3 || map.circle_size.round_ties_even() >= 5. {
        6 + i32::from(od > 5)
    } else if ratio > 0.6 {
        4 + i32::from(od > 4)
    } else {
        (od + 1).clamp(4, 7)
    }
}

fn factor(map: &Beatmap, columns: usize, mods: &[serde_json::Value]) -> f64 {
    let mut factor = 1.;
    if map.mode as u8 == 0 {
        let diff = normal_columns(map) - columns as i32;
        if diff != 0 {
            factor = 0.9 - f64::from(diff.max(0)) * 0.04;
        }
    }
    for m in mods {
        if matches!(m["acronym"].as_str(), Some("EZ" | "NF" | "HT" | "DC")) {
            factor *= 0.5;
        }
    }
    factor
}

#[derive(Default)]
struct Running {
    combo: u32,
    max_combo: u32,
    earned: f64,
    bonus: i32,
}

impl Running {
    fn update(&mut self, change: Change, unit: f64) {
        if let Change::Judge(grade) = change {
            self.bonus = (self.bonus + [2, 1, -8, -24, -44, -100][grade as usize]).clamp(0, 100);
        }
        // stable 每 384 连击覆盖一次奖励状态。长按刻度只加连击，断按
        // 只重置连击，两者都会影响下一次重置奖励的时机。
        if self.combo != 0 && self.combo.is_multiple_of(384) {
            self.bonus = 100;
        }
        if let Change::Judge(grade) = change {
            let value = [320., 300., 200., 100., 50., 0.][grade as usize];
            let weight = [32., 32., 16., 8., 4., 0.][grade as usize];
            self.earned += unit * (value + weight * f64::from(self.bonus).sqrt());
        }
        if matches!(change, Change::Break | Change::Judge(MISS)) {
            self.combo = 0;
        } else {
            self.combo += 1;
            self.max_combo = self.max_combo.max(self.combo);
        }
    }
}

/// 同一毫秒可能同时录到多列变化。查找实际的上升沿或下降沿，
/// 避免把松键前已发生的最后一次刻度抹掉。
pub(super) fn edge(frames: &[Frame], ms: f32, col: usize, down: bool) -> Option<usize> {
    let i = frames.partition_point(|f| f.ms < ms);
    let f = *frames.get(i)?;
    if f.ms != ms {
        return None;
    }
    let is_down = |frame: &Frame| frame.x as u32 & (1 << col) != 0;
    if frames.get(i + 1).is_none_or(|f| f.ms != ms) {
        return (is_down(&f) == down).then_some(i);
    }
    // 同一键在同一毫秒出现两个同向边沿，区间的起止时刻无法再区分
    // 先后。放弃计分，避免重复消费第一帧。恶意堆叠也只看有限帧。
    let mut previous = i > 0 && is_down(&frames[i - 1]);
    let mut edge = None;
    for (n, frame) in frames[i..].iter().take_while(|f| f.ms == ms).enumerate() {
        if n >= 64 {
            return None;
        }
        let now = is_down(frame);
        if now == down && previous != down && edge.replace(i + n).is_some() {
            return None;
        }
        previous = now;
    }
    edge
}

pub(super) struct Builder<'a> {
    frames: &'a [Frame],
    order: Option<&'a [Vec<u32>]>,
    unit: f64,
    steps: Vec<Step>,
    cancel: &'a AtomicBool,
}

impl<'a> Builder<'a> {
    pub(super) fn new(
        map: &Beatmap,
        columns: &[Vec<Held>],
        replay: &'a Replay,
        order: Option<&'a [Vec<u32>]>,
        cancel: &'a AtomicBool,
    ) -> Option<Self> {
        let count = columns.iter().map(Vec::len).sum::<usize>();
        if count == 0
            || count > MAX_STEPS
            || (map.mode as u8 == 0 && order.is_none())
            || cancel.load(Ordering::Relaxed)
        {
            return None;
        }
        let unit = 500_000. * factor(map, columns.len(), &replay.mods) / count as f64 / 320.;
        Some(Self {
            frames: replay.frames(),
            unit,
            order,
            steps: Vec::with_capacity(count),
            cancel,
        })
    }

    fn first(&self, ms: f32) -> usize {
        self.frames.partition_point(|f| f.ms < ms)
    }

    fn add(&mut self, frame: usize, note: Held, order: u32, change: Change) -> Option<()> {
        if self.steps.len() >= MAX_STEPS
            || frame >= self.frames.len()
            || self.steps.len().is_multiple_of(1024) && self.cancel.load(Ordering::Relaxed)
        {
            return None;
        }
        self.steps.push(Step {
            frame: frame as u32,
            start: note.from as i32,
            order,
            change,
        });
        Some(())
    }

    pub(super) fn add_note(
        &mut self,
        note: Held,
        at_index: (usize, usize),
        lane: &[Held],
        used: &[Held],
        grade: u8,
        hit: &[f64; 6],
    ) -> Option<()> {
        let (column, index) = at_index;
        let order = match self.order {
            Some(keys) => *keys.get(column)?.get(index)?,
            None => column as u32,
        };
        let start = note.from;
        let end = note.to;
        let ok = hit[3].floor() as f32;
        if end == start {
            let at = match used.first() {
                Some(p) => edge(self.frames, p.from, column, true)?,
                None => self.first(start + ok),
            };
            return self.add(at, note, order, Change::Judge(grade));
        }

        let meh = hit[4].floor() as f32;
        let head = self.first(start + meh);
        let head_frame = self.frames.get(head)?;
        let carried = used.is_empty() && head_frame.x as u32 & (1 << column) != 0;
        let mut exit = self.first(end + ok);
        if used.is_empty() {
            // 上一个物件留下的按住不能当成新的按键。直到它真正松开，才有
            // 空键更新。按住区间已有序，无须遍历整段帧表寻找第一次松开。
            if carried {
                let start_idx = lane.partition_point(|p| p.to < head_frame.ms);
                let up = lane.get(start_idx)?.to;
                if up < end + ok {
                    let release = edge(self.frames, up, column, false)?;
                    if up < end - meh {
                        self.add(release, note, order, Change::Break)?;
                    } else {
                        exit = release;
                    }
                }
            } else if head_frame.ms >= end - meh {
                exit = head;
            } else {
                self.add(head, note, order, Change::Break)?;
                let later = self.frames.partition_point(|f| f.ms <= start + meh);
                if self.frames.get(later)?.ms >= end - meh {
                    exit = later;
                }
            }
            return self.add(exit, note, order, Change::Judge(grade));
        }
        if used[0].from > head_frame.ms && head_frame.ms < end - meh {
            self.add(head, note, order, Change::Break)?;
        }
        for press in used {
            let release = if press.to >= end + ok {
                self.first(end + ok)
            } else {
                edge(self.frames, press.to, column, false)?
            };
            // 以这次按下为基准，每 100 毫秒一个刻度，每帧最多推进一个。
            // 补按从新的按下时刻重新起算，不能把中间没按的部分算成连击。
            let mut tick = press.from + TICK;
            let mut at = self.first(start.max(tick));
            while at < release && self.frames.get(at)?.ms <= end {
                self.add(at, note, order, Change::Tick)?;
                tick += TICK;
                at = (at + 1).max(self.first(tick));
            }
            if press.to >= end + ok {
                exit = self.first(end + meh);
            } else if press.to >= end - meh {
                exit = release;
            } else {
                self.add(release, note, order, Change::Break)?;
                // 短长按可能在头部窗口内提前松开。第一次空键检查已经
                // 进入尾窗时即可结算，无需推迟到尾判超时。
                if press.to <= start + meh {
                    let tail = self.first(end - meh);
                    let after_head = self.frames.partition_point(|f| f.ms <= start + meh);
                    if tail <= after_head {
                        exit = tail.max(release);
                    }
                }
            }
        }
        self.add(exit, note, order, Change::Judge(grade))
    }

    pub(super) fn finish(mut self) -> Option<Timeline> {
        if self.cancel.load(Ordering::Relaxed) {
            return None;
        }
        // 同一帧的和弦保持原始生成顺序。按画面上的列号排序会改变奖励的衰减顺序。
        self.steps
            .sort_unstable_by_key(|e| (e.frame, e.start, e.order, e.change));
        let mut running = Running {
            bonus: 100,
            ..Default::default()
        };
        let mut points = Vec::<Point>::with_capacity(self.steps.len());
        for (i, e) in self.steps.into_iter().enumerate() {
            if i.is_multiple_of(1024) && self.cancel.load(Ordering::Relaxed) {
                return None;
            }
            running.update(e.change, self.unit);
            let point = Point {
                at: self.frames[e.frame as usize].ms,
                combo: running.combo,
                score: running.earned.round_ties_even() as u32,
            };
            Timeline::push(&mut points, point);
        }
        Some(Timeline::new(points, running.max_combo))
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::Inputs;
    use super::*;

    fn chart(notes: &str) -> Beatmap {
        Beatmap::from_bytes(format!(
            "osu file format v14\n[General]\nMode:3\n[Difficulty]\nCircleSize:4\nOverallDifficulty:5\n[HitObjects]\n{notes}\n"
        ).as_bytes()).unwrap()
    }

    fn play(keys: &[(f32, f32)], count: u32, combo: u32) -> Replay {
        let mut r = Replay::test_mania_frames(keys);
        r.is_lazer = false;
        r.recorded.perfect = count;
        r.score = 1_000_000;
        r.max_combo = combo;
        r
    }

    fn read(map: &Beatmap, r: &Replay) -> Inputs {
        Inputs::new(map, &[], r, &AtomicBool::new(false)).unwrap()
    }

    #[test]
    fn tick_depends_on_the_held_frame_before_same_time_release() {
        let map = chart("64,192,1000,128,0,1400:0:0:0:0:");
        for last_down in [false, true] {
            let mut frames = vec![(1000., 1.), (1100., 1.), (1200., 1.), (1300., 1.)];
            if last_down {
                frames.push((1400., 1.));
            }
            frames.extend([(1400., 0.), (1700., 0.)]);
            let combo = 4 + u32::from(last_down);
            let r = play(&frames, 1, combo);
            let data = read(&map, &r);
            assert_eq!(data.score_at(1399.), Some((3, 0)));
            assert_eq!(data.score_at(1400.), Some((combo, 1_000_000)));
            assert_eq!(data.score_at(1100.), Some((1, 0)));
            assert_eq!(data.score_at(999.), Some((0, 0)));
        }
    }

    #[test]
    fn all_three_checks_are_required_to_show_the_timeline() {
        let map = chart("64,192,1000,1,0\n192,192,1200,1,0");
        let mut r = play(
            &[
                (1000., 1.),
                (1010., 0.),
                (1200., 2.),
                (1210., 0.),
                (1600., 0.),
            ],
            2,
            2,
        );
        let first = read(&map, &r);
        assert_eq!(first.score_at(1050.), Some((1, 500_000)));
        for (score, combo, count) in [
            (999_999, 2, 2),
            (1_000_000, 1, 2),
            (1_000_000, 2, 1),
            (0, 0, 0),
        ] {
            r.score = score;
            r.max_combo = combo;
            r.recorded.perfect = count;
            let data = read(&map, &r);
            assert_eq!(data.mania_result, first.mania_result);
            assert_eq!(data.checked, count == 2);
            assert_eq!(data.score_at(1250.), None);
        }
        r.mods = vec![serde_json::json!({"acronym":"V2"})];
        assert!(read(&map, &r).mania_result.is_none());
    }

    #[test]
    fn previous_key_held_until_tail_cannot_be_a_new_head() {
        let map = chart("64,192,700,1,0\n64,192,1000,128,0,1400:0:0:0:0:");
        let mut r = play(
            &[
                (700., 1.),
                (1000., 1.),
                (1140., 1.),
                (1280., 0.),
                (1590., 0.),
            ],
            1,
            1,
        );
        r.recorded.miss = 1;
        r.score = 500_000;
        let data = read(&map, &r);
        assert_eq!(data.score_at(1279.), Some((1, 500_000)));
        assert_eq!(data.score_at(1280.), Some((0, 500_000)));
        assert_eq!(data.score_at(1590.), Some((0, 500_000)));
    }

    #[test]
    fn same_frame_respects_original_order_and_384_combo_resets_bonus() {
        let map = chart("64,192,1000,1,0\n192,192,1000,1,0");
        let r = play(&[(1000., 3.), (1040., 0.), (1500., 0.)], 2, 2);
        let note = Held {
            from: 1000.,
            to: 1000.,
        };
        let cancel = AtomicBool::new(false);
        let mut b = Builder::new(&map, &[vec![note], vec![note]], &r, None, &cancel).unwrap();
        let i = b.first(1000.);
        b.add(i, note, 1, Change::Judge(MISS)).unwrap();
        b.add(i, note, 0, Change::Judge(0)).unwrap();
        let timeline = b.finish().unwrap();
        assert_eq!(timeline.points.len(), 1);
        assert_eq!(timeline.max_combo, 1);
        assert_eq!(timeline.at(1000.), (0, 500_000));
        let mut running = Running {
            bonus: 10,
            combo: 383,
            ..Default::default()
        };
        running.update(Change::Tick, 1.);
        assert_eq!((running.combo, running.bonus), (384, 10));
        running.update(Change::Judge(2), 1.);
        assert_eq!(
            (running.combo, running.bonus, running.earned),
            (385, 100, 360.)
        );
    }

    #[test]
    fn ambiguous_edges_and_excessive_work_disable_scoring() {
        let map = chart("64,192,1000,1,0");
        let r = play(
            &[
                (1000., 1.),
                (1000., 0.),
                (1000., 1.),
                (1050., 0.),
                (1500., 0.),
            ],
            1,
            1,
        );
        let note = Held {
            from: 1000.,
            to: 1000.,
        };
        let cancel = AtomicBool::new(false);
        let mut b = Builder::new(&map, &[vec![note]], &r, None, &cancel).unwrap();
        assert_eq!(edge(b.frames, 1000., 0, true), None);
        assert_eq!(edge(b.frames, 1000., 0, false), Some(b.first(1000.) + 1));
        b.steps.resize_with(MAX_STEPS, || Step {
            frame: 0,
            start: 0,
            order: 0,
            change: Change::Tick,
        });
        assert!(b.add(1, note, 1, Change::Tick).is_none());
        cancel.store(true, Ordering::Relaxed);
        assert!(b.finish().is_none());
        assert!(Builder::new(&map, &[vec![note]], &r, None, &cancel).is_none());
    }

    #[test]
    #[ignore = "大量长按与回拖，测量计分内存占用"]
    fn local_mania_timeline() {
        use std::fmt::Write;
        let mut notes = String::new();
        let mut frames = Vec::new();
        const COUNT: u32 = 16_000;
        for i in 0..COUNT / 4 {
            let at = 500 + i * 600;
            for x in [64, 192, 320, 448] {
                writeln!(&mut notes, "{x},192,{at},128,0,{}:0:0:0:0:", at + 420).unwrap();
            }
            for j in 0..5 {
                frames.push(((at + j * 100) as f32, 15.));
            }
            frames.push(((at + 420) as f32, 0.));
        }
        frames.push((frames.last().unwrap().0 + 500., 0.));
        let map = chart(&notes);
        let r = play(&frames, COUNT, COUNT * 5);
        drop((notes, frames));
        let now = std::time::Instant::now();
        for _ in 0..4 {
            let data = read(&map, &r);
            let history = data.timeline.as_ref().unwrap();
            assert_eq!(history.at(r.last_ms), (COUNT * 5, 1_000_000));
            assert_eq!(history.points.len(), (COUNT * 5 / 4) as usize);
            assert!(history.points.capacity() <= history.points.len() * 2);
            for step in (0..10_000).rev() {
                let t = step as f32 * 240.;
                let (combo, score) = history.at(t);
                assert!(combo <= COUNT * 5 && score <= 1_000_000);
            }
        }
        println!(
            "mania 4 x 16k holds, 80k changes, 10k seeks, elapsed {:?}",
            now.elapsed()
        );
    }
}
