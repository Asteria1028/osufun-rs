//! 练习室独立的本地索引。游戏文件全程只读，所有写入都在 osu!fun 自己的 SQLite 中。
//! 数据库按实际曲库目录隔离，不能把甲曲库的 ObjKey 用来读取乙曲库。
pub(crate) mod clips;
pub mod combo;
pub(crate) mod compare;
pub mod forecast;
pub mod growth;
pub mod lists;
mod maps;
pub mod query;
pub mod skills;
pub mod stats;
use super::{
    Location,
    realm::{catalog, check_cancel, snapshot},
    scores::history,
};
use anyhow::{Context, Result};
use rusqlite::Connection;
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
    time::Duration,
};

pub struct Store {
    root: PathBuf,
    db: Connection,
    scope: Option<(String, u8)>,
    // 置于连接之后，确保 SQLite 关闭完毕再释放缓存目录的共享锁。
    _lease: Option<fs::File>,
}

/// 单独锁定侧文件，不干扰 Realm 或 SQLite 自身的锁。后台查询尚未结束时跳过清理。
pub(crate) fn lease(directory: &Path, exclusive: bool) -> Result<fs::File> {
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(directory.join(".index.lock"))?;
    if exclusive {
        file.try_lock()?
    } else {
        file.try_lock_shared()?
    }
    Ok(file)
}

#[derive(Clone, Debug, Default)]
pub struct Inventory {
    pub(crate) revision: Option<super::scores::Revision>,
    pub maps: usize,
    pub scores: usize,
    pub skipped: usize,
    pub updated: usize,
}

impl Store {
    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    pub fn open(location: &Location) -> Result<Self> {
        let root = location.resolve()?.canonicalize()?;
        use base64::Engine as _;
        let id = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .encode(Sha256::digest(root.as_os_str().as_encoded_bytes()));
        let dir = crate::download::cache_dir().join("practice");
        fs::create_dir_all(&dir)?;
        let lock = lease(&dir, false).context("练习索引正在清理或目录不可写，请稍后重试")?;
        let mut db = Self::at(root, &dir.join(format!("history-v1-{id}.sqlite3")))?;
        db._lease = Some(lock);
        lists::attach(
            &db.db,
            &crate::download::library_path().with_file_name("practice-lists-v1.sqlite3"),
        )?;
        Ok(db)
    }

    fn at(root: PathBuf, path: &Path) -> Result<Self> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let db = Connection::open(path).context("无法打开练习索引")?;
        db.busy_timeout(Duration::from_secs(2))?;
        db.execute_batch(
            "PRAGMA trusted_schema=OFF; PRAGMA cache_size=-4096; PRAGMA foreign_keys=ON;",
        )?;
        query::session(&db)?;
        Ok(Self {
            root,
            db,
            scope: None,
            _lease: None,
        })
    }

    pub fn refresh(&mut self, rebuild: bool, cancel: &AtomicBool) -> Result<Inventory> {
        let (tx, inventory) = snapshot(&self.root, |f, header| {
            check_cancel(cancel)?;
            let (names, tables) = catalog(f, header)?;
            let tx = self.db.unchecked_transaction()?;
            let score = history::sync(f, &names, &tables, &tx, rebuild, cancel)?;
            let maps = maps::sync(f, &names, &tables, &tx, rebuild, cancel)?;
            let inventory = Inventory {
                revision: Some(super::scores::Revision::read(f, &names, &tables)?),
                maps,
                scores: score.total,
                skipped: score.skipped,
                updated: score.changed,
            };
            Ok((tx, inventory))
        })?;
        // snapshot 已复核 Realm 头。若期间发生写入，上一次闭包返回的事务会自动回滚。
        check_cancel(cancel)?;
        tx.commit()?;
        self.scope = None;
        Ok(inventory)
    }
}

