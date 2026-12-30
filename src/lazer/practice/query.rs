//! 练习室查询在工作线程中执行。临时表只存排序后的键和小型统计，UI 只拿可见区附近的行。
use super::*;
use crate::lazer::scores::Local;
use crate::preview::recording::clips::{ChartKey, Clips};
use chrono::{Local as Timezone, Utc};
use rusqlite::{OptionalExtension, Row, params, params_from_iter, types::Value};

pub const WINDOW: usize = 96;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Account {
    pub actor: String,
    pub id: u32,
    pub name: String,
    pub plays: usize,
}

impl Account {
    /// 用户可填写官网 ID 或昵称。数字优先按 ID 处理，已解析的官网 ID 能区分
    /// 同名记录。只有昵称时优先官网账号，再沿用局数和 actor 的稳定顺序。
    pub fn preferred<'a>(
        accounts: &'a [Self],
        name: &str,
        resolved_id: Option<u32>,
    ) -> Option<&'a Self> {
        let name = name.trim();
        let id = name
            .parse::<u32>()
            .ok()
            .or(resolved_id)
            .filter(|&id| id > 1);
        let found = if let Some(id) = id {
            accounts.iter().find(|a| a.id == id)
        } else if !name.is_empty() {
            accounts
                .iter()
                .filter(|a| a.name.eq_ignore_ascii_case(name))
                .min_by_key(|a| a.id <= 1)
        } else {
            None
        };
        found.or_else(|| accounts.first())
    }

    pub fn label(&self) -> String {
        if self.name.is_empty() {
            "离线玩家".into()
        } else if self.id <= 1 {
            format!("{} · 本机", self.name)
        } else {
            self.name.clone()
        }
    }
}

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    #[default]
    History,
    Near,
    Library,
    Lists,
    Stats,
    Growth,
}

#[derive(Default, Clone, Debug, PartialEq)]
pub struct Query {
    pub page: Page,
    pub mode: u8,
    pub actor: String,
    pub text: String,
    pub period: usize,
    pub day: Option<chrono::NaiveDate>,
    pub result: usize,
    /// 仅后台执行「有练习片段」的查询时传入快照，普通刷新无需枚举收藏。
    pub(crate) clips: Option<Clips>,
    /// 从收藏进入时限定同版谱面和玩法，不能用标题或在线 ID 模糊匹配。
    pub(crate) clip_chart: Option<ChartKey>,
    pub sort: usize,
    pub mods: usize,
    pub min_acc: usize,
    pub include_fc: bool,
    pub min_star: Option<f64>,
    pub max_star: Option<f64>,
    pub min_bpm: Option<f64>,
    pub max_bpm: Option<f64>,
    pub bounds: [Option<f64>; 8],
    pub bucket: Option<super::stats::Bucket>,
    pub focus: Option<i64>,
    pub song: Option<std::sync::Arc<crate::lazer::music::Charts>>,
    pub similar: Option<(i64, f64, f64, f64, f64, f64)>,
}

pub const PERIODS: [&str; 3] = ["全部时间", "近 7 天", "近 30 天"];
pub const PLAYED: [&str; 6] = ["全部难度", "未玩过", "玩过", "已通过", "已 FC", "未满连"];
pub const OUTCOMES: [&str; 8] = [
    "全部",
    "已通过",
    "未通过",
    "有录像",
    "未上传",
    "已 FC",
    "lazer 原生",
    "有练习片段",
];
pub const WITH_REPLAY: usize = 3;
pub const WITH_CLIPS: usize = 7;
pub const NEAR: [&str; 6] = [
    "1 Miss",
    "2 Miss",
    "3 Miss",
    "滑条断连",
    "高准确率",
    "全部机会",
];
pub const ACCURACIES: [&str; 6] = ["不限", "90%", "95%", "97%", "98%", "99%"];
pub const MODS: [&str; 10] = ["全部", "NM", "HD", "HR", "DT", "NC", "HT", "EZ", "FL", "CL"];

impl Query {
    pub(crate) fn with_clips(&self) -> bool {
        self.page == Page::History && self.result == WITH_CLIPS
    }

