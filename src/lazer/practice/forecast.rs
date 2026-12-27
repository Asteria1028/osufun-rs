//! 批量 PP 估算只在用户按收益排序时运行。按小批提交缓存，取消后再次查询可复用已完成的成绩。
use super::{Store, history, query::Window};
use crate::{
    lazer::{
        realm::{check_cancel, read_stored},
        scores::MAX_CHART,
    },
    performance::practice::{Best, Projection, estimate},
};
use anyhow::{Context, Result};
use rusqlite::{OptionalExtension, params};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

#[derive(Default)]
pub struct Progress {
    pub done: AtomicUsize,
    pub total: AtomicUsize,
}

#[derive(Clone, Copy, Default, Debug)]
pub struct Estimate {
    pub values: Projection,
    pub gain: Option<(usize, f64)>,
}

// Loved、未上架以及本机难度不计入官网排名。当前榜单也必须与选择的玩家、模式一致。
fn weighted(best: Option<&Best>, status: i32, bid: u32, fc: f64) -> Option<(usize, f64)> {
    best.filter(|_| matches!(status, 1 | 2))?.gain(bid, fc)
}

impl Store {
    pub fn projection(&self, key: i64, cancel: &AtomicBool) -> Result<Projection> {
        check_cancel(cancel)?;
        let mut previous = self
            .db
            .prepare_cached("SELECT pp,fc,stars,combo,rate FROM predictions WHERE key=?1")?;
        if let Some(found) = previous
            .query_row([key], |r| {
                Ok(Projection {
                    pp: r.get(0)?,
                    fc: r.get(1)?,
                    stars: r.get(2)?,
                    max_combo: r.get(3)?,
                    rate: r.get(4)?,
                })
            })
            .optional()?
        {
            return Ok(found);
        }
        let play = history::play(&self.db, &self.root, key)?;
        let hash = &play.local.as_ref().context("成绩没有谱面信息")?.hash;
        let bytes = read_stored(&self.root, hash, "谱面", MAX_CHART, cancel)?;
        let v = estimate(&bytes, &play, cancel)?;
        self.db
            .prepare_cached(
                "INSERT OR REPLACE INTO predictions(key,pp,fc,stars,combo,rate)
            VALUES(?1,?2,?3,?4,?5,?6)",
            )?
            .execute(params![key, v.pp, v.fc, v.stars, v.max_combo, v.rate])?;
        Ok(v)
    }

    pub fn estimate_one(
        &self,
        key: i64,
        bid: u32,
        status: i32,
        best: Option<&Best>,
        cancel: &AtomicBool,
    ) -> Result<Estimate> {
        let values = self.projection(key, cancel)?;
        let gain = weighted(best, status, bid, values.fc);
        Ok(Estimate { values, gain })
    }

