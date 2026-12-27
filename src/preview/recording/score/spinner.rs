//! 分数只在转满一圈时加奖励。小奖、大赏的数量由轨迹独立重演，
//! .osr 的两个奖励总数只用于核对，不分摊回时间轴。
use super::{MAX_EVENTS, judgement, multiplier::config};
use crate::{
    preview::{Chart, Mods},
    replay::Replay,
};
use anyhow::{Result, ensure};
use rosu_map::Beatmap;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Default)]
pub(super) struct Bonus {
    pub points: Vec<Turn>,
    small: u32,
    large: u32,
}

#[derive(Clone, Copy)]
pub(super) struct Turn {
    pub ms: f32,
    pub object: u32,
    pub points: u32,
}

/// 只保留每次奖励的时刻。前一段是小加分，后一段是大加分，各自按时间排序。
/// 拖动和倒放时可二分定位。空谱不分配，每圈仅需一个 f32。
#[derive(Clone, PartialEq)]
pub(super) struct Awards {
    times: Box<[f32]>,
    split: usize,
}

impl Awards {
    pub fn at(&self, ms: f32) -> [u32; 2] {
        let (small, large) = self.times.split_at(self.split);
        [small, large].map(|times| times.partition_point(|&at| at <= ms) as u32)
    }

    pub fn totals(&self) -> [u32; 2] {
        [self.split as u32, (self.times.len() - self.split) as u32]
    }
}

#[derive(Clone, Copy)]
struct Limits {
    required: u32,
    total: u32,
}

impl Limits {
    fn new(od: f64, duration: f64) -> Self {
        // ppy/osu Spinner.ApplyDefaultsToSelf。达标后仍有两圈小奖，再多才算大赏。
        let clear = 150. + (od - 5.) * if od < 5. { 12. } else { 15. };
        let full = 380. + (od - 5.) * if od < 5. { 26. } else { 10. };
        let turns = |rpm: f64| (rpm / 60. * (duration / 1000.) + 0.0001) as u32;
        let required = turns(clear);
        Self {
            required,
            total: turns(full).max(required + 2),
        }
    }
}

impl Bonus {
    pub fn awards(&self) -> Awards {
        let mut times = Vec::with_capacity(self.points.len());
        times.extend(self.points.iter().filter(|t| t.points == 10).map(|t| t.ms));
        let split = times.len();
        times.extend(self.points.iter().filter(|t| t.points == 50).map(|t| t.ms));
        debug_assert_eq!(times.len(), self.points.len());
        Awards {
            times: times.into_boxed_slice(),
            split,
        }
    }