#[cfg(test)]
pub(crate) fn fixture(dir: &Path) -> Result<Store> {
    let db = Store::at(dir.to_path_buf(), &dir.join("test-practice.sqlite3"))?;
    lists::attach(&db.db, &dir.join("test-lists.sqlite3"))?;
    history::schema(&db.db)?;
    db.db.execute_batch(maps::SCHEMA)?;
    db.db.execute_batch(maps::INDEXES)?;
    db.db.execute_batch("
    INSERT INTO owners VALUES(1,42,'Tester'),(2,51,'Other');
    WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<400)
    INSERT INTO maps(key,hash,set_key,sid,bid,mode,title,artist,creator,version,search,stars,bpm,seconds,cs,ar,od,hp,status,added,objects)
    SELECT i,printf('%064x',i),(i+1)/2,(i+1)/2,i,0,'Northern Lights '||i,'Evening','Mapper','Another difficulty '||i,
        'northern lights '||i||' evening mapper another difficulty', 5+(i%4)*0.5,160+i%40,130,4,9,8.5,6,1,unixepoch()-i,100 FROM n;
    INSERT INTO plays(key,page,owner,hash,mode,time,nanos,grade,score,combo,acc,pp,misses,drops,full,possible,
        mods,mods_json,stats,maximum,legacy,legacy_score,online,old_id,beatmap,replay)
    SELECT key,1,CASE WHEN key>301 THEN 2 WHEN key=301 THEN 0 ELSE 1 END,hash,0,unixepoch()-key*86400,0,
       CASE WHEN key%15=0 THEN -1 ELSE 3 END,850000,68,0.975,NULL,1,0,0,120,CASE WHEN key%2=0 THEN 'HD' ELSE 'NM' END,
       '[]','{}','{}',0,NULL,0,NULL,key,1 FROM maps WHERE key<=320;
    UPDATE plays SET full=1,misses=0,combo=120 WHERE key=2;
    UPDATE plays SET drops=1,misses=0 WHERE key=3;
    UPDATE plays SET hash=printf('%064x',2) WHERE key=4;
    ")?;
    Ok(db)
}

