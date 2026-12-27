//! 练习清单在配置目录单独保存。清单不引用可重建索引中的 ObjKey，
//! 每次浏览按当前曲库重新匹配。整套收藏和单个难度是两种不同的条目。
use super::Store;
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::Path,
};

const NAME_LEN: usize = 64;
const MAX_ITEMS: usize = 20_000;
const MAX_FILE: usize = 4 * 1024 * 1024;
const FORMAT: &str = "osufun.practice-list";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Summary {
    pub id: i64,
    pub name: String,
    pub total: usize,
    pub missing: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub id: i64,
    /// 仅本次查询有效。整套谱面会选一个已安装的代表难度，不等于用户指定了这个难度。
    pub key: Option<i64>,
    pub sid: u32,
    pub bid: u32,
    pub mode: Option<u8>,
    pub title: String,
    pub artist: String,
    pub version: String,
    pub set_only: bool,
    /// 原始指纹在当前曲库找不到，按在线难度 ID 找到了其他版本。
    pub changed: bool,
}

pub(super) fn attach(db: &Connection, path: &Path) -> Result<()> {
    if let Some(dir) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(dir).context("无法创建练习清单目录")?;
    }
    db.execute(
        "ATTACH DATABASE ?1 AS lists",
        [path.to_str().context("无法识别清单路径")?],
    )
    .context("无法打开练习清单")?;
    db.execute_batch("PRAGMA foreign_keys=ON; PRAGMA lists.cache_size=-1024;")?;
    // 自增 ID 防止删除后复用旧界面上仍在显示的条目 ID。
    db.execute_batch("
        CREATE TABLE IF NOT EXISTS lists.groups (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            name TEXT NOT NULL COLLATE NOCASE UNIQUE
        );
        CREATE TABLE IF NOT EXISTS lists.entries (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            list_id INTEGER NOT NULL REFERENCES groups(id) ON DELETE CASCADE,
            hash TEXT NOT NULL DEFAULT '',
            sid INTEGER NOT NULL DEFAULT 0,
            bid INTEGER NOT NULL DEFAULT 0,
            mode INTEGER,
            title TEXT NOT NULL DEFAULT '',
            artist TEXT NOT NULL DEFAULT '',
            version TEXT NOT NULL DEFAULT '',
            CHECK(hash <> '' OR bid > 0 OR (sid > 0 AND mode IS NULL)),
            CHECK(mode IS NULL OR mode BETWEEN 0 AND 3)
        );
        CREATE INDEX IF NOT EXISTS lists.by_group ON entries(list_id,id);
        CREATE UNIQUE INDEX IF NOT EXISTS lists.by_hash ON entries(list_id,hash) WHERE hash <> '';
        CREATE UNIQUE INDEX IF NOT EXISTS lists.by_bid ON entries(list_id,bid) WHERE bid > 0;
        CREATE UNIQUE INDEX IF NOT EXISTS lists.by_sid ON entries(list_id,sid) WHERE hash = '' AND bid = 0;
    ")?;
    Ok(())
}

// 三处查询共用同一套规则。分开的索引查找避免将每个条目与整个曲库逐行比对。
// 有指纹但没有 BID 的自制谱面只允许精确匹配，不能借用同一套里的其他难度。
const MATCH_KEY: &str = "CASE WHEN e.hash='' AND e.bid=0 THEN
    (SELECT key FROM main.maps WHERE sid=e.sid ORDER BY key LIMIT 1)
    ELSE COALESCE(
        CASE WHEN e.hash<>'' THEN (SELECT key FROM main.maps WHERE hash=e.hash ORDER BY key LIMIT 1) END,
        CASE WHEN e.bid>0 THEN (SELECT key FROM main.maps WHERE bid=e.bid
            AND (e.sid=0 OR sid=e.sid) AND (e.mode IS NULL OR mode=e.mode) ORDER BY key LIMIT 1) END
    ) END";