    pub fn rank_selection(
        &self,
        total: usize,
        best: Option<&Best>,
        cancel: &AtomicBool,
        progress: &Progress,
    ) -> Result<Window> {
        const CHUNK: usize = 24;
        progress.total.store(total, Ordering::Relaxed);
        let mut done = 0;
        while done < total {
            check_cancel(cancel)?;
            let tx = self.db.unchecked_transaction()?;
            {
                let mut stmt=tx.prepare_cached("SELECT s.idx,s.score_key,m.bid,m.status FROM selection s JOIN maps m ON m.key=s.map_key
                  WHERE s.idx>?1 ORDER BY s.idx LIMIT ?2")?;
                let keys = stmt
                    .query_map(params![done, CHUNK], |r| {
                        Ok((
                            r.get::<_, usize>(0)?,
                            r.get::<_, i64>(1)?,
                            r.get::<_, u32>(2)?,
                            r.get::<_, i32>(3)?,
                        ))
                    })?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                if keys.is_empty() {
                    break;
                }
                let mut update = tx.prepare_cached(
                    "UPDATE selection SET pp=?1,fc=?2,gain=?3,place=?4 WHERE idx=?5",
                )?;
                for (idx, key, bid, status) in keys {
                    check_cancel(cancel)?;
                    if let Ok(v) = self.estimate_one(key, bid, status, best, cancel) {
                        let (place, gain) = v.gain.unzip();
                        update.execute(params![v.values.pp, v.values.fc, gain, place, idx])?;
                    }
                    done = idx;
                    progress.done.store(done, Ordering::Relaxed);
                }
            }
            check_cancel(cancel)?;
            tx.commit()?;
        }
        check_cancel(cancel)?;
        let order = if best.is_some() { "gain DESC," } else { "" };
        let tx = self.db.unchecked_transaction()?;
        tx.execute_batch(&format!(
            "
            CREATE TEMP TABLE ranked AS SELECT * FROM selection;
            DELETE FROM selection;
            INSERT INTO selection(map_key,score_key,attempts,pp,fc,gain,place)
              SELECT map_key,score_key,attempts,pp,fc,gain,place FROM ranked
              ORDER BY {order}(fc-pp) DESC,idx;
            DROP TABLE ranked;"
        ))?;
        check_cancel(cancel)?;
        tx.commit()?;
        self.window(0, total)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        lazer::practice::{
            fixture,
            query::{Page, Query},
        },
        profile::{Map, Play},
    };
    #[test]
    fn rank_uses_only_ranked_maps_and_persists_predictions() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let mut db = fixture(temp.path())?;
        let query = Query {
            page: Page::Near,
            actor: "id:42".into(),
            ..Default::default()
        };
        let off = AtomicBool::new(false);
        let total = db.search(&query, &off)?.total;
        db.db.execute_batch(
            "INSERT INTO predictions SELECT key,100,100+key,5,120,1 FROM plays;
            UPDATE maps SET status=4 WHERE bid=299;",
        )?;
        let progress = Progress::default();
        assert!(
            db.rank_selection(total, None, &AtomicBool::new(true), &progress)
                .is_err()
        );
        let regular = db.rank_selection(total, None, &off, &progress)?;
        assert_eq!(regular.rows[0].score_key, 299);
        let best = Best::new(&[Play {
            user_id: 42,
            beatmap: Map {
                id: 298,
                ..Default::default()
            },
            pp: Some(430.),
            passed: true,
            ..Default::default()
        }])
        .unwrap();
        let weighted = db.rank_selection(total, Some(&best), &off, &progress)?;
        assert_eq!(weighted.rows[0].score_key, 297);
        assert_eq!(weighted.rows[0].place, Some(2));
        assert_eq!(progress.done.load(Ordering::Relaxed), total);
        db.db.execute("DELETE FROM plays WHERE key=1", [])?;
        assert_eq!(
            db.db
                .query_row("SELECT COUNT(*) FROM predictions WHERE key=1", [], |r| r
                    .get::<_, i64>(0))?,
            0
        );
        Ok(())
    }
}

#[test]
#[ignore = "只读本机成绩和谱面，临时库上复核批量估算开销"]
fn local_practice_forecast() -> Result<()> {
    use super::query::{Page, Query};
    use std::time::Instant;
    let dir = tempfile::tempdir()?;
    let mut db = Store::at(
        crate::lazer::Location::default().resolve()?,
        &dir.path().join("forecast.sqlite3"),
    )?;
    let cancel = AtomicBool::new(false);
    db.refresh(false, &cancel)?;
    let Some(account) = db.accounts()?.into_iter().next() else {
        return Ok(());
    };
    let q = Query {
        actor: account.actor,
        page: Page::Near,
        ..Default::default()
    };
    let rows = db.search(&q, &cancel)?;
    let progress = Progress::default();
    let started = Instant::now();
    let cold = db.rank_selection(rows.total, None, &cancel, &progress)?;
    let first = started.elapsed();
    let ready: usize = db
        .db
        .query_row("SELECT count(*) FROM predictions", [], |r| r.get(0))?;
    let started = Instant::now();
    let warm = db.rank_selection(rows.total, None, &cancel, &progress)?;
    println!(
        "{} candidates, {ready} estimated, first {first:?}, cache {:?}",
        rows.total,
        started.elapsed()
    );
    assert_eq!(cold.rows.len(), warm.rows.len());
    assert!(
        cold.rows
            .iter()
            .zip(warm.rows.iter())
            .all(|(a, b)| a.score_key == b.score_key && a.fc == b.fc)
    );
    Ok(())
}