#[cfg(all(test, feature = "ui-tests"))]
pub(crate) fn attempt_fixture(dir: &Path) -> Result<(Store, [String; 3])> {
    let (hash, recordings) = super::scores::write_test_attempts(dir)?;
    let store = fixture(dir)?;
    store
        .db
        .execute_batch("DELETE FROM plays WHERE key>3; DELETE FROM maps WHERE key>1;")?;
    store.db.execute("UPDATE maps SET hash=?1", [&hash])?;
    store.db.execute(
        "UPDATE plays SET hash=?1,beatmap=1,time=400-key*100,nanos=0,
         score=500000+key*100000,mods='NM',grade=CASE WHEN key=2 THEN -1 ELSE 3 END",
        [&hash],
    )?;
    Ok((store, recordings))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    #[ignore = "临时索引，只读本机原生 lazer 标准模式谱面和录像，不打开音视频"]
    fn local_lazer_practice_clips() -> Result<()> {
        use crate::preview::recording::clips::{ChartKey, Clip, Clips};
        use crate::replay::Replay;
        let tmp = tempfile::tempdir()?;
        let mut store = Store::at(
            Location::default().resolve()?,
            &tmp.path().join("clips.sqlite"),
        )?;
        let flag = AtomicBool::new(false);
        store.refresh(false, &flag)?;
        let mut checked = 0;
        let mut clips = Clips::default();
        let mut matches = 0;
        for a in store.accounts()? {
            let mut q = query::Query {
                actor: a.actor,
                result: 6,
                ..Default::default()
            };
            let win = store.search(&q, &flag)?;
            for e in win
                .rows
                .iter()
                .filter(|e| e.replay && e.map.key > 0)
                .take(24)
            {
                let local = store.local(e.score_key)?;
                assert!(!e.legacy && !local.legacy);
                let data = Replay::parse(&local.replay_bytes(&flag)?)?;
                let raw = local.bytes()?;
                let key = ChartKey::paired(&raw, &data).context("原生回放缺少谱面标识")?;
                assert_eq!(e.clip_key, Some(key));
                if data.last_ms >= 100. {
                    checked += 1;
                    clips
                        .add(Clip::new(key, 0., data.last_ms.min(3500.)).unwrap())
                        .unwrap();
                }
            }
            q.result = query::WITH_CLIPS;
            q.clips = Some(clips.clone());
            let now = Instant::now();
            let results = store.search(&q, &flag)?;
            for row in &results.rows {
                assert!(!clips.for_chart(row.clip_key.unwrap()).is_empty());
                assert!(row.replay && !row.legacy);
            }
            if results.total > 0 {
                println!("real entries {} in {:?}", results.total, now.elapsed());
                matches += results.total;
            }
        }
        assert!(checked > 0 && matches >= checked);
        println!(
            "verified {checked} native chart IDs, {} charts, {matches} selectable runs",
            clips.chart_hashes(0).len()
        );
        Ok(())
    }

    #[test]
    #[ignore = "只读检查各模式高物件量、长谱和普通谱面的资源限制，使用临时索引"]
    fn local_chart_budget_inventory() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut db = Store::at(
            Location::default().resolve()?,
            &dir.path().join("inventory.sqlite3"),
        )?;
        let cancel = AtomicBool::new(false);
        db.refresh(false, &cancel)?;
        let mut stmt = db.db.prepare(
            "SELECT hash FROM (SELECT hash FROM maps WHERE mode=?1 ORDER BY objects DESC,key LIMIT 128)
             UNION SELECT hash FROM (SELECT hash FROM maps WHERE mode=?1 ORDER BY seconds DESC,key LIMIT 64)
             UNION SELECT hash FROM (SELECT hash FROM maps WHERE mode=?1 ORDER BY key LIMIT 128)")?;
        for mode in 0..4 {
            let start = Instant::now();
            let (mut read, mut skipped, mut longest, mut total) = (0, 0, 0usize, 0usize);
            let mut failures = std::collections::BTreeMap::new();
            let mut excluded = std::collections::BTreeMap::new();
            for row in stmt.query_map([mode], |r| r.get::<_, String>(0))? {
                let hash = row?;
                let Ok(bytes) = crate::lazer::realm::read_stored(
                    &db.root,
                    &hash,
                    "谱面",
                    16 * 1024 * 1024,
                    &cancel,
                ) else {
                    skipped += 1;
                    continue;
                };
                read += 1;
                match crate::beatmap::decode::<rosu_map::Beatmap>(&bytes, &cancel) {
                    Ok(chart) => {
                        let n = chart.hit_objects.len();
                        longest = longest.max(n);
                        total += n;
                        drop(chart);
                        let other = crate::beatmap::decode::<rosu_pp::Beatmap>(&bytes, &cancel)?;
                        assert_eq!(other.hit_objects.len(), n);
                        if let Err(e) = crate::beatmap::check_calculation(&other, other.mode) {
                            *excluded.entry(e.to_string()).or_insert(0usize) += 1;
                        }
                    }
                    Err(e) => {
                        *failures.entry(e.to_string()).or_insert(0usize) += 1;
                        // 只输出异常形状的规模信息，日志不保留谱名和曲库路径。
                        let data = String::from_utf8_lossy(&bytes);
                        let mut largest = (0, 0, 0, 0, 0);
                        for line in data.lines() {
                            let mut parts = line.split(',');
                            if !parts
                                .nth(3)
                                .and_then(|s| s.parse::<i32>().ok())
                                .is_some_and(|i| i & 2 != 0)
                            {
                                continue;
                            }
                            let path = parts.nth(1).unwrap_or_default();
                            let mut run = 0;
                            let mut peak = 0;
                            let mut n = 0;
                            let mut last = "";
                            for p in path.split('|') {
                                if p == last || p.starts_with(char::is_alphabetic) {
                                    run = 0
                                }
                                run += 1;
                                n += 1;
                                peak = peak.max(run);
                                last = p;
                            }
                            largest = largest.max((
                                n,
                                peak,
                                line.len(),
                                path.as_bytes().first().copied().unwrap_or_default(),
                                parts
                                    .next()
                                    .and_then(|s| s.parse::<usize>().ok())
                                    .unwrap_or_default(),
                            ));
                        }
                        let controls = bytes.iter().filter(|&&b| b == b'|').count();
                        println!(
                            "limit {e} | path markers {controls} | longest path (points, run, bytes, type, spans) {largest:?}"
                        );
                    }
                }
            }
            println!(
                "mode {mode} | charts {read} | unreadable {skipped} | objects {total} | max {longest} | limits {failures:?} | PP excluded {excluded:?} | {:?}",
                start.elapsed()
            );
        }
        Ok(())
    }

    #[test]
    #[ignore = "只读统计本机各模式可复查的录像数量，不输出玩家或歌曲信息"]
    fn local_mode_inventory() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut db = Store::at(
            Location::default().resolve()?,
            &dir.path().join("inventory.sqlite3"),
        )?;
        let cancel = AtomicBool::new(false);
        db.refresh(false, &cancel)?;
        for mode in 0..4 {
            let (items,stored,adaptive):(usize,usize,usize)=db.db.query_row(
                "SELECT count(*),coalesce(sum(replay),0),coalesce(sum(replay AND instr(' '||mods||' ',' AS ')>0),0) FROM plays WHERE mode=?1",
                [mode],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
            let mut stmt = db.db.prepare(
                "SELECT key FROM plays WHERE mode=?1 AND replay=1 ORDER BY time DESC LIMIT 64",
            )?;
            let mut versions = std::collections::BTreeMap::new();
            let mut observations = std::collections::BTreeMap::new();
            let mut expanded = 0;
            let mut ordinary = 0;
            let mut rounds = 0;
            let mut with_reference = 0;
            let mut hold_count = 0;
            let mut scrubbed = 0;
            let mut verified_scores = 0;
            // 只输出不同类型的样本覆盖数，便于区分「没有样本」和「核对失败」。
            let mut drums = [0usize; 6];
            for row in stmt.query_map([mode], |r| r.get::<_, i64>(0))? {
                let key = row?;
                if let Ok(p) = history::play(&db.db, &db.root, key)
                    && let Some(local) = p.local
                    && let Ok(bytes) = local.replay_bytes(&cancel)
                    && bytes.len() >= 5
                {
                    let head = (bytes[0], i32::from_le_bytes(bytes[1..5].try_into()?));
                    *versions.entry(head).or_insert(0usize) += 1;
                    if mode != 0 {
                        let mut replay = crate::replay::Replay::for_mode(&bytes, mode, &cancel)?;
                        let chart = local.bytes()?;
                        let m = rosu_map::Beatmap::from_bytes(&chart)?;
                        let holds = m.hit_objects.iter().any(|o| {
                            matches!(
                                o.kind,
                                rosu_map::section::hit_objects::HitObjectKind::Hold(_)
                            )
                        });
                        let a = crate::preview::recording::lanes::Inputs::new(
                            &m, &chart, &replay, &cancel,
                        )?;
                        if mode == 1 {
                            let parts = a.drums.visible(f32::MIN, f32::MAX);
                            for (n, found) in drums.iter_mut().zip([
                                replay.mods.is_empty(),
                                a.checked,
                                parts.iter().any(|s| !s.swell()),
                                parts.iter().any(|s| s.swell()),
                                replay.recorded.large_bonus > 0,
                                a.score_at(replay.last_ms).is_some(),
                            ]) {
                                *n += usize::from(found);
                            }
                        }
                        if let Some(r) = &a.reference
                            && let Some(coverage) = r.coverage
                        {
                            assert!((0.0..=100.).contains(&coverage));
                            with_reference += 1;
                            hold_count += r.holds;
                        }
                        if mode == 3 && !a.converted {
                            let r = &replay.recorded;
                            let results =
                                (r.perfect + r.great + r.good + r.ok + r.meh + r.miss) as usize;
                            let tails = m
                                .hit_objects
                                .iter()
                                .filter(|o| {
                                    matches!(
                                        o.kind,
                                        rosu_map::section::hit_objects::HitObjectKind::Hold(_)
                                    )
                                })
                                .count();
                            ordinary += usize::from(results == m.hit_objects.len());
                            expanded += usize::from(results == m.hit_objects.len() + tails);
                        }
                        if let Some((final_counts, total)) = a.progress(f32::MAX) {
                            let s = &replay.recorded;
                            if mode != 2 {
                                assert_eq!(
                                    final_counts,
                                    [s.perfect, s.great, s.good, s.ok, s.meh, s.miss]
                                );
                            }
                            assert_eq!(final_counts.iter().sum::<u32>(), total);
                            let mut prior = [0; 6];
                            for n in 0..=100 {
                                let ms = replay.last_ms * (n as f32 * 0.01);
                                let (counts, _) = a.progress(ms).unwrap();
                                assert!(prior.iter().zip(counts).all(|(&a, b)| a <= b));
                                prior = counts;
                            }
                        } else {
                            assert!(!a.checked);
                        }
                        // 仅清空当前进程中的副本。重算时必须仍能看到原有操作，
                        // 但没有结算依据就不应展示任何经核对的漏键或目标。
                        if let Some((combo, points)) = a.mania_result {
                            let exact =
                                combo == replay.max_combo && u64::from(points) == replay.score;
                            assert_eq!(a.score_at(replay.last_ms).is_some(), a.checked && exact);
                            verified_scores += usize::from(a.checked && exact);
                        }
                        replay.recorded = Default::default();
                        replay.score = 0;
                        replay.max_combo = 0;
                        let clean = crate::preview::recording::lanes::Inputs::new(
                            &m, &chart, &replay, &cancel,
                        )?;
                        assert_eq!(a.total, clean.total);
                        assert_eq!(a.activity, clean.activity);
                        assert_eq!(a.lanes, clean.lanes);
                        assert_eq!(a.mania_result, clean.mania_result);
                        assert!(clean.score_at(replay.last_ms).is_none());
                        assert!(!clean.checked && clean.mean.is_none());
                        assert!(clean.progress(replay.last_ms).is_none());
                        assert!(clean.missed.is_empty() && clean.targets.is_empty());
                        assert!(!clean.converted || clean.reference.is_none());
                        drop(clean);
                        scrubbed += 1;
                        if rounds < 2 {
                            let music = crate::preview::recording::Recording::load(
                                &bytes,
                                Location::default(),
                                None,
                                &cancel,
                            )?;
                            let mut player = music.into_player(true, false);
                            player.toggle_play();
                            assert!(player.muted);
                            for f in [0.4, 0.95, 0.02, 0.61, 0.5] {
                                let ms = player.media.chart.duration * f;
                                player.seek(ms);
                                let track = player.replay.as_ref().unwrap();
                                let lanes = track.lanes.as_ref().unwrap();
                                assert_eq!(lanes.total, a.total);
                                assert_eq!(lanes.progress(ms), a.progress(ms));
                                for (l, r) in lanes.lanes.iter().zip(&a.lanes) {
                                    assert_eq!(l.at(ms, ms - 1000.), r.at(ms, ms - 1000.));
                                }
                            }
                            rounds += 1;
                        }
                        *observations
                            .entry((a.lanes.len(), a.converted, holds, a.checked))
                            .or_insert(0usize) += 1;
                    }
                }
            }
            println!(
                "mode {mode} / {items} scores / {stored} stored replays / AS {adaptive}, sample versions {versions:?}"
            );
            if !observations.is_empty() {
                if mode == 1 {
                    println!("taiko sample NM/verified/roll/swell/large bonus/score {drums:?}");
                }
                if mode == 3 {
                    println!("mania ScoreV1 grades, combo and total {verified_scores}/{scrubbed}");
                }
                println!(
                    "reference {with_reference} plays, {hold_count} complete holds, {scrubbed} inputs rechecked without totals"
                );
                println!("(columns, convert, holds, verified) {observations:?}");
                println!(
                    "silent rounds={rounds} native single total={ordinary}, expanded={expanded}"
                );
            }
        }
        Ok(())
    }

    #[test]
    #[ignore = "只读本机曲库，在临时索引核对成长档案、历史和标准模式谱面推荐"]
    fn local_growth_skills() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut db = Store::at(
            Location::default().resolve()?,
            &dir.path().join("growth.sqlite3"),
        )?;
        let abort = AtomicBool::new(false);
        db.refresh(false, &abort)?;
        let a = db
            .accounts()?
            .into_iter()
            .max_by_key(|a| a.plays)
            .context("无成绩")?;
        let mut query = query::Query {
            actor: a.actor,
            mode: 0,
            ..Default::default()
        };
        let rows = db.search(&query, &abort)?;
        let at = Instant::now();
        let latest = db.growth(0, 0, &abort)?;
        println!(
            "annual {} plays / {} days, {:?}",
            latest.annual.plays,
            latest.annual.active,
            at.elapsed()
        );
        if let Some(day) = latest.latest {
            query.day = Some(day);
            let day_rows = db.search(&query, &abort)?;
            assert_eq!(day_rows.total, latest.day(day).plays);
        }
        let mut count = 0;
        let mut tested = 0;
        let mut suggestions = 0;
        let mut max = std::time::Duration::ZERO;
        let start = Instant::now();
        for sample in rows
            .rows
            .iter()
            .filter(|e| e.map.key > 0)
            .step_by(5)
            .take(10)
        {
            let t = Instant::now();
            let s = db.skills(sample.map.key, Some(14.), &abort)?;
            let cost = t.elapsed();
            max = max.max(cost);
            assert!(s.picks.len() <= 3 && s.verified <= 18);
            count += 1;
            tested += s.verified;
            suggestions += s.picks.len();
        }
        assert!(count > 0);
        println!(
            "skills {count}, candidates {tested}, picks {suggestions}, {:?} total / {:?} max",
            start.elapsed(),
            max
        );
        Ok(())
    }
    #[test]
    #[ignore = "本机多账号、随机选图、曲库统计与旧成绩补全，写入隔离临时目录"]
    fn local_practice_tools() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut db = Store::at(
            Location::default().resolve()?,
            &dir.path().join("tools.sqlite3"),
        )?;
        let flag = AtomicBool::new(false);
        let info = db.refresh(false, &flag)?;
        let accounts = db.accounts()?;
        let mut total = 0;
        let mut samples = 0;
        let mut stats_duration = std::time::Duration::ZERO;
        let mut query_duration = std::time::Duration::ZERO;
        let mut random_duration = std::time::Duration::ZERO;
        for mode in 0..4 {
            let q = query::Query {
                page: query::Page::Library,
                mode,
                actor: accounts
                    .first()
                    .map(|a| a.actor.clone())
                    .unwrap_or_default(),
                ..Default::default()
            };
            let start = Instant::now();
            let window = db.search(&q, &flag)?;
            query_duration += start.elapsed();
            let start = Instant::now();
            let stats = db.statistics(mode, &flag)?;
            stats_duration += start.elapsed();
            assert_eq!(stats.total, window.total);
            total += stats.total;
            let start = Instant::now();
            let mut recent = Vec::new();
            for _ in 0..window.total.min(64) {
                let (w, i) = db.random(window.total, &recent)?;
                assert!(!recent.contains(&i));
                assert!(w.get(i).is_some());
                if recent.len() == 16 {
                    recent.remove(0);
                }
                recent.push(i);
                samples += 1;
            }
            random_duration += start.elapsed();
        }
        assert_eq!(total, info.maps);
        println!(
            "library {total}, filters {query_duration:?}, stats {stats_duration:?}, {samples} picks {random_duration:?}"
        );
        for pass in 0..2 {
            let start = Instant::now();
            let (mut candidates, mut updated, mut confirmed, mut unresolved, mut cached) =
                (0, 0, 0, 0, 0);
            for account in &accounts {
                let report =
                    db.complete_combos(&account.actor, &flag, &forecast::Progress::default())?;
                candidates += report.charts;
                updated += report.updated;
                confirmed += report.confirmed;
                unresolved += report.unresolved;
                cached += report.cached;
            }
            println!(
                "pass {pass}: charts {candidates}, cached {cached}, updated {updated}, confirmed FC {confirmed}, unknown {unresolved}, {:?}",
                start.elapsed()
            );
            if pass == 1 {
                assert_eq!(updated, 0);
            }
        }
        Ok(())
    }

    #[test]
    #[ignore = "只读本机曲库，临时库上测量首次、热更新和取消"]
    fn local_practice_index() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("test.sqlite3");
        let mut db = Store::at(Location::default().resolve()?, &path)?;
        let flag = AtomicBool::new(false);
        let start = Instant::now();
        let info = db.refresh(false, &flag)?;
        let built = start.elapsed();
        let started = Instant::now();
        let second = db.refresh(false, &flag)?;
        let hot = started.elapsed();
        println!("indexed {} maps", info.maps);
        let bad:i64=db.db.query_row("SELECT count(*) FROM maps WHERE length(hash)<>64 OR hash<>lower(hash) OR mode NOT BETWEEN 0 AND 3 OR seconds<0",[],|r|r.get(0))?;
        assert_eq!(bad, 0);
        let accounts = db.accounts()?;
        let mut played = 0;
        let mut near = 0;
        let mut max_rows = 0;
        let start = Instant::now();
        for a in &accounts {
            let mut q = query::Query {
                actor: a.actor.clone(),
                ..Default::default()
            };
            for mode in 0..4 {
                q.mode = mode;
                let win = db.search(&q, &flag)?;
                assert!(win.rows.len() <= query::WINDOW);
                played += win.total;
                max_rows = max_rows.max(win.rows.len());
                if win.total > query::WINDOW {
                    let last = db.window(win.total - 1, win.total)?;
                    assert_eq!(last.rows.len(), 1);
                    let score = last.get(win.total - 1).unwrap();
                    let expected: String = db.db.query_row(
                        "SELECT hash FROM plays WHERE key=?1",
                        [score.score_key],
                        |r| r.get(0),
                    )?;
                    assert_eq!(db.local(score.score_key)?.hash, expected);
                }
            }
            q.mode = 0;
            q.page = query::Page::Near;
            let win = db.search(&q, &flag)?;
            near += win.total;
            for row in win.rows {
                assert!(row.misses == Some(1) && row.map.key > 0);
            }
        }
        assert_eq!(played, info.scores);
        println!(
            "{} accounts, {} total, 1 miss filtered {}, peak visible {}, filters {:?}",
            accounts.len(),
            played,
            near,
            max_rows,
            start.elapsed()
        );
        let start = Instant::now();
        let mut queried = 0;
        for mode in 0..4 {
            let q = query::Query {
                page: query::Page::Library,
                mode,
                ..Default::default()
            };
            let win = db.search(&q, &flag)?;
            queried += win.total;
            assert!(win.rows.iter().all(|m| m.mode == mode));
        }
        assert_eq!(queried, info.maps);
        println!("all library pages {} {:?}", queried, start.elapsed());
        assert_eq!(info.maps, second.maps);
        assert_eq!(info.scores, second.scores);
        assert_eq!(second.updated, 0);
        assert!(db.refresh(true, &AtomicBool::new(true)).is_err());
        let (passed, misses,drops,fc,unknown,replays):(i64,i64,i64,i64,i64,i64)=db.db.query_row("SELECT count(*),coalesce(sum(misses=1),0),coalesce(sum(misses=0 AND drops>0),0),coalesce(sum(full=1),0),coalesce(sum(full IS NULL),0),coalesce(sum(replay),0) FROM plays WHERE mode=0 AND grade>=0",[],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?)))?;
        println!(
            "scores={} leaves={} skipped={} cold={built:?} warm={hot:?} index={} KiB; standard passed={passed}, 1miss={misses}, slider={drops}, full={fc}, unconfirmed={unknown}, replays={replays}",
            info.scores,
            info.updated,
            info.skipped,
            fs::metadata(&path)?.len() / 1024
        );
        if info.scores > 0 {
            let (key,): (i64,) = db.db.query_row(
                "SELECT key FROM plays ORDER BY time DESC LIMIT 1",
                [],
                |r| Ok((r.get(0)?,)),
            )?;
            let play = history::play(&db.db, &db.root, key)?;
            assert!(play.local.is_some());
        }
        db.db
            .execute("UPDATE history_version SET stamp='changed' WHERE id=1", [])?;
        let start = Instant::now();
        let inc = db.refresh(false, &flag)?;
        println!(
            "Score table re-check {:?} changed {}",
            start.elapsed(),
            inc.updated
        );
        assert_eq!(inc.updated, 0);
        Ok(())
    }
}
