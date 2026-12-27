//! 第二道检查在完成解析后、模式转换与难度计算前执行。
//! 很短的谱面文本也可以描述巨量刻度。只看物件起点和总数无法估计展开后的大小。
use anyhow::{Result, ensure};
use rosu_map::section::{
    general::GameMode,
    hit_objects::{BorrowedCurve, CurveBuffers},
    timing_points::TimingPoint,
};
use rosu_pp::{
    Beatmap,
    model::hit_object::{HitObjectKind, Slider},
};

const DAY: f64 = 86_400_000.;

pub(crate) struct SliderTiming {
    pub duration: f64,
    pub beat: f64,
    ticks: f64,
}

/// 展开预算与变速分析必须用同一条滑速计算路径。长度是全部折返的游戏内毫秒数。
pub(crate) fn slider_timing(
    map: &Beatmap,
    target: GameMode,
    start: f64,
    slider: &Slider,
    scratch: &mut CurveBuffers,
) -> SliderTiming {
    let spans = slider.span_count();
    // 没有长度字段的旧谱才需要实际量曲线，其余情况下不生成轨迹。
    let distance = slider.expected_dist.unwrap_or_else(|| {
        BorrowedCurve::new(map.mode, &slider.control_points, None, scratch).dist()
    });
    let i = map.timing_points.partition_point(|p| p.time <= start);
    let beat = map
        .timing_points
        .get(i.saturating_sub(1))
        .map_or(TimingPoint::DEFAULT_BEAT_LEN, |p| p.beat_len);
    let i = map.difficulty_points.partition_point(|p| p.time <= start);
    let point = map.difficulty_points[..i].last();
    let speed = point.map_or(1., |p| p.slider_velocity);
    let adjust = f64::from(((100. / speed) as f32).clamp(10., 10_000.)) / 100.;
    let per_beat = 100. * map.slider_multiplier / adjust;
    let length = distance / per_beat * beat * spans as f64;
    // 接水果即使在关闭普通滑条刻度的绿线上也会生成水滴。
    let ticks = if target == GameMode::Osu && point.is_some_and(|p| !p.generate_ticks) {
        0.
    } else {
        let legacy = if map.version < 8 { speed } else { 1. };
        (distance * map.slider_tick_rate * legacy / per_beat).ceil()
    };
    SliderTiming {
        duration: length,
        beat,
        ticks,
    }
}

pub(crate) fn check_calculation(map: &Beatmap, target: GameMode) -> Result<()> {
    map.check_suspicion()
        .map_err(|_| anyhow::anyhow!("谱面数据异常，已停止计算"))?;
    check(map, target, 250_000, false)
}

pub(crate) fn check_replay(map: &Beatmap, target: GameMode, limit: usize) -> bool {
    check(map, target, limit, true).is_ok()
}

fn check(map: &Beatmap, target: GameMode, limit: usize, replay: bool) -> Result<()> {
    let convert = map.mode != target;
    let mut cost = map.hit_objects.len() as f64;
    let mut moves = 0usize;
    let mut scratch = CurveBuffers::default();
    let first = map.hit_objects.first().map_or(0., |o| o.start_time);
    for (index, object) in map.hit_objects.iter().enumerate() {
        let start = object.start_time;
        let duration = match &object.kind {
            HitObjectKind::Slider(slider) => {
                let spans = slider.span_count();
                if replay {
                    // 渐进估算和输入对照额外保留物件数据，允许使用更小的预算。
                    ensure!(slider.control_points.len() <= 4096, "滑条控制点过多");
                    cost += slider.control_points.len() as f64;
                }
                if convert && target == GameMode::Taiko {
                    // 转太鼓的短滑条会在原物件列表中反复插入鼓点，计入尾部搬移。
                    moves += map.hit_objects.len() - index;
                    ensure!(moves <= 16_000_000, "转谱需要移动的物件过多");
                }
                let SliderTiming {
                    duration: length,
                    ticks,
                    ..
                } = slider_timing(map, target, start, slider, &mut scratch);
                cost += (1. + ticks) * spans as f64;
                if target == GameMode::Catch {
                    // 果汁流在两个节点间反复二分，直到间隔不大于 100 ms。
                    cost += (length / 50.).ceil();
                }
                length
            }
            HitObjectKind::Spinner(s) => {
                if target == GameMode::Catch {
                    cost += (s.duration / 50.).ceil();
                }
                s.duration
            }
            HitObjectKind::Hold(h) => h.duration,
            HitObjectKind::Circle => 0.,
        };
        ensure!(
            (-DAY..=DAY).contains(&start)
                && (0.0..=DAY).contains(&duration)
                && start + duration - first <= DAY,
            "谱面物件时长异常"
        );
        ensure!((0.0..=limit as f64).contains(&cost), "谱面展开后的物件过多");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    fn slider(beat: f64, spans: usize, length: usize) -> Beatmap {
        let text = format!(
            "osu file format v14\n[Difficulty]\nSliderMultiplier:1\nSliderTickRate:4\n[TimingPoints]\n0,{beat},4,1,0,100,1,0\n[HitObjects]\n90,50,100,1,0\n100,50,500,2,0,L|200:50,{spans},{length}\n"
        );
        let map: Beatmap = super::super::decode(text.as_bytes(), &AtomicBool::new(false)).unwrap();
        assert_eq!(map.hit_objects.len(), 2);
        map
    }

    #[test]
    fn early_failure_does_not_skip_unplayed_ticks_or_the_last_end_time() {
        let map = slider(6., 1000, 8000);
        assert!(check_calculation(&map, GameMode::Osu).is_err());
        let long = slider(60_000., 2, 80_000);
        assert!(check_calculation(&long, GameMode::Osu).is_err());
        let normal = slider(500., 6, 400);
        for mode in [
            GameMode::Osu,
            GameMode::Taiko,
            GameMode::Catch,
            GameMode::Mania,
        ] {
            check_calculation(&normal, mode).unwrap();
        }
    }

    #[test]
    fn conversion_checks_the_destination_before_creating_droplets() {
        let map = slider(60000., 50, 500);
        assert!(check_calculation(&map, GameMode::Osu).is_ok());
        assert!(check_calculation(&map, GameMode::Catch).is_err());
    }
}