    /// ObjKey 仅在来源曲库内有意义。使用 Store 打开时解析过的规范路径，
    /// 既能识别 storage.ini 重定向，也不会因同一目录的不同写法清空筛选。
    pub fn bind_library(&mut self, previous: &mut Option<PathBuf>, store: &Store) -> bool {
        if previous.as_ref() == Some(&store.root) {
            return false;
        }
        self.focus = None;
        self.similar = None;
        *previous = Some(store.root.clone());
        true
    }

    pub fn order_labels(&self) -> &'static [&'static str] {
        match self.page {
            Page::History => &["最近游玩", "最高准确率", "最高得分", "最高星级"],
            Page::Near => &["最近游玩", "尝试最多", "最高准确率", "单曲提升", "加权收益"],
            Page::Lists | Page::Stats | Page::Growth => &[],
            Page::Library => &[
                "最近入库",
                "最近游玩",
                "星级升序",
                "星级降序",
                "BPM 升序",
                "时长升序",
                "游玩最多",
            ],
        }
    }
    pub fn reset(&mut self) {
        *self = Self {
            mode: self.mode,
            actor: self.actor.clone(),
            page: self.page,
            text: self.text.clone(),
            ..Self::default()
        };
    }
}

#[derive(Clone, Default, Debug)]
pub struct MapInfo {
    pub key: i64,
    pub sid: u32,
    pub bid: u32,
    pub title: String,
    pub artist: String,
    pub creator: String,
    pub version: String,
    pub stars: f64,
    pub bpm: f64,
    pub seconds: u32,
    pub cs: f64,
    pub ar: f64,
    pub od: f64,
    pub hp: f64,
    pub status: i32,
}

impl MapInfo {
    fn read(row: &Row<'_>) -> rusqlite::Result<Self> {
        let Some(key) = row.get("map_key")? else {
            let hash: String = row.get("chart_hash")?;
            return Ok(Self {
                title: "原版本未入库".into(),
                version: hash.chars().take(12).collect(),
                ..Default::default()
            });
        };
        Ok(Self {
            key,
            sid: row.get("sid")?,
            bid: row.get("bid")?,
            title: row.get("title")?,
            artist: row.get("artist")?,
            creator: row.get("creator")?,
            version: row.get("version")?,
            stars: row.get("stars")?,
            bpm: row.get("bpm")?,
            seconds: row.get("seconds")?,
            cs: row.get("cs")?,
            ar: row.get("ar")?,
            od: row.get("od")?,
            hp: row.get("hp")?,
            status: row.get("status")?,
        })
    }
}

#[derive(Clone, Default, Debug)]
pub struct Entry {
    pub index: usize,
    pub clip_key: Option<ChartKey>,
    pub map: MapInfo,
    pub score_key: i64,
    pub mode: u8,
    pub date: String,
    pub grade: String,
    pub acc: f64,
    pub combo: u32,
    pub possible: Option<u32>,
    pub points: u64,
    pub mods: String,
    pub misses: Option<u32>,
    pub drops: Option<u32>,
    pub full: Option<bool>,
    pub replay: bool,
    pub online: bool,
    pub legacy: bool,
    pub attempts: u32,
    pub pp: Option<f64>,
    pub fc: Option<f64>,
    pub gain: Option<f64>,
    pub place: Option<usize>,
}

#[derive(Debug, Default)]
pub struct Window {
    pub total: usize,
    pub start: usize,
    pub rows: Vec<Entry>,
}

impl Window {
    pub fn get(&self, i: usize) -> Option<&Entry> {
        self.rows.get(i.checked_sub(self.start)?)
    }
}