    pub fn build(
        map: &Beatmap,
        chart: &Chart,
        replay: &Replay,
        cancel: &AtomicBool,
    ) -> Result<Option<Self>> {
        let mods = Mods {
            hard: config(replay, "HR").is_some(),
            easy: config(replay, "EZ").is_some(),
            ..Default::default()
        };
        let od = super::super::replay_od(replay)
            .unwrap_or_else(|| f64::from(mods.adjust(map.overall_difficulty, false)));
        let automatic = config(replay, "SO").is_some();
        let end = judgement::scoring_end(replay);
        let mut out = Self::default();
        let mut remaining = 4_000_000usize;
        let frames = replay.frames();
        for (object, note) in chart
            .notes
            .iter()
            .enumerate()
            .take_while(|(_, n)| n.start < end)
            .filter(|(_, n)| n.spinner)
        {
            ensure!(!cancel.load(Ordering::Relaxed), "已取消");
            let duration = f64::from(note.end) - f64::from(note.start);
            if duration <= 0. {
                continue;
            }
            let limits = Limits::new(od, duration);
            let mut turns = 0;
            let mut award = |ms: f32| {
                if turns >= limits.total || ms > end || out.points.len() >= MAX_EVENTS {
                    return;
                }
                turns += 1;
                let points = if turns <= limits.required + 2 {
                    out.small += 1;
                    10
                } else {
                    out.large += 1;
                    50
                };
                out.points.push(Turn {
                    ms,
                    object: object as u32,
                    points,
                });
            };
            if automatic {
                // SO 先除 Clock.Rate，AddRotation 再乘原局的 Mods 倍率。
                // 按谱面时间取目标转速的 101%，观看时调速不能影响奖励。
                let count = f64::from(limits.required) * 1.01;
                if count as usize > remaining {
                    return Ok(None);
                }
                remaining -= count as usize;
                // SO 首次更新从上一帧开始累计 elapsed。只在起点两侧都有正常
                // 采样时计入这一帧，不能把一段缺帧的时间全部补给自动转盘。
                let first = frames.partition_point(|f| f.ms < note.start);
                let origin = first
                    .checked_sub(1)
                    .and_then(|i| frames.get(i).zip(frames.get(first)))
                    .filter(|(p, q)| {
                        q.ms - p.ms
                            <= crate::replay::Frame::sample_interval(replay.rate_at(note.start))
                                + 1.
                    })
                    .map_or(note.start, |(p, _)| p.ms);
                for i in 1..=count as u32 {
                    let offset = (duration * f64::from(i) / count) as f32;
                    let at = origin + offset;
                    if at > end {
                        break;
                    }
                    let index = frames.partition_point(|f| f.ms < at);
                    if let Some(mut frame) = frames.get(index) {
                        // 上一条普通录帧和转盘起点之间可能仍有未写入的更新。
                        // 在这段不确定范围内，优先使用按键未变的额外判定帧。
                        if let Some(next) = frames.get(index + 1)
                            && next.ms < note.end
                            && next.ms <= note.start + offset + 1.
                            && next.forced_after(frame, replay.rate_at(next.ms))
                            && !index.checked_sub(1).is_some_and(|i| {
                                frame.forced_after(&frames[i], replay.rate_at(frame.ms))
                            })
                        {
                            frame = next;
                        }
                        award(frame.ms.min(note.end));
                    }
                }
            } else {
                // 对恶意堆叠转盘限制遍历的帧数，普通谱面每帧至多被读一次。
                let first = frames.partition_point(|f| f.ms < note.start);
                let last = frames.partition_point(|f| f.ms < note.end);
                let Some(left) = remaining.checked_sub(last - first) else {
                    return Ok(None);
                };
                remaining = left;
                judgement::spinner_turns(note, replay, cancel, award)?;
            }
            if out.points.len() >= MAX_EVENTS {
                return Ok(None);
            }
        }
        out.points
            .sort_unstable_by(|a, b| a.ms.total_cmp(&b.ms).then(a.object.cmp(&b.object)));
        Ok(Some(out))
    }

