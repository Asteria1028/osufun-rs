//! 在加载时按原谱顺序生成落点，对照 CatchBeatmapProcessor、JuiceStream、
//! BananaShower 和 LegacyRandom。香蕉与小水滴也会推进后续 HR 位置所用的序列。
use super::{Beatmap, HitObjectKind, Result, ensure, judgement, pp};
use rosu_map::section::hit_objects::{CurveBuffers, SliderEvent, SliderEventType};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Kind {
    Fruit,
    Droplet,
    Tiny,
    Banana,
}

/// 仅用于复现游戏中固定种子 1337 的落点序列。方向每 32 次只消耗一个数。
struct Offsets {
    state: [u32; 4],
    bits: u32,
    left: u8,
    last: Option<(f64, f32)>,
    extra: usize,
}

impl Offsets {
    fn new() -> Self {
        Self {
            state: [1337, 842_502_087, 3_579_807_591, 273_326_509],
            bits: 0,
            left: 0,
            last: None,
            extra: 0,
        }
    }

    fn next(&mut self) -> u32 {
        let [x, y, z, w] = self.state;
        let t = x ^ (x << 11);
        let value = w ^ (w >> 19) ^ t ^ (t >> 8);
        self.state = [y, z, w, value];
        value
    }

    fn sample(&mut self) -> f64 {
        f64::from(self.next() & 0x7fff_ffff) / 2_147_483_648.
    }

    fn right(&mut self) -> bool {
        if self.left == 0 {
            self.bits = self.next();
            self.left = 32;
        }
        let right = self.bits & 1 != 0;
        self.bits >>= 1;
        self.left -= 1;
        right
    }

    fn fruit(&mut self, at: f64, x: f32) -> f32 {
        let mut y = x;
        if let Some((prev_at, prev)) = self.last
            && prev != 0.
        {
            let dt = (at - prev_at) as i32;
            let diff = x - prev;
            if dt <= 1000 {
                if diff == 0. {
                    let sign = if self.right() { 1. } else { -1. };
                    let d =
                        sign * (self.sample() * f64::from(dt.max(0)) / 4.).trunc().min(20.) as f32;
                    // 同位置偏移不更新基准，后续物件继续使用上一次非重复位置。
                    return if (0.0..=512.).contains(&(x + d)) {
                        x + d
                    } else {
                        x - d
                    };
                }
                if diff.abs() < (dt / 3) as f32 && x + diff > 0. && x + diff < 512. {
                    y += diff;
                }
            }
        }
        self.last = Some((at, y));
        y
    }

    // 隐藏节点也有独立的工作量上限，不能因为界面不画香蕉就无限推进随机数。
    fn reserve(&mut self, n: usize) -> Result<()> {
        ensure!(n <= pp::MAX_NODES - self.extra, "接取辅助节点过多");
        self.extra += n;
        Ok(())
    }

    fn shower(
        &mut self,
        at: f64,
        duration: f64,
        cancel: &AtomicBool,
        mut add: impl FnMut(f32, f32) -> Result<()>,
    ) -> Result<()> {
        let mut spacing = duration as f32;
        ensure!(spacing.is_finite() && spacing >= 0., "香蕉雨时长异常");
        if spacing == 0. {
            return Ok(());
        }
        while spacing > 100. {
            spacing /= 2.;
        }
        let mut t = at as i32 as f32;
        let end = (at + duration) as i32 as f32;
        while t <= end {
            self.reserve(1)?;
            if self.extra.is_multiple_of(1024) {
                ensure!(!cancel.load(Ordering::Relaxed), "已取消")
            }
            // CatchBeatmapProcessor 先抽取位置，再为旧版类型、旋转和颜色消耗三次。
            // 未启用计分时也要保持后续 HR 水果和小水滴的随机序列一致。
            let x = (self.sample() * 512.) as f32;
            for _ in 0..3 {
                self.next();
            }
            add(t, x)?;
            let next = t + spacing;
            ensure!(next > t, "香蕉雨间隔异常");
            t = next;
        }
        Ok(())
    }
}

