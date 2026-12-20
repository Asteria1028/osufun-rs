//! SQLite 保存上架目录和扫描断点。断点表示已处理到哪一页，下载和导入各有自己的进度。
use super::*;
use rusqlite::{Connection, OptionalExtension, params};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Position {
    pub lower: NaiveDate,
    pub started: NaiveDate,
    pub phase: usize,
    pub pages: usize,
    pub through: String,
    pub cursor: Option<String>,
    pub updated: chrono::DateTime<Utc>,
    pub complete: bool,
    generation: u64,
}

impl Position {
    pub fn label(&self) -> String {
        let time = self
            .updated
            .with_timezone(&chrono::Local)
            .format("%m-%d %H:%M");
        if self.pages == 0 {
            format!("{} 起待扫描", self.lower)
        } else if self.complete {
            format!("上次同步 {time} · 下次增量检查")
        } else if self.phase == 1 {
            format!("{time} · 待续扫 Qualified · 第 {} 页", self.pages)
        } else {
            format!(
                "{time} · 已存 {} 页 · {} 起待续扫",
                self.pages, self.through
            )
        }
    }
}

pub(super) struct Index {
    conn: Connection,
    scope: String,
}
fn scope(options: &Options) -> String {
    format!(
        "{}:{}:{}",
        options.mode,
        options.ranked_only,
        options.date.trim()
    )
}

pub fn path() -> PathBuf {
    crate::download::library_path().with_file_name("beatmaps-v1.sqlite3")
}

pub fn status(options: &Options) -> Option<String> {
    let conn =
        Connection::open_with_flags(path(), rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).ok()?;
    let index = Index {
        conn,
        scope: scope(options),
    };
    index.saved().ok()?.map(|p| p.label())
}