fn check_name(name: &str) -> Result<&str> {
    let name = name.trim();
    ensure!(
        !name.is_empty() && name.chars().count() <= NAME_LEN && !name.chars().any(char::is_control),
        "清单名称需要 1 至 {NAME_LEN} 个可见字符"
    );
    Ok(name)
}

fn create(db: &Connection, name: &str) -> Result<i64> {
    let added = db.execute(
        "INSERT INTO lists.groups(name) VALUES(?1) ON CONFLICT(name) DO NOTHING",
        [check_name(name)?],
    )?;
    ensure!(added == 1, "已存在同名清单");
    Ok(db.last_insert_rowid())
}

fn require_list(db: &Connection, id: i64) -> Result<()> {
    let found: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM lists.groups WHERE id=?1)",
        [id],
        |r| r.get(0),
    )?;
    ensure!(found, "练习清单不存在");
    Ok(())
}

fn check_count(db: &Connection, id: i64) -> Result<()> {
    let count: usize = db.query_row(
        "SELECT count(*) FROM lists.entries WHERE list_id=?1",
        [id],
        |r| r.get(0),
    )?;
    ensure!(count <= MAX_ITEMS, "每份练习清单最多 {MAX_ITEMS} 项");
    Ok(())
}

impl Store {
    pub fn lists(&self) -> Result<Vec<Summary>> {
        let sql = format!(
            "SELECT g.id,g.name,count(e.id),
            sum(CASE WHEN e.id IS NOT NULL AND ({MATCH_KEY}) IS NULL THEN 1 ELSE 0 END)
            FROM lists.groups g LEFT JOIN lists.entries e ON e.list_id=g.id
            GROUP BY g.id ORDER BY g.id"
        );
        let mut stmt = self.db.prepare(&sql)?;
        Ok(stmt
            .query_map([], |r| {
                Ok(Summary {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    total: r.get(2)?,
                    missing: r.get(3)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn list_entries(&self, id: i64, offset: usize, limit: usize) -> Result<Vec<Entry>> {
        let sql = format!("SELECT e.id,m.key,
            coalesce(nullif(m.sid,0),e.sid), CASE WHEN e.hash='' AND e.bid=0 THEN 0 ELSE coalesce(nullif(m.bid,0),e.bid) END,
            CASE WHEN e.hash='' AND e.bid=0 THEN NULL ELSE coalesce(m.mode,e.mode) END,
            substr(coalesce(nullif(m.title,''),nullif(e.title,''),
                CASE WHEN e.bid>0 THEN '难度 #'||e.bid
                    WHEN e.sid>0 THEN '谱面集 #'||e.sid ELSE '本地谱面 '||substr(e.hash,1,8) END),1,256),
            substr(coalesce(nullif(m.artist,''),e.artist),1,256),
            CASE WHEN e.hash='' AND e.bid=0 THEN '' ELSE substr(coalesce(nullif(m.version,''),e.version),1,256) END,
            (e.hash='' AND e.bid=0), (m.key IS NOT NULL AND e.hash<>'' AND m.hash<>e.hash)
            FROM lists.entries e LEFT JOIN main.maps m ON m.key=({MATCH_KEY})
            WHERE e.list_id=?1 ORDER BY e.id LIMIT ?2 OFFSET ?3");
        let mut stmt = self.db.prepare(&sql)?;
        Ok(stmt
            .query_map(
                params![id, limit.min(MAX_ITEMS), offset.min(MAX_ITEMS)],
                |r| {
                    Ok(Entry {
                        id: r.get(0)?,
                        key: r.get(1)?,
                        sid: r.get(2)?,
                        bid: r.get(3)?,
                        mode: r.get(4)?,
                        title: r.get(5)?,
                        artist: r.get(6)?,
                        version: r.get(7)?,
                        set_only: r.get(8)?,
                        changed: r.get(9)?,
                    })
                },
            )?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn missing_sids(&self, id: i64) -> Result<Vec<u32>> {
        let sql = format!(
            "SELECT DISTINCT e.sid FROM lists.entries e
            WHERE e.list_id=?1 AND e.sid>0 AND ({MATCH_KEY}) IS NULL ORDER BY e.sid"
        );
        let mut stmt = self.db.prepare(&sql)?;
        Ok(stmt
            .query_map([id], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn create_list(&self, name: &str) -> Result<i64> {
        create(&self.db, name)
    }

    pub fn rename_list(&self, id: i64, name: &str) -> Result<()> {
        let updated = self.db.execute(
            "UPDATE OR IGNORE lists.groups SET name=?1 WHERE id=?2",
            params![check_name(name)?, id],
        )?;
        ensure!(updated == 1, "清单不存在或名称已使用");
        Ok(())
    }

    pub fn delete_list(&self, id: i64) -> Result<()> {
        ensure!(
            self.db
                .execute("DELETE FROM lists.groups WHERE id=?1", [id])?
                == 1,
            "练习清单不存在"
        );
        Ok(())
    }

    pub fn add_maps(&self, id: i64, keys: &[i64]) -> Result<usize> {
        self.edit_list(id, keys, |db| {
            let mut insert = db.prepare(
               "INSERT INTO lists.entries(list_id,hash,sid,bid,mode,title,artist,version)
                SELECT ?1,hash,sid,bid,mode,substr(title,1,256),substr(artist,1,256),substr(version,1,256)
                FROM main.maps WHERE key=?2 ON CONFLICT DO NOTHING",
            )?;
            let mut added = 0;
            for key in keys {
                added += insert.execute(params![id, key])?;
            }
            Ok(added)
        })
    }

    pub fn add_sets(&self, id: i64, sids: &[u32]) -> Result<usize> {
        self.edit_list(id, sids, |db| {
            let mut insert = db.prepare(
                "INSERT INTO lists.entries(list_id,sid) VALUES(?1,?2) ON CONFLICT DO NOTHING",
            )?;
            let mut added = 0;
            for &sid in sids {
                ensure!(sid > 0 && i32::try_from(sid).is_ok(), "无效的谱面集 ID");
                added += insert.execute(params![id, sid])?;
            }
            Ok(added)
        })
    }

    /// 目标组已有相同项目时合并，返回实际离开原组的条目数。
    pub fn move_entries(&self, from: i64, to: i64, ids: &[i64]) -> Result<usize> {
        self.edit_list(to, ids, |db| {
            if from == to {
                return Ok(0);
            }
            require_list(db, from)?;
            let mut copy = db.prepare(
                "INSERT INTO lists.entries(list_id,hash,sid,bid,mode,title,artist,version)
                SELECT ?1,hash,sid,bid,mode,title,artist,version FROM lists.entries
                WHERE list_id=?2 AND id=?3 ON CONFLICT DO NOTHING",
            )?;
            let mut remove = db.prepare("DELETE FROM lists.entries WHERE list_id=?1 AND id=?2")?;
            let mut moved = 0;
            for id in ids {
                copy.execute(params![to, from, id])?;
                moved += remove.execute(params![from, id])?;
            }
            Ok(moved)
        })
    }

    pub fn remove_entries(&self, id: i64, ids: &[i64]) -> Result<usize> {
        self.edit_list(id, ids, |db| {
            let mut remove = db.prepare("DELETE FROM lists.entries WHERE list_id=?1 AND id=?2")?;
            let mut count = 0;
            for row in ids {
                count += remove.execute(params![id, row])?;
            }
            Ok(count)
        })
    }

    fn edit_list<T>(
        &self,
        id: i64,
        items: &[T],
        edit: impl FnOnce(&Connection) -> Result<usize>,
    ) -> Result<usize> {
        ensure!(items.len() <= MAX_ITEMS, "单次操作最多 {MAX_ITEMS} 项");
        let tx = self.db.unchecked_transaction()?;
        require_list(&tx, id)?;
        let result = edit(&tx)?;
        check_count(&tx, id)?;
        tx.commit()?;
        Ok(result)
    }

    /// 只导出谱面身份。使用原始指纹，不让临时匹配到的新版覆盖旧版本选择。
    pub fn export_list(&self, id: i64, path: &Path) -> Result<usize> {
        check_json(path)?;
        let tx = self.db.unchecked_transaction()?;
        require_list(&tx, id)?;
        check_count(&tx, id)?;
        let entries = tx
            .prepare("SELECT sid,bid,hash,mode FROM lists.entries WHERE list_id=?1 ORDER BY id")?
            .query_map([id], |r| {
                Ok(Reference {
                    sid: r.get(0)?,
                    bid: r.get(1)?,
                    hash: r.get(2)?,
                    mode: r.get(3)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        tx.commit()?;
        for entry in &entries {
            entry.validate()?;
        }
        let data = Manifest {
            format: FORMAT.into(),
            version: 1,
            entries,
        };
        let bytes = serde_json::to_vec(&data)?;
        ensure!(bytes.len() <= MAX_FILE, "清单文件超过 4 MiB");
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let mut temp =
            tempfile::NamedTempFile::new_in(parent).context("无法在目标目录创建清单文件")?;
        temp.write_all(&bytes)?;
        temp.as_file().sync_all()?;
        temp.persist_noclobber(path)
            .map_err(|err| err.error)
            .context("无法写出清单，请选择尚未使用的文件名")?;
        Ok(data.entries.len())
    }

    pub fn import_list(&self, path: &Path) -> Result<i64> {
        check_json(path)?;
        let meta = fs::symlink_metadata(path).context("找不到练习清单文件")?;
        ensure!(
            meta.is_file() && meta.len() <= MAX_FILE as u64,
            "请选择不超过 4 MiB 的普通 JSON 文件"
        );
        let mut bytes = Vec::with_capacity(meta.len() as usize);
        File::open(path)?
            .take(MAX_FILE as u64 + 1)
            .read_to_end(&mut bytes)?;
        ensure!(bytes.len() <= MAX_FILE, "清单文件超过 4 MiB");
        let Object(data): Object<Manifest> =
            serde_json::from_slice(&bytes).map_err(|_| anyhow::anyhow!("练习清单格式不正确"))?;
        drop(bytes);
        ensure!(
            data.version == 1 && data.format == FORMAT,
            "不支持此清单格式或版本"
        );
        for entry in &data.entries {
            entry.validate()?;
        }
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("导入清单");
        let base: String = stem.trim().chars().take(NAME_LEN).collect();
        let base = check_name(&base).unwrap_or("导入清单");
        let tx = self.db.unchecked_transaction()?;
        let id = import_group(&tx, base)?;
        {
            let mut add = tx.prepare(
                "INSERT INTO lists.entries(list_id,sid,bid,hash,mode)
                    VALUES(?1,?2,?3,?4,?5) ON CONFLICT DO NOTHING",
            )?;
            for r in data.entries {
                add.execute(params![id, r.sid, r.bid, r.hash, r.mode])?;
            }
        }
        tx.commit()?;
        Ok(id)
    }
}

fn check_json(path: &Path) -> Result<()> {
    ensure!(
        path.extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("json")),
        "请选择 .json 文件"
    );
    Ok(())
}

fn import_group(db: &Connection, base: &str) -> Result<i64> {
    let mut insert =
        db.prepare("INSERT INTO lists.groups(name) VALUES(?1) ON CONFLICT(name) DO NOTHING")?;
    for n in 1..=10_000 {
        let name = if n == 1 {
            base.to_owned()
        } else {
            let suffix = format!(" ({n})");
            let mut name: String = base.chars().take(NAME_LEN - suffix.len()).collect();
            name.push_str(&suffix);
            name
        };
        if insert.execute([name])? == 1 {
            return Ok(db.last_insert_rowid());
        }
    }
    anyhow::bail!("同名清单过多，请更改文件名后重试")
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    format: String,
    version: u32,
    #[serde(deserialize_with = "read_entries")]
    entries: Vec<Reference>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Reference {
    #[serde(default)]
    sid: u32,
    #[serde(default)]
    bid: u32,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    hash: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mode: Option<u8>,
}

impl Reference {
    fn validate(&self) -> Result<()> {
        ensure!(
            i32::try_from(self.sid).is_ok() && i32::try_from(self.bid).is_ok(),
            "无效的在线谱面编号"
        );
        ensure!(self.mode.is_none_or(|m| m <= 3), "无效的游戏模式");
        if self.hash.is_empty() {
            ensure!(
                self.bid > 0 || (self.sid > 0 && self.mode.is_none()),
                "缺少有效的谱面标识"
            );
        } else {
            ensure!(
                self.hash.len() == 64
                    && self
                        .hash
                        .bytes()
                        .all(|v| v.is_ascii_hexdigit() && !v.is_ascii_uppercase()),
                "无效的谱面指纹"
            );
        }
        Ok(())
    }
}

// serde 默认也接受按字段顺序排列的数组。清单和条目必须是带名字的对象，
// 以免把别处导出的 [sid, bid] 或 [bid, sid] 当成有效清单。
struct Object<T>(T);

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Object<T> {
    fn deserialize<D: serde::Deserializer<'de>>(de: D) -> Result<Self, D::Error> {
        use serde::de::{MapAccess, Visitor, value::MapAccessDeserializer};
        struct Expected<T>(std::marker::PhantomData<T>);
        impl<'de, T: Deserialize<'de>> Visitor<'de> for Expected<T> {
            type Value = Object<T>;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("JSON 对象")
            }
            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
                T::deserialize(MapAccessDeserializer::new(map)).map(Object)
            }
        }
        de.deserialize_map(Expected(std::marker::PhantomData))
    }
}

// 边解析边限数，防止由大量短对象组成的小文件在反序列化后膨胀成超大数组。
fn read_entries<'de, D: serde::Deserializer<'de>>(de: D) -> Result<Vec<Reference>, D::Error> {
    use serde::de::{Error, SeqAccess, Visitor};
    struct Entries;
    impl<'de> Visitor<'de> for Entries {
        type Value = Vec<Reference>;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("有限数量的谱面标识")
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
            let mut items = Vec::new();
            while let Some(Object(item)) = seq.next_element()? {
                if items.len() >= MAX_ITEMS {
                    return Err(A::Error::custom("清单条目过多"));
                }
                items.push(item);
            }
            Ok(items)
        }
    }
    de.deserialize_seq(Entries)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    // main 始终使用独立的内存数据库。只在临时目录中生成可持久化的清单文件。
    fn fixture(dir: &Path) -> Result<Store> {
        let db = Connection::open_in_memory()?;
        db.execute_batch("PRAGMA trusted_schema=OFF;
            CREATE TABLE maps(key INTEGER PRIMARY KEY,hash TEXT,sid INTEGER,bid INTEGER,mode INTEGER,title TEXT,artist TEXT,version TEXT);
            CREATE INDEX maps_hash ON maps(hash);
            CREATE INDEX maps_sid ON maps(sid);
            CREATE INDEX maps_bid ON maps(bid);")?;
        attach(&db, &dir.join("练习's/practice-lists-v1.sqlite3"))?;
        Ok(Store {
            db,
            root: dir.into(),
            scope: None,
            _lease: None,
        })
    }

    fn populate(store: &Store) -> Result<()> {
        for (key, hash, sid, bid, mode) in [
            (1, "a", 33, 101, 0),
            (2, "b", 33, 102, 3),
            (3, "c", 0, 0, 0),
        ] {
            store.db.execute("INSERT INTO maps VALUES (?1,?2,?3,?4,?5,'Private song','Private artist','Private diff')",
                params![key,hash.repeat(64),sid,bid,mode])?;
        }
        Ok(())
    }

    #[test]
    fn rematches_after_cache_rebuild_and_distinguishes_whole_sets() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = fixture(dir.path())?;
        populate(&store)?;
        let id = store.create_list("混合")?;
        assert_eq!(store.add_maps(id, &[1, 2, 3, 1])?, 3);
        assert_eq!(store.add_sets(id, &[33, 44, 33])?, 2);
        assert_eq!(
            store.lists()?[0],
            Summary {
                id,
                name: "混合".into(),
                total: 5,
                missing: 1
            }
        );
        let rows = store.list_entries(id, 3, 1)?;
        assert!(rows[0].set_only && rows[0].key.is_some());
        assert_eq!(
            (rows[0].bid, rows[0].mode, rows[0].version.as_str()),
            (0, None, "")
        );
        assert_eq!(store.missing_sids(id)?, [44]);
        drop(store);

        // 重新建库后旧 ObjKey 可能已指向别的文件。用 BID 找新版，但仍优先原指纹。
        let store = fixture(dir.path())?;
        assert_eq!(store.lists()?[0].missing, 5);
        assert_eq!(store.missing_sids(id)?, [33, 44]);
        assert_eq!(store.list_entries(id, 0, 1)?[0].title, "Private song");
        store.db.execute(
            "INSERT INTO maps VALUES(1,?1,33,101,0,'New','Artist','v2')",
            ["d".repeat(64)],
        )?;
        let rows = store.list_entries(id, 0, 5)?;
        assert_eq!(rows[0].key, Some(1));
        assert!(rows[0].changed);
        assert_eq!(rows[1].key, None);
        assert_eq!(rows[2].key, None);
        assert!(rows[3].set_only && rows[3].key.is_some());
        store.db.execute(
            "INSERT INTO maps VALUES(77,?1,33,101,0,'Old','Artist','v1')",
            ["a".repeat(64)],
        )?;
        let row = store.list_entries(id, 0, 1)?.remove(0);
        assert_eq!((row.key, row.changed), (Some(77), false));
        Ok(())
    }

    #[test]
    fn bulk_edits_are_atomic_and_scoped_to_the_selected_list() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = fixture(dir.path())?;
        let a = store.create_list(" A ")?;
        let b = store.create_list("B")?;
        assert!(store.create_list("a").is_err());
        assert!(store.create_list("   ").is_err());
        assert!(store.rename_list(a, "B").is_err());
        store.rename_list(a, "新清单")?;
        assert!(store.add_sets(a, &[77, 0]).is_err());
        assert_eq!(store.lists()?[0].total, 0);
        store.add_sets(a, &[1, 2, 3])?;
        store.add_sets(b, &[2])?;
        let rows = store.list_entries(a, 0, 10)?;
        let keep = store.list_entries(b, 0, 10)?[0].id;
        let ids = [rows[0].id, rows[1].id, rows[1].id, keep];
        assert!(store.move_entries(a, 777, &ids).is_err());
        assert_eq!(store.move_entries(a, b, &ids)?, 2);
        assert_eq!(store.missing_sids(a)?, [3]);
        assert_eq!(store.missing_sids(b)?, [1, 2]);
        assert_eq!(store.remove_entries(a, &[keep, rows[2].id])?, 1);
        assert_eq!(
            store.lists()?[0],
            Summary {
                id: a,
                name: "新清单".into(),
                total: 0,
                missing: 0
            }
        );
        store.delete_list(b)?;
        assert!(store.list_entries(b, 0, 10)?.is_empty());
        assert!(store.add_sets(b, &[99]).is_err());
        assert!(store.create_list("B")? > b);
        Ok(())
    }

    #[test]
    fn portable_json_excludes_local_data_and_never_overwrites() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = fixture(dir.path())?;
        populate(&store)?;
        let id = store.create_list("Private group")?;
        store.add_sets(id, &[44])?;
        store.add_maps(id, &[1, 3])?;
        let path = dir.path().join("挑战.JSON");
        assert_eq!(store.export_list(id, &path)?, 3);
        let bytes = fs::read(&path)?;
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&bytes)?,
            json!({
                "format": FORMAT, "version":1, "entries":[
                    {"sid":44,"bid":0},
                    {"sid":33,"bid":101,"hash":"a".repeat(64),"mode":0},
                    {"sid":0,"bid":0,"hash":"c".repeat(64),"mode":0}
                ]
            })
        );
        store.remove_entries(id, &[store.list_entries(id, 0, 1)?[0].id])?;
        assert!(store.export_list(id, &path).is_err());
        assert_eq!(fs::read(&path)?, bytes);
        let imported = store.import_list(&path)?;
        assert_eq!(store.missing_sids(imported)?, [44]);
        assert_eq!(store.list_entries(imported, 2, 1)?[0].key, Some(3));
        store.import_list(&path)?;
        assert_eq!(store.lists()?[2].name, "挑战 (2)");
        Ok(())
    }

    #[test]
    fn rejects_malformed_or_oversized_manifests_before_writing() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = fixture(dir.path())?;
        let path = dir.path().join("import.json");
        for bad in [
            json!({}),
            json!({"sid":-5}),
            json!({"sid":1,"file":"../private"}),
            json!({"sid":1,"mode":0}),
            json!({"bid":1,"mode":4}),
            json!({"hash":"A".repeat(64)}),
            json!({"hash":"abcdef"}),
            json!([1, 2]),
            json!({"bid":i32::MAX as u32+1}),
        ] {
            fs::write(
                &path,
                json!({"format":FORMAT,"version":1,"entries":[{"sid":22},bad]}).to_string(),
            )?;
            assert!(store.import_list(&path).is_err());
        }
        for bad in [
            json!({"format":FORMAT,"version":999,"entries":[]}),
            json!({"format":FORMAT,"version":1,"entries":[],"user":"someone"}),
            json!({"format":"other","version":1,"entries":[]}),
            json!([FORMAT, 1, []]),
        ] {
            fs::write(&path, bad.to_string())?;
            assert!(store.import_list(&path).is_err());
        }
        fs::write(
            &path,
            format!(
                r#"{{"format":"{FORMAT}","version":1,"entries":[{}{{"sid":1}}]}}"#,
                r#"{"sid":1},"#.repeat(MAX_ITEMS)
            ),
        )?;
        assert!(store.import_list(&path).is_err());
        File::create(&path)?.set_len(MAX_FILE as u64 + 1)?;
        assert!(store.import_list(&path).is_err());
        assert!(store.lists()?.is_empty());
        Ok(())
    }

    #[test]
    fn imported_bid_never_matches_the_wrong_set_or_mode() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = fixture(dir.path())?;
        populate(&store)?;
        let path = dir.path().join("ids.json");
        fs::write(
            &path,
            json!({"format":FORMAT,"version":1,"entries":[
                {"sid":55,"bid":101},{"sid":33,"bid":102,"mode":0},{"sid":55,"bid":101},{"bid":999}
            ]})
            .to_string(),
        )?;
        let id = store.import_list(&path)?;
        assert_eq!(store.lists()?[0].total, 3);
        assert_eq!(store.lists()?[0].missing, 3);
        assert_eq!(store.missing_sids(id)?, [33, 55]);
        store.db.execute(
            "INSERT INTO maps VALUES(8,?1,88,999,1,'Known','Song','v1')",
            ["f".repeat(64)],
        )?;
        let row = store.list_entries(id, 2, 1)?.remove(0);
        assert_eq!(
            (row.key, row.mode, row.sid, row.changed),
            (Some(8), Some(1), 88, false)
        );
        Ok(())
    }
}