/// 返回是否遍历并生成了整张图的所有计分节点。部分回放仍可复盘已核对的目标。
pub(super) fn walk(
    map: &Beatmap,
    hard_rock: bool,
    tiny: bool,
    bananas: bool,
    until: f32,
    cancel: &AtomicBool,
    mut add: impl FnMut(f32, f32, Kind) -> Result<()>,
) -> Result<bool> {
    let mut random = Offsets::new();
    let mut complete = true;
    let mut curves = CurveBuffers::default();
    let mut ticks = Vec::new();
    for (i, obj) in map.hit_objects.iter().enumerate() {
        ensure!(!cancel.load(Ordering::Relaxed), "已取消接取核对");
        let at = obj.start_time;
        if at as f32 > until {
            complete = false;
            break;
        }
        match &obj.kind {
            HitObjectKind::Circle(h) => {
                let x = if hard_rock {
                    random.fruit(at, h.pos.x)
                } else {
                    h.pos.x
                };
                add(at as f32, x, Kind::Fruit)?;
            }
            HitObjectKind::Slider(s) => {
                let (path, events) = judgement::catch_path(map, i, &mut curves, &mut ticks)?;
                let origin = s.pos.x.clamp(0., 512.);
                // HR 下一颗水果的基准取末控制点和起始时刻，与实际尾端和折返次数无关。
                if hard_rock {
                    let end = s
                        .path
                        .control_points()
                        .last()
                        .ok_or_else(|| anyhow::anyhow!("果汁流缺少控制点"))?;
                    random.last = Some((at, s.pos.x + end.pos.x));
                }
                let mut prev: Option<SliderEvent> = None;
                for (index, event) in events.enumerate() {
                    if index.is_multiple_of(1024) {
                        ensure!(!cancel.load(Ordering::Relaxed), "已取消接取核对");
                    }
                    if event.time as f32 > until {
                        complete = false;
                        // 重叠物件的 HR 和小水滴仍依赖当前果汁流消耗的随机数。
                        if !tiny && !hard_rock {
                            break;
                        }
                    }
                    if let Some(last) = &prev {
                        // 先分别截断两个时刻，再把间隔等分到不超过 100ms。
                        let gap = (event.time as i32).saturating_sub(last.time as i32);
                        if gap > 100 && !tiny {
                            // 没有小水滴统计，但原谱确实有小水滴，不能据零值计算满分。
                            complete = false;
                        }
                        if gap > 100 && (tiny || hard_rock) {
                            let parts = (gap as usize).div_ceil(100).next_power_of_two();
                            random.reserve(parts - 1)?;
                            for j in 1..parts {
                                if j.is_multiple_of(1024) {
                                    ensure!(!cancel.load(Ordering::Relaxed), "已取消")
                                }
                                let shift = (-20. + random.sample() * 40.).trunc() as f32;
                                if tiny {
                                    let t = j as f64 / parts as f64;
                                    let pos = last.path_progress
                                        + t * (event.path_progress - last.path_progress);
                                    let x = origin + path.position_at(pos).x;
                                    let time = last.time + t * f64::from(gap);
                                    add(time as f32, x + shift, Kind::Tiny)?;
                                }
                            }
                        }
                    }
                    let kind = match event.kind {
                        SliderEventType::LastTick => {
                            prev = Some(event);
                            continue;
                        }
                        SliderEventType::Tick => {
                            if tiny || hard_rock || bananas {
                                random.next();
                            }
                            Kind::Droplet
                        }
                        _ => Kind::Fruit,
                    };
                    let x = origin + path.position_at(event.path_progress).x;
                    add(event.time as f32, x, kind)?;
                    prev = Some(event);
                }
            }
            HitObjectKind::Spinner(h) => {
                complete &= bananas && (at + h.duration) as f32 <= until;
                if tiny || hard_rock || complete {
                    let shower = random.shower(at, h.duration, cancel, |time, x| {
                        if complete {
                            add(time, x, Kind::Banana)?;
                        }
                        Ok(())
                    });
                    if tiny || hard_rock {
                        shower?;
                    } else if shower.is_err() {
                        // 只有计分需要香蕉时，超预算只放弃计分，水果时间图仍然可用。
                        complete = false;
                    }
                }
            }
            HitObjectKind::Hold(_) if tiny || hard_rock => anyhow::bail!("无法确定长按转换的物件"),
            HitObjectKind::Hold(_) => complete = false,
        }
    }
    Ok(complete)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fmt::Write;

    #[test]
    fn shower_includes_both_endpoints_and_advances_the_shared_random_sequence() -> Result<()> {
        let mut points = Vec::new();
        let mut roll = Offsets::new();
        roll.shower(1000.75, 300., &AtomicBool::new(false), |time, x| {
            points.push((time, x));
            Ok(())
        })?;
        let expected = [65.5512, 482.8816, 164.7701, 315.2167, 145.717];
        assert_eq!(points.len(), expected.len());
        for (i, ((time, x), goal)) in points.into_iter().zip(expected).enumerate() {
            assert_eq!(time, 1000. + i as f32 * 75.);
            assert!((x - goal).abs() < 0.001);
        }
        assert!((roll.sample() * 512. - 159.17236).abs() < 0.001);
        Ok(())
    }

    #[test]
    fn hard_rock_matches_generated_lazer_map_through_streams_and_bananas() {
        // 对照本机规则集。重复同坐标超过 32 次，跨越方向缓冲区边界。
        let mut raw = "osu file format v14
[General]
Mode:2
[Metadata]
Artist:Fixture
Title:Test
Version:Trial
[Difficulty]
CircleSize:5
OverallDifficulty:5
SliderMultiplier:1
SliderTickRate:1
[TimingPoints]
0,500,4,1,0,100,1,0
[HitObjects]
63,192,500,1,0
93,192,700,1,0
123,192,800,1,0
112,192,1100,2,0,L|312:192,1,200
312,192,2100,1,0
312,192,2200,1,0
220,192,2400,1,0
256,192,2500,8,0,2950
220,192,3000,1,0
200,192,3200,1,0
200,192,3500,2,0,L|350:192,2,100
350,192,4500,1,0
2,192,5100,1,0
2,192,5200,1,0
510,192,6000,1,0
510,192,6200,1,0
"
        .to_string();
        for i in 1..=40 {
            writeln!(raw, "510,192,{},1,0", 7000 + 20 * i).unwrap();
        }
        let map = Beatmap::from_bytes(raw.as_bytes()).unwrap();
        for (tiny, bananas) in [(true, false), (false, false), (true, true)] {
            let mut xs = Vec::new();
            let mut small = Vec::new();
            let mut bonus = 0;
            walk(
                &map,
                true,
                tiny,
                bananas,
                f32::INFINITY,
                &AtomicBool::new(false),
                |at, x, kind| {
                    match kind {
                        Kind::Tiny => small.push((at, x)),
                        Kind::Banana => bonus += 1,
                        Kind::Fruit | Kind::Droplet => xs.push(x),
                    }
                    Ok(())
                },
            )
            .unwrap();
            assert_eq!(bonus, if bananas { 9 } else { 0 });
            assert_eq!(
                xs,
                [
                    63., 123., 118., 112., 212., 312., 292., 312., 220., 200., 180., 200., 300.,
                    200., 330., 2., 22., 510., 490., 510., 507., 504., 500., 492., 507., 498.,
                    501., 490., 490., 490., 496., 494., 490., 490., 490., 490., 490., 507., 503.,
                    490., 490., 490., 490., 490., 490., 499., 506., 490., 490., 490., 490., 490.,
                    490., 490., 490., 490., 490., 490., 490.
                ]
            );
            if tiny {
                assert_eq!(small.len(), 28);
                assert_eq!(small[0], (1162.5, 122.5));
                assert_eq!(small[7], (1658., 220.6));
                assert_eq!(small[14], (3562.5, 213.5));
            } else {
                assert!(small.is_empty());
            }
        }
    }

    #[test]
    fn cap_hidden_objects_and_abort_when_float_clock_stalls() {
        let cancel = AtomicBool::new(false);
        let skip = |_, _| Ok(());
        assert!(
            Offsets::new()
                .shower(100., 12_000_000., &cancel, skip)
                .is_err()
        );
        assert!(
            Offsets::new()
                .shower(12_000_000., 0.25, &cancel, skip)
                .is_err()
        );
        let mut state = Offsets::new();
        state.reserve(pp::MAX_NODES - 1).unwrap();
        assert!(state.reserve(2).is_err());
        assert!(state.reserve(1).is_ok());
        cancel.store(true, Ordering::Release);
        assert!(Offsets::new().shower(100., 90_000., &cancel, skip).is_err());
    }
}
