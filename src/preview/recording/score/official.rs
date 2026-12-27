//! 通过已有的 .NET 适配器调用本机 osu!standard 规则集。只传谱面、Mods、
//! 计分版本和重演出的动作。播放器不向子进程提供玩家信息或原局结算数据。
use super::{
    BONUS_DIFF, Event, Grade, MAX_EVENTS, Part, ScoreTimeline, Step, judgement::ScoredEvent,
    spinner::Bonus, steps,
};
use crate::{preview::Chart, replay::Replay};
use anyhow::{Context, Result, ensure};
use rosu_map::Beatmap;
use serde::Deserialize;
use std::{
    fs::{self, File},
    io::{BufReader, BufWriter, Read, Write},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

// 与 ReplayScore.cs 的 Part / Grade 对应，不依赖 Rust 或游戏内部枚举的内存布局。
// 小型请求和回执使用 JSON。逐事件流采用固定长度的小端记录，避免大型谱面堵塞管道。
const PROTOCOL: u8 = 1;
const RESULT_BYTES: usize = 13;

#[derive(Deserialize)]
struct Receipt {
    timeline: u8,
    events: usize,
    multiplier: f64,
    highest: u32,
    version: String,
}

fn write_step(out: &mut impl Write, ms: f32, step: Step<'_>) -> Result<()> {
    let (object, part, grade) = match step {
        Step::Spin(turn) => (turn.object, 7, 5),
        Step::Hit(e) => {
            let part = match e.part {
                Part::Circle => 0,
                Part::Head => 1,
                Part::Tick => 2,
                Part::Repeat(_) => 3,
                Part::Tail => 4,
                Part::Slider => 5,
                Part::Spinner => 6,
            };
            // 圆圈和滑条头只传是否按中，由实际的 HitWindows 重新给出档位。
            let grade = match e.result {
                Grade::Miss => 0,
                Grade::Drop => 4,
                Grade::Hit => 5,
                _ if matches!(e.part, Part::Circle | Part::Head) => 5,
                Grade::Meh => 1,
                Grade::Ok => 2,
                Grade::Great => 3,
            };
            (u32::try_from(e.object)?, part, grade)
        }
    };
    out.write_all(&object.to_le_bytes())?;
    out.write_all(&[part, grade])?;
    out.write_all(&ms.to_le_bytes())?;
    Ok(())
}

fn read_result(
    mut input: impl Read,
    receipt: Receipt,
    events: &[Event],
    bonus: &Bonus,
    cancel: &AtomicBool,
) -> Result<(ScoreTimeline, Vec<ScoredEvent>)> {
    let count = events.len() + bonus.points.len();
    ensure!(
        receipt.timeline == PROTOCOL
            && receipt.events == count
            && receipt.multiplier.is_finite()
            && receipt.multiplier > 0.
            && !receipt.version.is_empty()
            && receipt.version.len() <= 80
            && !receipt.version.chars().any(char::is_control),
        "规则集回执无效"
    );
    let mut score = ScoreTimeline {
        points: Vec::with_capacity(count),
        spins: Some(bonus.awards()),
        ruleset_version: Some(receipt.version),
        multiplier: Some(receipt.multiplier),
        ..Default::default()
    };
    let mut states = Vec::with_capacity(events.len());
    let mut highest = 0;
    let mut previous = 0;
    for (ms, step) in steps(events, bonus) {
        ensure!(!cancel.load(Ordering::Relaxed), "已取消");
        let mut row = [0; RESULT_BYTES];
        input.read_exact(&mut row)?;
        let value = u32::from_le_bytes(row[0..4].try_into()?);
        let combo = u32::from_le_bytes(row[4..8].try_into()?);
        let accuracy = f32::from_le_bytes(row[8..12].try_into()?);
        let grade = match row[12] {
            0 => Grade::Miss,
            1 => Grade::Meh,
            2 => Grade::Ok,
            3 => Grade::Great,
            4 => Grade::Drop,
            5 => Grade::Hit,
            _ => anyhow::bail!("未知的规则集判定"),
        };
        ensure!(
            combo <= previous + 1 && (0.0..=1.0).contains(&accuracy),
            "规则集返回的连击或准度无效"
        );
        match step {
            Step::Spin(_) => ensure!(grade == Grade::Hit && combo == previous, "转盘奖励异常"),
            Step::Hit(event) => {
                let nested = |g| matches!(g, Grade::Hit | Grade::Drop);
                ensure!(
                    nested(grade) == nested(event.result),
                    "规则集与谱面节点不匹配"
                );
                states.push(ScoredEvent {
                    grade,
                    combo,
                    accuracy,
                });
            }
        }
        previous = combo;
        highest = highest.max(combo);
        score.push(ms, value);
    }
    ensure!(
        highest == receipt.highest && input.read(&mut [0])? == 0,
        "规则集返回的时间线不完整"
    );
    Ok((score, states))
}

pub(super) fn calculate(
    map: &Beatmap,
    chart: &Chart,
    replay: &Replay,
    events: &[Event],
    raw: &[u8],
    exe: &Path,
    cancel: &AtomicBool,
) -> Result<(ScoreTimeline, Vec<ScoredEvent>)> {
    // 先确认规则集可用，避免回退时白做一次转盘计算、事件序列化和临时文件写入。
    ensure!(
        !replay.graded_strict_tails,
        "当前规则集不支持早期 ST 的独立滑条尾判"
    );
    let root =
        crate::preferences::environment::rules_root(exe).context("找不到客户端或官方规则集")?;
    // 失败录像的事件只覆盖前半局，规则集会一次展开整张图，先只枚举每条滑条的第一段。
    ensure!(super::within_budget(map, cancel)?, "整图判定点过多");
    let bonus = Bonus::build(map, chart, replay, cancel)?.context("无法生成转盘事件")?;
    let count = events.len() + bonus.points.len();
    ensure!((1..=MAX_EVENTS * 2).contains(&count), "回放事件数量无效");
    let temp = tempfile::tempdir()?;
    let dir = temp.path();
    fs::write(dir.join("beatmap.osu"), raw)?;
    fs::write(dir.join("mods.json"), serde_json::to_vec(&replay.mods)?)?;
    {
        let mut out = BufWriter::new(File::create(dir.join("events.bin"))?);
        for (ms, step) in steps(events, &bonus) {
            ensure!(!cancel.load(Ordering::Relaxed), "已取消");
            write_step(&mut out, ms, step)?;
        }
        out.flush()?;
    }
    let request = serde_json::json!({"timeline":PROTOCOL,"events":count,"objects":chart.notes.len(),"version":replay.multiplier_version()});
    let receipt = crate::performance::official::run(dir, &root, request, cancel)?;
    let file = File::open(dir.join("scores.bin"))?;
    ensure!(
        file.metadata()?.len() == (count * RESULT_BYTES) as u64,
        "规则集返回的数据长度不符"
    );
    let (mut score, states) = read_result(BufReader::new(file), receipt, events, &bonus, cancel)?;
    if replay.has_statistics && !bonus.matches(replay) {
        score.note = Some(BONUS_DIFF);
    }
    Ok((score, states))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_or_partial_replies_never_supply_a_partial_timeline() {
        let events = [Event {
            ms: 5.,
            frame: 0,
            object: 0,
            part: Part::Circle,
            result: Grade::Great,
            sound: true,
            legacy_end_value: false,
            offset_ms: Some(0.),
            pos: Default::default(),
            node: 0,
        }];
        let read = |data: &[u8], cancelled| {
            read_result(
                data,
                Receipt {
                    timeline: PROTOCOL,
                    events: 1,
                    multiplier: 1.,
                    highest: 1,
                    version: "test".into(),
                },
                &events,
                &Bonus::default(),
                &AtomicBool::new(cancelled),
            )
        };
        let mut data = Vec::new();
        data.extend(1_000_000_u32.to_le_bytes());
        data.extend(1_u32.to_le_bytes());
        data.extend(1_f32.to_le_bytes());
        data.push(3);
        assert_eq!(read(&data, false).unwrap().0.at(5.), Some(1_000_000));
        assert!(read(&data, true).is_err());
        assert!(read(&data[..12], false).is_err());
        data[12] = 5;
        assert!(read(&data, false).is_err());
        data[12] = 3;
        data[8..12].copy_from_slice(&f32::NAN.to_le_bytes());
        assert!(read(&data, false).is_err());
    }
}