    pub fn matches(&self, replay: &Replay) -> bool {
        self.small == replay.recorded.small_bonus && self.large == replay.recorded.large_bonus
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lzma_rust2::{LzmaOptions, LzmaWriter};
    use std::io::Write;

    #[test]
    fn awards_keep_coincident_turns_and_support_backward_seeks() {
        let mut bonus = Bonus::default();
        for (i, (ms, points)) in [(10., 10), (12., 50), (12., 10), (18., 50)]
            .into_iter()
            .enumerate()
        {
            bonus.points.push(Turn {
                ms,
                points,
                object: i as u32,
            });
        }
        let data = bonus.awards();
        assert_eq!(data.totals(), [2, 2]);
        assert_eq!(data.at(18.), [2, 2]);
        assert_eq!(data.at(12.), [2, 1]);
        assert_eq!(data.at(11.99), [1, 0]);
        assert_eq!(data.at(9.), [0, 0]);
        assert_eq!(data.at(12.), [2, 1]);
        assert_eq!(std::mem::size_of_val(&*data.times), 16);
    }

    #[test]
    fn award_storage_scales_with_turns_instead_of_frames() {
        let count = 100_000;
        let mut bonus = Bonus::default();
        bonus.points.extend((0..count).map(|i| Turn {
            object: i / 24,
            ms: (i * 100) as f32,
            points: if i % 4 == 3 { 50 } else { 10 },
        }));
        let start = std::time::Instant::now();
        let data = bonus.awards();
        let build = start.elapsed();
        drop(bonus);
        let bytes = std::mem::size_of_val(&*data.times);
        assert_eq!(bytes, 400_000);
        let start = std::time::Instant::now();
        for i in (1..=count).rev().step_by(5) {
            let at = ((i - 1) * 100) as f32;
            assert_eq!(data.at(at), [i - i / 4, i / 4]);
        }
        println!(
            "100k turn timestamps: {bytes} bytes, built in {build:?}, 20k backwards lookups in {:?}",
            start.elapsed()
        );
    }

    /// 构造无音频的最小回放。输入为绝对谱面毫秒、顺时针角度和原始动作位。
    fn turns(frames: &[(u32, f32, u8)], end: u32, rate: f32) -> Vec<f32> {
        let mut rows = String::new();
        let mut last = 0;
        for &(ms, degrees, actions) in frames {
            let (s, c) = degrees.to_radians().sin_cos();
            let (x, y) = (256. - s * 100., 192. + c * 100.);
            rows.push_str(&format!("{}|{x}|{y}|{actions},", ms - last));
            last = ms;
        }
        let mut encoder = LzmaWriter::new_use_header(
            Vec::new(),
            &LzmaOptions::with_preset(0),
            Some(rows.len() as u64),
        )
        .unwrap();
        encoder.write_all(rows.as_bytes()).unwrap();
        let compressed = encoder.finish().unwrap();
        let mut bytes = vec![0];
        bytes.extend(30_000_000i32.to_le_bytes());
        bytes.extend([11, 32]);
        bytes.extend([b'0'; 32]);
        // 玩家名、校验、统计、成绩头、Mods 和血量曲线均留空。
        bytes.extend([0; 2 + 12 + 4 + 2 + 1 + 4 + 1 + 8]);
        bytes.extend((compressed.len() as i32).to_le_bytes());
        bytes.extend(compressed);
        bytes.extend([0; 8]);
        let mut replay = Replay::parse(&bytes).unwrap();
        replay.clock_rate = rate;
        let text = format!("osu file format v14\n[HitObjects]\n256,192,17,8,0,{end}\n");
        let mut map = Beatmap::from_bytes(text.as_bytes()).unwrap();
        let cancel = AtomicBool::new(false);
        let chart = Chart::new(&mut map, Some(replay.last_ms), &cancel).unwrap();
        let mut result = vec![];
        judgement::spinner_turns(&chart.notes[0], &replay, &cancel, |t| result.push(t)).unwrap();
        result
    }

    #[test]
    fn release_and_end_are_exclusive_and_mod_rate_changes_rotation() {
        let mut seq = [
            (0, 0., 1),
            (17, 95., 1),
            (34, 190., 1),
            (51, 285., 1),
            (68, 380., 1),
        ];
        assert_eq!(turns(&seq, 69, 1.), vec![68.]);
        assert!(turns(&seq, 68, 1.).is_empty());
        assert_eq!(turns(&seq, 69, 1.5), vec![51.]);
        assert!(turns(&seq, 69, 0.75).is_empty());
        seq[4].2 = 0;
        assert!(turns(&seq, 69, 1.).is_empty());
    }

    #[test]
    fn dt_accepts_a_regular_twenty_five_ms_sample_before_the_first_turn() {
        // 转盘从 17 ms 开始，第一段横跨起点。152 ms 的常规帧含起点前的位移，
        // 下一次额外同键帧才是实际跨圈时刻。
        let frames =
            [2, 27, 52, 77, 102, 127, 152, 162, 187].map(|t| (t, (t - 2) as f32 * 1.65, 1));
        assert_eq!(turns(&frames, 188, 1.5), vec![162.]);
    }

    #[test]
    fn spun_out_keeps_the_judgement_frame_when_the_start_falls_between_samples() {
        let raw=b"osu file format v14\n[Difficulty]\nOverallDifficulty:5\n[HitObjects]\n256,192,500,8,0,3500\n";
        let input = crate::replay::test_modded_frames(
            &"a".repeat(32),
            "0|0|0|0,493|0|0|0,17|0|0|0,391|0|0|0,17|0|0|0,6|0|0|0,17|0|0|0,",
            r#"{"mods":[{"acronym":"SO"}]}"#,
        );
        let replay = Replay::parse(&input).unwrap();
        let flag = AtomicBool::new(false);
        let mut map = Beatmap::from_bytes(raw).unwrap();
        let chart = Chart::new(&mut map, Some(replay.last_ms), &flag).unwrap();
        let bonus = Bonus::build(&map, &chart, &replay, &flag).unwrap().unwrap();
        assert_eq!(bonus.points.len(), 1);
        assert_eq!(bonus.points[0].ms, 924.);
        let timeline = crate::preview::recording::score::ScoreTimeline::build(
            &map,
            &chart,
            &replay,
            &judgement::Judgements::default(),
            &flag,
            super::super::Base::new(&map),
        )
        .unwrap();
        assert_eq!(timeline.spinner_totals(), Some([1, 0]));
        assert_eq!(timeline.spinner_awards(923.99), Some([0, 0]));
        assert_eq!(timeline.spinner_awards(924.), Some([1, 0]));
    }

    #[test]
    fn a_later_turn_confirms_an_earlier_rounded_frame_after_regrabbing() {
        // 松键前的 16° 未记入，重新按下却带入了 8°。单看 93 ms 的普通
        // 录帧还不能确定第一次跨线。165 ms 额外录帧才提供独立证据。
        for sign in [1., -1.] {
            let frames = [
                (16, 0., 1),
                (17, 0., 1),
                (30, 90., 1),
                (43, 180., 1),
                (56, 270., 1),
                (64, 286., 0),
                (68, 294., 1),
                (81, 334., 1),
                (93, 372., 1),
                (106, 406., 1),
                (119, 486., 1),
                (132, 566., 1),
                (145, 646., 1),
                (158, 721., 1),
                (165, 731., 1),
            ]
            .map(|(ms, angle, key)| (ms, sign * angle / 0.75, key));
            assert_eq!(turns(&frames, 180, 0.75), [93., 165.]);
            assert_eq!(turns(&frames[..14], 180, 0.75), [106.]);
            let mut regular = frames;
            for f in &mut regular[8..] {
                f.0 += 1;
            }
            assert_eq!(turns(&regular, 180, 0.75), [107., 166.]);
            let mut switched = frames;
            switched[14].2 = 2;
            assert_eq!(turns(&switched, 180, 0.75), [106.]);
        }
    }

    #[test]
    fn only_a_matching_forced_result_can_correct_displacement_before_press() {
        // 第一帧按下前存在一段 40° 的位移。普通帧显示 85 ms 过线，
        // 92 ms 的同键强制帧才佐证真实第一圈。该位移不能再误算进第二圈。
        let mut seq = [
            (0, 0., 0),
            (17, 40., 1),
            (34, 120., 1),
            (51, 200., 1),
            (68, 290., 1),
            (85, 370., 1),
            (92, 410., 1),
            (109, 500., 1),
            (126, 575., 1),
            (143, 660., 1),
            (160, 740., 1),
        ];
        assert_eq!(turns(&seq, 170, 1.), vec![92.]);
        seq[6].2 = 17; // 按下烟雾键同样会强制录帧，不能当作转盘判定。
        assert_eq!(turns(&seq, 170, 1.), vec![85., 160.]);
        seq[6].2 = 1;
        seq[6].1 = 382.; // 强制录帧也可能来自别的物件，候选轨迹没有跨圈。
        assert_eq!(turns(&seq, 170, 1.), vec![85., 160.]);
    }

    #[test]
    fn crossing_centre_needs_both_direction_ambiguity_and_a_result_frame() {
        // 相邻两个采样可能表示 +165° 或 -195°。不能单凭大幅反向位移增加一圈。
        let mut seq = [
            (0, 0., 1),
            (17, -65., 1),
            (34, -117., 1),
            (51, 48., 1),
            (68, 21., 1),
            (77, -3., 1),
        ];
        assert_eq!(turns(&seq, 100, 1.), vec![77.]);
        seq[5].0 = 85;
        assert!(turns(&seq, 100, 1.).is_empty());
        seq[5] = (77, 9., 1);
        assert!(turns(&seq, 100, 1.).is_empty());
        seq[5] = (77, -3., 0);
        assert!(turns(&seq, 100, 1.).is_empty());
    }

    #[test]
    fn edge_motion_needs_a_result_frame_to_change_the_spin_count() {
        let mut trace = [
            (0, 0., 1),
            (17, 90., 1),
            (34, 155., 0),
            (51, 160., 1),
            (68, 240., 1),
            (85, 320., 1),
            (92, 370., 1),
        ];
        assert_eq!(turns(&trace, 120, 1.), vec![92.]);
        trace[6].0 = 102;
        assert!(turns(&trace, 120, 1.).is_empty());
    }

    #[test]
    fn first_sweep_through_centre_uses_direction_on_both_sides() {
        let mut trace = [
            (0, 0., 0),
            (17, -5., 1),
            (34, 174., 1),
            (51, 124., 1),
            (68, 64., 1),
            (85, 4., 1),
            (102, -45., 1),
        ];
        assert_eq!(turns(&trace, 110, 1.), vec![102.]);
        trace[3].1 = 179.;
        assert!(turns(&trace, 110, 1.).is_empty());
    }

    #[test]
    fn a_last_crossing_must_precede_the_end_and_keep_the_same_action() {
        let mut trace = [
            (0, 0., 1),
            (17, 90., 1),
            (34, 180., 1),
            (51, 270., 1),
            (68, 360., 1),
            (85, 450., 1),
            (102, 540., 1),
            (119, 630., 1),
            (136, 700., 1),
            (144, 740., 1),
        ];
        assert_eq!(turns(&trace, 144, 1.), vec![68., 143.]);
        trace[9].2 = 0;
        assert_eq!(turns(&trace, 144, 1.), vec![68.]);
        trace[9] = (144, 720., 1);
        assert_eq!(turns(&trace, 144, 1.), vec![68.]);
    }
}
