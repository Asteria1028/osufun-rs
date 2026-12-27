//! 从当前局出发，按实际玩法、谱面版本及账号查找两种常用对照。
//! 仅在选中成绩时读取索引中的元数据。用户点对比后，播放器才解析两局录像。
use super::{Store, query::Entry};
use crate::lazer::{realm::check_cancel, scores::Local};
use anyhow::{Result, ensure};
use std::sync::atomic::AtomicBool;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Attempt {
    key: i64,
    time: (i64, u32),
    pub score: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Choices {
    pub previous: Option<Attempt>,
    pub highest: Option<Attempt>,
}

impl Choices {
    pub fn available(row: &Entry) -> bool {
        row.replay && !row.legacy && row.attempts > 1 && row.map.key > 0
    }
}

// 复用 history_by_chart，避免对整张成绩表排序或逐局加载操作帧。
// 同一账号可能指向不同的 RealmUser 行，沿用列表的 actor 识别玩家。
const CANDIDATES: &str = "SELECT b.key, b.time, b.nanos, b.score, b.grade >= 0,
    (b.time,b.nanos) < (a.time,a.nanos)
    FROM results a JOIN results b ON b.hash=a.hash AND b.mode=a.mode AND b.actor=a.actor
    WHERE a.key=?1 AND a.legacy=0 AND a.replay
      AND b.legacy=0 AND b.replay AND (b.time,b.nanos) <> (a.time,a.nanos)";

impl Store {
    pub fn comparisons(&self, key: i64, cancel: &AtomicBool) -> Result<Choices> {
        check_cancel(cancel)?;
        let mut stmt = self.db.prepare_cached(CANDIDATES)?;
        let mut rows = stmt.query([key])?;
        let mut choices = Choices::default();
        while let Some(row) = rows.next()? {
            check_cancel(cancel)?;
            let item = Attempt {
                key: row.get(0)?,
                time: (row.get(1)?, row.get(2)?),
                score: row.get(3)?,
            };
            if row.get::<_, bool>(5)?
                && choices
                    .previous
                    .is_none_or(|old| (item.time, item.key) > (old.time, old.key))
            {
                choices.previous = Some(item);
            }
            if row.get::<_, bool>(4)?
                && choices.highest.is_none_or(|old| {
                    (item.score, item.time, item.key) > (old.score, old.time, old.key)
                })
            {
                choices.highest = Some(item);
            }
        }
        Ok(choices)
    }

    pub fn opponent(&self, key: i64, target: Attempt, cancel: &AtomicBool) -> Result<Local> {
        // 后台可能已更新索引。不能用过期的行号打开另一局，或把已删除的录像换成其他局。
        let options = self.comparisons(key, cancel)?;
        ensure!(
            options.previous == Some(target) || options.highest == Some(target),
            "对照成绩已变化，请刷新后重新选择"
        );
        self.local(target.key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lazer::practice::fixture;

    #[test]
    fn quick_comparison_only_probes_the_selected_chart() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let db = fixture(tmp.path())?;
        let cancel = AtomicBool::new(false);
        let plan = db
            .db
            .prepare(&format!("EXPLAIN QUERY PLAN {CANDIDATES}"))?
            .query_map([2], |r| r.get::<_, String>(3))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        assert!(plan.iter().any(|line|
            line.contains("history_by_chart") && line.contains("hash=? AND mode=?")
        ), "{plan:?}");
        assert!(
            !plan
                .iter()
                .any(|line| line.contains("SCAN ") || line.contains("TEMP B-TREE")),
            "{plan:?}"
        );
        let start = std::time::Instant::now();
        for _ in 0..256 {
            let choice = db.comparisons(2, &cancel)?;
            assert_eq!(choice.previous, choice.highest);
            assert_eq!(choice.previous.unwrap().key, 4);
        }
        println!(
            "256 chart lookups: {:?}, {} B per selected score",
            start.elapsed(),
            std::mem::size_of::<Choices>()
        );
        Ok(())
    }

    #[test]
    fn recent_and_highest_match_the_player_mode_and_exact_map() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let db = fixture(tmp.path())?;
        let cancel = AtomicBool::new(false);
        db.db.execute_batch("
          INSERT INTO owners VALUES(3,42,'Previous name'),(4,99,'Tester');
          UPDATE plays SET time=100,nanos=10,score=900000,hash=printf('%064x',2) WHERE key BETWEEN 1 AND 12;
          UPDATE plays SET nanos=9,grade=-1,score=990000 WHERE key=1;
          UPDATE plays SET time=200,score=950000 WHERE key=3;
          UPDATE plays SET time=99,owner=3,score=960000 WHERE key=4;
          UPDATE plays SET nanos=8,owner=4,score=999999 WHERE key=5;
          UPDATE plays SET nanos=8,mode=2,score=999999 WHERE key=6;
          UPDATE plays SET nanos=8,replay=0,score=999999 WHERE key=7;
          UPDATE plays SET nanos=8,legacy=1,score=999999 WHERE key=8;
          UPDATE plays SET nanos=8,score=999999,hash=printf('%064x',100) WHERE key=9;
          UPDATE plays SET score=999999 WHERE key=10;
        ")?;
        let choices = db.comparisons(2, &cancel)?;
        let previous = choices.previous.unwrap();
        let highest = choices.highest.unwrap();
        assert_eq!((previous.key, highest.key), (1, 4));
        assert_eq!(db.opponent(2, highest, &cancel)?.owner, "Previous name");
        assert_eq!(
            db.opponent(2, previous, &cancel)?
                .time
                .timestamp_subsec_nanos(),
            9
        );
        assert_eq!(db.comparisons(4, &cancel)?.previous, None);
        assert_eq!(db.comparisons(6, &cancel)?, Choices::default());
        assert_eq!(db.comparisons(7, &cancel)?, Choices::default());
        assert_eq!(db.comparisons(8, &cancel)?, Choices::default());
        db.db.execute("UPDATE plays SET replay=0 WHERE key=4", [])?;
        assert!(db.opponent(2, highest, &cancel).is_err());
        assert_eq!(db.comparisons(2, &cancel)?.highest.unwrap().key, 3);
        assert!(db.comparisons(2, &AtomicBool::new(true)).is_err());
        Ok(())
    }
}