pub(super) fn session(db: &Connection) -> Result<()> {
    db.execute_batch("
        CREATE TEMP VIEW results AS
          SELECT p.*, COALESCE(u.name,'') AS username, COALESCE(u.uid,0) AS uid,
          CASE WHEN u.uid>1 THEN 'id:'||u.uid ELSE 'local:'||lower(COALESCE(u.name,'')) END AS actor
          FROM plays p LEFT JOIN owners u ON p.owner=u.key;
        CREATE TEMP TABLE selection(
          idx INTEGER PRIMARY KEY, map_key INTEGER, score_key INTEGER, attempts INTEGER,
          pp REAL, fc REAL, gain REAL, place INTEGER
        );
        CREATE TEMP TABLE mine(key INTEGER PRIMARY KEY);
        CREATE TEMP TABLE summary(hash TEXT PRIMARY KEY, attempts INTEGER, passed INTEGER, full INTEGER, last INTEGER, best INTEGER) WITHOUT ROWID;
    ")?;
    Ok(())
}

struct Criteria {
    sql: String,
    args: Vec<Value>,
}

impl Criteria {
    fn new() -> Self {
        Self {
            sql: String::new(),
            args: vec![],
        }
    }
    fn field(&mut self, sql: &str, value: impl Into<Value>) {
        self.sql.push_str(" AND ");
        self.sql.push_str(sql);
        self.args.push(value.into());
    }

    fn maps(&mut self, q: &Query) -> Result<()> {
        if let Some(song) = &q.song {
            let sql = if q.page == Page::Library {
                "m.hash IN (SELECT value FROM json_each(?))"
            } else {
                "p.hash IN (SELECT value FROM json_each(?))"
            };
            self.field(sql, serde_json::to_string(&song.hashes)?);
        }
        if q.page == Page::Library {
            for (col, pair) in ["m.cs", "m.ar", "m.od", "m.seconds"]
                .into_iter()
                .zip(q.bounds.as_chunks::<2>().0)
            {
                if let Some(v) = pair[0] {
                    self.field(&format!("{col}>=?"), v);
                }
                if let Some(v) = pair[1] {
                    self.field(&format!("{col}<=?"), v);
                }
            }
            if let Some(bucket) = &q.bucket {
                bucket.apply(&mut self.sql, &mut self.args);
            }
            if let Some(key) = q.focus {
                self.field("m.key=?", key);
            }
        }
        for (field, lo, hi) in [
            ("m.stars", q.min_star, q.max_star),
            ("m.bpm", q.min_bpm, q.max_bpm),
        ] {
            anyhow::ensure!(
                !matches!((lo,hi),(Some(l),Some(h)) if l>h),
                "下限不能高于上限"
            );
            if let Some(v) = lo {
                self.field(&format!("{field}>=?"), v);
            }
            if let Some(v) = hi {
                self.field(&format!("{field}<=?"), v);
            }
        }
        for word in q.text.split_whitespace().take(12) {
            self.field("instr(m.search,?)>0", word.to_lowercase());
        }
        Ok(())
    }

    fn scores(&mut self, q: &Query) {
        if let Some(day) = q.day {
            let (start, end) = super::growth::day_bounds(day);
            self.field("p.time>=?", start);
            self.field("p.time<?", end);
        } else if let Some(&days) = [0, 7, 30].get(q.period).filter(|&&v| v > 0) {
            self.field("p.time>=?", Utc::now().timestamp() - days * 86_400);
        }
        if let Some(&min) = [0., 0.90, 0.95, 0.97, 0.98, 0.99]
            .get(q.min_acc)
            .filter(|&&v| v > 0.)
        {
            self.field("p.acc>=?", min);
        }
        if q.mods > 0
            && let Some(&name) = MODS.get(q.mods)
        {
            self.field("instr(' '||p.mods||' ',?)>0", format!(" {name} "));
        }
    }
}

impl Store {
    pub fn accounts(&self) -> Result<Vec<Account>> {
        self.account_rows("SELECT actor,uid,username,count(*),max(time) FROM results GROUP BY actor ORDER BY count(*) DESC,actor")
    }

    /// 录像制作仅列出有标准模式录像的账号，避免默认落在只有其他玩法的玩家上。
    pub(crate) fn recording_accounts(&self) -> Result<Vec<Account>> {
        self.account_rows("SELECT actor,uid,username,count(*),max(time) FROM results WHERE mode=0 AND replay GROUP BY actor ORDER BY count(*) DESC,actor")
    }

    fn account_rows(&self, sql: &str) -> Result<Vec<Account>> {
        let mut stmt = self.db.prepare(sql)?;
        let rows = stmt.query_map([], |r| {
            Ok(Account {
                actor: r.get(0)?,
                id: r.get(1)?,
                name: r.get(2)?,
                plays: r.get(3)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn local(&self, key: i64) -> Result<Local> {
        history::play(&self.db, &self.root, key)?
            .local
            .context("找不到这局成绩")
    }

    /// 切换账号、模式或重建时更新个人统计。一次聚合复用于搜索、状态筛选和随机抽图。
    fn scope(&self, q: &Query, db: &Connection) -> Result<()> {
        db.execute_batch("DELETE FROM mine; DELETE FROM summary;")?;
        db.execute(
            "INSERT INTO mine SELECT key FROM results WHERE actor=?1 AND mode=?2",
            params![q.actor, q.mode],
        )?;
        db.execute_batch(
            "INSERT INTO summary(hash,attempts,passed,full,last,best)
            SELECT hash,count(*),max(grade>=0),max(full),max(time),max(score)
            FROM plays p JOIN mine t ON t.key=p.key GROUP BY hash;",
        )?;
        Ok(())
    }

    pub fn search(&mut self, q: &Query, cancel: &AtomicBool) -> Result<Window> {
        check_cancel(cancel)?;
        let scope = (q.actor.clone(), q.mode);
        let tx = self.db.unchecked_transaction()?;
        if self.scope.as_ref() != Some(&scope) {
            self.scope(q, &tx)?;
        }
        tx.execute("DELETE FROM selection", [])?;
        let mut criteria = Criteria::new();
        criteria.maps(q)?;
        let total = match q.page {
            Page::History | Page::Near => {
                criteria.scores(q);
                let condition = match q.page {
                    Page::Near => {
                        if !q.include_fc {
                            criteria.sql.push_str(" AND COALESCE(a.full,0)=0");
                        }
                        criteria.sql.push_str(
                            " AND p.grade>=0 AND p.misses IS NOT NULL AND m.key IS NOT NULL",
                        );
                        match q.result {
                            0 => "p.misses=1",
                            1 => "p.misses=2",
                            2 => "p.misses=3",
                            3 => "p.misses=0 AND p.drops>0",
                            4 => "p.acc>=0.97 AND p.full=0",
                            _ => "(p.misses BETWEEN 1 AND 3 OR (p.misses=0 AND p.full=0))",
                        }
                    }
                    _ => match q.result {
                        1 => "p.grade>=0",
                        2 => "p.grade<0",
                        WITH_REPLAY => "p.replay",
                        4 => "p.online=0 AND p.old_id IS NULL",
                        5 => "p.full=1",
                        6 => "p.legacy=0",
                        WITH_CLIPS => {
                            let keys = match (q.clips.as_ref(), q.clip_chart) {
                                (Some(c), Some(key))
                                    if key.mode() == q.mode && !c.for_chart(key).is_empty() =>
                                {
                                    vec![key.hash_hex()]
                                }
                                (Some(c), None) => c.chart_hashes(q.mode),
                                _ => Vec::new(),
                            };
                            // bundled SQLite 以一项参数构造查找表，不拼接用户输入或打开录像。
                            criteria.field(
                                "p.hash IN (SELECT value FROM json_each(?))",
                                serde_json::to_string(&keys)?,
                            );
                            "p.replay AND p.legacy=0 AND m.key IS NOT NULL"
                        }
                        _ => "1",
                    },
                };
                let order = match (q.page, q.sort) {
                    (Page::Near, 1) => "a.attempts DESC,",
                    (Page::Near, 2) | (Page::History, 1) => "p.acc DESC,",
                    (Page::History, 2) => "p.score DESC,",
                    (Page::History, 3) => "m.stars DESC,",
                    _ => "",
                };
                let sql=format!("INSERT INTO selection(map_key,score_key,attempts)
                  SELECT m.key,p.key,a.attempts FROM mine t JOIN plays p ON p.key=t.key
                  JOIN summary a ON a.hash=p.hash
                  LEFT JOIN maps m ON m.key=(SELECT key FROM maps WHERE hash=p.hash ORDER BY key LIMIT 1)
                  WHERE {condition} {} ORDER BY {order}p.time DESC,p.nanos DESC,p.key DESC",criteria.sql);
                tx.execute(&sql, params_from_iter(criteria.args))?
            }
            Page::Lists | Page::Stats | Page::Growth => 0,
            Page::Library => {
                criteria.field("m.mode=?", q.mode);
                criteria.sql.push_str(match q.result {
                    1 => " AND a.attempts IS NULL",
                    2 => " AND a.attempts>0",
                    3 => " AND a.passed=1",
                    4 => " AND a.full=1",
                    5 => " AND a.full=0",
                    _ => "",
                });
                let order = if let Some((key, sr, bpm, cs, ar, od)) = q.similar {
                    criteria.field("m.key<>?", key);
                    criteria.args.extend([sr, bpm, cs, ar, od].map(Value::from));
                    "abs(m.stars-?)*3+abs(m.bpm-?)/25+abs(m.cs-?)+abs(m.ar-?)+abs(m.od-?)"
                } else {
                    match q.sort {
                        1 => "a.last DESC",
                        2 => "m.stars",
                        3 => "m.stars DESC",
                        4 => "m.bpm",
                        5 => "m.seconds",
                        6 => "a.attempts DESC",
                        _ => "m.added DESC",
                    }
                };
                let sql=format!("INSERT INTO selection(map_key,score_key,attempts)
                    SELECT m.key,NULL,COALESCE(a.attempts,0) FROM maps m LEFT JOIN summary a ON a.hash=m.hash
                    WHERE 1 {} ORDER BY {order},m.key DESC",criteria.sql);
                tx.execute(&sql, params_from_iter(criteria.args))?
            }
        };
        check_cancel(cancel)?;
        tx.commit()?;
        self.scope = Some(scope);
        self.window(0, total)
    }

    pub fn window(&self, start: usize, total: usize) -> Result<Window> {
        let mut stmt=self.db.prepare_cached("SELECT s.idx,m.key AS map_key,COALESCE(m.hash,p.hash) AS chart_hash,
            m.sid,m.bid,m.title,m.artist,m.creator,m.version,m.stars,m.bpm,m.seconds,m.cs,m.ar,m.od,m.hp,m.status,
            s.score_key,COALESCE(p.mode,m.mode) AS mode,COALESCE(p.time,a.last) AS time,p.grade,p.acc,p.combo,p.possible,
            COALESCE(p.score,a.best) AS score,p.mods,p.misses,p.drops,CASE WHEN p.key IS NULL THEN a.full ELSE p.full END AS full,
            p.replay,p.online,p.old_id,p.legacy,s.attempts,COALESCE(s.pp,f.pp,p.pp) AS pp,COALESCE(s.fc,f.fc) AS fc,s.gain,s.place
            FROM selection s LEFT JOIN maps m ON s.map_key=m.key LEFT JOIN plays p ON s.score_key=p.key
            LEFT JOIN predictions f ON f.key=p.key
            LEFT JOIN summary a ON a.hash=m.hash WHERE s.idx>?1 AND s.idx<=?2 ORDER BY s.idx")?;
        let mut rows = stmt.query(params![start, start.saturating_add(WINDOW)])?;
        let mut items = Vec::with_capacity(WINDOW);
        while let Some(r) = rows.next()? {
            let grade = r
                .get::<_, Option<i64>>("grade")?
                .and_then(|v| super::super::scores::rank(v).ok())
                .unwrap_or_default();
            let date = r
                .get::<_, Option<i64>>("time")?
                .and_then(|s| chrono::DateTime::from_timestamp(s, 0))
                .map(|d| {
                    d.with_timezone(&Timezone)
                        .format("%Y-%m-%d %H:%M")
                        .to_string()
                })
                .unwrap_or_default();
            let mode = r.get("mode")?;
            let replay = r.get::<_, Option<bool>>("replay")?.unwrap_or(false);
            let legacy = r.get::<_, Option<bool>>("legacy")?.unwrap_or(false);
            let clip_key = if replay && !legacy {
                ChartKey::new(r.get_ref("chart_hash")?.as_str()?, mode)
            } else {
                None
            };
            items.push(Entry {
                clip_key,
                index: r.get::<_, usize>("idx")? - 1,
                map: MapInfo::read(r)?,
                score_key: r.get::<_, Option<i64>>("score_key")?.unwrap_or_default(),
                mode,
                date,
                grade: grade.into(),
                acc: r.get::<_, Option<f64>>("acc")?.unwrap_or_default(),
                combo: r.get::<_, Option<u32>>("combo")?.unwrap_or_default(),
                possible: r.get("possible")?,
                points: r.get::<_, Option<u64>>("score")?.unwrap_or_default(),
                mods: r.get::<_, Option<String>>("mods")?.unwrap_or_default(),
                misses: r.get("misses")?,
                drops: r.get("drops")?,
                full: r.get("full")?,
                replay,
                online: r.get::<_, Option<i64>>("online")?.unwrap_or(0) > 0
                    || r.get::<_, Option<i64>>("old_id")?.is_some(),
                legacy,
                attempts: r.get("attempts")?,
                pp: r.get("pp")?,
                fc: r.get("fc")?,
                gain: r.get("gain")?,
                place: r.get("place")?,
            });
        }
        Ok(Window {
            total,
            start,
            rows: items,
        })
    }

    /// 同一曲库在刷新期间也可能删掉已定位的谱面，不能让整个练习室一直报错。
    pub fn resolve_focus(&self, q: &mut Query) -> Result<()> {
        if let Some(key) = q.focus {
            match self
                .db
                .query_row("SELECT mode FROM maps WHERE key=?1", [key], |r| r.get(0))
                .optional()?
            {
                Some(mode) => q.mode = mode,
                None => q.focus = None,
            }
        }
        Ok(())
    }

    pub fn random(&self, total: usize, recent: &[usize]) -> Result<(Window, usize)> {
        anyhow::ensure!(total > 0, "筛选结果为空");
        // 每次改变排序或筛选都会清空 recent，因此可直接避开这些行号。
        // 在剩余下标中均匀抽样，再跳过排除项。无须对整张 selection 做反向查找。
        let mut omitted: Vec<_> = recent
            .iter()
            .rev()
            .copied()
            .filter(|&i| i < total)
            .take(total.saturating_sub(1).min(16))
            .collect();
        omitted.sort_unstable();
        omitted.dedup();
        let mut index = fastrand::usize(0..total - omitted.len());
        for skip in omitted {
            if skip > index {
                break;
            }
            index += 1;
        }
        let start = index
            .saturating_sub(WINDOW / 2)
            .min(total.saturating_sub(WINDOW));
        Ok((self.window(start, total)?, index))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn music_scope_filters_by_chart_and_respects_the_active_account() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let mut db = super::super::fixture(temp.path())?;
        let cancel = AtomicBool::new(false);
        let mut query = Query {
            actor: "id:42".into(),
            song: Some(std::sync::Arc::new(crate::lazer::music::Charts {
                title: "Song".into(),
                modes: 1,
                hashes: vec![format!("{:064x}", 2)],
            })),
            ..Default::default()
        };
        let scores = db.search(&query, &cancel)?;
        assert_eq!(
            scores.rows.iter().map(|e| e.score_key).collect::<Vec<_>>(),
            [2, 4]
        );
        query.actor = "id:51".into();
        assert_eq!(db.search(&query, &cancel)?.total, 0);
        query.page = Page::Library;
        let maps = db.search(&query, &cancel)?;
        assert_eq!(maps.total, 1);
        assert_eq!(maps.rows[0].map.key, 2);
        query.reset();
        assert_eq!(db.search(&query, &cancel)?.total, 400);
        Ok(())
    }

    #[test]
    fn clip_filter_matches_the_played_chart_and_active_account_only() -> Result<()> {
        use crate::preview::recording::clips::Clip;
        let temp = tempfile::tempdir()?;
        let mut store = super::super::fixture(temp.path())?;
        let flag = AtomicBool::new(false);
        let mut q = Query {
            actor: "id:42".into(),
            result: WITH_CLIPS,
            ..Default::default()
        };
        assert_eq!(store.search(&q, &flag)?.total, 0);
        let key = ChartKey::new(&format!("{:064x}", 2), 0).unwrap();
        let other = ChartKey::new(&format!("{:064x}", 3), 1).unwrap();
        let mut clips = Clips::default();
        for (n, k) in [key, key, other].into_iter().enumerate() {
            clips
                .add(Clip::new(k, n as f32 * 100., 3000.).unwrap())
                .unwrap();
        }
        assert_eq!(clips.chart_hashes(0), [format!("{:064x}", 2)]);
        q.clips = Some(clips);
        let found = store.search(&q, &flag)?;
        assert_eq!(
            found.rows.iter().map(|e| e.score_key).collect::<Vec<_>>(),
            [2, 4]
        );
        assert!(found.rows.iter().all(|e| e.clip_key == Some(key)));
        let second = ChartKey::new(&format!("{:064x}", 5), 0).unwrap();
        q.clips
            .as_mut()
            .unwrap()
            .add(Clip::new(second, 0., 3000.).unwrap())
            .unwrap();
        q.clip_chart = Some(second);
        let selected = store.search(&q, &flag)?;
        assert!(selected.total > 0 && selected.rows.iter().all(|e| e.clip_key == Some(second)));
        q.clip_chart = Some(other);
        assert_eq!(store.search(&q, &flag)?.total, 0);
        q.clip_chart = Some(key);
        q.actor = "id:51".into();
        assert_eq!(store.search(&q, &flag)?.total, 0);
        q.actor = "id:42".into();
        q.text = "Northern".into();
        q.period = 1;
        q.mods = 2;
        assert_eq!(store.search(&q, &flag)?.total, 2);
        store.db.execute_batch(
            "UPDATE plays SET legacy=1 WHERE key=2; UPDATE plays SET replay=0 WHERE key=4;",
        )?;
        assert_eq!(store.search(&q, &flag)?.total, 0);
        q.reset();
        assert!(q.clip_chart.is_none());
        q.result = 6;
        assert_eq!(store.search(&q, &flag)?.total, 299);
        assert!(store.search(&q, &AtomicBool::new(true)).is_err());
        Ok(())
    }

    #[test]
    fn account_preference_resolves_ids_before_ambiguous_names() {
        let player = |id: u32, name: &str| Account {
            id,
            name: name.into(),
            actor: if id > 1 {
                format!("id:{id}")
            } else {
                format!("local:{name}")
            },
            plays: 10,
        };
        let accounts = [
            player(7, "Common"),
            player(0, "51"),
            player(1, "Tester"),
            player(42, "Tester"),
            player(51, "Tester"),
        ];
        let choose = |name: &str, id| Account::preferred(&accounts, name, id).unwrap().id;
        assert_eq!(choose(" 51 ", Some(42)), 51);
        assert_eq!(choose("tEsTeR", Some(51)), 51);
        assert_eq!(choose("tester", None), 42);
        assert_eq!(choose("", None), 7);
        assert_eq!(choose("Not present", None), 7);
        assert!(Account::preferred(&[], "42", None).is_none());
    }

    #[test]
    fn map_keys_are_scoped_to_the_open_library_while_regular_filters_survive() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let mut a = super::super::fixture(&temp.path().join("a"))?;
        let mut b = super::super::fixture(&temp.path().join("b"))?;
        // 两份 Realm 都有第 42 行，但内容和玩法不同，绝不能让旧定位反向切换玩法。
        b.db.execute(
            "UPDATE maps SET hash=printf('%064x',9001),mode=3,title='Another map' WHERE key=42",
            [],
        )?;
        let cancel = AtomicBool::new(false);
        let ordinary = Query {
            page: Page::Library,
            actor: "id:42".into(),
            text: "Northern".into(),
            sort: 3,
            min_star: Some(5.),
            ..Default::default()
        };
        for similar in [false, true] {
            let mut q = ordinary.clone();
            let mut root = None;
            assert!(q.bind_library(&mut root, &a));
            if similar {
                q.similar = Some((42, 6., 180., 4., 9., 8.5));
            } else {
                q.focus = Some(42);
            }
            let selected = q.clone();
            assert!(!q.bind_library(&mut root, &a));
            a.resolve_focus(&mut q)?;
            assert_eq!(q, selected);
            let same = a.search(&q, &cancel)?;
            assert_eq!(same.total, if similar { 399 } else { 1 });
            assert!(q.bind_library(&mut root, &b));
            b.resolve_focus(&mut q)?;
            assert_eq!(q, ordinary);
            assert_eq!(b.search(&q, &cancel)?.total, 399);
        }
        Ok(())
    }

    #[test]
    fn deleting_the_focused_map_does_not_break_the_next_search() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let mut db = super::super::fixture(temp.path())?;
        let mut q = Query {
            page: Page::Library,
            mode: 2,
            focus: Some(42),
            ..Default::default()
        };
        db.resolve_focus(&mut q)?;
        assert_eq!((q.mode, q.focus), (0, Some(42)));
        db.db.execute("DELETE FROM maps WHERE key=42", [])?;
        db.resolve_focus(&mut q)?;
        assert_eq!((q.mode, q.focus), (0, None));
        assert_eq!(db.search(&q, &AtomicBool::new(false))?.total, 399);
        Ok(())
    }

    #[test]
    fn recent_random_results_are_excluded_even_on_a_short_page() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let mut db = super::super::fixture(temp.path())?;
        let q = Query {
            page: Page::Library,
            ..Default::default()
        };
        let win = db.search(&q, &AtomicBool::new(false))?;
        assert!(win.total >= 4);
        for _ in 0..8 {
            assert_eq!(db.random(4, &[3, 1, 0, 2])?.1, 3);
            assert_eq!(db.random(3, &[1, 2])?.1, 0);
            assert_eq!(db.random(1, &[0])?.1, 0);
            assert_ne!(db.random(win.total, &[0, win.total, 1])?.1, 0);
        }
        assert!(db.random(0, &[]).is_err());
        Ok(())
    }

    #[test]
    fn account_boundaries_filters_and_virtual_rows() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let mut db = super::super::fixture(temp.path())?;
        let cancel = AtomicBool::new(false);
        let mut q = Query {
            actor: "id:42".into(),
            ..Default::default()
        };
        let r = db.search(&q, &cancel)?;
        assert_eq!(r.total, 300);
        assert_eq!(r.rows.len(), WINDOW);
        assert_eq!(r.rows[0].score_key, 1);
        let end = db.window(296, 300)?;
        assert_eq!(end.rows.len(), 4);
        assert_eq!(end.get(299).unwrap().score_key, 300);
        q.actor = "id:51".into();
        assert_eq!(db.search(&q, &cancel)?.total, 19);
        q.actor = "local:".into();
        assert_eq!(db.search(&q, &cancel)?.total, 1);
        q.actor = "id:42".into();
        q.mode = 1;
        assert_eq!(db.search(&q, &cancel)?.total, 0);
        q.mode = 0;
        q.text = "' OR 1=1;--".into();
        assert_eq!(db.search(&q, &cancel)?.total, 0);
        q.text = "Lights Evening".into();
        q.max_star = Some(5.5);
        q.min_bpm = Some(161.);
        q.period = 1;
        // 第 4 局使用的是第 2 个难度的哈希，按真实版本筛选后只剩第 1、5 局。
        assert_eq!(
            db.search(&q, &cancel)?
                .rows
                .iter()
                .map(|r| r.score_key)
                .collect::<Vec<_>>(),
            [1, 5]
        );
        q.text.clear();
        q.page = Page::Near;
        q.reset();
        let hits = db.search(&q, &cancel)?;
        assert_eq!(hits.total, 277);
        assert!(
            hits.rows
                .iter()
                .all(|e| e.map.bid != 2 && e.grade != "F" && e.misses == Some(1))
        );
        q.include_fc = true;
        assert_eq!(db.search(&q, &cancel)?.total, 278);
        q.result = 3;
        assert_eq!(db.search(&q, &cancel)?.rows[0].score_key, 3);
        q.page = Page::Library;
        q.reset();
        let maps = db.search(&q, &cancel)?;
        assert_eq!(maps.total, 400);
        assert_eq!(maps.rows[1].attempts, 2);
        assert_eq!(maps.rows[1].full, Some(true));
        assert!(db.search(&q, &AtomicBool::new(true)).is_err());
        Ok(())
    }
}
