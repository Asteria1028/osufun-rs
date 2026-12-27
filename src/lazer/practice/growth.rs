//! 按成绩完成时的本地日期归档。只使用本机留存的成绩，不把单局 PP 当成账号总 PP。
use super::{Store, check_cancel};
use anyhow::{Result, ensure};
use chrono::{Datelike, Days, Local, NaiveDate, TimeZone};
use rusqlite::params;
use std::sync::atomic::AtomicBool;

#[derive(Clone, Copy, Default, Debug)]
pub struct Summary {
    pub active: usize,
    pub plays: usize,
    pub passed: usize,
    pub timed: usize,
    pub seconds: u64,
    pub first_fc: usize,
    pub improved: usize,
    pub peak_pp: Option<f64>,
    pub with_pp: usize,
    pub rated: usize,
    acc_sum: f64,
    stars_sum: f64,
}

impl Summary {
    pub fn accuracy(self) -> Option<f64> {
        if self.plays == 0 {
            return None;
        }
        Some(self.acc_sum * 100. / self.plays as f64)
    }

    pub fn stars(self) -> Option<f64> {
        if self.rated == 0 {
            return None;
        }
        Some(self.stars_sum / self.rated as f64)
    }

    fn merge(&mut self, day: &Self) {
        self.active += day.active;
        self.plays += day.plays;
        self.passed += day.passed;
        self.timed += day.timed;
        self.seconds += day.seconds;
        self.first_fc += day.first_fc;
        self.improved += day.improved;
        if let Some(pp) = day.peak_pp {
            self.peak_pp = Some(pp.max(self.peak_pp.unwrap_or(pp)));
        }
        self.with_pp += day.with_pp;
        self.rated += day.rated;
        self.acc_sum += day.acc_sum;
        self.stars_sum += day.stars_sum;
    }
}

pub struct Growth {
    pub year: i32,
    pub previous: Option<i32>,
    pub next: Option<i32>,
    pub today: NaiveDate,
    pub first: NaiveDate,
    pub last: NaiveDate,
    pub latest: Option<NaiveDate>,
    pub longest: usize,
    pub annual: Summary,
    // 两端各加六天，使跨年自然周和年初最近七天仍是完整的区间。
    days: Vec<Summary>,
}

impl Growth {
    pub fn selected(&self, choice: Option<NaiveDate>) -> NaiveDate {
        choice
            .filter(|d| d.year() == self.year && *d <= self.today)
            .or(self.latest)
            .unwrap_or(self.today.min(self.last))
    }

    pub fn day(&self, day: NaiveDate) -> Summary {
        let i = (day - self.first).num_days() + 6;
        self.days.get(i as usize).copied().unwrap_or_default()
    }

    pub fn range(&self, start: NaiveDate, end: NaiveDate) -> Summary {
        let mut sum = Summary::default();
        for day in start
            .max(self.first - Days::new(6))
            .iter_days()
            .take_while(|d| *d <= end.min(self.last + Days::new(6)))
        {
            sum.merge(&self.day(day));
        }
        sum
    }
}

