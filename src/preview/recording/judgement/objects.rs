//! 从按键的上升沿分配圆圈和滑条头。一条输入至多命中一个物件。
//! 松键、光标移动帧仍留给滑条和转盘，不能只用 KPS 统计的按键时刻。
use super::{
    AtomicBool, Beatmap, Chart, Event, Grade, Judgements, Mods, Ordering, Part, Point2, Replay,
    Result, Strict, ensure, slider,
};
use crate::{preview::Note, replay::Frame};

mod rotation;
mod stable;

pub(super) struct Rules {
    pub mods: Mods,
    pub classic: bool,
    pub strict: Strict,
    pub legacy_v2: bool,
    pub always_tail: bool,
    pub radius: f32,
    pub end: f32,
    pub preempt: f32,
    lock: bool,
    hittable_range: f32,
    adaptive: bool,
    spun_out: bool,
    od: f32,
    great: f32,
    ok: f32,
    meh: f32,
}

impl Rules {
    pub(super) fn windows(&self) -> [f32; 3] {
        [self.great, self.ok, self.meh]
    }

    pub(super) fn sample_rate(&self, replay: &Replay, from: f32, to: f32) -> Option<f32> {
        // AS 没有记录实际倍率。第一次估算速度时也不使用依赖采样频率的推断。
        if self.adaptive || replay.sparse_judgements {
            return None;
        }
        replay.constant_rate_between(from, to)
    }

    pub(super) fn new(map: &Beatmap, chart: &Chart, mods: Mods, replay: &Replay) -> Self {
        let find = |name: &str| replay.mods.iter().find(|m| m["acronym"] == name);
        let classic = |key: &str| {
            !replay.is_lazer
                || find("CL").is_some_and(|m| m["settings"][key].as_bool().unwrap_or(true))
        };
        let od = super::super::replay_od(replay)
            .map(|v| v as f32)
            .unwrap_or_else(|| mods.adjust(map.overall_difficulty, false));
        // ppy/osu 0f078ee5 起先向下取整再减半毫秒。此前的原生录像直接
        // 按插值窗口比较，沿用新窗口会将临界的 300 重演成 100。
        let window = |base: f64, slope: f64| {
            let width = base - f64::from(od) * slope;
            if replay.is_lazer && replay.original_hit_windows {
                width as f32
            } else {
                width.floor() as f32 - 0.5
            }
        };
        let lock = classic("classic_note_lock");
        Self {
            mods,
            classic: classic("no_slider_head_accuracy"),
            strict: if !replay.is_lazer || find("ST").is_none() || find("CL").is_some() {
                Strict::Off
            } else if replay.graded_strict_tails {
                Strict::Graded
            } else {
                Strict::Tail
            },
            legacy_v2: !replay.is_lazer && (find("SV2").is_some() || find("V2").is_some()),
            lock,
            adaptive: find("AS").is_some(),
            // OsuModClassic 会在同时使用 Autopilot 时缩小可消费按键的范围。
            // 它只影响提前点击，300/100/50 的窗口仍取决于 OD。
            hittable_range: if lock && find("AP").is_some() {
                200.
            } else {
                400.
            },
            always_tail: classic("always_play_tail_sample"),
            end: scoring_end(replay),
            preempt: mods.approach(chart.ar).trunc(),
            spun_out: find("SO").is_some(),
            // 旧版圆圈贴图留有少量边缘容差，lazer 的判定半径也会保留它。
            radius: mods.radius(chart.cs) * 1.00041,
            od,
            great: window(80., 6.),
            ok: window(140., 8.),
            meh: window(200., 10.),
        }
    }

    fn grade(&self, delta: f32) -> Grade {
        match delta.abs() {
            d if d <= self.great => Grade::Great,
            d if d <= self.ok => Grade::Ok,
            d if d <= self.meh => Grade::Meh,
            _ => Grade::Miss,
        }
    }
}

