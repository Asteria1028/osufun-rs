//! 旧版标准模式 ScoreV2。计分组成见
//! [osu! 论坛的计分说明](https://osu.ppy.sh/community/forums/topics/1887515)。
//! 计分以两项独立的统计量表示，满分通过等差数列直接计算，无需生成模拟击打。
use super::super::{MAX_EVENTS, judgement};
use super::{AtomicBool, Beatmap, Event, Grade, Ordering, Part, Result, ScoreTimeline, ensure};
use rosu_map::section::hit_objects::{CurveBuffers, HitObjectKind};

/// 用整数保存十分之一分。每个连续命中序列的加权和是等差数列，
/// 在 50 万个事件的上限内，最坏情况也不会超过 u64。
fn series(first_combo: usize, count: usize, points: u64) -> u64 {
    let n = count as u64;
    n * (20 + 2 * first_combo as u64 + n + 1) / 2 * points
}

struct Maximum {
    weighted: u64,
    objects: u32,
}

impl Maximum {
    /// 从原谱独立计算满分。旧版先计头、折返和尾，再计小刻度。
    /// 滑条的整条评价与尾部共享连击，不再加一次。
    fn new(map: &Beatmap, cancel: &AtomicBool) -> Result<Option<Self>> {
        let objects = map.hit_objects.len();
        if objects == 0 || objects > MAX_EVENTS {
            return Ok(None);
        }
        let mut combo = 0;
        let mut count = objects;
        let mut weighted = 0;
        let mut scratch = CurveBuffers::default();
        for (i, note) in map.hit_objects.iter().enumerate() {
            ensure!(!cancel.load(Ordering::Relaxed), "已取消");
            if let HitObjectKind::Slider(slider) = &note.kind {
                let Ok(nested) = judgement::nested_count(map, i, &mut scratch) else {
                    return Ok(None);
                };
                count += nested + 2;
                if count > MAX_EVENTS {
                    return Ok(None);
                }
                let large = slider.span_count() as usize + 1;
                let Some(ticks) = (nested + 2).checked_sub(large) else {
                    return Ok(None);
                };
                weighted += series(combo, large, 30) + series(combo + large, ticks, 10);
                combo += nested + 2;
            } else {
                combo += 1;
            }
            weighted += (10 + combo as u64) * 300;
        }
        Ok(Some(Self {
            weighted,
            objects: objects as u32,
        }))
    }
}

/// 普通分与「分值 × 连击数」分开累计。两项均为整数，整个加权比值只做一次除法。
#[derive(Default)]
struct Play {
    combo: u32,
    base: u32,
    moment: u64,
    hits: u32,
    raw: u32,
    bonus: u32,
}

impl Play {
    fn apply(&mut self, e: &Event) {
        let points = super::value(e);
        let main = matches!(e.part, Part::Circle | Part::Slider | Part::Spinner);
        if main {
            self.hits += 1;
            self.raw += points;
        }
        self.combo = match (e.result, e.part) {
            (Grade::Miss, _) => 0,
            (Grade::Drop, Part::Tail) => self.combo,
            (Grade::Drop, _) => 0,
            (_, Part::Slider) => self.combo,
            _ => self.combo + 1,
        };
        self.base += points;
        self.moment += u64::from(points) * u64::from(self.combo);
    }

    fn score(&self, max: &Maximum, multiplier: f64) -> u32 {
        let earned = 10 * u64::from(self.base) + self.moment;
        let combo = earned as f64 / max.weighted as f64 * 700_000.;
        // 无主判定时完成度为零。使用双精度直到合并奖励和倍率，避免临界值偏离一分。
        let completed = f64::from(self.hits) / f64::from(max.objects);
        let fraction = f64::from(self.raw) / f64::from(300 * self.hits.max(1));
        let accuracy = fraction.powi(10) * completed * 300_000.;
        ((combo + accuracy + f64::from(self.bonus)) * multiplier).round_ties_even() as u32
    }
}

