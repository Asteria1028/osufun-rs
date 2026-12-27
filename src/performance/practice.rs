//! 「差一点 FC」批量估算。只使用调用方提供的谱面和成绩，不访问网络或启动外部进程。
use super::{Analysis, game_mods, rust_estimate};
use crate::profile::Play;
use anyhow::{Context, Result, ensure};
use rosu_map::section::general::GameMode;
use rosu_pp::{Beatmap, Difficulty};
use std::{
    collections::HashMap,
    sync::atomic::{AtomicBool, Ordering},
};

#[derive(Clone, Copy, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Projection {
    pub pp: f64,
    pub fc: f64,
    pub stars: f64,
    pub max_combo: u32,
    pub rate: f64,
}

pub fn estimate(raw: &[u8], play: &Play, cancel: &AtomicBool) -> Result<Projection> {
    let check = || -> Result<()> {
        ensure!(!cancel.load(Ordering::Relaxed), "已取消");
        Ok(())
    };
    check()?;
    ensure!(play.ruleset_id < 4, "无法识别游戏模式");
    ensure!(
        !raw.is_empty() && raw.len() <= 16 * 1024 * 1024,
        "谱面文件大小异常"
    );
    let chart = crate::beatmap::decode::<Beatmap>(raw, cancel)?;
    check()?;
    ensure!(!chart.hit_objects.is_empty(), "谱面没有可计算的物件");
    let mode = GameMode::from(play.ruleset_id);
    crate::beatmap::check_calculation(&chart, mode)?;
    check()?;
    let mods = game_mods(play.ruleset_id, &play.mods)?;
    let map = chart.convert(mode, &mods).context("不支持该模式转换")?;
    let settings = Difficulty::new().mods(mods).lazer(play.lazer());
    // 与单局分析共用判定换算及满连假设。省去密度分桶、在线校验和逐条计算日志。
    let mut result = Analysis {
        rate: map.attributes().difficulty(&settings).build().clock_rate(),
        ..Analysis::default()
    };
    check()?;
    rust_estimate(&map, play, settings, &mut result)?;
    check()?;
    Ok(Projection {
        pp: result.pp,
        fc: result.fc,
        stars: result.stars,
        max_combo: result.max_combo,
        rate: result.rate,
    })
}

const LIMIT: usize = 100;
const DECAY: f64 = 0.95;

#[derive(Clone, Copy, Debug)]
struct Slot {
    pp: f64,
    weight: f64,
    /// 此名次之前的所有成绩各后移一名时，累计损失的加权 PP。
    shift_cost: f64,
}

/// 仅保存同一玩家、同一模式的榜单摘要。每次预估独立替换一个难度，不累加预估结果。
#[derive(Clone, Debug)]
pub struct Best {
    by_bid: HashMap<u32, usize>,
    slots: Box<[Slot]>,
}

impl Best {
    pub fn new(plays: &[Play]) -> Option<Self> {
        let first = plays.first()?;
        if plays.len() > LIMIT || first.user_id == 0 || first.ruleset_id >= 4 {
            return None;
        }
        // 服务端和缓存的顺序都不作为计算依据。难度 ID 才能区分同一谱面集的不同难度。
        let mut rows = [(0, 0.); LIMIT];
        for (row, p) in rows.iter_mut().zip(plays) {
            let pp = p.pp?;
            if p.user_id != first.user_id
                || p.ruleset_id != first.ruleset_id
                || !p.passed
                || p.beatmap.id == 0
                || !pp.is_finite()
                || pp < 0.
            {
                return None;
            }
            *row = (p.beatmap.id, pp);
        }
        rows[..plays.len()].sort_unstable_by(|a, b| b.1.total_cmp(&a.1));
        let mut by_bid = HashMap::with_capacity(plays.len());
        // 榜单不足 100 条时保留一个 0 PP 空位；满榜时新成绩挤掉原第 100 名。
        let len = (plays.len() + 1).min(LIMIT);
        let mut slots = Vec::with_capacity(len);
        let mut weight = 1.;
        let mut shift_cost = 0.;
        for &(bid, pp) in &rows[..len] {
            if bid != 0 && by_bid.insert(bid, slots.len()).is_some() {
                return None;
            }
            slots.push(Slot {
                pp,
                weight,
                shift_cost,
            });
            shift_cost += pp * weight * (1. - DECAY);
            weight *= DECAY;
        }
        Some(Self {
            by_bid,
            slots: slots.into_boxed_slice(),
        })
    }