pub(in crate::preview::recording) fn scoring_end(replay: &Replay) -> f32 {
    let end = replay.last_ms;
    if !replay.is_lazer || replay.mods.iter().any(|m| m["acronym"] == "NF") {
        return end;
    }
    // 失败动画仍写入回放帧。优先用血量归零的时间，避免把动画内的物件补成 Miss。
    if let Some(&(ms, hp)) = replay.health().last() {
        return if hp == 0. && ms > 0. && ms < end {
            ms.ceil()
        } else {
            end
        };
    }
    // ppy/osu 的 FailAnimationContainer 在 2500 ms 内将频率线性降至 0。
    // 对频率积分得到约 1250 ms。先扣除原局变速，避免 DT 的采样间距
    // 被当成缺帧，也避免用最后一帧的瞬时倍率反推整个变速区间。
    let Some(tail) = replay.frames().last_chunk::<40>() else {
        return end;
    };
    let time = |i: usize| replay.real_time(f64::from(tail[i].ms));
    let first = time(0);
    let finish = time(39);
    let start = finish - 1250.;
    let middle = time(20);
    let near_end = time(30);
    let second_half = finish - middle;
    let final_span = finish - near_end;
    // DrawableRuleset 也会在按键、判定时增加录帧。一串同毫秒的判定，
    // 或由低频采样突然变为等间隔的密集输入，都不能证明播放在持续减速。
    if start >= 0.
        && first >= start
        && second_half < 24.
        && middle - first > 2. * second_half
        // 前段 10 个间隔，末段 9 个，比较平均间隔并给时间戳取整留余量。
        && near_end - middle > final_span * (10. / 9.) + 1.
        // 最末几帧可能全部取整到同一毫秒。此时再看前半段是否已经减速，
        // 并排除同毫秒换键导致的密集录帧。前 20 帧等速或后 20 帧全重复均不算。
        && (final_span > 0.
            || (time(10) - first > middle - time(10) + 1.
                && tail[30..].iter().all(|f| f.same_actions(&tail[30]))))
    {
        terminal_frame(replay, replay.map_time(start) as f32)
    } else {
        end
    }
}

/// 由减速曲线积分得到的起点有时会早一个采样。此时若下一帧没有
/// 换键却提前到达，且后面又恢复正常间隔，保留这次额外的判定录帧。
/// 不跨过新按键，也不因后续动画逐渐变慢而不断延长计分。
fn terminal_frame(replay: &Replay, estimated: f32) -> f32 {
    if replay.mode != 0 || replay.sparse_judgements || replay.is_variable() {
        return estimated;
    }
    let frames = replay.frames();
    let i = frames.partition_point(|f| f.ms < estimated);
    if i > 0 && i + 1 < frames.len() {
        let [before, at, next] = [frames[i - 1], frames[i], frames[i + 1]];
        let rate = replay.clock_rate;
        if at.forced_after(&before, rate)
            && next.same_actions(&at)
            && next.ms - at.ms + 1. >= Frame::sample_interval(rate)
        {
            return at.ms;
        }
    }
    estimated
}

pub(super) fn inside(pos: Point2, x: f32, y: f32, radius: f32) -> bool {
    let dx = pos.0 - x;
    let dy = pos.1 - y;
    dx * dx + dy * dy <= radius * radius
}

#[derive(Clone, Copy)]
pub(super) struct Action {
    pub ms: f32,
    pub grade: Grade,
    pub key: u8,
    // 自动超时在帧尾结算，子节点要到下一帧才能参与判定。
    deferred: bool,
    /// 滑条可以处理后续节点的首个录制帧。同一毫秒可能先松开、再按下。
    pub frame: usize,
}

impl Action {
    fn miss(ms: f32, frame: usize) -> Self {
        Self {
            ms,
            grade: Grade::Miss,
            key: 0,
            deferred: false,
            frame,
        }
    }
}

