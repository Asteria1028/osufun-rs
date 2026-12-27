//! 仅在玩家要求补全时读取原始谱面。图的计数可按内容哈希复用，
//! 成绩是否满连则要逐局核对，不能将同一张图上不同玩家的结果混用。
use super::{Store, forecast::Progress};
use crate::{
    lazer::{
        realm::{check_cancel, read_stored},
        scores::MAX_CHART,
    },
    preview::recording::combo_counts,
    profile::Judgments,
};
use anyhow::Result;
use rusqlite::{Connection, params};
use std::sync::atomic::{AtomicBool, Ordering};

const BATCH: usize = 16;
// 即使没有 ANALYZE 统计也要按哈希查找。只按模式扫描在大曲库上会为每条
// 候选成绩重扫数万张图。先按账号和哈希聚合，再为每个候选谱面查一次索引。
const CANDIDATES: &str = "INSERT INTO combo_work(hash,n)
    SELECT p.hash,count(*) FROM results p
    WHERE p.actor=?1 AND p.mode=0 AND p.grade>=0 AND p.misses=0 AND p.possible IS NULL
    GROUP BY p.hash
    HAVING EXISTS(SELECT 1 FROM maps m INDEXED BY maps_hash WHERE m.hash=p.hash AND m.mode=0)";

#[derive(Debug, Default, Clone)]
pub struct Report {
    pub charts: usize,
    pub cached: usize,
    pub updated: usize,
    pub confirmed: usize,
    pub unresolved: usize,
    reasons: std::collections::BTreeMap<&'static str, usize>,
}

impl Report {
    fn skip(&mut self, why: &'static str, count: usize) {
        self.unresolved += count;
        *self.reasons.entry(why).or_default() += count;
    }
}

#[derive(Debug, Clone, Copy)]
struct Counts {
    objects: u32,
    sliders: u32,
    ticks: u32,
}

impl Counts {
    fn maximum(self) -> Option<u32> {
        // 普通 lazer 为头判定 + 刻度/折返 + 尾。CL 为头部大刻度 +
        // 刻度/折返 + 滑条总判定，小尾点不再加连击。理论上限相同。
        let n = self
            .objects
            .checked_add(self.sliders)?
            .checked_add(self.ticks)?;
        (self.objects > 0 && self.sliders <= self.objects && n <= 500_000).then_some(n)
    }
}

struct Job {
    hash: String,
    plays: usize,
    cached: bool,
    counts: Option<Counts>,
}

// 只接受不会增删物件或重写连击规则的已知 Mods。
fn classic(mods: &str) -> Result<bool, &'static str> {
    if mods.is_empty() {
        return Ok(false);
    }
    let values: Vec<serde_json::Value> = serde_json::from_str(mods).map_err(|_| "Mods 格式无效")?;
    let mut cl = false;
    for m in values {
        match m["acronym"]
            .as_str()
            .or_else(|| m.as_str())
            .ok_or("Mods 缩写缺失")?
        {
            "CL" => {
                let setting = &m["settings"]["no_slider_head_accuracy"];
                cl = setting.is_null() || setting.as_bool().ok_or("CL 设置无效")?;
            }
            // 旧版 ScoreV2 使用 SV2 或 V2 标记，只改变计分，不增删连击节点。
            "SV2" | "V2" => {}
            "NM" | "HD" | "HR" | "EZ" | "DT" | "NC" | "HT" | "DC" | "FL" | "NF" | "SO" | "PF"
            | "SD" | "TD" | "MR" | "DA" | "WU" | "WD" | "AS" | "BL" => {}
            "AP" | "RX" | "AT" | "CN" => return Err("自动操作 Mods"),
            _ => return Err("特殊或未知 Mods"),
        }
    }
    Ok(cl)
}

// 旧成绩可能根本没有记录滑条细项。未提供和明确记录为零不能混用。
#[derive(serde::Deserialize)]
struct Recorded {
    large_tick_hit: Option<u32>,
    slider_tail_hit: Option<u32>,
    #[serde(flatten)]
    main: Judgments,
}