impl Index {
    pub fn open(path: &Path, options: &Options) -> Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let conn = Connection::open(path).context("无法打开本地谱面索引")?;
        Self::new(conn, options)
    }
    pub fn new(conn: Connection, options: &Options) -> Result<Self> {
        conn.execute_batch("
            CREATE TABLE IF NOT EXISTS runs(scope TEXT PRIMARY KEY, state TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS sets(sid INTEGER PRIMARY KEY, title TEXT, artist TEXT, creator TEXT);
            CREATE TABLE IF NOT EXISTS hits(scope TEXT, sid INTEGER, stamp INTEGER, status INTEGER, generation INTEGER,
                PRIMARY KEY(scope,sid)) WITHOUT ROWID;
            CREATE INDEX IF NOT EXISTS by_ranked_date ON hits(scope,stamp,sid);
            CREATE TABLE IF NOT EXISTS cursors(scope TEXT, phase INTEGER, cursor TEXT,
                PRIMARY KEY(scope,phase,cursor)) WITHOUT ROWID;")?;
        Ok(Self {
            conn,
            scope: scope(options),
        })
    }

    pub fn saved(&self) -> Result<Option<Position>> {
        let json: Option<String> = self
            .conn
            .query_row(
                "SELECT state FROM runs WHERE scope=?1",
                [&self.scope],
                |r| r.get(0),
            )
            .optional()?;
        json.map(|s| serde_json::from_str(&s).context("本地断点已损坏"))
            .transpose()
    }

    pub fn begin(&mut self, start: NaiveDate, today: NaiveDate, full: bool) -> Result<Position> {
        let previous = if full {
            self.saved().unwrap_or(None)
        } else {
            self.saved()?
        };
        if !full
            && let Some(p) = &previous
            && !p.complete
            // Qualified is a moving list. After crossing UTC midnight, recheck
            // recent leaderboard changes before reading the new queue.
            && !(p.phase == 1 && p.started < today)
        {
            ensure!(
                p.lower >= start
                    && p.lower <= today
                    && p.phase <= 1
                    && p.cursor.as_ref().is_none_or(|c| c.len() <= 8192),
                "本地断点无效，请重新全量检查"
            );
            return Ok(p.clone());
        }
        // Overlap the last UTC day so equal timestamps and rankings received
        // during the previous scan cannot fall between consecutive requests.
        let lower = previous
            .as_ref()
            .filter(|_| !full)
            .map(|p| (p.started.min(today) - TimeDelta::days(1)).max(start))
            .unwrap_or(start);
        let p = Position {
            lower,
            started: today,
            phase: 0,
            pages: 0,
            cursor: None,
            complete: false,
            through: lower.to_string(),
            updated: Utc::now(),
            generation: previous.map_or(1, |p| p.generation + 1),
        };
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM cursors WHERE scope=?1", [&self.scope])?;
        if full {
            tx.execute("DELETE FROM hits WHERE scope=?1", [&self.scope])?;
        }
        tx.execute(
            "INSERT OR REPLACE INTO runs VALUES (?1,?2)",
            params![self.scope, serde_json::to_string(&p)?],
        )?;
        tx.commit()?;
        Ok(p)
    }

    pub fn read_cached(
        &self,
        p: &Position,
        mode: u8,
        stop: &AtomicBool,
        mut visit: impl FnMut(Set),
    ) -> Result<()> {
        let mut stmt = self.conn.prepare(
            "SELECT sid,title,artist,creator,status FROM hits JOIN sets USING(sid)
           WHERE scope=?1 AND (generation=?2 OR (status!=3 AND stamp<?3)) ORDER BY stamp,sid",
        )?;
        let mut rows = stmt.query(params![self.scope, p.generation, midnight(p.lower)])?;
        while let Some(row) = rows.next()? {
            check(stop)?;
            visit(Set {
                sid: row.get(0)?,
                title: row.get(1)?,
                artist: row.get(2)?,
                creator: row.get(3)?,
                approved: row.get(4)?,
                modes: 1 << mode,
                ..Default::default()
            });
        }
        Ok(())
    }

    pub fn commit(&mut self, old: &Position, p: &Position, hits: &[(Set, i64)]) -> Result<()> {
        // 同一事务内写入这一页及其下一页游标。中途由 ? 返回时，未提交的事务会回滚。
        let tx = self.conn.transaction()?;
        if let Some(next) = &p.cursor {
            ensure!(
                tx.execute(
                    "INSERT OR IGNORE INTO cursors VALUES(?1,?2,?3)",
                    params![self.scope, p.phase, next]
                )? == 1,
                "官网分页游标重复，可重新全量检查"
            );
        }
        {
            let mut meta = tx.prepare("INSERT OR REPLACE INTO sets VALUES(?1,?2,?3,?4)")?;
            let mut hit = tx.prepare("INSERT OR REPLACE INTO hits VALUES(?1,?2,?3,?4,?5)")?;
            for (set, stamp) in hits {
                meta.execute(params![set.sid, set.title, set.artist, set.creator])?;
                hit.execute(params![
                    self.scope,
                    set.sid,
                    stamp,
                    set.approved,
                    p.generation
                ])?;
            }
        }
        if p.complete {
            tx.execute(
                "DELETE FROM hits WHERE scope=?1 AND generation!=?2 AND (status=3 OR stamp>=?3)",
                params![self.scope, p.generation, midnight(p.lower)],
            )?;
            tx.execute("DELETE FROM cursors WHERE scope=?1", [&self.scope])?;
        }
        // 用读取时的旧断点作更新条件。另一次扫描若已抢先提交，这次更新会影响零行，
        // 整页一起回滚，防止用较旧的游标覆盖新进度。
        ensure!(
            tx.execute(
                "UPDATE runs SET state=?1 WHERE scope=?2 AND state=?3",
                params![
                    serde_json::to_string(p)?,
                    self.scope,
                    serde_json::to_string(old)?
                ]
            )? == 1,
            "断点已由其他任务更新，请重新开始检查"
        );
        tx.commit()?;
        Ok(())
    }
}
fn midnight(date: NaiveDate) -> i64 {
    date.and_hms_opt(0, 0, 0).unwrap().and_utc().timestamp()
}
