//! 全量历史独立于个人数据的最近 100 局。Realm 以叶子为单位读取，SQLite 只重写有变化的叶子。
//! 表版本未变时不扫描任何成绩。跨快照不持有 Realm 的节点，也不缓存谱面原件或录像帧。
use super::{Local, Play, Table, check_cancel, judgements, rank};
use crate::lazer::{Array, file_id};
use crate::profile::Judgments;
use anyhow::{Context, Result, ensure};
use chrono::DateTime;
use rusqlite::{Connection, OptionalExtension, params};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    fs::File,
    path::Path,
    sync::atomic::AtomicBool,
};

#[derive(Debug, Default)]
pub(in crate::lazer) struct Summary {
    pub total: usize,
    pub changed: usize,
    pub skipped: usize,
}

pub(in crate::lazer) fn schema(db: &Connection) -> Result<()> {
    db.execute_batch("
    CREATE TABLE IF NOT EXISTS history_version(id INTEGER PRIMARY KEY,stamp TEXT NOT NULL);
    CREATE TABLE IF NOT EXISTS score_pages(first INTEGER PRIMARY KEY, digest BLOB NOT NULL, skipped INTEGER NOT NULL);
    CREATE TABLE IF NOT EXISTS owners(key INTEGER PRIMARY KEY, uid INTEGER NOT NULL, name TEXT NOT NULL);
    CREATE TABLE IF NOT EXISTS plays(
        key INTEGER PRIMARY KEY, page INTEGER NOT NULL, owner INTEGER NOT NULL, hash TEXT NOT NULL,
        mode INTEGER NOT NULL, time INTEGER NOT NULL, nanos INTEGER NOT NULL, grade INTEGER NOT NULL,
        score INTEGER NOT NULL, combo INTEGER NOT NULL, acc REAL NOT NULL, pp REAL,
        misses INTEGER, drops INTEGER, full INTEGER, possible INTEGER,
        mods TEXT NOT NULL, mods_json TEXT NOT NULL, stats TEXT NOT NULL, maximum TEXT NOT NULL,
        legacy INTEGER NOT NULL, legacy_score INTEGER, online INTEGER NOT NULL, old_id INTEGER,
        beatmap INTEGER NOT NULL, replay INTEGER NOT NULL
    );
    CREATE INDEX IF NOT EXISTS history_by_page ON plays(page);
    CREATE INDEX IF NOT EXISTS history_by_time ON plays(mode,time DESC,nanos DESC);
    CREATE INDEX IF NOT EXISTS history_by_chart ON plays(hash,mode,owner);
    CREATE INDEX IF NOT EXISTS history_by_user ON plays(owner);
    CREATE INDEX IF NOT EXISTS owner_by_id ON owners(uid);
    CREATE TABLE IF NOT EXISTS predictions(key INTEGER PRIMARY KEY REFERENCES plays(key) ON DELETE CASCADE,
      pp REAL, fc REAL, stars REAL, combo INTEGER, rate REAL);
    ")?;
    Ok(())
}

// 只对包含判定明细的成绩分类。缺少最大判定统计的旧成绩不能凭 0 Miss 认定已 FC。
fn classify(mode: u8, passed: bool, combo: u32, raw: &str, maximum: &str) -> [Option<u32>; 4] {
    let Ok(j) = judgements(raw) else {
        return [None; 4];
    };
    let max = judgements(maximum).unwrap_or_default();
    let sum = |items: &[u32]| items.iter().fold(0u32, |n, &v| n.saturating_add(v));
    let primary = |v: &Judgments| sum(&[v.perfect, v.great, v.good, v.ok, v.meh, v.miss]);
    let mut hit = primary(&j);
    let mut misses = j.miss;
    let possible = match mode {
        // 普通尾判不打断连击；CL 的小 tick 不参与最大连击。
        0 => sum(&[max.great, max.large_tick_hit, max.slider_tail_hit]),
        2 => {
            hit = sum(&[hit, j.large_tick_hit, j.large_tick_miss]);
            misses = sum(&[misses, j.large_tick_miss]);
            sum(&[max.great, max.large_tick_hit])
        }
        _ => primary(&max),
    };
    if hit == 0 {
        return [None; 4];
    }
    let drops = if mode == 0 { j.large_tick_miss } else { 0 };
    let required = (possible > 0 && possible >= combo).then_some(possible);
    let full = if !passed || misses > 0 || drops > 0 {
        Some(0)
    } else {
        required.map(|n| u32::from(combo == n))
    };
    [Some(misses), Some(drops), full, required]
}

fn texts(f: &mut File, column: &Array, n: usize, limit: usize) -> Result<Vec<String>> {
    let mut values = Vec::with_capacity(n);
    let mut bytes = 0usize;
    column.visit_strings(f, n, |_, s| {
        if s.len() > limit || bytes.saturating_add(s.len()) > 16 * 1024 * 1024 {
            values.push(String::new());
        } else {
            bytes += s.len();
            values.push(s.into_owned());
        }
    })?;
    Ok(values)
}

struct Scan<'a> {
    db: &'a Connection,
    scores: &'a Table,
    modes: HashMap<i64, u8>,
    previous: HashMap<i64, Vec<u8>>,
    cancel: &'a AtomicBool,
    changed: usize,
}