fn midnight(day: NaiveDate) -> i64 {
    let zero = day.and_hms_opt(0, 0, 0).unwrap();
    if let Some(t) = Local.from_local_datetime(&zero).earliest() {
        return t.timestamp();
    }
    // 少数地区在午夜进入夏令时，甚至曾经跳过一整天。找当天或之后的第一秒。
    let utc = zero.and_utc().timestamp();
    let (mut lo, mut hi) = (utc - 86400, utc + 86400);
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if Local
            .timestamp_opt(mid, 0)
            .single()
            .is_some_and(|t| t.date_naive() < day)
        {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    lo
}

/// 当天的前闭后开时间范围，历史筛选和日历共用相同边界。不假设每天都长 24 小时。
pub fn day_bounds(day: NaiveDate) -> (i64, i64) {
    (midnight(day), day.succ_opt().map_or(i64::MAX, midnight))
}

// 按谱面分组，只需保存当前谱面的历史最高分和首次 FC 标记。指定 hash 索引避免
// SQLite 在每个谱面下反复扫描整个模式的时间索引；排序只发生在单张谱面内部。
const SCORES: &str = "
    SELECT a.hash,p.time,p.grade>=0,p.acc,p.score,p.full,p.pp,m.seconds,
           CASE WHEN m.mode=p.mode THEN m.stars END
      FROM summary a
      LEFT JOIN maps m ON m.key=(SELECT key FROM maps WHERE hash=a.hash ORDER BY key LIMIT 1)
      CROSS JOIN plays p INDEXED BY history_by_chart ON p.hash=a.hash AND p.mode=?1
      CROSS JOIN mine t ON t.key=p.key
     WHERE p.time<?2
     ORDER BY a.hash,p.time,p.nanos,p.key";

impl Store {
    pub fn growth(&self, mode: u8, year: i32, cancel: &AtomicBool) -> Result<Growth> {
        check_cancel(cancel)?;
        ensure!(
            self.scope.as_ref().is_some_and(|(_, m)| *m == mode),
            "请先选择玩家和模式"
        );
        let today = Local::now().date_naive();
        let year = if year == 0 { today.year() } else { year };
        ensure!((1900..=today.year()).contains(&year), "请选择有效年份");
        let first = NaiveDate::from_ymd_opt(year, 1, 1).unwrap();
        let last = NaiveDate::from_ymd_opt(year, 12, 31).unwrap();
        // 一次性换算午夜时间，避免每局都触发本地时区查询。
        let bounds = (first - Days::new(6))
            .iter_days()
            .take(last.ordinal() as usize + 13)
            .map(midnight)
            .collect::<Vec<_>>();
        let mut days = vec![Summary::default(); bounds.len() - 1];
        let mut prev = None;
        let mut next = None;
        let mut hash = String::new();
        let mut best = None;
        let mut fc = false;
        let mut statement = self.db.prepare_cached(SCORES)?;
        let mut rows = statement.query(params![mode, day_bounds(today).1])?;
        while let Some(row) = rows.next()? {
            check_cancel(cancel)?;
            let current = row.get_ref(0)?.as_str()?;
            if hash != current {
                hash.clear();
                hash.push_str(current);
                best = None;
                fc = false;
            }
            let time: i64 = row.get(1)?;
            if time < bounds[6] {
                prev = Some(time.max(prev.unwrap_or(time)));
            } else if time >= bounds[6 + last.ordinal() as usize] {
                next = Some(time.min(next.unwrap_or(time)));
            }
            let pass: bool = row.get(2)?;
            let score: i64 = row.get(4)?;
            let full = pass && row.get::<_, Option<bool>>(5)? == Some(true);
            let improved = pass && best.is_some_and(|old| score > old);
            let first_fc = full && !fc;
            // 选定年份之前的成绩也参与去重，否则每年首次游玩都会重新计作突破。
            if pass {
                best = Some(score.max(best.unwrap_or(score)));
            }
            fc |= full;
            let i = bounds.partition_point(|t| *t <= time);
            let Some(day) = i.checked_sub(1).and_then(|i| days.get_mut(i)) else {
                continue;
            };
            day.active = 1;
            day.plays += 1;
            day.acc_sum += row.get::<_, f64>(3)?;
            day.passed += usize::from(pass);
            day.improved += usize::from(improved);
            day.first_fc += usize::from(first_fc);
            if pass {
                if let Some(pp) = row
                    .get::<_, Option<f64>>(6)?
                    .filter(|v| v.is_finite() && *v >= 0.)
                {
                    day.peak_pp = Some(pp.max(day.peak_pp.unwrap_or(pp)));
                    day.with_pp += 1;
                }
                if let Some(seconds) = row.get::<_, Option<u32>>(7)?.filter(|v| *v > 0) {
                    day.timed += 1;
                    day.seconds += u64::from(seconds);
                }
            }
            if let Some(stars) = row
                .get::<_, Option<f64>>(8)?
                .filter(|s| s.is_finite() && *s > 0.)
            {
                day.stars_sum += stars;
                day.rated += 1;
            }
        }
        check_cancel(cancel)?;
        let mut annual = Summary::default();
        let mut latest = None;
        let (mut longest, mut streak) = (0, 0);
        for (i, day) in days[6..days.len() - 6].iter().enumerate() {
            annual.merge(day);
            if day.plays > 0 {
                latest = Some(first + Days::new(i as u64));
                streak += 1;
                longest = longest.max(streak);
            } else {
                streak = 0;
            }
        }
        let local_year = |time| Local.timestamp_opt(time, 0).single().map(|t| t.year());
        Ok(Growth {
            year,
            previous: prev.and_then(local_year).filter(|year| *year >= 1900),
            next: next
                .and_then(local_year)
                .or((year < today.year()).then_some(today.year())),
            today,
            first,
            last,
            latest,
            longest,
            annual,
            days,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lazer::practice::{
        fixture,
        query::{Page, Query},
    };

    fn date(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    #[test]
    fn local_midnights_follow_calendar_dates() {
        for d in date(2024, 1, 1).iter_days().take(366) {
            let (first, next) = day_bounds(d);
            assert_eq!(Local.timestamp_opt(first, 0).unwrap().date_naive(), d);
            assert_eq!(Local.timestamp_opt(next - 1, 0).unwrap().date_naive(), d);
            assert_eq!(day_bounds(d.succ_opt().unwrap()).0, next);
        }
    }

    #[test]
    fn isolated_history_tracks_breakthroughs_across_years_and_weighs_by_play() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut store = fixture(dir.path())?;
        let cancel = AtomicBool::new(false);
        assert!(store.growth(0, 0, &cancel).is_err());
        let jan = date(2024, 1, 1);
        let leap = date(2024, 2, 29);
        let (start, next) = day_bounds(jan);
        let db = &store.db;
        db.execute_batch("
            DELETE FROM plays WHERE key>9;
            UPDATE plays SET hash=printf('%064x',1),acc=0.9,grade=2,score=200,full=1,pp=55;
            UPDATE plays SET score=150 WHERE key=1;
            UPDATE plays SET hash=printf('%064x',4),pp=NULL WHERE key IN (4,8);
            UPDATE plays SET grade=-1,full=NULL,pp=1000,score=999,hash=printf('%064x',500) WHERE key=5;
            UPDATE plays SET owner=2 WHERE key=6;
            UPDATE plays SET mode=1 WHERE key=7;
            UPDATE plays SET score=250,acc=1.0,pp=270 WHERE key=8;
            UPDATE maps SET mode=1 WHERE key=4;")?;
        db.execute(
            "UPDATE plays SET time=CASE key WHEN 1 THEN ?1-1 WHEN 5 THEN ?2-1 WHEN 8 THEN ?3 WHEN 9 THEN ?4 ELSE ?1 END",
            params![start,next,midnight(leap),midnight(date(2025,1,1))],
        )?;
        let mut q = Query {
            page: Page::Stats,
            actor: "id:42".into(),
            ..Default::default()
        };
        store.search(&q, &cancel)?;
        assert!(store.growth(1, 2024, &cancel).is_err());
        assert!(store.growth(0, 2024, &AtomicBool::new(true)).is_err());
        let g = store.growth(0, 2024, &cancel)?;
        assert_eq!((g.previous, g.next), (Some(2023), Some(2025)));
        assert_eq!(g.selected(None), leap);
        assert_eq!(g.selected(Some(jan)), jan);
        assert_eq!(g.selected(Some(date(2025, 1, 1))), leap);
        assert_eq!((g.latest, g.longest, g.annual.active), (Some(leap), 1, 2));
        let a = g.day(jan);
        assert_eq!((a.plays, a.passed, a.first_fc, a.improved), (4, 3, 1, 1));
        assert_eq!(
            (a.with_pp, a.peak_pp, a.timed, a.seconds),
            (2, Some(55.), 3, 390)
        );
        assert_eq!((a.rated, a.stars()), (2, Some(5.5)));
        assert_eq!(g.range(jan - Days::new(6), jan).plays, 5);
        assert_eq!(g.range(jan, date(2024, 1, 31)).plays, 4);
        assert_eq!(
            (g.annual.plays, g.annual.first_fc, g.annual.improved),
            (5, 1, 2)
        );
        assert_eq!(g.annual.peak_pp, Some(270.));
        assert!((g.annual.accuracy().unwrap() - 92.).abs() < 1e-7);
        q.page = Page::History;
        q.day = Some(jan);
        assert_eq!(store.search(&q, &cancel)?.total, a.plays);
        q.day = Some(leap);
        assert_eq!(store.search(&q, &cancel)?.total, g.day(leap).plays);
        q.actor = "id:51".into();
        store.search(&q, &cancel)?;
        let other = store.growth(0, 2024, &cancel)?;
        assert_eq!((other.annual.plays, other.annual.first_fc), (1, 1));
        assert_eq!(other.day(leap).accuracy(), None);
        Ok(())
    }
}
