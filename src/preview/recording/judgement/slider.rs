//! 滑条逐段重演。判定时间来自 rosu-map 的滑条事件，跟随位置取自已叠打的轨迹。
//! 只有进入 / 离开跟随圈的时间需要保存，播放时无需回扫输入帧。
mod evidence;
mod legacy;
mod motion;

use super::{
    Beatmap, Event, Grade, Judgements, Part, Replay, Result, ensure,
    objects::{Action, Budget, MAX_EVENTS, Rules, inside},
};
use crate::{
    preview::{Note, Point2},
    replay::Frame,
};
use rosu_map::section::hit_objects::{
    BorrowedCurve, CurveBuffers, HitObjectKind, SliderEvent, SliderEventType, SliderEventsIter,
};
use rosu_map::section::timing_points::TimingPoint;

const FOLLOW_SCALE: f32 = 2.4;
const TAIL_LENIENCY: f64 = 36.;
// FrameStabilityContainer 把跨越超过 1.2 个 60Hz 帧的推进拆分为小步。
pub(super) const MAX_FRAME_GAP: f32 = 20.;

/// 场地时钟按谱面时间补帧，录像则按真实时间限频。DT 的连续录帧通常
/// 相隔 25 ms，不能把有效的 60 Hz 记录当成丢帧。保留取整和一次更新的余量。
fn sample_gap(rate: f32) -> f32 {
    (MAX_FRAME_GAP + 1.).max(Frame::sample_interval(rate) + rate + 1.)
}

#[derive(Default)]
pub(super) struct Scratch {
    curve: CurveBuffers,
    ticks: Vec<SliderEvent>,
    held: TrackingFrames,
}

/// 一个毫秒里可能先命中尾部，然后松键。仅存时间区间会把这次命中抹掉。
/// 按原顺序记下每个录制帧的跟随状态，判完这条滑条即可复用缓冲区。
#[derive(Default)]
struct TrackingFrames {
    first: usize,
    state: Vec<bool>,
    first_loss: Option<NodeTime>,
}

/// SliderInputManager 在上一帧已松开另一键后才记下切换时刻。
/// 同一时刻再按下另一键仍不能接管，必须等游玩时钟向前走。
#[derive(Default)]
struct TrackingKeys {
    previous: u8,
    head: u8,
    accept_after: Option<f32>,
}

impl TrackingKeys {
    fn accepts(&mut self, ms: f32, pressed: u8) -> bool {
        if self.head != 0 && self.accept_after.is_none() && self.previous & !self.head == 0 {
            self.accept_after = Some(ms);
        }
        self.previous = pressed;
        pressed != 0
            && (self.head == 0
                || pressed & self.head != 0
                || self.accept_after.is_some_and(|after| ms > after))
    }
}

struct Schedule<'map> {
    curve: BorrowedCurve<'map>,
    legacy: Option<rosu_map::section::hit_objects::Curve>,
    start: f64,
    span_ms: f64,
    velocity: f64,
    distance: f64,
    length: f64,
    spans: i32,
}

impl<'map> Schedule<'map> {
    fn new(map: &Beatmap, start: f64, curve: BorrowedCurve<'map>, spans: i32) -> Result<Self> {
        let length = curve.dist();
        let control = map.control_points.difficulty_point_at(start);
        let speed = control.map_or(1., |c| c.slider_velocity);
        let beat = map
            .control_points
            .timing_point_at(start)
            .map_or(TimingPoint::DEFAULT_BEAT_LEN, |t| t.beat_len);
        // LegacyRulesetExtensions.GetPrecisionAdjustedBeatLength 会先将绿线
        // 节拍长度收窄为 float，再用 double 算速度。保留这次转换，避免长滑条
        // 的尾部在半毫秒边界提前或延后一个录制帧。
        let multiplier = f64::from(((100. / speed) as f32).clamp(10., 10_000.)) / 100.;
        let velocity = 100. * map.slider_multiplier / (beat * multiplier);
        let span_ms = length / velocity;
        let distance = if control.is_some_and(|c| !c.generate_ticks) {
            f64::INFINITY
        } else {
            let legacy = if map.format_version < 8 {
                speed.recip()
            } else {
                1.
            };
            velocity * beat / map.slider_tick_rate * legacy
        };
        // SliderEventsIter 会一次性缓存一整段的 tick，先限制单段容量。
        ensure!(
            span_ms.is_finite()
                && span_ms >= 0.
                && velocity.is_finite()
                && velocity > 0.
                && spans > 0
                && distance > 0.
                && length / distance < 32_768.,
            "滑条判定点过多或速度异常"
        );
        Ok(Self {
            curve,
            legacy: None,
            start,
            span_ms,
            velocity,
            distance,
            length,
            spans,
        })
    }

    fn events<'a>(&self, scratch: &'a mut Vec<SliderEvent>) -> SliderEventsIter<'a> {
        SliderEventsIter::new(
            self.start,
            self.span_ms,
            self.velocity,
            self.distance,
            self.length,
            self.spans,
            scratch,
        )
    }

    fn end(&self) -> f64 {
        self.start + f64::from(self.spans) * self.span_ms
    }
}