fn classify(
    counts: Counts,
    combo: u32,
    legacy: bool,
    mods: &str,
    stats: &str,
    maximum: &str,
) -> Result<bool, &'static str> {
    let limit = counts.maximum().ok_or("谱面节点数无效")?;
    let cl = classic(mods)?;
    let recorded = serde_json::from_str::<Recorded>(stats).map_err(|_| "判定数据缺失")?;
    let j = recorded.main;
    let primary = j
        .great
        .checked_add(j.ok)
        .and_then(|v| v.checked_add(j.meh))
        .ok_or("主判定数异常")?;
    if primary != counts.objects {
        return Err("主判定数不等于物件数");
    }
    if j.miss != 0 || j.good != 0 || j.perfect != 0 {
        return Err("判定种类不符");
    }
    if combo == 0 {
        return Err("没有连击记录");
    }
    if combo > limit {
        return Err("连击超过理论值");
    }
    // stable 旧成绩通常只保存主判定，不能从较低的连击推断具体漏点次数。
    let large = counts.ticks + if cl || legacy { counts.sliders } else { 0 };
    let large_seen = recorded
        .large_tick_hit
        .unwrap_or_default()
        .saturating_add(j.large_tick_miss);
    let small_seen = j.small_tick_hit.saturating_add(j.small_tick_miss);
    let tail_hits = recorded.slider_tail_hit.unwrap_or_default();
    if large_seen > large {
        return Err("大刻度数过多");
    }
    if small_seen > counts.sliders || tail_hits > counts.sliders {
        return Err("尾判数过多");
    }
    if !maximum.is_empty() {
        let max = serde_json::from_str::<Judgments>(maximum).map_err(|_| "无法解析最大判定")?;
        if max.great > 0 && max.great != counts.objects
            || max.large_tick_hit > large
            || max.slider_tail_hit > counts.sliders
        {
            return Err("最大判定与谱面不符");
        }
    }
    // 明确的漏大刻度与最高连击冲突。CL 掉小尾点不影响连击，
    // 普通尾判则会少一次加连击，但不等同于断连。
    if combo == limit && j.large_tick_miss > 0 {
        return Err("有断点却达到最大连击");
    }
    if !legacy {
        if (cl && tail_hits > 0) || (!cl && small_seen > 0) {
            return Err("尾判种类与 Mods 不符");
        }
        let large_missing = recorded.large_tick_hit.is_some_and(|n| n != large);
        let tail_missing = !cl
            && recorded
                .slider_tail_hit
                .is_some_and(|n| n != counts.sliders);
        if combo == limit && (large_missing || tail_missing) {
            return Err("滑条命中不完整却达到最大连击");
        }
    }
    if combo < limit
        && (counts.sliders == 0
            || (!legacy
                && large_seen == large
                && j.large_tick_miss == 0
                && (cl || tail_hits == counts.sliders)))
    {
        return Err("判定完整但最高连击不足");
    }
    Ok(combo == limit)
}

fn write_scores(
    db: &Connection,
    actor: &str,
    job: &Job,
    report: &mut Report,
    cancel: &AtomicBool,
) -> Result<()> {
    let Some(counts) = job.counts else {
        report.skip("谱面读取或校验失败", job.plays);
        return Ok(());
    };
    let Some(limit) = counts.maximum() else {
        report.skip("谱面节点数无效", job.plays);
        return Ok(());
    };
    if !job.cached {
        db.prepare_cached(
            "INSERT OR REPLACE INTO combo_cache(hash,objects,sliders,ticks)
            VALUES(?1,?2,?3,?4)",
        )?
        .execute(params![
            job.hash,
            counts.objects,
            counts.sliders,
            counts.ticks
        ])?;
    }
    let mut query = db.prepare_cached(
        "SELECT key,combo,legacy,mods_json,stats,maximum FROM results
        WHERE hash=?1 AND actor=?2 AND mode=0 AND grade>=0 AND misses=0
            AND possible IS NULL AND key>?3 ORDER BY key LIMIT 128",
    )?;
    let mut update = db.prepare_cached(
        "UPDATE plays SET possible=?1,full=COALESCE(full,?2)
        WHERE key=?3 AND possible IS NULL",
    )?;
    let mut after = 0_i64;
    loop {
        check_cancel(cancel)?;
        // 先关闭查询游标再写同一张表。即使反复重试过几千次，
        // 内存中也只需保留当页的键和判断结果。
        let mut changes = Vec::new();
        let mut len = 0;
        {
            let mut rows = query.query(params![job.hash, actor, after])?;
            while let Some(row) = rows.next()? {
                check_cancel(cancel)?;
                len += 1;
                after = row.get(0)?;
                let full = classify(
                    counts,
                    row.get(1)?,
                    row.get(2)?,
                    row.get_ref(3)?.as_str()?,
                    row.get_ref(4)?.as_str()?,
                    row.get_ref(5)?.as_str()?,
                );
                match full {
                    Ok(full) => changes.push((after, full)),
                    Err(reason) => report.skip(reason, 1),
                }
            }
        }
        for (key, full) in changes {
            let n = update.execute(params![limit, full, key])?;
            report.updated += n;
            if full {
                report.confirmed += n;
            }
        }
        if len < 128 {
            break;
        }
    }
    Ok(())
}