    /// 返回预计名次（从 1 开始）及当前 BP100 加权总和的增量。不计奖励 PP 和榜外成绩。
    pub fn gain(&self, bid: u32, fc: f64) -> Option<(usize, f64)> {
        if bid == 0 || !fc.is_finite() || fc <= 0. {
            return None;
        }
        let removed = self
            .by_bid
            .get(&bid)
            .copied()
            .unwrap_or(self.slots.len() - 1);
        let old = self.slots[removed];
        if fc <= old.pp {
            return None;
        }
        // 同分排在已有成绩后面。只有 [rank, removed) 之间的成绩会后移一名。
        let rank = self.slots[..removed].partition_point(|entry| entry.pp >= fc);
        let new = self.slots[rank];
        let gain = if rank == removed {
            (fc - old.pp) * new.weight
        } else {
            fc * new.weight - old.pp * old.weight - (old.shift_cost - new.shift_cost)
        };
        (gain.is_finite() && gain > 0.).then_some((rank + 1, gain))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::Map;
    use std::fmt::Write;

    fn score(bid: u32, pp: f64) -> Play {
        Play {
            user_id: 42,
            passed: true,
            pp: Some(pp),
            beatmap: Map {
                id: bid,
                beatmapset_id: 8,
                ..Map::default()
            },
            ..Play::default()
        }
    }

    #[test]
    fn projections_use_the_raw_chart_and_recorded_speed() {
        let mut raw = String::from(
            "osu file format v14\n[Difficulty]\nCircleSize:4\nOverallDifficulty:8\nApproachRate:9\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n",
        );
        for i in 0..60 {
            writeln!(raw, "{},192,{},1,0", 64 + 128 * (i % 4), 1000 + 180 * i).unwrap();
        }
        let mut play = score(1, 0.);
        play.mods = vec![serde_json::json!({"acronym":"DT", "settings":{"speed_change":1.25}})];
        play.max_combo = 30;
        play.statistics.great = 59;
        play.statistics.miss = 1;
        let result = estimate(raw.as_bytes(), &play, &AtomicBool::new(false)).unwrap();
        assert_eq!(result.rate, 1.25);
        assert_eq!(result.max_combo, 60);
        assert!(result.stars > 0. && result.pp > 0. && result.fc > result.pp);
        assert!(estimate(b"invalid", &play, &AtomicBool::new(false)).is_err());
        let cancelled = estimate(b"", &play, &AtomicBool::new(true)).unwrap_err();
        assert_eq!(cancelled.to_string(), "已取消");
    }

    #[test]
    fn replacing_a_difficulty_keeps_other_difficulties_and_the_original_list() {
        let plays = [score(3, 100.), score(1, 300.), score(2, 200.)];
        let best = Best::new(&plays).unwrap();
        let (rank, gain) = best.gain(3, 250.).unwrap();
        assert_eq!(rank, 2);
        assert!((gain - (50. * 0.95 + 100. * 0.95 * 0.95)).abs() < 1e-9);
        assert_eq!(best.gain(1, 300.), None);
        assert_eq!(best.gain(2, 199.), None);
        assert_eq!(best.gain(3, 110.).unwrap().0, 3);
        assert_eq!(best.gain(4, 200.).unwrap().0, 3);
        let (rank, gain) = best.gain(4, 90.).unwrap();
        assert_eq!(rank, 4);
        assert!((gain - 90. * 0.95f64.powi(3)).abs() < 1e-9);
    }

    #[test]
    fn insertion_and_replacement_match_resorting_the_top_hundred() {
        let plays: Vec<_> = (1..=100).map(|i| score(i, f64::from(501 - i))).collect();
        let best = Best::new(&plays).unwrap();
        let sum = |pp: &[f64]| {
            pp.iter()
                .take(LIMIT)
                .enumerate()
                .map(|(i, p)| p * DECAY.powi(i as i32))
                .sum::<f64>()
        };
        let before = sum(&plays.iter().map(|p| p.pp.unwrap()).collect::<Vec<_>>());
        for (bid, fc) in [
            (100, 512.),
            (150, 401.5),
            (150, 465.),
            (88, 495.5),
            (1, 510.),
        ] {
            let mut pp: Vec<_> = plays
                .iter()
                .filter(|p| p.beatmap.id != bid)
                .map(|p| p.pp.unwrap())
                .collect();
            let expected_rank = pp.iter().filter(|&&p| p >= fc).count() + 1;
            pp.push(fc);
            pp.sort_unstable_by(|a, b| b.total_cmp(a));
            let (rank, delta) = best.gain(bid, fc).unwrap();
            assert_eq!(rank, expected_rank);
            assert!((delta - (sum(&pp) - before)).abs() < 1e-8);
        }
        assert_eq!(best.gain(101, 401.), None);
        assert_eq!(best.gain(101, 400.), None);
    }

    #[test]
    fn invalid_or_mixed_best_lists_have_no_gain_estimate() {
        assert!(Best::new(&[]).is_none());
        for bad in [
            score(0, 80.),
            score(1, 80.),
            score(2, f64::NAN),
            score(2, -1.),
            Play {
                pp: None,
                ..score(2, 80.)
            },
            Play {
                user_id: 5,
                ..score(2, 80.)
            },
            Play {
                ruleset_id: 1,
                ..score(2, 80.)
            },
            Play {
                passed: false,
                ..score(2, 80.)
            },
        ] {
            assert!(Best::new(&[score(1, 100.), bad]).is_none());
        }
        let best = Best::new(&[score(1, 100.)]).unwrap();
        assert_eq!(best.gain(0, 200.), None);
        assert_eq!(best.gain(2, f64::INFINITY), None);
    }
}