impl Scan<'_> {
    fn leaf(&mut self, f: &mut File, node: &Array, keys: &[i64]) -> Result<()> {
        check_cancel(self.cancel)?;
        let Some(&first) = keys.first() else {
            return Ok(());
        };
        let column = |f: &mut File, k: &str, ty| self.scores.column(f, node, k, ty);
        let dates = column(f, "Date", 8)?;
        let secs = dates.child(f, 0)?;
        let nanos = dates.child(f, 1)?;
        let deleted = column(f, "DeletePending", 1)?;
        let mode = column(f, "Ruleset", 12)?;
        let owner = column(f, "User", 12)?;
        let legacy = column(f, "IsLegacyScore", 1)?;
        let scores = column(f, "TotalScore", 0)?;
        let ranks = column(f, "Rank", 0)?;
        let combos = column(f, "MaxCombo", 0)?;
        let acc = column(f, "Accuracy", 10)?;
        let pp = column(f, "PP", 10).ok();
        let online = column(f, "OnlineID", 0)?;
        let legacy_id = column(f, "LegacyOnlineID", 0)?;
        let legacy_score = column(f, "LegacyTotalScore", 0).ok();
        let beatmap = column(f, "BeatmapInfo", 12).ok();
        let files = column(f, "Files", 12).ok();
        ensure!(
            secs.count == keys.len() + 1 && nanos.count == keys.len(),
            "成绩时间格式异常"
        );
        let mut digest = Sha256::new();
        for key in keys {
            digest.update(key.to_le_bytes());
        }
        for a in [
            &secs, &nanos, &deleted, &mode, &owner, &legacy, &scores, &ranks, &combos, &acc,
            &online, &legacy_id,
        ]
        .into_iter()
        .chain(
            [
                pp.as_ref(),
                legacy_score.as_ref(),
                beatmap.as_ref(),
                files.as_ref(),
            ]
            .into_iter()
            .flatten(),
        ) {
            digest.update([a.flags]);
            digest.update(a.data.len().to_le_bytes());
            digest.update(&a.data);
        }
        // 内容摘要也覆盖外置字符串，不能只比较节点地址。Realm 可能重用已释放的页。
        let mut read = |field: &str, limit: usize| -> Result<Vec<String>> {
            check_cancel(self.cancel)?;
            let a = column(f, field, 2)?;
            let strings = texts(f, &a, keys.len(), limit)?;
            for s in &strings {
                digest.update(s.len().to_le_bytes());
                digest.update(s.as_bytes());
            }
            Ok(strings)
        };
        let hashes = read("BeatmapHash", 64)?;
        let mods = read("Mods", 8192)?;
        let stats = read("Statistics", 8192)?;
        let max = read("MaximumStatistics", 8192)?;
        let digest: [u8; 32] = digest.finalize().into();
        let old = self.previous.remove(&first);
        if old.as_deref() == Some(digest.as_slice()) {
            return Ok(());
        }
        self.changed += 1;
        self.db
            .execute("DELETE FROM plays WHERE page=?1", [first])?;
        let mut insert=self.db.prepare_cached("INSERT OR REPLACE INTO plays(
            key,page,owner,hash,mode,time,nanos,grade,score,combo,acc,pp,misses,drops,full,possible,
            mods,mods_json,stats,maximum,legacy,legacy_score,online,old_id,beatmap,replay)
            VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23,?24,?25,?26)")?;
        let mut skipped = 0;
        for (i, &key) in keys.iter().enumerate() {
            check_cancel(self.cancel)?;
            if deleted.int(i)? != 0 {
                continue;
            }
            let Some(&mode) = self.modes.get(&mode.int(i)?) else {
                skipped += 1;
                continue;
            };
            let time = secs.int(i + 1)?;
            let nano = nanos.int(i)?;
            let grade = ranks.int(i)?;
            let accuracy = acc.number(i)?;
            let hash = &hashes[i];
            if time == secs.int(0)?
                || !(0..1_000_000_000).contains(&nano)
                || DateTime::from_timestamp(time, nano as u32).is_none()
                || rank(grade).is_err()
                || file_id(hash).is_none()
                || !(0.0..=1.0).contains(&accuracy)
            {
                skipped += 1;
                continue;
            }
            let is_legacy = legacy.int(i)? != 0;
            let old = if let Some(v) = &legacy_score
                && is_legacy
            {
                let value = v.int(i + 1)?;
                (value != v.int(0)? && value > 0).then_some(value)
            } else {
                None
            };
            let map = beatmap.as_ref().map_or(0, |v| v.int(i).unwrap_or_default());
            let replay = files
                .as_ref()
                .and_then(|v| v.child(f, i).ok())
                .is_some_and(|v| v.count > 0);
            let pp = pp
                .as_ref()
                .and_then(|v| v.number(i).ok())
                .filter(|v| v.is_finite() && *v >= 0.);
            let combo = u32::try_from(combos.int(i)?).unwrap_or_default();
            let [miss, drop, fc, possible] = classify(mode, grade >= 0, combo, &stats[i], &max[i]);
            let parsed = if mods[i].is_empty() {
                Some(vec![])
            } else {
                serde_json::from_str::<Vec<serde_json::Value>>(&mods[i]).ok()
            };
            let labels = parsed.map_or_else(
                || "未知".to_owned(),
                |mods| {
                    Play {
                        mods,
                        ..Default::default()
                    }
                    .mods_text()
                    .to_ascii_uppercase()
                },
            );
            let old_id = legacy_id.int(i)?;
            insert.execute(params![
                key,
                first,
                owner.int(i)?,
                hash.to_ascii_lowercase(),
                mode,
                time,
                nano,
                grade,
                scores.int(i)?.max(0),
                combo,
                accuracy,
                pp,
                miss,
                drop,
                fc,
                possible,
                labels,
                mods[i],
                stats[i],
                max[i],
                is_legacy,
                old,
                online.int(i)?.max(0),
                (old_id > 0).then_some(old_id),
                map,
                replay
            ])?;
        }
        self.db.execute(
            "INSERT OR REPLACE INTO score_pages(first,digest,skipped) VALUES(?1,?2,?3)",
            params![first, digest, skipped],
        )?;
        Ok(())
    }
}