impl Store {
    pub fn complete_combos(
        &mut self,
        actor: &str,
        cancel: &AtomicBool,
        progress: &Progress,
    ) -> Result<Report> {
        progress.done.store(0, Ordering::Relaxed);
        progress.total.store(0, Ordering::Relaxed);
        check_cancel(cancel)?;
        self.db.execute_batch(
            "CREATE INDEX IF NOT EXISTS combo_needed ON plays(mode,hash,key,owner)
                WHERE mode=0 AND grade>=0 AND misses=0 AND possible IS NULL;
            CREATE TABLE IF NOT EXISTS combo_cache(
                hash TEXT PRIMARY KEY,objects INTEGER NOT NULL,sliders INTEGER NOT NULL,ticks INTEGER NOT NULL
            ) WITHOUT ROWID;
            CREATE TEMP TABLE IF NOT EXISTS combo_work(hash TEXT PRIMARY KEY,n INTEGER NOT NULL) WITHOUT ROWID;
            DELETE FROM combo_work;")?;
        let charts = self.db.execute(CANDIDATES, [actor])?;
        progress.total.store(charts, Ordering::Release);
        if charts == 0 {
            return Ok(Report::default());
        }
        self.scope = None;
        self.db
            .execute_batch("DELETE FROM mine;DELETE FROM summary;")?;
        let result = self.run_combos(actor, charts, cancel, progress);
        self.db.execute("DELETE FROM combo_work", [])?;
        result
    }

    fn run_combos(
        &self,
        actor: &str,
        charts: usize,
        cancel: &AtomicBool,
        progress: &Progress,
    ) -> Result<Report> {
        let mut report = Report {
            charts,
            ..Default::default()
        };
        let mut cursor = String::new();
        let mut done = 0;
        let mut batch = self.db.prepare_cached(
            "SELECT w.hash,w.n,c.objects,c.sliders,c.ticks FROM combo_work w
            LEFT JOIN combo_cache c ON c.hash=w.hash WHERE w.hash>?1 ORDER BY w.hash LIMIT ?2",
        )?;
        while done < charts {
            check_cancel(cancel)?;
            let mut jobs = batch
                .query_map(params![cursor, BATCH], |row| {
                    let counts = if let Some(objects) = row.get::<_, Option<u32>>(2)? {
                        Some(Counts {
                            objects,
                            sliders: row.get(3)?,
                            ticks: row.get(4)?,
                        })
                    } else {
                        None
                    };
                    Ok(Job {
                        hash: row.get(0)?,
                        plays: row.get(1)?,
                        cached: counts.is_some(),
                        counts,
                    })
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            let Some(last) = jobs.last() else { break };
            cursor.clone_from(&last.hash);
            // 文件校验和滑条计算全部在写事务外逐张进行，仅缓存可靠的计数。
            for job in &mut jobs {
                check_cancel(cancel)?;
                if job.cached {
                    report.cached += 1;
                    continue;
                }
                job.counts = read_stored(&self.root, &job.hash, "谱面", MAX_CHART, cancel)
                    .and_then(|raw| combo_counts(&raw, cancel))
                    .ok()
                    .map(|(objects, sliders, ticks)| Counts {
                        objects,
                        sliders,
                        ticks,
                    });
                check_cancel(cancel)?;
            }
            let tx = self.db.unchecked_transaction()?;
            for job in &jobs {
                check_cancel(cancel)?;
                write_scores(&tx, actor, job, &mut report, cancel)?;
            }
            check_cancel(cancel)?;
            tx.commit()?;
            done += jobs.len();
            progress.done.store(done, Ordering::Release);
        }
        #[cfg(test)]
        if report.unresolved > 0 {
            println!("连击待定 {} 局 · {:?}", report.unresolved, report.reasons);
        }
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lazer::{
        practice::{fixture, query::Query},
        realm::path_for,
    };
    use sha2::{Digest, Sha256};
    use std::{fs, path::Path};

    fn verdict(
        counts: Counts,
        combo: u32,
        legacy: bool,
        mods: &str,
        stats: &str,
        maximum: &str,
    ) -> Option<bool> {
        classify(counts, combo, legacy, mods, stats, maximum).ok()
    }

    const MAP: &str = "osu file format v14
[Difficulty]
SliderMultiplier:1
SliderTickRate:2
[TimingPoints]
0,100,4,2,1,75,1,0
[HitObjects]
100,50,500,2,0,L|220:50,2,120
180,120,800,1,0
240,180,1200,1,0
256,192,1500,8,0,2200
";

    fn install(dir: &Path, raw: &str) -> Result<String> {
        let hash = Sha256::digest(raw.as_bytes())
            .iter()
            .map(|v| format!("{v:02x}"))
            .collect::<String>();
        let path = path_for(dir, &hash)?;
        fs::create_dir_all(path.parent().unwrap())?;
        fs::write(path, raw)?;
        Ok(hash)
    }

    #[test]
    fn candidates_probe_installed_maps_by_hash_without_scanning_the_mode() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut store = fixture(dir.path())?;
        store.complete_combos("id:42", &AtomicBool::new(false), &Progress::default())?;
        let sql = format!("EXPLAIN QUERY PLAN {CANDIDATES}");
        let mut statement = store.db.prepare(&sql)?;
        let plan = statement
            .query_map(["id:42"], |row| row.get::<_, String>(3))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        assert!(
            plan.iter()
                .any(|s| s.contains("maps_hash") && s.contains("hash=?")),
            "{plan:?}"
        );
        assert!(
            !plan
                .iter()
                .any(|s| s.contains("maps_mode") || s.contains("SCAN m ")),
            "{plan:?}"
        );
        Ok(())
    }

    #[test]
    fn maximum_includes_heads_tails_ticks_repeats_and_legacy_timing() -> Result<()> {
        let active = AtomicBool::new(false);
        assert_eq!(combo_counts(MAP.as_bytes(), &active)?, (4, 1, 5));
        let modern = "osu file format v14\n[Difficulty]\nSliderMultiplier:1\nSliderTickRate:1\n[TimingPoints]\n0,500,4,2,1,75,1,0\n100,-50,4,2,1,75,0,0\n[HitObjects]\n100,50,500,2,0,L|340:50,1,240\n";
        assert_eq!(combo_counts(modern.as_bytes(), &active)?, (1, 1, 1));
        assert_eq!(
            combo_counts(modern.replace("v14", "v7").as_bytes(), &active)?,
            (1, 1, 2)
        );
        assert!(
            combo_counts(
                MAP.replace("[Difficulty]", "[General]\nMode:3\n[Difficulty]")
                    .as_bytes(),
                &active
            )
            .is_err()
        );
        assert!(combo_counts(MAP.as_bytes(), &AtomicBool::new(true)).is_err());
        Ok(())
    }

    #[test]
    fn legacy_score_v2_changes_scoring_but_does_not_create_extra_combo_nodes() {
        let counts = Counts {
            objects: 4,
            sliders: 1,
            ticks: 5,
        };
        let raw = r#"{"great":3,"ok":1}"#;
        for mods in [
            r#"["V2"]"#,
            r#"[{"acronym":"SV2"},{"acronym":"HD"}]"#,
            r#"[{"acronym":"CL"},{"acronym":"SV2"}]"#,
        ] {
            assert_eq!(verdict(counts, 10, true, mods, raw, "{}"), Some(true));
            assert_eq!(verdict(counts, 9, true, mods, raw, "{}"), Some(false));
            assert_eq!(verdict(counts, 11, true, mods, raw, "{}"), None);
            assert_eq!(
                verdict(counts, 10, true, mods, r#"{"great":2}"#, "{}"),
                None
            );
        }
        assert_eq!(
            verdict(counts, 10, true, r#"["SV2","AT"]"#, raw, "{}"),
            None
        );
    }

    #[test]
    fn classic_small_tail_and_lazer_tail_use_distinct_rules() {
        let counts = Counts {
            objects: 4,
            sliders: 1,
            ticks: 5,
        };
        let simple = r#"{"great":3,"ok":1}"#;
        let tail = r#"{"great":3,"ok":1,"large_tick_hit":5,"slider_tail_hit":0}"#;
        let small = r#"{"great":3,"ok":1,"large_tick_hit":6,"small_tick_miss":1}"#;
        let drop = r#"{"great":4,"large_tick_hit":4,"large_tick_miss":1}"#;
        assert_eq!(verdict(counts, 10, true, "[]", simple, "{}"), Some(true));
        assert_eq!(verdict(counts, 9, true, "[]", simple, "{}"), Some(false));
        assert_eq!(verdict(counts, 9, false, "[]", tail, "{}"), Some(false));
        assert_eq!(verdict(counts, 10, false, "[]", tail, "{}"), None);
        assert_eq!(verdict(counts, 9, false, r#"["CL"]"#, small, "{}"), None);
        assert_eq!(
            verdict(counts, 10, false, r#"[{"acronym":"CL"}]"#, small, "{}"),
            Some(true)
        );
        assert_eq!(
            verdict(
                counts,
                10,
                false,
                r#"[{"acronym":"CL","settings":{"no_slider_head_accuracy":false}}]"#,
                small,
                "{}"
            ),
            None
        );
        assert_eq!(verdict(counts, 10, false, "[]", drop, "{}"), None);
        assert_eq!(verdict(counts, 5, false, "[]", drop, "{}"), Some(false));
        assert_eq!(verdict(counts, 10, true, r#"["AC"]"#, simple, "{}"), None);
        assert_eq!(
            verdict(counts, 10, true, "[]", r#"{"great":3}"#, "{}"),
            None
        );
        assert_eq!(verdict(counts, 11, true, "[]", simple, "{}"), None);
        assert_eq!(
            verdict(counts, 10, true, "[]", simple, r#"{"great":5}"#),
            None
        );
    }

    #[test]
    fn updates_only_selected_player_and_reuses_verified_chart_counts() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut store = fixture(dir.path())?;
        let hash = install(dir.path(), MAP)?;
        store
            .db
            .execute("UPDATE maps SET hash=?1 WHERE key=1", [&hash])?;
        store.db.execute(
            "UPDATE plays SET hash=?1,possible=NULL,full=NULL,legacy=1,
            misses=0,drops=0,combo=10,stats='{\"great\":4}'
            WHERE key IN (1,2,3,4,5,6,302)",
            [&hash],
        )?;
        store.db.execute_batch(
            "UPDATE plays SET combo=9 WHERE key=2;
            UPDATE plays SET grade=-1 WHERE key=3;
            UPDATE plays SET misses=1 WHERE key=4;
            UPDATE plays SET possible=20,full=0 WHERE key=5;
            UPDATE plays SET mode=1 WHERE key=6;",
        )?;
        let progress = Progress::default();
        let off = AtomicBool::new(false);
        let query = Query {
            actor: "id:42".into(),
            ..Default::default()
        };
        store.search(&query, &off)?;
        assert!(store.scope.is_some());
        let first = store.complete_combos("id:42", &off, &progress)?;
        assert!(store.scope.is_none());
        assert_eq!(
            (
                first.charts,
                first.cached,
                first.updated,
                first.confirmed,
                first.unresolved
            ),
            (1, 0, 2, 1, 0)
        );
        assert_eq!(progress.done.load(Ordering::Acquire), 1);
        assert_eq!(progress.total.load(Ordering::Acquire), 1);
        assert_eq!(
            store.db.query_row(
                "SELECT count(*) FROM plays WHERE key IN (3,4,6,302) AND possible IS NULL",
                [],
                |r| r.get::<_, usize>(0)
            )?,
            4
        );
        assert!(store.db.query_row(
            "SELECT full=0 AND drops=0 AND possible=10 FROM plays WHERE key=2",
            [],
            |r| r.get::<_, bool>(0)
        )?);
        assert!(store.db.query_row(
            "SELECT full=0 AND possible=20 FROM plays WHERE key=5",
            [],
            |r| r.get::<_, bool>(0)
        )?);
        store.search(&query, &off)?;
        assert!(
            store
                .db
                .query_row("SELECT full=1 FROM summary WHERE hash=?1", [&hash], |r| {
                    r.get::<_, bool>(0)
                })?
        );
        assert_eq!(store.complete_combos("id:42", &off, &progress)?.charts, 0);
        // 仅删除测试目录中的模拟文件。另一账号仍能通过已验过的同一哈希复用计数。
        fs::remove_file(path_for(dir.path(), &hash)?)?;
        let second = store.complete_combos("id:51", &off, &progress)?;
        assert_eq!((second.cached, second.updated, second.confirmed), (1, 1, 1));
        Ok(())
    }

    #[test]
    fn failed_batch_rolls_back_only_uncommitted_work() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut db = fixture(dir.path())?;
        let off = AtomicBool::new(false);
        let progress = Progress::default();
        db.complete_combos("missing", &off, &progress)?;
        let last = BATCH + 2;
        db.db.execute(
            "UPDATE plays SET hash=printf('%064x',key),possible=NULL,full=NULL,legacy=1,
              grade=3,misses=0,drops=0,combo=10,stats='{\"great\":4}' WHERE key<=?1",
            [last],
        )?;
        db.db.execute(
            "INSERT INTO combo_cache SELECT hash,4,1,5 FROM plays WHERE key<=?1",
            [last],
        )?;
        db.db.execute_batch(&format!(
            "CREATE TEMP TRIGGER stop BEFORE UPDATE OF possible ON plays
             WHEN NEW.key={last} BEGIN SELECT RAISE(ABORT,'test'); END;"
        ))?;
        assert!(db.complete_combos("id:42", &off, &progress).is_err());
        assert_eq!(progress.done.load(Ordering::Acquire), BATCH);
        let completed: usize = db.db.query_row(
            "SELECT COUNT(*) FROM plays WHERE key<=?1 AND possible IS NOT NULL",
            [last],
            |r| r.get(0),
        )?;
        assert_eq!(completed, BATCH);
        db.db.execute_batch("DROP TRIGGER stop;")?;
        let resumed = db.complete_combos("id:42", &off, &progress)?;
        assert_eq!(
            (resumed.charts, resumed.cached, resumed.confirmed),
            (2, 2, 2)
        );
        Ok(())
    }

    #[test]
    fn mismatched_bytes_do_not_populate_the_cache_or_change_results() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut store = fixture(dir.path())?;
        let hash = install(dir.path(), MAP)?;
        let path = path_for(dir.path(), &hash)?;
        fs::write(&path, b"wrong map")?;
        store
            .db
            .execute("UPDATE maps SET hash=?1 WHERE key=1", [&hash])?;
        store.db.execute("UPDATE plays SET hash=?1,possible=NULL,full=NULL,legacy=1,misses=0,drops=0,combo=10,stats='{\"great\":4}' WHERE key=1",[&hash])?;
        let progress = Progress::default();
        let flag = AtomicBool::new(true);
        assert!(store.complete_combos("id:42", &flag, &progress).is_err());
        flag.store(false, Ordering::Release);
        let skipped = store.complete_combos("id:42", &flag, &progress)?;
        assert_eq!((skipped.updated, skipped.unresolved), (0, 1));
        assert_eq!(
            store
                .db
                .query_row("SELECT count(*) FROM combo_cache", [], |r| r
                    .get::<_, usize>(0))?,
            0
        );
        fs::write(path, MAP)?;
        assert_eq!(
            store.complete_combos("id:42", &flag, &progress)?.confirmed,
            1
        );
        Ok(())
    }
}