/// 果汁流与标准模式共用时刻生成器。保留提前尾判事件，它本身不生成水果，
/// 但决定最后一串小水滴的间距。复用调用方的曲线和刻度缓冲区。
pub(in crate::preview::recording) fn catch_path<'a, 'b>(
    map: &'a Beatmap,
    index: usize,
    curves: &'a mut CurveBuffers,
    ticks: &'b mut Vec<SliderEvent>,
) -> Result<(BorrowedCurve<'a>, SliderEventsIter<'b>)> {
    let obj = &map.hit_objects[index];
    let HitObjectKind::Slider(s) = &obj.kind else {
        anyhow::bail!("接取对象不是果汁流");
    };
    ensure!(
        s.path.control_points().len() <= 4096 && s.span_count() <= 1024,
        "果汁流过于复杂"
    );
    let path = s.path.borrowed_curve(curves);
    let plan = Schedule::new(map, obj.start_time, path, s.span_count())?;
    let events = plan.events(ticks);
    Ok((plan.curve, events))
}

/// 只展开第一段，折返每次另算一个节点，头尾均不计入。
pub(in crate::preview::recording) fn nested_count(
    map: &Beatmap,
    index: usize,
    scratch: &mut CurveBuffers,
) -> Result<usize> {
    let Some(raw) = map.hit_objects.get(index) else {
        anyhow::bail!("滑条下标超出谱面范围")
    };
    let HitObjectKind::Slider(slider) = &raw.kind else {
        return Ok(0);
    };
    let curve = slider.path.borrowed_curve(scratch);
    let mut schedule = Schedule::new(map, raw.start_time, curve, slider.span_count())?;
    let spans = schedule.spans as usize;
    schedule.spans = 1;
    let ticks = schedule
        .events(&mut Vec::new())
        .filter(|e| e.kind == SliderEventType::Tick)
        .count();
    let total = (ticks + 1).saturating_mul(spans) - 1;
    ensure!(total <= MAX_EVENTS, "滑条判定点过多");
    Ok(total)
}

/// 谱面毫秒与录制帧下标。相同毫秒内用帧下标确定先后，插值判定排在真实输入之后。
type NodeTime = (f32, u32);

impl TrackingFrames {
    fn get(&self, index: usize) -> bool {
        index
            .checked_sub(self.first)
            .and_then(|i| self.state.get(i))
            .copied()
            .unwrap_or(false)
    }

    fn first_active(
        &self,
        first: usize,
        until: usize,
        replay: &Replay,
        budget: &mut Budget<'_>,
    ) -> Result<Option<NodeTime>> {
        if let Some(candidates) = replay.frames().get(first..until) {
            for (offset, frame) in candidates.iter().enumerate() {
                budget.spend()?;
                if self.get(first + offset) {
                    return Ok(Some((frame.ms, (first + offset) as u32)));
                }
            }
        }
        Ok(None)
    }
}

pub(super) struct Input<'a> {
    pub map: &'a Beatmap,
    pub note: &'a Note,
    pub object: usize,
    pub action: Action,
    pub replay: &'a Replay,
    pub rules: &'a Rules,
    pub overlaps: bool,
}