fn owners(f: &mut File, table: &Table, db: &Connection, cancel: &AtomicBool) -> Result<()> {
    let mut needed = db
        .prepare("SELECT DISTINCT owner FROM plays WHERE owner>0")?
        .query_map([], |r| r.get::<_, i64>(0))?
        .collect::<rusqlite::Result<HashSet<_>>>()?;
    db.execute("DELETE FROM owners", [])?;
    let mut insert = db.prepare_cached("INSERT INTO owners(key,uid,name) VALUES(?1,?2,?3)")?;
    table.visit(f, |f, node, keys| {
        check_cancel(cancel)?;
        if needed.is_empty() || !keys.iter().any(|k| needed.contains(k)) {
            return Ok(());
        }
        let ids = table.column(f, &node, "OnlineID", 0)?;
        let names = table.column(f, &node, "Username", 2)?;
        let names = texts(f, &names, keys.len(), 256)?;
        for (i, key) in keys.iter().enumerate() {
            if needed.remove(key) {
                insert.execute(params![key, ids.int(i)?.max(0), names[i]])?;
            }
        }
        Ok(())
    })
}

pub(in crate::lazer) fn sync(
    f: &mut File,
    names: &Array,
    tables: &Array,
    db: &Connection,
    rebuild: bool,
    cancel: &AtomicBool,
) -> Result<Summary> {
    check_cancel(cancel)?;
    schema(db)?;
    let mut stamp = String::new();
    for name in ["class_Score", "class_Ruleset", "class_RealmUser"] {
        let tab = tables.child(f, names.find(name)?)?;
        stamp.push_str(&format!("{}:{}/", tab.int(2)?, tab.int(6)?));
    }
    let prior: Option<String> = db
        .query_row("SELECT stamp FROM history_version WHERE id=1", [], |r| {
            r.get(0)
        })
        .optional()?;
    let mut changed = 0;
    if rebuild || prior.as_ref() != Some(&stamp) {
        let users = Table::new(f, names, tables, "class_RealmUser")?;
        let rules = Table::new(f, names, tables, "class_Ruleset")?;
        let scores = Table::new(f, names, tables, "class_Score")?;
        let mut modes = HashMap::new();
        rules.visit(f, |f, node, keys| {
            let ids = rules.column(f, &node, "OnlineID", 0)?;
            for (i, &key) in keys.iter().enumerate() {
                let id = ids.int(i)?;
                if (0..4).contains(&id) {
                    modes.insert(key, id as u8);
                }
            }
            Ok(())
        })?;
        let old_modes: Option<String> = db
            .query_row("SELECT stamp FROM history_version WHERE id=2", [], |r| {
                r.get(0)
            })
            .optional()?;
        let mut mapping = modes.iter().collect::<Vec<_>>();
        mapping.sort_unstable();
        let mapping = format!("{mapping:?}");
        if rebuild || old_modes.as_deref() != Some(&mapping) {
            db.execute_batch("DELETE FROM plays; DELETE FROM score_pages;")?;
        }
        let previous = db
            .prepare("SELECT first,digest FROM score_pages")?
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<HashMap<_, _>>>()?;
        let mut scan = Scan {
            db,
            scores: &scores,
            modes,
            previous,
            cancel,
            changed: 0,
        };
        scores.visit(f, |f, node, keys| scan.leaf(f, &node, keys))?;
        changed = scan.changed + scan.previous.len();
        for k in scan.previous.keys() {
            check_cancel(cancel)?;
            db.execute("DELETE FROM plays WHERE page=?1", [k])?;
            db.execute("DELETE FROM score_pages WHERE first=?1", [k])?;
        }
        owners(f, &users, db, cancel)?;
        db.execute(
            "INSERT OR REPLACE INTO history_version(id,stamp) VALUES(1,?1),(2,?2)",
            params![stamp, mapping],
        )?;
    }
    let total = db.query_row("SELECT COUNT(*) FROM plays", [], |r| r.get(0))?;
    let skipped = db.query_row(
        "SELECT COALESCE(SUM(skipped),0) FROM score_pages",
        [],
        |r| r.get(0),
    )?;
    Ok(Summary {
        total,
        changed,
        skipped,
    })
}

