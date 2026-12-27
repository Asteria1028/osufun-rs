//! rosu-pp 的一次难度计算只接受一个固定倍率。将这次分析专用的谱面
//! 换成实际经过的时间，再按 1× 计算。它不参与判定、计分、星级或 PP。
use super::{Beatmap, Replay, Result, ensure};
#[cfg(test)]
mod tests;
use rosu_map::section::hit_objects::CurveBuffers;
use rosu_pp::model::{control_point::TimingPoint, hit_object::HitObjectKind};
use std::sync::atomic::{AtomicBool, Ordering};

pub(super) fn project(map: &mut Beatmap, replay: &Replay, cancel: &AtomicBool) -> Result<()> {
    let mut scratch = CurveBuffers::default();
    let mut timings = Vec::<TimingPoint>::new();
    let real = |ms| replay.real_time(ms);

    // 只为滑条的起点建立临时红线。速度和刻度密度仍由原绿线决定。
    // 一条滑条内可能跨过多档变速，以整条实际时长作为平均值，让头尾都对齐。
    for (i, obj) in map.hit_objects.iter().enumerate() {
        if i.is_multiple_of(512) {
            ensure!(!cancel.load(Ordering::Relaxed), "已取消");
        }
        let HitObjectKind::Slider(slider) = &obj.kind else {
            continue;
        };
        let at = obj.start_time;
        let timing = crate::beatmap::slider_timing(map, map.mode, at, slider, &mut scratch);
        let time = real(at);
        let len = timing.duration;
        let scale = if len > 0. {
            (real(at + len) - time) / len
        } else {
            f64::from(replay.rate_at(at as f32)).recip()
        };
        let beat_len = timing.beat * scale;
        // 不让计算器静默截掉超出范围的速度。冲突的同刻滑条也无法用单条红线表示。
        ensure!(
            time.is_finite() && (6.0..=60_000.).contains(&beat_len),
            "滑条变速超出分析范围"
        );
        if let Some(prev) = timings.last()
            && prev.time == time
        {
            ensure!((prev.beat_len - beat_len).abs() < 1e-6, "同刻滑条变速冲突");
        } else {
            timings.push(TimingPoint::new(time, beat_len));
        }
    }
    map.timing_points = timings;
    for object in &mut map.hit_objects {
        let start = object.start_time;
        object.start_time = real(start);
        let duration = match &mut object.kind {
            HitObjectKind::Spinner(s) => &mut s.duration,
            HitObjectKind::Hold(h) => &mut h.duration,
            _ => continue,
        };
        *duration = real(start + *duration) - object.start_time;
    }
    for point in &mut map.difficulty_points {
        point.time = real(point.time);
    }
    for point in &mut map.effect_points {
        point.time = real(point.time);
    }
    for br in &mut map.breaks {
        br.start_time = real(br.start_time);
        br.end_time = real(br.end_time);
    }
    ensure!(!cancel.load(Ordering::Relaxed), "已取消");
    Ok(())
}