impl Scratch {
    pub(super) fn judge(
        &mut self,
        input: Input<'_>,
        output: &mut Judgements,
        budget: &mut Budget<'_>,
    ) -> Result<()> {
        let Input {
            map,
            note,
            object,
            action,
            rules,
            replay,
            ..
        } = input;
        let raw = &map.hit_objects[object];
        let HitObjectKind::Slider(slider) = &raw.kind else {
            anyhow::bail!("滑条数据不一致");
        };
        // 自动超时发生在最后一帧，后面的 tick / 尾已没有机会更新。
        if action.frame >= replay.frames().len() {
            return Ok(());
        }
        let curve = slider.path.borrowed_curve(&mut self.curve);
        let mut schedule = Schedule::new(map, raw.start_time, curve, note.spans)?;
        if !replay.is_lazer {
            // 只有旧版判定需要逐段访问顶点和弧长，借用视图不公开这两组数据。
            // 这一份临时折线只服务于当前滑条，判完即释放。
            schedule.legacy = Some(schedule.curve.to_owned_curve());
        }
        let late = if replay.is_lazer {
            input.late_nodes(&schedule, &mut self.ticks, budget)?
        } else {
            None
        };
        let start = output.tracking.len();
        input.track(
            output,
            &mut self.held,
            &schedule,
            &mut self.ticks,
            late,
            budget,
        )?;
        input.check_tail(
            &schedule,
            &mut self.ticks,
            &mut output.tracking,
            &mut self.held,
            budget,
        )?;
        let mut last = if replay.is_lazer {
            action.ms
        } else {
            note.start
        };
        let mut applied = last;
        let mut hit = usize::from(action.grade.hit());
        let mut total = 1;
        let nodes_start = output.events.len();
        // Strict Tracking 在第一次断跟时就结算滑条尾。尾判可以先于折返和
        // 中间刻度，也可能在失败之前已经发生，不能等到整条滑条结束才补判。
        let mut tail_lost = false;
        if let Some((loss, frame)) = self.held.first_loss {
            let end = schedule.end();
            let paid = if f64::from(loss) < end - TAIL_LENIENCY {
                false
            } else {
                input
                    .judge_at(
                        &output.tracking[start..],
                        &self.held,
                        Part::Tail,
                        end,
                        last,
                        budget,
                    )?
                    .0
                    .is_some_and(|time| time <= (loss, frame))
            };
            if !paid && loss <= rules.end {
                ensure!(output.events.len() < MAX_EVENTS, "回放判定数量过多");
                output.events.push(Event {
                    ms: loss,
                    frame,
                    object,
                    part: Part::Tail,
                    result: Grade::Drop,
                    sound: false,
                    legacy_end_value: false,
                    offset_ms: None,
                    pos: input.at(&schedule, end),
                    node: note.spans as usize,
                });
                tail_lost = true;
            }
        }
        for event in schedule.events(&mut self.ticks) {
            budget.spend()?;
            let (part, node) = match event.kind {
                SliderEventType::Head | SliderEventType::LastTick => continue,
                SliderEventType::Tick => (Part::Tick, 0),
                SliderEventType::Repeat => (
                    Part::Repeat(event.span_idx as u32 + 1),
                    event.span_idx as usize + 1,
                ),
                SliderEventType::Tail if tail_lost => continue,
                SliderEventType::Tail => (Part::Tail, note.spans as usize),
            };
            let expected = event.time;
            let pos = input.at(&schedule, expected);
            // lazer 等待头判定，stable 在预定时刻检查跟随状态。
            let (ms, deadline) = input.judge_at(
                &output.tracking[start..],
                &self.held,
                part,
                expected,
                last,
                budget,
            )?;
            let mut success = ms.is_some();
            let (at, frame) = ms.unwrap_or(deadline);
            if at > rules.end {
                return Ok(());
            }
            if expected <= f64::from(action.ms)
                && let Some(group_hit) = late
            {
                success = group_hit;
            }
            // 录像把输入取整到毫秒，能证明当时是否在跟随圈内；节点本身却可落在
            // 两个整数毫秒之间。沿用原帧判定，但计分不能早于实际门槛和前一个节点。
            // 掉尾要等到结束，只有命中才能提前 36 ms。最后一帧已经截断时不延长录像。
            applied = if replay.is_lazer {
                let due = if part == Part::Tail && success {
                    expected - TAIL_LENIENCY
                } else {
                    expected
                };
                applied
                    .max(at)
                    .max(crate::replay::first_time_at_or_after(due))
                    .min(rules.end)
            } else {
                at
            };
            ensure!(output.events.len() < MAX_EVENTS, "回放判定数量过多");
            if part == Part::Tail
                && !replay.is_lazer
                && !rules.legacy_v2
                && replay.version >= 20190506
            {
                legacy::mark_end_value(&mut output.events[nodes_start..], at, replay);
            }
            output.events.push(Event {
                ms: applied,
                frame,
                object,
                part,
                result: if success { Grade::Hit } else { Grade::Drop },
                sound: success || (part == Part::Tail && rules.always_tail),
                legacy_end_value: false,
                offset_ms: None,
                pos,
                node,
            });
            last = at;
            hit += usize::from(success);
            total += 1;
        }
        if rules.classic && note.end.max(applied) <= rules.end {
            ensure!(output.events.len() < MAX_EVENTS, "回放判定数量过多");
            let completion = if hit == total {
                Grade::Great
            } else if hit == 0 {
                Grade::Miss
            } else if hit * 2 >= total {
                Grade::Ok
            } else {
                Grade::Meh
            };
            // stable 的 ScoreV2 仍只有一次滑条总判定，但头部时机限制总评价。
            let result = match (rules.legacy_v2, action.grade, completion) {
                (true, Grade::Ok, Grade::Great) => Grade::Ok,
                (true, Grade::Meh | Grade::Miss, Grade::Great | Grade::Ok) => Grade::Meh,
                _ => completion,
            };
            output.events.push(Event {
                ms: note.end.max(applied),
                frame: u32::MAX,
                object,
                part: Part::Slider,
                result,
                sound: false,
                legacy_end_value: false,
                offset_ms: None,
                pos: input.at(&schedule, schedule.end()),
                node: note.spans as usize,
            });
        }
        Ok(())
    }
}

fn first_tracking(intervals: &[(usize, f32, f32)], earliest: f32, deadline: f32) -> Option<f32> {
    let i = intervals.partition_point(|&(_, _, end)| end <= earliest);
    let start = intervals.get(i)?.1;
    (start <= deadline).then_some(start.max(earliest))
}