/// 只有打开详情、开始复盘或计算 PP 时才还原 Play。磁盘路径只能从已验证的曲库和哈希生成。
pub(in crate::lazer) fn play(db: &Connection, root: &Path, key: i64) -> Result<Play> {
    let mut stmt = db.prepare_cached(
        "SELECT p.*,COALESCE(u.name,'') AS username,COALESCE(u.uid,0) AS uid
        FROM plays p LEFT JOIN owners u ON u.key=p.owner WHERE p.key=?1",
    )?;
    let mut rows = stmt.query([key])?;
    let row = rows.next()?.context("这局成绩已不在本机索引中")?;
    let hash: String = row.get("hash")?;
    ensure!(
        file_id(&hash).is_some(),
        "成绩索引中谱面版本无效，请重建索引"
    );
    let time =
        DateTime::from_timestamp(row.get("time")?, row.get("nanos")?).context("无效的成绩时间")?;
    let local = Local {
        time,
        root: root.into(),
        beatmap: row.get("beatmap")?,
        hash,
        owner: row.get("username")?,
        replay_score: row.get::<_, bool>("replay")?.then_some(key),
        legacy: row.get("legacy")?,
    };
    let mods: String = row.get("mods_json")?;
    let grade = rank(row.get("grade")?)?;
    Ok(Play {
        id: row.get("online")?,
        user_id: row.get("uid")?,
        ruleset_id: row.get("mode")?,
        mods: if mods.is_empty() {
            vec![]
        } else {
            serde_json::from_str(&mods).context("无法读取成绩 Mods")?
        },
        passed: grade != "F",
        rank: grade.to_owned(),
        ended_at: time.to_rfc3339(),
        accuracy: row.get("acc")?,
        total_score: row.get("score")?,
        max_combo: row.get("combo")?,
        pp: row.get("pp")?,
        legacy_score_id: row.get("old_id")?,
        legacy_total_score: row.get("legacy_score")?,
        statistics: judgements(&row.get::<_, String>("stats")?)?,
        maximum_statistics: judgements(&row.get::<_, String>("maximum")?)?,
        local: Some(local),
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn missing_statistics_and_dropped_tails_are_not_slider_breaks() {
        assert_eq!(classify(0, true, 5, "{}", "{}"), [None; 4]);
        assert_eq!(
            classify(0, true, 2, r#"{"great":2}"#, "{}"),
            [Some(0), Some(0), None, None]
        );
        let max = r#"{"great":2,"large_tick_hit":1,"slider_tail_hit":1}"#;
        assert_eq!(
            classify(0, true, 3, r#"{"great":2,"large_tick_hit":1}"#, max),
            [Some(0), Some(0), Some(0), Some(4)]
        );
        assert_eq!(
            classify(
                0,
                true,
                4,
                r#"{"great":2,"large_tick_hit":1,"slider_tail_hit":1}"#,
                max
            )[2],
            Some(1)
        );
        assert_eq!(classify(0, false, 4, r#"{"great":2}"#, max)[2], Some(0));
    }
}
