//! 公开资料的每日样本。仅随用户原本的资料查询写入，离线回退不产生新的日期。
use super::{Overview, cache, store};
use anyhow::{Result, ensure};
use chrono::{Datelike, Local, NaiveDate};
use serde::{Deserialize, Serialize};
use std::{io::Read, path::Path};

const LIMIT: usize = 732;
const BYTES: u64 = 256 * 1024;
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Entry {
    pub day: NaiveDate,
    pub pp: Option<f64>,
    pub world: Option<u32>,
    pub region: Option<u32>,
}
#[derive(Default, Serialize, Deserialize)]
struct Log {
    id: u32,
    mode: u8,
    items: Vec<Entry>,
}
fn filename(id: u32, mode: u8) -> String {
    format!("records-{id}-{mode}.json")
}
fn read(path: &Path, id: u32, mode: u8) -> Option<Vec<Entry>> {
    let file = std::fs::File::open(path).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > BYTES {
        return None;
    }
    let mut bytes = vec![];
    file.take(BYTES + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > BYTES {
        return None;
    }
    let log: Log = serde_json::from_slice(&bytes).ok()?;
    (log.id == id
        && log.mode == mode
        && log.items.len() <= LIMIT
        && log.items.windows(2).all(|w| w[0].day < w[1].day)
        && log
            .items
            .iter()
            .all(|e| e.pp.is_none_or(|v| v.is_finite() && v >= 0.)))
    .then_some(log.items)
}
fn write(p: &Path, id: u32, mode: u8, item: Entry) -> Result<()> {
    ensure!(id > 1 && mode < 4, "无效的账号或模式");
    // 由 save_overview 与资料文件一起串行写入，避免两个请求交错覆盖同一天。
    let mut items = read(p, id, mode).unwrap_or_default();
    match items.binary_search_by_key(&item.day, |e| e.day) {
        Ok(i) if items[i] == item => return Ok(()),
        Ok(i) => items[i] = item,
        Err(i) => items.insert(i, item),
    }
    if items.len() > LIMIT {
        items.drain(..items.len() - LIMIT);
    }
    store(p, &serde_json::to_vec(&Log { id, mode, items })?)
}

pub(super) fn record(dir: &Path, info: &Overview, mode: u8) {
    let user = &info.user;
    let Some(stats) = &user.statistics else {
        return;
    };
    let item = Entry {
        day: info.updated.with_timezone(&Local).date_naive(),
        pp: stats.pp.filter(|v| v.is_finite() && *v >= 0.),
        world: stats.global_rank.filter(|v| *v > 0),
        region: stats.country_rank.filter(|v| *v > 0),
    };
    if item.pp.is_some() || item.world.is_some() || item.region.is_some() {
        let _ = write(&dir.join(filename(user.id, mode)), user.id, mode, item);
    }
}

pub(crate) fn for_year(id: u32, mode: u8, year: i32) -> Vec<Entry> {
    if id <= 1 || mode >= 4 {
        return Vec::new();
    }
    let mut history = read(&cache(&filename(id, mode)), id, mode).unwrap_or_default();
    history.retain(|e| e.day.year() == year);
    history
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn superseded_fetch_cannot_roll_back_cached_profile_or_daily_record() -> Result<()> {
        use crate::profile::{Source, Stats, compose, save_overview};
        use std::sync::atomic::{AtomicBool, Ordering};
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("player.json");
        let history = dir.path().join(filename(42, 0));
        let old = AtomicBool::new(false);
        let new = AtomicBool::new(false);
        let mut slow = compose("test", Source::Web, None, &[]);
        slow.user.id = 42;
        slow.user.statistics = Some(Stats {
            pp: Some(301.),
            ..Default::default()
        });
        let mut latest = slow.clone();
        latest.user.statistics.as_mut().unwrap().pp = Some(320.);
        // A 读到资料后等待成绩。B 刷新并保存，随后 A 才完成。
        old.store(true, Ordering::Release);
        save_overview(&file, &latest, 0, &new)?;
        assert!(save_overview(&file, &slow, 0, &old).is_err());
        let cached: Overview = serde_json::from_slice(&std::fs::read(&file)?)?;
        assert_eq!(cached.user.statistics.unwrap().pp, Some(320.));
        let items = read(&history, 42, 0).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].pp, Some(320.));
        // 跨天后收到新资料，保留真实响应日期，离线回退不会新增样本。
        latest.updated += chrono::TimeDelta::days(2);
        save_overview(&file, &latest, 0, &new)?;
        let items = read(&history, 42, 0).unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(
            items[1].day,
            latest.updated.with_timezone(&Local).date_naive()
        );
        Ok(())
    }

    #[test]
    fn records_replace_the_same_local_day_and_keep_real_gaps() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("records.json");
        let first = NaiveDate::from_ymd_opt(2025, 12, 30).unwrap();
        let later = first + chrono::Days::new(8);
        let make = |day, pp| Entry {
            day,
            pp: Some(pp),
            world: None,
            region: None,
        };
        write(&file, 42, 0, make(later, 310.))?;
        write(&file, 42, 0, make(first, 301.))?;
        write(&file, 42, 0, make(later, 320.))?;
        assert_eq!(
            read(&file, 42, 0),
            Some(vec![make(first, 301.), make(later, 320.)])
        );
        assert!(read(&file, 11, 0).is_none());
        assert!(read(&file, 42, 1).is_none());
        let items = (0..LIMIT)
            .map(|i| make(first + chrono::Days::new(i as u64), 100.))
            .collect();
        store(
            &file,
            &serde_json::to_vec(&Log {
                id: 42,
                mode: 0,
                items,
            })?,
        )?;
        write(
            &file,
            42,
            0,
            make(first + chrono::Days::new(LIMIT as u64), 350.),
        )?;
        let rows = read(&file, 42, 0).unwrap();
        assert_eq!(rows.len(), LIMIT);
        assert_eq!(rows[0].day, first.succ_opt().unwrap());
        std::fs::write(&file, vec![0; BYTES as usize + 1])?;
        assert!(read(&file, 42, 0).is_none());
        Ok(())
    }
}
