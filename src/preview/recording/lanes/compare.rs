//! 非标准玩法的两局都使用谱面毫秒。各自的变速时钟只影响操作重演和真实时长，
//! 不把一局的播放倍率再套用到另一局。副局不创建播放器，也不加载音视频。
use super::{Held, Inputs, mania, timeline};
use crate::{
    lazer::replays::alternatives::same_play,
    preview::{
        Resources,
        recording::{compare::read_chart, mod_label, read_replay},
    },
    replay::{MAX_COLUMNS, Replay},
};
use anyhow::{Result, ensure};
use rosu_map::{Beatmap, section::hit_objects::HitObjectKind};
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

// 与标准模式双局共用规模上限。每个原生 mania 物件最多产生头、尾两个差异。
const MAX_OBJECTS: usize = 120_000;
const MAX_FRAMES: usize = 1_000_000;
const BINS: usize = 1200;

pub(crate) struct Pair {
    pub data: Arc<Replay>,
    pub inputs: Arc<Inputs>,
    pub mods_label: String,
    /// 共同有录帧且尚未停止计分的谱面区间，两端均可定位。
    pub start: f32,
    pub end: f32,
    /// 两局的主判定均已核对，且原谱目标能一一对应。
    pub comparable: bool,
    /// 只有两局都核对了小水滴，区间统计才包含这两档。
    pub tiny: bool,
    pub differences: Vec<Difference>,
    /// 相对主局完整播放时长的标记位置。仅绘图分桶，跳转始终使用原始差异。
    pub markers: Arc<[f32]>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Difference {
    pub ms: f32,
    /// 两局实际显示的轨道，从 0 起算。太鼓 0 边、1 面，接水果固定 0。
    pub lane: u8,
    pub other_lane: u8,
    pub primary_missed: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Stats {
    pub presses: usize,
    /// 沿用 Inputs::progress 的档位次序。只读这一局独立核对过的判定。
    pub counts: Option<[u32; 6]>,
    pub drum_bonus: Option<[u32; 2]>,
    pub bananas: Option<u32>,
    pub releases: Option<u32>,
}

fn check(cancel: &AtomicBool) -> Result<()> {
    ensure!(!cancel.load(Ordering::Relaxed), "已取消回放对比");
    Ok(())
}

impl Pair {
    pub fn load(
        source: &Resources,
        main: &Replay,
        inputs: &Inputs,
        bytes: &[u8],
        exe: Option<&Path>,
        cancel: &AtomicBool,
    ) -> Result<Self> {
        check(cancel)?;
        ensure!(
            main.is_lazer && (1..=3).contains(&main.mode) && inputs.mode == main.mode,
            "请选择同一玩法的 osu!lazer 回放"
        );
        ensure!(!inputs.input_only, "请先为当前回放匹配原谱");
        ensure!(bytes.first() == Some(&main.mode), "两局回放的玩法不同");
        let mut data = read_replay(bytes, cancel)?;
        ensure!(
            data.is_lazer && data.mode == main.mode,
            "请选择同一玩法的 osu!lazer 回放"
        );
        ensure!(
            data.beatmap_md5.eq_ignore_ascii_case(&main.beatmap_md5),
            "请选择同一难度、同一版本谱面的回放"
        );
        ensure!(
            main.frame_count() + data.frame_count() <= MAX_FRAMES,
            "两局回放的操作帧过多，暂不支持对比"
        );
        ensure!(
            !same_play(main, &data),
            "当前已在播放这局，请选择另一局回放"
        );
        let raw = read_chart(source, &main.beatmap_md5, cancel)?;
        let mut map = crate::beatmap::decode::<Beatmap>(&raw, cancel)?;
        ensure!(
            map.mode as u8 == if inputs.converted { 0 } else { main.mode },
            "当前谱面与回放玩法不一致"
        );
        ensure!(
            map.hit_objects.len() <= MAX_OBJECTS,
            "当前谱面过大，暂不支持双局对比"
        );
        // timeline 初始化 WU / WD，以整张图为基准；AS 则由 playable 重建反馈。
        drop(timeline(&mut map, &mut data, cancel)?);
        let other = Inputs::playable(&map, &raw, &mut data, exe, cancel)?;
        drop(raw);
        check(cancel)?;
        let start = main.first_ms.max(data.first_ms).max(0.);
        let end = main
            .last_ms
            .min(data.last_ms)
            .min(inputs.until)
            .min(other.until);
        ensure!(end > start, "这两局没有共同的播放区间");

        let columns = matching_columns(main, inputs, &data, &other);
        let comparable = columns.is_some();
        let tiny = inputs.tiny_verified() && other.tiny_verified();
        let differences = if let Some(layouts) = columns {
            compare_misses(&map, inputs, &other, &layouts, start, end, cancel)?
        } else {
            Vec::new()
        };
        drop(map);
        let markers = markers(&differences, main.last_ms);
        check(cancel)?;
        Ok(Self {
            mods_label: mod_label(&data.mods),
            data: Arc::new(data),
            inputs: Arc::new(other),
            start,
            end,
            comparable,
            tiny,
            differences,
            markers,
        })
    }

    /// [from, to) 与播放器循环一致。相邻两段不会重复统计 B 点。取共同区间
    /// 以后才查两局索引，不能用最后一帧把尚未到达的目标时刻提前算入。
    pub fn range(&self, main: &Inputs, from: f32, to: f32) -> Option<[Stats; 2]> {
        if !from.is_finite() || !to.is_finite() || main.mode != self.inputs.mode {
            return None;
        }
        let from = from.max(self.start);
        let last = to.next_down().min(self.end);
        if from > last {
            return None;
        }
        let sides = [main, self.inputs.as_ref()];
        let bonuses = main.mode == 1 && sides.iter().any(|s| s.drums.has_bonuses());
        let breaks = main.mode == 3 && sides.iter().any(|s| !s.early_releases().is_empty());
        Some(sides.map(|input| {
            Stats {
                presses: input
                    .lanes
                    .iter()
                    .map(|l| l.presses_between(from, last))
                    .sum(),
                counts: input.checked.then(|| {
                    let before = input.times.through(from.next_down());
                    let through = input.times.through(last);
                    let mut counts = std::array::from_fn(|i| through[i] - before[i]);
                    if input.mode == 2 && !self.tiny {
                        counts[2] = 0;
                        counts[4] = 0;
                    }
                    counts
                }),
                drum_bonus: if bonuses && input.checked {
                    input.drums.between(from, last)
                } else {
                    None
                },
                bananas: input.bananas_between(from, last).map(|v| v.len() as u32),
                // 断按按实际松键时刻统计，长按尾判的时刻和档位不能用来替代。
                releases: if breaks {
                    input.releases_between(from, last)
                } else {
                    None
                },
            }
        }))
    }

    pub fn progress(&self, main: &Inputs, ms: f32) -> Option<[Stats; 2]> {
        if !ms.is_finite() {
            return None;
        }
        self.range(main, 0., ms.min(self.end).next_up())
    }

    /// 直接复用当前片段或累计档位。双方的小水滴若未同时核对，range 会
    /// 去掉这两档，此时不能把省略后的档位当成完整准确率。
    pub fn accuracies(&self, main: &Inputs, stats: [Stats; 2]) -> [Option<f64>; 2] {
        if main.mode == 2 && !self.tiny && (main.tiny_verified() || self.inputs.tiny_verified()) {
            return [None; 2];
        }
        let [a, b] = stats;
        [
            a.counts.and_then(|v| main.accuracy(v)),
            b.counts.and_then(|v| self.inputs.accuracy(v)),
        ]
    }

    pub fn adjacent(&self, ms: f32, selected: Option<usize>, forward: bool) -> Option<usize> {
        let list = &self.differences;
        if let Some(i) = selected.filter(|&i| list.get(i).is_some_and(|d| d.ms == ms)) {
            return if forward {
                (i + 1 < list.len()).then_some(i + 1)
            } else {
                i.checked_sub(1)
            };
        }
        if forward {
            let i = list.partition_point(|d| d.ms <= ms);
            (i < list.len()).then_some(i)
        } else {
            list.partition_point(|d| d.ms < ms).checked_sub(1)
        }
    }

    pub fn nearest(&self, ms: f32, radius: f32) -> Option<usize> {
        let list = &self.differences;
        let i = list.partition_point(|d| d.ms < ms);
        let distance = |k: usize| (list[k].ms - ms).abs();
        (i.saturating_sub(1)..(i + 1).min(list.len()))
            .min_by(|&a, &b| distance(a).total_cmp(&distance(b)))
            .filter(|&k| distance(k) <= radius)
    }
}

/// 同一和弦在镜像或随机排列后，按键的列号会变。先还原到原谱列号，
/// 按原谱物件比较两局漏击，再换回各自的按键列。映射只在加载期使用。
#[derive(Clone, Copy)]
struct Columns {
    original: [u8; MAX_COLUMNS],
    played: [u8; MAX_COLUMNS],
}

impl Columns {
    fn new(order: [usize; MAX_COLUMNS]) -> Self {
        let played = order.map(|i| i as u8);
        let mut original = [0; MAX_COLUMNS];
        for (i, &key) in played.iter().enumerate() {
            original[key as usize] = i as u8;
        }
        Self { original, played }
    }
}

fn matching_columns(main: &Replay, a: &Inputs, other: &Replay, b: &Inputs) -> Option<[Columns; 2]> {
    if !a.checked || !b.checked || a.converted || b.converted || a.lanes.len() != b.lanes.len() {
        return None;
    }
    let aligned = match a.mode {
        // 纯连打、转盘没有可对齐的普通鼓点。
        1 => a.reference.is_some() && b.reference.is_some(),
        2 => {
            // 接水果的 MR、HR 和 DA 偏移可改变横向落点，不直接比较变位后的漏接。
            let layout = |r: &Replay| {
                let mirror = r.mods.iter().any(|m| m["acronym"] == "MR");
                let shift = r.mods.iter().any(|m| {
                    m["acronym"] == "HR"
                        || (m["acronym"] == "DA" && m["settings"]["hard_rock_offsets"] == true)
                });
                (mirror, shift)
            };
            layout(main) == layout(other)
        }
        3 => {
            a.reference.as_ref()?;
            b.reference.as_ref()?;
            if mania::hold_rule(main)? != mania::hold_rule(other)? {
                return None;
            }
            let n = a.lanes.len();
            return Some([
                Columns::new(mania::layout::order(n, main)?),
                Columns::new(mania::layout::order(n, other)?),
            ]);
        }
        _ => false,
    };
    aligned.then(|| [Columns::new(std::array::from_fn(|i| i)); 2])
}

// 逐次取同一时刻所有漏击列。全局已按时间和列号排序，游标只向前移动。
fn take_misses(items: &mut &[(f32, u8)], ms: f32, layout: &Columns) -> u32 {
    let mut mask = 0;
    while let Some(&(time, lane)) = items.first() {
        if time != ms {
            break;
        }
        mask |= 1 << layout.original[lane as usize];
        *items = &items[1..];
    }
    mask
}

/// 失败可能只结算和弦中的几列。必须知道两局都判完这一拍，才可以把
/// “另一局没有这条 Miss”理解为命中。同列的尾与下一拍重合时无法区分，跳过该拍。
fn chord_size(columns: &mut [&[Held]], map: &Beatmap, ms: f32) -> Option<usize> {
    let mut total = 0;
    for row in columns {
        while row.first().is_some_and(|s| s.to < ms) {
            *row = &row[1..];
        }
        let mut found = false;
        for n in row.iter().take_while(|n| n.from <= ms) {
            if n.from == ms || n.to == ms {
                if found {
                    return None;
                }
                found = true;
                total += 1;
            }
        }
    }
    // 零时长长按与普通单点在参考框中形状相同，头尾却可能分别判定。
    let i = map
        .hit_objects
        .partition_point(|n| (n.start_time as f32) < ms);
    for n in map.hit_objects[i..]
        .iter()
        .take_while(|n| n.start_time as f32 == ms)
    {
        if let HitObjectKind::Hold(h) = &n.kind
            && ms + h.duration as f32 == ms
        {
            return None;
        }
    }
    Some(total)
}

fn judged(input: &Inputs, ms: f32, expected: usize) -> bool {
    if input.mode == 2 {
        // 同时刻的多个水果和水滴在漏接列表里都用第 0 列，不能猜物件身份。
        let i = input.targets.partition_point(|n| n.at < ms);
        return input.targets.get(i).is_some_and(|n| n.at == ms)
            && input.targets.get(i + 1).is_none_or(|n| n.at != ms);
    }
    input
        .times
        .0
        .iter()
        .map(|times| {
            let i = times.partition_point(|&t| t < ms);
            times[i..].partition_point(|&t| t == ms)
        })
        .sum::<usize>()
        == expected
}

fn compare_misses(
    map: &Beatmap,
    a: &Inputs,
    b: &Inputs,
    layouts: &[Columns; 2],
    start: f32,
    end: f32,
    cancel: &AtomicBool,
) -> Result<Vec<Difference>> {
    let mut left = &a.missed[a.missed.partition_point(|p| p.0 < start)..];
    let mut right = &b.missed[b.missed.partition_point(|p| p.0 < start)..];
    let mut columns: Vec<_> = a
        .reference
        .iter()
        .flat_map(|r| r.columns.iter().map(Vec::as_slice))
        .collect();
    let mut changes = Vec::new();
    while !left.is_empty() || !right.is_empty() {
        check(cancel)?;
        let head = |list: &[(f32, u8)]| list.first().map_or(f32::INFINITY, |p| p.0);
        let ms = head(left).min(head(right));
        if ms > end {
            break;
        }
        let primary = take_misses(&mut left, ms, &layouts[0]);
        let mut diff = primary ^ take_misses(&mut right, ms, &layouts[1]);
        if diff == 0 {
            continue;
        }
        let count = if a.mode == 3 {
            let Some(size) = chord_size(&mut columns, map, ms) else {
                continue;
            };
            size
        } else {
            1
        };
        if count == 0 || !judged(a, ms, count) || !judged(b, ms, count) {
            continue;
        }
        while diff != 0 {
            ensure!(changes.len() < 2 * MAX_OBJECTS, "回放差异数量过多");
            let lane = diff.trailing_zeros() as usize;
            changes.push(Difference {
                ms,
                lane: layouts[0].played[lane],
                other_lane: layouts[1].played[lane],
                primary_missed: primary & (1 << lane) != 0,
            });
            diff &= diff - 1;
        }
    }
    changes.shrink_to_fit();
    Ok(changes)
}

fn markers(changes: &[Difference], duration: f32) -> Arc<[f32]> {
    let mut previous = None;
    changes
        .iter()
        .filter_map(|d| {
            let fraction = (d.ms / duration).clamp(0., 1.);
            let bucket = ((fraction * BINS as f32) as usize).min(BINS - 1);
            (previous.replace(bucket) != Some(bucket)).then_some(fraction)
        })
        .collect()
}

#[cfg(test)]
mod tests;
