//! 比赛载入后只变动光标与离场状态，名单、成绩和离场时刻均可复用。
//! 保存在当前对比会话里，换局时与输入帧一同释放。
use super::{Arc, Input, Match};
use crate::display::{grouped, timestamp};
use gpui_kit::SharedString;

pub(crate) struct Roster {
    pub data: Arc<Match>,
    pub rows: Box<[RunnerRow]>,
}

pub(crate) struct RunnerRow {
    pub player: SharedString,
    pub result: SharedString,
    pub departure: SharedString,
    pub marker: Option<usize>,
}

impl Roster {
    pub(super) fn new(race: Match, sources: &[Input]) -> Self {
        let rows = race
            .group
            .iter()
            .enumerate()
            .map(|(i, runner)| {
                let input = &runner.input;
                let name = input.player.trim();
                let base = if name.is_empty() {
                    "本机玩家"
                } else {
                    name
                };
                // 同一账号可能入选多局，匿名录像也可能恰好在同一物件离场。
                let duplicate = race
                    .group
                    .iter()
                    .enumerate()
                    .any(|(j, other)| i != j && other.input.player.trim() == name);
                let player = if i == 0 {
                    format!("{base}  ·  本局")
                } else if duplicate {
                    format!("{base}  ·  第 {} 局", i + 1)
                } else {
                    base.to_owned()
                };
                // lazer 导入的录像可能采用不同的分数尺度和 Mods 名称。中途会跳过重复、
                // 无效的录像，按已验证的文件标识对齐名单，不能按队列下标配对。
                let local = sources.iter().find_map(|source| match source {
                    Input::Local(row) if row.matches_replay(input) => Some(row),
                    _ => None,
                });
                let (mods, score) = local.map_or((runner.label.as_str(), input.score), |row| {
                    (row.mods.as_str(), row.score)
                });
                let prefix = if local.is_none() && !input.is_lazer {
                    "stable "
                } else {
                    ""
                };
                let result = format!("{prefix}{mods}  ·  {} 分", grouped(score));
                let (departure, marker) = match runner.exit {
                    Some((ms, reason)) => (
                        format!("{}  {reason}", timestamp(ms)).into(),
                        race.nearest(ms, 0.),
                    ),
                    None => ("无离场记录".into(), None),
                };
                RunnerRow {
                    player: player.into(),
                    result: result.into(),
                    departure,
                    marker,
                }
            })
            .collect();
        Self {
            data: Arc::new(race),
            rows,
        }
    }
}