pub(super) fn calculate(
    map: &Beatmap,
    multiplier: f64,
    events: &[Event],
    bonus: &[(f32, u32)],
    cancel: &AtomicBool,
) -> Result<Option<ScoreTimeline>> {
    let Some(max) = Maximum::new(map, cancel)? else {
        return Ok(None);
    };
    let mut score = Play::default();
    let mut out = ScoreTimeline {
        multiplier: Some(multiplier),
        points: Vec::with_capacity(events.len() + bonus.len()),
        note: Some("按旧版 ScoreV2 计算，已核对判定、最高连击和最终分数"),
        ..Default::default()
    };
    let mut turns = bonus.iter().peekable();
    for e in events {
        ensure!(!cancel.load(Ordering::Relaxed), "已取消");
        while let Some(&(ms, points)) = turns.next_if(|p| p.0 <= e.ms) {
            ensure!(!cancel.load(Ordering::Relaxed), "已取消");
            score.bonus += match points {
                1100 => 500,
                100 => 100,
                _ => return Ok(None),
            };
            out.push(ms, score.score(&max, multiplier));
        }
        score.apply(e);
        out.push(e.ms, score.score(&max, multiplier));
    }
    Ok((score.hits <= max.objects && turns.peek().is_none()).then_some(out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::preview::Point2;

    fn event(part: Part, result: Grade) -> Event {
        Event {
            ms: 1000.,
            frame: 0,
            object: 0,
            part,
            result,
            sound: false,
            legacy_end_value: false,
            pos: Point2::default(),
            offset_ms: None,
            node: 0,
        }
    }

    #[test]
    fn weighted_parts_agree_with_a_full_combo_including_the_tail() {
        let mut play = Play::default();
        for (part, grade) in [
            (Part::Circle, Grade::Great),
            (Part::Head, Grade::Hit),
            (Part::Repeat(1), Grade::Hit),
            (Part::Tail, Grade::Hit),
            (Part::Slider, Grade::Great),
        ] {
            play.apply(&event(part, grade));
        }
        let max = Maximum {
            weighted: series(0, 1, 300) + series(1, 3, 30) + 14 * 300,
            objects: 2,
        };
        assert_eq!(play.score(&max, 1.), 1_000_000);
        play.apply(&event(Part::Slider, Grade::Miss));
        assert_eq!(play.combo, 0);
    }

    #[test]
    fn final_accuracy_keeps_double_precision_and_score_can_go_down() {
        // 第十个圈打出 100。若把 2800 / 3000 先转为 f32，
        // 求十次方后的总和会从 790268.49 变成 790268.50。
        let max = Maximum {
            weighted: 46_500,
            objects: 10,
        };
        let mut p = Play::default();
        for _ in 0..9 {
            p.apply(&event(Part::Circle, Grade::Great));
        }
        let before = p.score(&max, 1.);
        p.apply(&event(Part::Circle, Grade::Ok));
        assert_eq!(p.score(&max, 1.), 790_268);
        assert!(before > p.score(&max, 1.));
    }

    #[test]
    fn full_map_sliders_and_unplayed_objects_share_a_fixed_denominator() -> Result<()> {
        let cancel = AtomicBool::new(false);
        let raw=b"osu file format v14\n[Difficulty]\nSliderMultiplier:1\nSliderTickRate:1\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n100,50,500,1,0\n120,110,1200,2,0,L|270:110,2,150\n";
        let map = Beatmap::from_bytes(raw)?;
        let max = Maximum::new(&map, &cancel)?.unwrap();
        // 圆圈、滑条头/折返/尾、两个刻度、滑条整条。连击数最终为 6。
        assert_eq!(
            max.weighted,
            300 * 11 + 30 * (12 + 13 + 14) + 10 * (15 + 16) + 300 * 16
        );
        assert_eq!(max.objects, 2);
        let mut p = Play::default();
        p.apply(&event(Part::Circle, Grade::Great));
        assert!(p.score(&max, 1.) < 500_000);
        p.apply(&event(Part::Head, Grade::Hit));
        p.apply(&event(Part::Tick, Grade::Drop));
        assert_eq!(p.combo, 0);
        p.apply(&event(Part::Repeat(1), Grade::Hit));
        p.apply(&event(Part::Tail, Grade::Drop));
        p.apply(&event(Part::Slider, Grade::Ok));
        assert_eq!((p.hits, p.raw, p.combo), (2, 400, 1));
        cancel.store(true, Ordering::Relaxed);
        assert!(Maximum::new(&map, &cancel).is_err());
        Ok(())
    }

    #[test]
    fn spinner_bonus_uses_v2_weights_and_is_multiplied() -> Result<()> {
        let cancel = AtomicBool::new(false);
        let map = Beatmap::from_bytes(b"osu file format v14\n[HitObjects]\n256,192,0,8,0,1000\n")?;
        let e = event(Part::Spinner, Grade::Great);
        let timeline = calculate(&map, 1.2, &[e], &[(400., 100), (600., 1100)], &cancel)?.unwrap();
        assert_eq!(timeline.at(1000.), Some(1_200_720));
        assert_eq!(timeline.at(600.), Some(720));
        assert_eq!(timeline.at(599.), Some(120));
        assert_eq!(timeline.at(399.), Some(0));
        Ok(())
    }

    #[test]
    #[ignore = "ScoreV2 大量物件和回拖的内存压力检查"]
    fn local_v2_timeline() -> Result<()> {
        let flag = AtomicBool::new(false);
        let mut map = Beatmap::from_bytes(b"osu file format v14\n[HitObjects]\n120,30,500,1,0\n")?;
        let n = 100_000;
        map.hit_objects.resize(n, map.hit_objects[0].clone());
        let mut events = vec![event(Part::Circle, Grade::Great); n];
        for (i, (e, o)) in events.iter_mut().zip(&mut map.hit_objects).enumerate() {
            e.ms = 500. + i as f32 * 20.;
            e.object = i;
            o.start_time = f64::from(e.ms);
        }
        let start = std::time::Instant::now();
        for _ in 0..4 {
            let out = calculate(&map, 1., &events, &[], &flag)?.unwrap();
            assert_eq!(out.points.len(), n);
            assert_eq!(out.points.capacity(), n);
            assert_eq!(out.at(f32::MAX), Some(1_000_000));
            for i in (0..10_000).rev() {
                let t = 500. + i as f32 * 200.;
                assert!(out.at(t).unwrap() <= 1_000_000);
            }
        }
        println!(
            "4 x 100k ScoreV2 events and 10k seeks {:?}",
            start.elapsed()
        );
        Ok(())
    }
}
