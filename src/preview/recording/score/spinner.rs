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
        let od = config(replay, "DA")
            .and_then(|s| s["overall_difficulty"].as_f64())
            .map(|od| od.clamp(0., 11.))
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
                for i in 1..=count as u32 {
                    let at = note.start + (duration * f64::from(i) / count) as f32;
                    if at > end {
                        break;
                    }
                    let index = frames.partition_point(|f| f.ms < at);
                    if let Some(frame) = frames.get(index) {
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