/// 限制异常谱面的重叠物件、超长滑条导致的重复扫描，正常谱面接近线性。
pub(super) struct Budget<'a> {
    left: usize,
    cancel: &'a AtomicBool,
}

impl Budget<'_> {
    pub fn spend(&mut self) -> Result<()> {
        ensure!(!self.cancel.load(Ordering::Relaxed), "已取消");
        ensure!(self.left > 0, "谱面或回放过于密集，无法重演判定");
        self.left -= 1;
        Ok(())
    }
}

pub(super) const MAX_EVENTS: usize = 500_000;

pub(super) fn judge(
    map: &Beatmap,
    chart: &Chart,
    replay: &Replay,
    rules: &Rules,
    result: &mut Judgements,
    cancel: &AtomicBool,
) -> Result<()> {
    let mut budget = Budget {
        left: 16_000_000,
        cancel,
    };
    let mut heads = Heads {
        first: 0,
        outside: Vec::new(),
        show_misses: !replay.mods.iter().any(|m| m["acronym"] == "RX"),
        notes: &chart.notes,
        actions: vec![None; chart.notes.len()],
        rules,
        replay,
    };
    let mut previous = 0;
    for (index, &frame) in replay.frames().iter().enumerate() {
        if frame.ms > rules.end {
            break;
        }
        budget.spend()?;
        let down = frame.buttons & !previous;
        previous = frame.buttons;
        for key in [1, 2] {
            if down & key != 0 {
                heads.press(frame, index, key, &mut budget)?;
            }
        }
        // 同一帧进入按键分发后，才在 UpdateAfterChildren 中检查自动 Miss。
        heads.expire(frame.ms);
    }
    heads.expire(rules.end);
    result.off_circle = std::mem::take(&mut heads.outside);
    let mut scratch = slider::Scratch::default();
    for (object, note) in chart.notes.iter().enumerate() {
        budget.spend()?;
        ensure!(result.events.len() < MAX_EVENTS, "回放判定数量过多");
        let pos = note.pos.flip(rules.mods);
        if note.spinner {
            if note.end <= rules.end {
                let grade = if !replay.is_lazer {
                    stable::evaluate(
                        note,
                        rules.od,
                        rules.spun_out,
                        replay,
                        &mut budget,
                        &mut result.legacy_bonus,
                    )?
                } else {
                    spinner(note, replay, rules, &mut budget)?
                };
                result.events.push(Event {
                    ms: note.end,
                    frame: replay.frames().partition_point(|f| f.ms < note.end) as u32,
                    object,
                    part: Part::Spinner,
                    result: grade,
                    sound: grade.hit(),
                    legacy_end_value: false,
                    offset_ms: None,
                    pos,
                    node: 0,
                });
            }
            continue;
        }
        let Some(action) = heads.actions[object] else {
            continue;
        };
        let slider = !note.path.is_empty();
        let hit = action.grade.hit();
        let grade = if slider && rules.classic {
            if hit { Grade::Hit } else { Grade::Drop }
        } else {
            action.grade
        };
        // 录像可能在旧版短滑条离场后，头部超时前就结束。已经发生的节点
        // 仍要计入，但不能补上尚未发生的漏头断连。
        if action.ms <= rules.end {
            result.events.push(Event {
                ms: action.ms,
                // 同一毫秒还可能有后续输入，不能仅凭时间戳相同判断是不是同一帧。
                frame: (action.frame - usize::from(action.deferred)) as u32,
                object,
                part: if slider { Part::Head } else { Part::Circle },
                result: grade,
                sound: hit,
                legacy_end_value: false,
                offset_ms: hit.then_some(action.ms - note.start),
                pos,
                node: 0,
            });
        }
        if slider {
            let overlaps = object > 0 && chart.notes[object - 1].latest_end > note.start
                || chart
                    .notes
                    .get(object + 1)
                    .is_some_and(|n| n.start < note.end);
            let input = slider::Input {
                overlaps,
                map,
                note,
                object,
                action,
                replay,
                rules,
            };
            scratch.judge(input, result, &mut budget)?;
        }
    }
    Ok(())
}