impl Input<'_> {
    /// PostProcessHeadJudgement 对迟到的头判定前已经经过的所有节点一起补判。
    /// 只要其中一个不在跟随圈中，就不能给其余节点单独算命中。
    fn late_nodes(
        &self,
        schedule: &Schedule<'_>,
        ticks: &mut Vec<SliderEvent>,
        budget: &mut Budget<'_>,
    ) -> Result<Option<bool>> {
        let now = f64::from(self.action.ms);
        if !self.action.grade.hit()
            || now < schedule.start + schedule.length.min(schedule.distance) / schedule.velocity
        {
            return Ok(None);
        }
        let press = self.replay.frames()[self.action.frame];
        let reachable = |ms| {
            inside(
                self.at(schedule, ms),
                press.x,
                press.y,
                self.rules.radius * FOLLOW_SCALE,
            )
        };
        if !reachable(now) {
            return Ok(None);
        }
        for event in schedule.events(ticks) {
            budget.spend()?;
            if event.time > now {
                break;
            }
            if !matches!(
                event.kind,
                SliderEventType::Head | SliderEventType::LastTick
            ) && !reachable(event.time)
            {
                return Ok(Some(false));
            }
        }
        Ok(Some(true))
    }

    /// lazer 的 DrawableRuleset.SetRecordTarget 在每次 NewResult 时强制录帧。
    /// 常规 60Hz 帧之间的插值可用来更新跟随圈，但不能凭空多一次判定机会。
    fn judge_at(
        &self,
        tracking: &[(usize, f32, f32)],
        held: &TrackingFrames,
        part: Part,
        expected: f64,
        last: f32,
        budget: &mut Budget<'_>,
    ) -> Result<(Option<NodeTime>, NodeTime)> {
        if !self.replay.is_lazer {
            return Ok(self.legacy_node(tracking, held, part, expected, last));
        }
        let gate = if part == Part::Tail {
            expected - TAIL_LENIENCY
        } else {
            expected
        };
        let deadline = (expected as f32).max(last);
        if self.replay.sparse_judgements {
            // 无逐判定录帧时，尾判窗口可能落在两个采样之间。只检查已经由实际操作
            // 重建的连续跟随区间，不能把下一帧的松手提前到窗口起点。
            let at = crate::replay::first_time_at_or_after(gate).max(last);
            return Ok((
                first_tracking(tracking, at, deadline.min(self.rules.end)).map(|t| (t, u32::MAX)),
                (deadline, u32::MAX),
            ));
        }
        let start = (gate.round_ties_even() as f32).max(last);
        let end = (expected.round_ties_even() as f32).max(last);
        let frames = self.replay.frames();
        let first = frames
            .partition_point(|f| f.ms < start)
            .max(self.action.frame);
        let last_frame = frames
            .partition_point(|f| f.ms < end)
            .max(self.action.frame);
        // 录制在尾部容错区内结束时没有“到期帧”。此时只认实际记录到的
        // 跟随帧，不能拿插值虚构一个命中，也不能给尚未到期的尾部补 Miss。
        if end > self.rules.end {
            let until = frames.partition_point(|f| f.ms <= self.rules.end);
            return Ok((
                held.first_active(first, until, self.replay, budget)?,
                (end, until as u32),
            ));
        }
        if let Some(f) = frames.get(last_frame)
            && (f.ms == end
                || (f.ms - end <= MAX_FRAME_GAP
                    && last_frame > 0
                    && f.ms - frames[last_frame - 1].ms <= sample_gap(self.replay.rate_at(end))))
        {
            return Ok((
                held.first_active(first, last_frame + 1, self.replay, budget)?,
                (f.ms, last_frame as u32),
            ));
        }
        // 缺帧时只能在已录制输入中插值。
        Ok((
            first_tracking(tracking, (gate as f32).max(last), deadline).map(|t| (t, u32::MAX)),
            (deadline, u32::MAX),
        ))
    }

    /// 判定直接借用谱面解析器的折线和累计弧长。从原始曲线上取点，
    /// 避免画布的等距采样削平尖角，或在超长滑条上改变跟随范围。
    fn at(&self, schedule: &Schedule<'_>, ms: f64) -> Point2 {
        let p = schedule.legacy_position(ms).unwrap_or_else(|| {
            let x = if schedule.span_ms > 0. {
                ((ms - schedule.start) / schedule.span_ms).clamp(0., f64::from(schedule.spans))
            } else {
                0.
            };
            let progress = if (x as i32) % 2 == 0 {
                x.fract()
            } else {
                1. - x.fract()
            };
            schedule.curve.position_at(progress)
        });
        let origin = self.note.pos;
        Point2(
            origin.0 + p.x,
            origin.1 + if self.note.reflected_y { -p.y } else { p.y },
        )
        .flip(self.rules.mods)
    }

    /// .osr 的坐标来自取整前的时刻。仅在有真实采样时检查半毫秒
    /// 区间的两个端点，不能对每个插值点扩大判定范围。
    fn edge_contact(
        &self,
        schedule: &Schedule<'_>,
        frame: &Frame,
        radius: f32,
        earliest: f64,
    ) -> bool {
        let ms = f64::from(frame.ms);
        [(ms - 0.5).max(earliest), ms + 0.5]
            .into_iter()
            .any(|t| inside(self.at(schedule, t), frame.x, frame.y, radius))
    }

    /// 同一输入批次的换指可能先录松键，再录按键，跟随圈只在 Update 更新。
    /// 漏头时只合并本次按下同步触发的判定，自动超时后的首帧松键仍独立处理。
    fn swapped_in_place(&self, i: usize) -> bool {
        let frames = self.replay.frames();
        let f = frames[i];
        if i == 0
            || !self.replay.is_lazer
            || !self.action.grade.hit() && (i + 1 != self.action.frame || self.action.ms != f.ms)
        {
            return false;
        }
        frames.get(i + 1).is_some_and(|next| {
            next.ms == f.ms
                && next.x == f.x
                && next.y == f.y
                && next.buttons != 0
                && next.buttons & frames[i - 1].buttons == 0
        })
    }

    fn track(
        &self,
        output: &mut Judgements,
        saved: &mut TrackingFrames,
        schedule: &Schedule<'_>,
        ticks: &mut Vec<SliderEvent>,
        late: Option<bool>,
        budget: &mut Budget<'_>,
    ) -> Result<()> {
        let frames = self.replay.frames();
        saved.state.clear();
        saved.first_loss = None;
        let start = if self.replay.is_lazer {
            self.action.ms.min(self.note.start)
        } else {
            self.note.start
        }
        .max(self.replay.first_ms);
        let mut end = (schedule.end() as f32).min(self.rules.end);
        if self.replay.is_lazer {
            end = end.max(self.action.ms);
            let end_frame = (schedule.end().round_ties_even() as f32)
                .max(self.action.ms)
                .min(self.rules.end);
            let at = frames
                .partition_point(|f| f.ms < end_frame)
                .max(self.action.frame);
            if let Some(f) = frames.get(at).filter(|f| f.ms - end <= MAX_FRAME_GAP) {
                end = end.max(f.ms).min(self.rules.end);
            }
        }
        if start > end {
            return Ok(());
        }
        let mut first = frames.partition_point(|f| f.ms < start);
        // 入场后、到达起点前已经可以跟随。漏头时若另一键始终按住，
        // 需从最后一次开始按住的位置重演进入跟随圈的过程。
        let mut begin = start;
        if self.replay.is_lazer && !self.action.grade.hit() {
            let visible = self.note.start - self.rules.preempt;
            while first > 0 && frames[first - 1].buttons != 0 && begin > visible {
                budget.spend()?;
                if frames[first - 1].ms < visible {
                    begin = visible;
                    break;
                }
                first -= 1;
                begin = frames[first].ms;
            }
        }
        saved.first = first;
        let mut held = first.checked_sub(1).map_or(0, |i| frames[i].buttons);
        let mut keys = TrackingKeys {
            previous: held,
            ..Default::default()
        };
        if !self.replay.is_lazer {
            self.early_keys(frames, first, &mut keys, budget)?;
        }
        let mut motion = motion::Motion::default();
        let watch_peaks = self.replay.is_lazer
            && !self.overlaps
            && (schedule.spans > 1
                || schedule.distance < schedule.length
                || self.action.ms >= self.note.end)
            && self
                .rules
                .sample_rate(self.replay, self.note.start, self.note.end)
                .is_some();
        let mut following = false;
        let mut audible = false;
        let mut update =
            |ms: f32, x: f32, y: f32, pressed: u8, index: Option<usize>| -> Result<bool> {
                budget.spend()?;
                let head_press = index == Some(self.action.frame) && self.action.key != 0;
                let just_hit = self.replay.is_lazer && head_press && self.action.grade.hit();
                if head_press {
                    keys.head = self.action.key;
                    // HitReceptor 在命中后才赋 HitAction。头判补判时只知道已分发的键。
                    // 同一帧的两次新按下按左、右顺序处理；第一键命中时，第二键
                    // 尚未按下。只有此前一直按着的另一键才需要先松开再接管。
                    if just_hit
                        && inside(
                            self.at(schedule, ms.into()),
                            x,
                            y,
                            self.rules.radius * FOLLOW_SCALE,
                        )
                    {
                        let dispatched = if self.action.key == 1 { 1 } else { 3 };
                        keys.previous = pressed & (keys.previous | dispatched);
                    }
                }
                let valid = keys.accepts(ms, pressed);
                let scale = if (following || just_hit) && !(just_hit && late == Some(false)) {
                    FOLLOW_SCALE
                } else {
                    1.
                };
                // 漏头时，头判定前擦到内圈也可以开始跟随。
                let mut distance = None;
                let mut now = valid && {
                    let p = self.at(schedule, ms.into());
                    let d2 = (x - p.0).powi(2) + (y - p.1).powi(2);
                    let within = d2 <= (self.rules.radius * scale).powi(2);
                    if watch_peaks && following && within && d2 > self.rules.radius.powi(2) {
                        distance = Some(d2.sqrt());
                    }
                    within
                        || !following
                            && self.replay.is_lazer
                            && self.action.key == 0
                            && ms >= self.note.start
                            && ms < self.action.ms
                            && index.is_some_and(|i| {
                                self.edge_contact(
                                    schedule,
                                    &frames[i],
                                    self.rules.radius,
                                    schedule.start,
                                )
                            })
                };
                if watch_peaks
                    && let Some(peak) = motion.possible_exit(
                        ms,
                        Point2(x, y),
                        index.is_some(),
                        distance,
                        schedule.velocity as f32,
                        self.rules.radius * FOLLOW_SCALE,
                    )
                    && self.sustained_graze(schedule, peak, ticks, budget)?
                {
                    now = false;
                }
                // 区间也给持续音效使用。起点之前的跟随只影响判定，不能提前出声。
                if ms >= self.note.start && ms <= self.note.end {
                    if now && !audible {
                        ensure!(output.tracking.len() < MAX_EVENTS, "滑条跟踪区间过多");
                        output
                            .tracking
                            .push((self.object, ms, end.min(self.note.end).next_up()));
                    } else if audible && !now {
                        output.tracking.last_mut().unwrap().2 = ms;
                    }
                    audible = now;
                }
                // 换指时保留外圈资格，松键帧本身仍不能用于命中。
                let still_tracking = now
                    || following && pressed == 0 && index.is_some_and(|i| self.swapped_in_place(i));
                if following
                    && !still_tracking
                    && ms >= self.note.start
                    && self.rules.strict != super::Strict::Off
                    && saved.first_loss.is_none()
                {
                    saved.first_loss = Some((ms, index.map_or(u32::MAX, |i| i as u32)));
                }
                following = still_tracking;
                Ok(now)
            };
        if !self.replay.is_lazer {
            // stable 在收到实际输入帧时更新。两帧之间穿过内圈不能自动获得
            // 跟随，同一毫秒按下和松开仍依照原始顺序处理。
            for (index, f) in frames
                .iter()
                .enumerate()
                .skip(first)
                .take_while(|(_, f)| f.ms <= end)
            {
                saved
                    .state
                    .push(update(f.ms, f.x, f.y, f.buttons, Some(index))?);
            }
            return Ok(());
        }
        // cursor(t) 给绘制用，返回同一毫秒的最后一个位置。若起点已有
        // 录制帧，直接按原始顺序处理，不能提前把末帧位置喂给跟随状态。
        let mut pos = if let Some(f) = frames.get(first).filter(|f| f.ms == begin) {
            Point2(f.x, f.y)
        } else {
            let (x, y) = self.replay.cursor(begin);
            update(begin, x, y, held, None)?;
            Point2(x, y)
        };
        let mut prev = begin;
        for (index, f) in frames.iter().enumerate().skip(first) {
            // 录制帧可相隔十几毫秒，跟随圈和光标都在移动。只在按住时补位置，
            // 不改变按键状态。用整数递增避免 f32 在很长的时间轴上无法前进。
            let next = Point2(f.x, f.y);
            if held == 0 && f.ms > prev + 1. && prev >= self.action.ms && self.action.key != 0 {
                // 全部松开时不必每毫秒计算光标，只补一次空帧以解除按键限制。
                update(prev + 1., pos.0, pos.1, 0, None)?;
            }
            if held != 0 && f.ms > prev {
                let inv = 1. / (f.ms - prev);
                let until = f.ms.min(end);
                let segment = motion::Segment::new(frames, index, prev, pos);
                for tick in (prev.floor() as i32 + 1)..(until.ceil() as i32) {
                    let ms = tick as f32;
                    let p = segment.at((ms - prev) * inv);
                    update(ms, p.0, p.1, held, None)?;
                }
                if f.ms > end {
                    let p = segment.at((end - prev) * inv);
                    update(end, p.0, p.1, held, None)?;
                }
            }
            if f.ms > end {
                break;
            }
            saved
                .state
                .push(update(f.ms, f.x, f.y, f.buttons, Some(index))?);
            prev = f.ms;
            held = f.buttons;
            pos = next;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{recorded, run};
    use super::{Grade, Part};

    const SLIDER: &str = "100,50,500,2,0,L|200:50,1,100";

    #[test]
    fn before_lazer_recorded_each_result_a_release_can_follow_the_tail_gate() {
        let mut replay = recorded(
            "0|0|0|0,500|100|50|1,17|117|50|1,17|134|50|1,17|151|50|1,18|169|50|0,17|186|50|0,15|201|50|0,",
        );
        // 新格式在 564 ms 有实际命中时会保留额外的判定帧，这份输入没有。
        let tail = |r: &crate::replay::Replay| {
            let j = run(r, SLIDER);
            let hit = j.events.iter().find(|e| e.part == Part::Tail).unwrap();
            (hit.result, hit.ms)
        };
        assert_eq!(tail(&replay).0, Grade::Drop);
        replay.sparse_judgements = true;
        assert_eq!(tail(&replay), (Grade::Hit, 564.));
        let mut early = recorded(
            "0|0|0|0,500|100|50|1,17|117|50|1,17|134|50|1,17|151|50|1,13|164|50|0,17|181|50|0,19|200|50|0,",
        );
        early.sparse_judgements = true;
        assert_eq!(tail(&early).0, Grade::Drop);
    }

    #[test]
    fn dt_whole_sample_does_not_fabricate_a_slider_tail_contact() {
        let mut replay = recorded(
            "0|0|0|0,500|100|50|1,25|125|50|1,25|150|50|1,25|275|50|1,26|326|50|1,25|326|50|0,",
        );
        replay.clock_rate = 1.5;
        let j = run(&replay, SLIDER);
        let tail = j.events.iter().find(|e| e.part == Part::Tail).unwrap();
        assert_eq!((tail.result, tail.ms), (Grade::Drop, 601.));
        assert_eq!(super::sample_gap(1.), 21.);
        assert!(super::sample_gap(1.5) >= 26.);
    }

    #[test]
    fn tail_observation_accounts_for_surrounding_frame_pacing() {
        // 先出现 21、18、18、17 ms 的采样间隔。窗口刚开 4 ms 才有第一帧，
        // 这一次的偏迟仍在邻近采样的波动内，不应把随后出圈提前到开窗之前。
        let replay = recorded(
            "0|0|0|0,494|100|50|1,21|146|50|1,18|175|50|1,18|220|50|1,17|252|50|1,18|276|50|1,15|286|50|1,18|315|50|0,",
        );
        let j = run(&replay, SLIDER);
        let tail = j.events.iter().find(|e| e.part == Part::Tail).unwrap();
        assert_eq!((tail.result, tail.ms), (Grade::Hit, 568.));
    }

    #[test]
    fn rounded_normal_frame_needs_an_outward_path_and_no_additional_hit_frame() {
        let chart = "100,50,500,2,0,L|210:50,1,100.4";
        let check = |middle: &str| {
            let replay = recorded(&format!(
                "0|0|0|0,500|100|50|1,13|120|50|1,17|151|50|1,17|187|50|1,17|234|50|1,{middle}17|360|50|1,3|360|50|1,10|360|50|0,"
            ));
            run(&replay, chart).events.last().unwrap().result
        };
        // 564 ms 的普通采样恰好早于 564.4 ms，下一帧光标已远离。
        assert_eq!(check("17|320|50|1,"), Grade::Drop);
        // 保留额外判定帧或只在圈边移动时，不能只凭采样早半毫秒就判掉尾。
        assert_eq!(check("1|235|50|1,16|320|50|1,"), Grade::Hit);
        assert_eq!(check("17|244|50|1,"), Grade::Hit);
    }

    #[test]
    fn key_change_before_rounded_tail_cannot_establish_the_sampling_phase() {
        // 547 ms 松开副键，564 ms 才出现换键后的第一帧。这帧可能正是
        // 564.4 ms 的尾判，不能根据 581 ms 已经出圈倒推一定掉尾。
        let replay = recorded(
            "0|0|0|0,500|100|50|1,13|120|50|1,17|151|50|3,17|187|50|1,17|234|50|1,17|320|50|1,17|360|50|1,3|360|50|1,10|360|50|0,",
        );
        let j = run(&replay, "100,50,500,2,0,L|210:50,1,100.4");
        assert_eq!(j.events.last().unwrap().result, Grade::Hit);
    }

    #[test]
    fn other_finger_must_be_released_before_taking_over() {
        // 右键起初按住，左键击中头。松开左键后，右键在同一毫秒内松开又按下，
        // 不能接住这次 tick。时钟继续推进后才能重新获得跟随。
        let r = recorded(
            "0|0|0|2,500|100|50|3,17|117|50|3,17|134|50|3,15|149|50|2,1|150|50|0,0|150|50|2,14|164|50|2,17|181|50|2,19|200|50|2,50|200|50|0,",
        );
        let j = run(&r, SLIDER);
        assert_eq!(j.events[0].result, Grade::Great);
        assert_eq!(
            (j.events[1].part, j.events[1].result),
            (Part::Tick, Grade::Drop)
        );
        assert!(!j.tracking(0, 550.));
        assert!(j.tracking(0, 551.));
        assert_eq!(
            (j.events[2].part, j.events[2].result),
            (Part::Tail, Grade::Hit)
        );
    }

    #[test]
    fn incomplete_tail_only_scores_when_a_held_frame_was_recorded() {
        let begin = "0|0|0|0,500|100|50|1,17|117|50|1,17|134|50|1,16|150|50|1,";
        // 容错从 564ms 开始，录像在 565ms 结束。只有插值光标时不补尾判定。
        let stopped = recorded(&format!("{begin}15|165|50|0,"));
        let j = run(&stopped, SLIDER);
        assert_eq!(j.events.last().unwrap().part, Part::Tick);
        let held = recorded(&format!("{begin}14|164|50|1,1|165|50|0,"));
        let j = run(&held, SLIDER);
        let tail = j.events.last().unwrap();
        assert_eq!(
            (tail.part, tail.result, tail.ms),
            (Part::Tail, Grade::Hit, 564.)
        );
    }

    #[test]
    fn rounded_capture_allows_a_half_millisecond_of_travel_before_the_missed_head() {
        let approach = |x: &str| {
            recorded(&format!(
                "0|10|50|1,500|50|50|1,17|{x}|50|1,17|94|50|1,16|110|50|1,100|160|50|1,1|160|50|1,20|160|50|0,"
            ))
        };
        // 每毫秒前进 1px。录像写为 517ms 时，球心最早可能在 x=116.5。
        let j = run(&approach("80.3"), SLIDER);
        assert_eq!(j.events[0].result, Grade::Miss);
        assert!(j.tracking(0, 517.));
        assert_eq!(j.events.last().unwrap().result, Grade::Hit);
        assert_eq!(
            run(&approach("79.9"), SLIDER).events.last().unwrap().result,
            Grade::Drop
        );
    }

    #[test]
    fn extra_result_frame_can_preserve_tracking_through_an_unsampled_corner() {
        // 两个采样点间有一处折返。直线插值一度超出外圈，但真实帧都在外圈内。
        let corner = "100,50,500,2,0,L|125:50|50:50,1,100";
        let record = |x: u8, key: u8| {
            recorded(&format!(
                "0|0|0|0,500|100|50|1,17|32|50|1,17|{x}|50|1,16|32|50|1,14|32|50|{key},17|16|50|1,17|0|50|1,2|0|50|1,10|0|50|0,"
            ))
        };
        let restored = run(&record(32, 1), corner);
        assert!(restored.tracking(0, 525.));
        assert_eq!(restored.events[1].result, Grade::Hit);
        assert_eq!(restored.events[2].result, Grade::Hit);
        // 确有越界样本，或是烟雾键额外触发了录帧，均不可恢复。
        for r in [record(20, 1), record(32, 17)] {
            let j = run(&r, corner);
            assert_eq!(j.events[1].result, Grade::Drop);
            assert_eq!(j.events[2].result, Grade::Drop);
        }
    }

    #[test]
    fn missed_head_swap_distinguishes_forced_miss_from_automatic_timeout() {
        // 两键交换时，下一圆圈的按下会立即令短滑条漏头。两次动作之间没有
        // 跟随更新。此时在外圈内、内圈外，后续节点仍能接到。
        let r = recorded(
            "0|100|50|1,500|100|50|1,50|150|50|1,50|200|50|1,10|240|50|1,7|260|50|0,0|260|50|2,2|260|50|2,30|260|50|0,",
        );
        let forced = run(&r, &format!("{SLIDER}\n260,50,640,1,0"));
        assert_eq!(forced.first_event(0).unwrap().ms, 617.);
        assert_eq!(forced.events.last().unwrap().result, Grade::Hit);

        // 自动超时已经发生，待处理的第一个录制帧是松键，不能用下一条输入覆盖它。
        let r = recorded(
            "0|100|50|1,500|100|50|1,50|150|50|1,50|200|50|1,40|300|50|1,10|310|50|1,1|310|50|0,0|310|50|2,9|310|50|2,20|310|50|0,",
        );
        let timeout = run(&r, "100,50,500,2,0,L|260:50,1,160");
        assert_eq!(timeout.first_event(0).unwrap().ms, 650.);
        assert_eq!(timeout.events.last().unwrap().result, Grade::Drop);
    }

    #[test]
    fn missing_tail_capture_requires_an_edge_excursion_and_no_reentry() {
        let trace = |edge: u8, late: u8| {
            recorded(&format!(
                "0|0|0|0,500|100|50|1,17|100|50|1,17|{edge}|50|1,16|90|50|1,17|100|50|1,17|{late}|50|1,16|130|50|1,10|130|50|0,"
            ))
        };
        // 534 ms 恰好擦过外沿。容错区内只留下普通轨迹帧，且未回到内圈。
        let j = run(&trace(48, 120), SLIDER);
        assert!(j.tracking(0, 520.));
        assert!(!j.tracking(0, 550.));
        assert_eq!(j.events[1].result, Grade::Drop);
        assert_eq!(j.events[2].result, Grade::Drop);
        // 窗口开得晚本身不能证明掉尾。未擦边、回到内圈均保留几何判定。
        for r in [trace(95, 120), trace(48, 180)] {
            let j = run(&r, SLIDER);
            assert_eq!(j.events[1].result, Grade::Hit);
            assert_eq!(j.events[2].result, Grade::Hit);
        }
    }

    #[test]
    fn confirmed_tail_frame_checks_its_half_millisecond_rounding_interval() {
        let edge = |x: &str| {
            recorded(&format!(
                "0|0|0|0,500|100|50|1,17|125|50|1,17|180|50|1,16|230|50|1,14|{x}|50|1,17|273|50|1,17|295|50|1,2|300|50|1,10|300|50|0,"
            ))
        };
        // 记录时间为 564，实际位置可以比整数时刻多走半像素。
        assert_eq!(run(&edge("251.8"), SLIDER).events[2].result, Grade::Hit);
        assert_eq!(run(&edge("252.3"), SLIDER).events[2].result, Grade::Drop);
    }

    #[test]
    fn ambiguous_tail_timing_leaves_the_geometric_judgement_alone() {
        let begin = "0|0|0|0,500|100|50|1,17|100|50|1,17|48|50|1,16|90|50|1,17|100|50|1,";
        let mut r = recorded(&format!("{begin}17|120|50|1,16|130|50|1,10|130|50|0,"));
        let overlap = run(&r, &format!("{SLIDER}\n300,90,580,1,0"));
        assert_eq!(overlap.events[2].result, Grade::Hit);
        r.mods = vec![serde_json::json!({"acronym":"WU"})];
        r.configure_ramp(500., 600.);
        assert!(r.is_variable());
        assert_eq!(run(&r, SLIDER).events[2].result, Grade::Hit);
        // 同一段轨迹，位于 WU 长图的第一个恒速区间时应当和 NM 一样核对尾判。
        r.configure_ramp(500., 180500.);
        assert_eq!(run(&r, SLIDER).events[2].result, Grade::Drop);
        // AS 的时钟是由重演结果估算，不能反过来充当额外录帧证据。
        r.mods = vec![serde_json::json!({"acronym":"AS"})];
        r.configure_adaptive(std::iter::empty());
        assert_eq!(run(&r, SLIDER).events[2].result, Grade::Hit);
        let stopped = recorded(&format!("{begin}17|120|50|1,"));
        assert_eq!(run(&stopped, SLIDER).events[2].result, Grade::Hit);
    }
}