struct Heads<'a> {
    first: usize,
    outside: Vec<(u32, u32)>,
    show_misses: bool,
    notes: &'a [Note],
    actions: Vec<Option<Action>>,
    rules: &'a Rules,
    replay: &'a Replay,
}

impl Heads<'_> {
    /// 若输入帧与前一个物件的中心同毫秒，实际时刻可能仍在中心前。
    /// 当后续帧明确保留了更早圆圈的自动超时判定时，这次输入不能已经将它跳过。
    /// 此处只检查独立的超时证据，连按消歧另见 paired_press。
    fn pending_timeout(&self, index: usize, budget: &mut Budget<'_>) -> Result<bool> {
        let first = &self.notes[self.first];
        let deadline = (first.start + self.rules.meh).floor() + 1.;
        let frames = self.replay.frames();
        let ms = frames[index].ms;
        if deadline <= ms || deadline > self.rules.end {
            return Ok(false);
        }
        let Some(rate) = self.rules.sample_rate(self.replay, ms, deadline) else {
            return Ok(false);
        };
        let at = frames.partition_point(|f| f.ms < deadline);
        let Some(f) = frames.get(at) else {
            return Ok(false);
        };
        if f.ms != deadline || at <= index || !f.forced_after(&frames[at - 1], rate) {
            return Ok(false);
        }
        // 排除其间有新按键、同帧输入、重叠滑条、转盘或其它已知判定的情况。
        for pair in frames[index..=at].windows(2) {
            budget.spend()?;
            if pair[1].buttons & !pair[0].buttons != 0 {
                return Ok(false);
            }
        }
        if frames.get(at + 1).is_some_and(|next| next.ms == deadline) {
            return Ok(false);
        }
        if self.first > 0 && self.notes[self.first - 1].latest_end >= ms {
            return Ok(false);
        }
        for n in &self.notes[self.first..] {
            budget.spend()?;
            if n.start > deadline {
                break;
            }
            if n.spinner || !n.path.is_empty() {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// .osr 的时间取整可能将提前不到半毫秒的按键推到解锁边界。只有
    /// 下一次按下仍在后一物件的 Great 窗内，才考虑首击实际被前一物件挡住。
    fn paired_press(&self, index: usize, target: usize, budget: &mut Budget<'_>) -> Result<bool> {
        let frames = self.replay.frames();
        let press = frames[index];
        let note = &self.notes[target];
        let earlier = &self.notes[self.first];
        if index == 0
            || target != self.first + 1
            || !earlier.path.is_empty()
            || self.rules.grade(press.ms - note.start) != Grade::Meh
            || self.first > 0 && self.notes[self.first - 1].latest_end >= press.ms
        {
            return Ok(false);
        }

        let deadline = (press.ms + self.rules.meh).min(self.rules.end);
        let covers = |n: &Note, f: Frame| {
            !n.spinner && inside(n.pos.flip(self.rules.mods), f.x, f.y, self.rules.radius)
        };
        let before = frames[index - 1];
        let idle = before.buttons == 0 && press.buttons.count_ones() == 1;
        let Some(rate) = self.rules.sample_rate(self.replay, before.ms, deadline) else {
            return Ok(false);
        };
        let cadence = Frame::sample_interval(rate);
        let (mut handoff, mut lifted, mut returned, mut stayed) = (false, false, false, true);
        for pair in frames[index..].windows(2) {
            budget.spend()?;
            let f = pair[1];
            if f.ms > deadline || f.ms - pair[0].ms > slider::MAX_FRAME_GAP + 1. {
                break;
            }
            stayed &= covers(note, f);
            returned |= covers(earlier, f);
            if f.buttons & !pair[0].buttons != 0 {
                if self.rules.grade(f.ms - note.start) != Grade::Great || covers(earlier, f) {
                    break;
                }
                // 另一物件也能接收第二击时，通常保留原先的分配。仅在光标
                // 已经穿过两圈的重叠区，或首击同时擦着时间和空间边界时消歧。
                if let Some(third) = self
                    .notes
                    .get(target + 1)
                    .filter(|n| n.start <= f.ms + 400. && covers(n, f))
                {
                    let crossed = idle && !covers(note, f) && covers(third, press);
                    let rim = inside(
                        earlier.pos.flip(self.rules.mods),
                        press.x,
                        press.y,
                        self.rules.radius + 0.5,
                    );
                    return Ok(crossed || rim);
                }
                if !covers(note, f) {
                    break;
                }
                if !note.path.is_empty() {
                    return Ok((f.ms - note.start).abs() <= cadence);
                }
                return Ok((stayed && (idle || lifted || handoff)) || (returned && handoff));
            }
            if f.buttons != pair[0].buttons {
                // 换指时上一键可能晚于新按键松开。区分短暂双押与长按另一键。
                handoff |= before.buttons != 0
                    && f.buttons & before.buttons == 0
                    && f.ms - press.ms <= cadence;
                lifted |= press.buttons == 3 && f.buttons == 0;
            } else if f.forced_after(&pair[0], rate) || !f.same_actions(&pair[0]) {
                break;
            }
        }
        Ok(false)
    }

    fn expire(&mut self, ms: f32) {
        while let Some(n) = self.notes.get(self.first) {
            if !n.spinner && self.actions[self.first].is_none() {
                let deadline = (n.start + self.rules.meh).floor() + 1.;
                // 旧版短滑条离场时停止接收新的头部输入，但漏头断连仍按 50
                // 窗口超时处理。提前断连会改变整条滑条及紧邻物件的连击加分。
                let finished = !self.replay.is_lazer && !n.path.is_empty() && n.end.floor() <= ms;
                if !finished && deadline > ms {
                    break;
                }
                // DrawableSlider 的尾和 tick 在头之前更新。若头在本帧 Update
                // 阶段才超时，后续节点需等下一帧。由按键触发的判定则同步生效。
                let mut miss = Action::miss(deadline, 0);
                if self.replay.is_lazer && !self.replay.sparse_judgements {
                    let frames = self.replay.frames();
                    let i = frames.partition_point(|f| f.ms < deadline);
                    if let Some(f) = frames
                        .get(i)
                        .filter(|f| f.ms <= ms && f.ms - deadline <= slider::MAX_FRAME_GAP)
                    {
                        miss = Action::miss(f.ms, i + 1);
                        miss.deferred = true;
                    }
                }
                self.actions[self.first] = Some(miss);
            }
            self.first += 1;
        }
    }

    fn press(
        &mut self,
        frame: Frame,
        index: usize,
        key: u8,
        budget: &mut Budget<'_>,
    ) -> Result<()> {
        let ms = frame.ms;
        self.expire(ms.next_down());
        let mut previous: Option<f32> = None;
        // Classic 下滑条头已判定，整条滑条的输入遮挡却仍可持续到末尾。
        // 通过最大结束时间跳过已经离场的物件，避免每次按键扫完整张图。
        let begin = if self.rules.lock {
            self.notes[..self.first].partition_point(|n| n.latest_end < ms)
        } else {
            self.first
        };
        for i in begin..self.notes.len() {
            budget.spend()?;
            let note = &self.notes[i];
            if note.start > ms + self.rules.hittable_range {
                break;
            }
            if note.spinner || self.actions[i].is_some() {
                if self.rules.lock && note.end >= ms && (note.spinner || !note.path.is_empty()) {
                    if !note.spinner
                        && inside(
                            note.pos.flip(self.rules.mods),
                            frame.x,
                            frame.y,
                            self.rules.radius,
                        )
                    {
                        break;
                    }
                    previous = Some(previous.unwrap_or(note.end).min(note.end));
                }
                continue;
            }
            // 普通 lazer 允许在前一物件中心时刻过后提前击打下一物件，
            // 同时把被越过的未判定物件判为 Miss。CL 会锁到前一物件超时。
            if let Some(blocking) = previous {
                if self.rules.lock && blocking + 3. < note.start {
                    break;
                }
                if !self.rules.lock && blocking < note.start && ms < blocking {
                    break;
                }
            }
            // LegacyHitPolicy 优先保护正叠打中尚未完成的前一物件。即使两者
            // 间距在 3 ms 容差内，也不能从圆圈边缘提前打到下一层。
            let stacked = self.rules.lock && i > 0 && self.notes[i - 1].positive_stack && {
                let prior = &self.notes[i - 1];
                self.actions[i - 1].is_none() || (!prior.path.is_empty() && prior.end >= ms)
            };
            if stacked
                || !inside(
                    note.pos.flip(self.rules.mods),
                    frame.x,
                    frame.y,
                    self.rules.radius,
                )
            {
                // 仅观察本来就在响应按键的物件。该分支不会消费按键，也不创建计分事件。
                // 两个按键在同一输入帧落到同一物件时只留一个点，异常连点最多占 256 KiB。
                if self.show_misses
                    && !stacked
                    && self.outside.len() < 32_768
                    && (note.start - ms).abs() < self.rules.hittable_range.min(self.rules.preempt)
                {
                    let mark = (i as u32, index as u32);
                    if self
                        .outside
                        .last()
                        .is_none_or(|p| p.1 != mark.1 || p.0 < mark.0)
                    {
                        self.outside.push(mark);
                    }
                }
                previous = if self.rules.lock {
                    Some(previous.unwrap_or(note.end).min(note.end))
                } else {
                    Some(note.start)
                };
                continue;
            }
            if !self.rules.lock {
                if self.replay.is_lazer
                    && previous == Some(ms)
                    && note.start > ms
                    && (self.pending_timeout(index, budget)?
                        || self.paired_press(index, i, budget)?)
                {
                    break;
                }
                for j in self.first..i {
                    if !self.notes[j].spinner && self.notes[j].start < note.start {
                        self.actions[j].get_or_insert(Action::miss(ms, index));
                    }
                }
            } else if (note.start - ms).abs() >= self.rules.hittable_range {
                break;
            }
            self.actions[i] = Some(Action {
                ms,
                grade: self.rules.grade(ms - note.start),
                key,
                deferred: false,
                frame: index,
            });
            break;
        }
        Ok(())
    }
}

fn spinner(note: &Note, replay: &Replay, rules: &Rules, budget: &mut Budget<'_>) -> Result<Grade> {
    // 官方按 OD 在 90 / 150 / 225 RPM 三点插值，并向下取整需要的圈数。
    let rpm = 150. + (f64::from(rules.od) - 5.) * if rules.od < 5. { 12. } else { 15. };
    let seconds = (f64::from(note.end) - f64::from(note.start)) / 1000.;
    let required = (rpm / 60. * seconds + 0.0001).floor() as f32;
    if required <= 0. || rules.spun_out {
        return Ok(Grade::Great);
    }
    let progress = rotation::progress(note, replay, budget, |_| {})? / required;
    Ok(if progress >= 1. {
        Grade::Great
    } else if progress > 0.9 {
        Grade::Ok
    } else if progress > 0.75 {
        Grade::Meh
    } else {
        Grade::Miss
    })
}

/// 按输入记录推送每个完整圈的到达时刻，保留转盘判定使用的方向和变速规则。
pub(in crate::preview::recording) fn spinner_turns(
    note: &Note,
    replay: &Replay,
    cancel: &AtomicBool,
    on_spin: impl FnMut(f32),
) -> Result<()> {
    let mut budget = Budget {
        left: replay.frame_count(),
        cancel,
    };
    rotation::progress(note, replay, &mut budget, on_spin)?;
    Ok(())
}
