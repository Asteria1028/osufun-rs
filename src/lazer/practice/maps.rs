//! 按 Realm 的关联键建立难度索引，不打开单个 .osu 文件。
//! 同步与成绩在同一个 SQLite 事务中完成，取消或快照变动时由调用者整体回滚。

use crate::lazer::{
    Array,
    realm::{Table, check_cancel},
};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OptionalExtension, params};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs::File,
    sync::atomic::AtomicBool,
};

const CLASSES: [&str; 6] = [
    "class_Beatmap",
    "class_BeatmapSet",
    "class_BeatmapMetadata",
    "class_BeatmapDifficulty",
    "class_RealmUser",
    "class_Ruleset",
];

// 排除 LastPlayed、编辑器位置、账号状态等与列表无关的列。
// 用户打完一局时表版本常会更新，但这些列没变就不需要重新展开字段。
fn indexed_columns(name: &str) -> &'static [&'static str] {
    match name {
        "class_Beatmap" => &[
            "BeatmapSet",
            "Metadata",
            "Difficulty",
            "Ruleset",
            "Hidden",
            "StarRating",
            "BPM",
            "Length",
            "OnlineID",
            "Status",
            "TotalObjectCount",
            "DifficultyName",
            "Hash",
        ],
        "class_BeatmapSet" => &["DeletePending", "OnlineID", "DateAdded"],
        "class_BeatmapMetadata" => &["Title", "Artist", "TitleUnicode", "ArtistUnicode", "Author"],
        "class_BeatmapDifficulty" => &[
            "CircleSize",
            "ApproachRate",
            "OverallDifficulty",
            "DrainRate",
        ],
        "class_RealmUser" => &["Username"],
        "class_Ruleset" => &["OnlineID"],
        _ => unreachable!(),
    }
}

pub(super) const INDEXES: &str = "
CREATE INDEX IF NOT EXISTS maps_hash ON maps(hash);
CREATE INDEX IF NOT EXISTS maps_mode ON maps(mode);
CREATE INDEX IF NOT EXISTS maps_sid ON maps(sid);
CREATE INDEX IF NOT EXISTS maps_bid ON maps(bid);";

pub(super) const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS maps(
    key INTEGER PRIMARY KEY, hash TEXT NOT NULL, set_key INTEGER NOT NULL,
    sid INTEGER NOT NULL, bid INTEGER NOT NULL, mode INTEGER NOT NULL,
    title TEXT NOT NULL, artist TEXT NOT NULL, creator TEXT NOT NULL,
    version TEXT NOT NULL, search TEXT NOT NULL, stars REAL NOT NULL,
    bpm REAL NOT NULL, seconds INTEGER NOT NULL, cs REAL NOT NULL, ar REAL NOT NULL,
    od REAL NOT NULL, hp REAL NOT NULL, status INTEGER NOT NULL, added INTEGER NOT NULL,
    objects INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS map_sync(
    name TEXT PRIMARY KEY, root INTEGER NOT NULL, version INTEGER NOT NULL
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS map_leaves(
    name TEXT NOT NULL, first INTEGER NOT NULL, last INTEGER NOT NULL,
    digest BLOB NOT NULL, PRIMARY KEY(name, first)
) WITHOUT ROWID;";

// 写回时略过内容一致的行。LastPlayed、编辑器位置等变更可能仅替换了叶子节点。
fn upsert() -> String {
    const FIELDS: &str = "hash,set_key,sid,bid,mode,title,artist,creator,version,search,stars,bpm,seconds,cs,ar,od,hp,status,added,objects";
    let incoming = FIELDS
        .split(',')
        .map(|s| format!("excluded.{s}"))
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "INSERT INTO maps(key,{FIELDS}) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)
        ON CONFLICT(key) DO UPDATE SET ({FIELDS})=({incoming})
        WHERE ({FIELDS}) IS NOT ({incoming})"
    )
}

#[derive(Default)]
struct Changed(Vec<(i64, i64)>);

impl Changed {
    fn merge(&mut self) {
        self.0.sort_unstable();
        let mut merged = Vec::<(i64, i64)>::new();
        for &(start, end) in &self.0 {
            if let Some(last) = merged.last_mut()
                && start <= last.1.saturating_add(1)
            {
                last.1 = last.1.max(end);
            } else {
                merged.push((start, end));
            }
        }
        self.0 = merged;
    }

    fn contains(&self, key: i64) -> bool {
        self.overlaps(key, key)
    }

    fn overlaps(&self, lo: i64, hi: i64) -> bool {
        let i = self.0.partition_point(|&(_, end)| end < lo);
        self.0.get(i).is_some_and(|&(start, _)| start <= hi)
    }
}

struct Stamp {
    name: &'static str,
    root: i64,
    version: i64,
    changed: bool,
    fresh: bool,
    invalidate: bool,
}

struct Leaf {
    node: Array,
    keys: Vec<i64>,
}

impl Leaf {
    fn row(&self, key: i64) -> Option<usize> {
        if key < self.keys[0] || key > self.keys[self.keys.len() - 1] {
            return None;
        }
        // 未删除过的连续行可以直接定位，稀疏页面仍按真实键值二分。
        let index = (key - self.keys[0]) as usize;
        if self.keys.get(index) == Some(&key) {
            Some(index)
        } else {
            self.keys.binary_search(&key).ok()
        }
    }
}

struct Source {
    table: Table,
    pages: BTreeMap<i64, Leaf>,
    dirty: Changed,
}

struct Sync<'a> {
    f: &'a mut File,
    names: &'a Array,
    tables: &'a Array,
    db: &'a Connection,
    cancel: &'a AtomicBool,
}

impl Sync<'_> {
    fn stamp(&mut self, name: &'static str) -> Result<Stamp> {
        let tab = self.tables.child(self.f, self.names.find(name)?)?;
        let root = tab.int(2)?;
        let version = tab.int(6)?;
        let cached = self
            .db
            .query_row(
                "SELECT root,version FROM map_sync WHERE name=?",
                [name],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)),
            )
            .optional()?;
        Ok(Stamp {
            name,
            root,
            version,
            changed: cached != Some((root, version)),
            fresh: cached.is_none(),
            // Realm v24 的表版本使用奇数编码，单次递增为 2。跨多个版本、恢复旧快照
            // 或根地址被重用时，旧列地址可能已指向新内容，保守重读整个变化表。
            invalidate: cached.is_some_and(|(prev, v)| {
                version < v || version.saturating_sub(v) > 2 || (prev == root && version != v)
            }),
        })
    }

    fn source(&mut self, stamp: &Stamp) -> Result<Source> {
        let name = stamp.name;
        let table = Table::new(self.f, self.names, self.tables, name)?;
        let mut previous = HashMap::new();
        if stamp.changed {
            let mut stmt = self
                .db
                .prepare("SELECT first,last,digest FROM map_leaves WHERE name=?")?;
            for row in stmt.query_map([name], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    (r.get::<_, i64>(1)?, r.get::<_, Vec<u8>>(2)?),
                ))
            })? {
                let (key, descriptor) = row?;
                previous.insert(key, descriptor);
            }
        }
        let mut save = self
            .db
            .prepare("INSERT OR REPLACE INTO map_leaves(name,first,last,digest) VALUES(?,?,?,?)")?;
        let mut pages = BTreeMap::new();
        let mut dirty = Changed::default();
        table.visit(self.f, |_, node, keys| {
            check_cancel(self.cancel)?;
            let (Some(&first), Some(&last)) = (keys.first(), keys.last()) else {
                return Ok(());
            };
            ensure!(keys.windows(2).all(|p| p[0] < p[1]), "曲库索引行号乱序");
            if stamp.changed {
                // Realm 写入新快照时替换受影响的列引用。键也纳入摘要，以区分
                // 分裂、合并和稀疏节点。删除时同时处理新旧区间，避免留下旧难度。
                let mut hasher = Sha256::new();
                for &column in indexed_columns(name) {
                    hasher.update(table.column_ref(&node, column)?.to_le_bytes());
                }
                hasher.update(keys.len().to_le_bytes());
                if last - first + 1 != keys.len() as i64 {
                    for &key in keys {
                        hasher.update(key.to_le_bytes());
                    }
                }
                let digest = hasher.finalize();
                let old = previous.remove(&first);
                if stamp.invalidate
                    || old
                        .as_ref()
                        .is_none_or(|(end, hash)| *end != last || hash.as_slice() != &digest[..])
                {
                    dirty
                        .0
                        .push((first, old.map_or(last, |(end, _)| end.max(last))));
                    save.execute(params![name, first, last, &digest[..]])?;
                }
            }
            ensure!(
                pages
                    .insert(
                        first,
                        Leaf {
                            node,
                            keys: keys.to_vec()
                        }
                    )
                    .is_none(),
                "曲库索引键重复"
            );
            Ok(())
        })?;
        if stamp.changed {
            let mut remove = self
                .db
                .prepare("DELETE FROM map_leaves WHERE name=? AND first=?")?;
            for (first, (last, _)) in previous {
                dirty.0.push((first, last));
                remove.execute(params![name, first])?;
            }
            dirty.merge();
            self.db.execute(
                "INSERT OR REPLACE INTO map_sync(name,root,version) VALUES(?,?,?)",
                params![name, stamp.root, stamp.version],
            )?;
        }
        Ok(Source {
            table,
            pages,
            dirty,
        })
    }
}

impl Source {
    fn locate(&self, key: i64) -> Option<(&Leaf, usize)> {
        let (_, page) = self.pages.range(..=key).next_back()?;
        Some((page, page.row(key)?))
    }
}

// 只缓存最近一批实际命中的叶子。十万张图也不需要把全部标题、谱师和难度参数
// 常驻内存。按关联键查找，不能假定难度、元数据和谱师在各表中的物理顺序相同。
struct Cache<'a, T> {
    source: &'a Source,
    read: fn(&mut File, &Table, &Leaf) -> Result<T>,
    current: Option<(&'a Leaf, T)>,
    loaded: HashMap<i64, T>,
}

impl<'a, T> Cache<'a, T> {
    fn new(source: &'a Source, read: fn(&mut File, &Table, &Leaf) -> Result<T>) -> Self {
        Self {
            source,
            read,
            current: None,
            loaded: HashMap::new(),
        }
    }
    fn row(&mut self, f: &mut File, key: i64) -> Result<Option<(&T, usize)>> {
        // 同批导入的难度通常连续。命中当前页时不需要为每个字段查两次表。
        let row = if let Some(row) = self.current.as_ref().and_then(|(p, _)| p.row(key)) {
            row
        } else {
            let Some((page, row)) = self.source.locate(key) else {
                return Ok(None);
            };
            let data = match self.loaded.remove(&page.keys[0]) {
                Some(data) => data,
                None => (self.read)(f, &self.source.table, page)?,
            };
            if let Some((prev, data)) = self.current.replace((page, data)) {
                if self.loaded.len() >= 15 {
                    self.loaded.clear();
                }
                self.loaded.insert(prev.keys[0], data);
            }
            row
        };
        Ok(self.current.as_ref().map(|(_, data)| (data, row)))
    }
}

struct Sets {
    pending: Array,
    sid: Array,
    added: Array,
}

struct Metadata {
    title: Vec<String>,
    artist: Vec<String>,
    native_title: Vec<String>,
    native_artist: Vec<String>,
    author: Array,
}

fn texts(f: &mut File, table: &Table, page: &Leaf, column: &str) -> Result<Vec<String>> {
    let mut result = Vec::with_capacity(page.keys.len());
    table
        .column(f, &page.node, column, 2)?
        .visit_strings(f, page.keys.len(), |_, s| {
            result.push(short(&s));
        })?;
    Ok(result)
}

fn short(s: &str) -> String {
    let s = s.trim();
    if s.len() <= 512 {
        s.to_owned()
    } else {
        s.chars().take(512).collect()
    }
}

fn finite(v: f64) -> f64 {
    if v.is_finite() { v.max(0.) } else { 0. }
}

// BeatmapDifficulty 的四列是 Realm Float，不能套用 BPM、星级的 Double 解码。
fn difficulty(field: &Array, row: usize) -> Result<f64> {
    ensure!(
        field.flags & 24 == 8 && field.width == 4 && row < field.count,
        "谱面难度字段格式异常"
    );
    let bytes = field
        .data
        .get(row * 4..row * 4 + 4)
        .context("谱面难度数据不完整")?;
    Ok(finite(f32::from_le_bytes(bytes.try_into()?).into()))
}

pub(super) fn sync(
    f: &mut File,
    names: &Array,
    tables: &Array,
    db: &Connection,
    rebuild: bool,
    cancel: &AtomicBool,
) -> Result<usize> {
    check_cancel(cancel)?;
    db.execute_batch(SCHEMA)?;
    if rebuild {
        db.execute_batch(
            "DROP INDEX IF EXISTS maps_hash; DROP INDEX IF EXISTS maps_mode;
            DROP INDEX IF EXISTS maps_sid; DROP INDEX IF EXISTS maps_bid;
            DELETE FROM map_sync; DELETE FROM map_leaves; DELETE FROM maps;",
        )?;
    }
    let mut sync = Sync {
        f,
        names,
        tables,
        db,
        cancel,
    };
    let stamps = CLASSES
        .into_iter()
        .map(|name| sync.stamp(name))
        .collect::<Result<Vec<_>>>()?;
    let count = || db.query_row("SELECT count(*) FROM maps", [], |r| r.get::<_, usize>(0));
    let cold = stamps[0].fresh;
    if !cold {
        db.execute_batch(INDEXES)?;
    }
    if !stamps.iter().any(|s| s.changed) {
        return Ok(count()?);
    }
    let mut pages: [Option<Source>; CLASSES.len()] = Default::default();
    for (slot, stamp) in pages.iter_mut().zip(&stamps) {
        if stamp.changed {
            *slot = Some(sync.source(stamp)?);
        }
    }
    if !cold && pages.iter().flatten().all(|s| s.dirty.0.is_empty()) {
        // 本次快照只有不展示的列变化。其余表连叶子目录都无需打开。
        return Ok(count()?);
    }
    let mut load = |i: usize| match pages[i].take() {
        Some(page) => Ok(page),
        None => sync.source(&stamps[i]),
    };
    let maps = load(0)?;
    let sets = load(1)?;
    let meta = load(2)?;
    let diffs = load(3)?;
    let users = load(4)?;
    let rules = load(5)?;

    // 谱师名称通过 Metadata.Author 间接关联。只追踪变更区间内的引用，
    // 不把 RealmUser 里的账号资料复制到数据库。
    let mut renamed = HashSet::new();
    if !cold && !users.dirty.0.is_empty() {
        for page in meta.pages.values() {
            check_cancel(cancel)?;
            let authors = meta.table.column(f, &page.node, "Author", 12)?;
            for (row, &link) in page.keys.iter().enumerate() {
                if users.dirty.contains(authors.int(row)?) {
                    renamed.insert(link);
                }
            }
        }
    }
    let mut remove = db.prepare("DELETE FROM maps WHERE key=?")?;
    if !cold {
        let mut existing = db.prepare("SELECT key FROM maps WHERE key BETWEEN ? AND ?")?;
        let mut stale = Vec::new();
        for &(first, last) in &maps.dirty.0 {
            check_cancel(cancel)?;
            for key in existing.query_map([first, last], |r| r.get::<_, i64>(0))? {
                let key = key?;
                if maps.locate(key).is_none() {
                    stale.push(key);
                }
            }
        }
        for key in stale {
            check_cancel(cancel)?;
            remove.execute([key])?;
        }
    }
    let mut owners = Cache::new(&sets, |f, t, p| {
        Ok(Sets {
            pending: t.column(f, &p.node, "DeletePending", 1)?,
            sid: t.column(f, &p.node, "OnlineID", 0)?,
            added: t.column(f, &p.node, "DateAdded", 8)?.child(f, 0)?,
        })
    });
    let mut modes = Cache::new(&rules, |f, t, p| t.column(f, &p.node, "OnlineID", 0));
    let mut params = Cache::new(&diffs, |f, t, p| {
        Ok([
            t.column(f, &p.node, "CircleSize", 9)?,
            t.column(f, &p.node, "ApproachRate", 9)?,
            t.column(f, &p.node, "OverallDifficulty", 9)?,
            t.column(f, &p.node, "DrainRate", 9)?,
        ])
    });
    let mut titles = Cache::new(&meta, |f, t, p| {
        Ok(Metadata {
            title: texts(f, t, p, "Title")?,
            artist: texts(f, t, p, "Artist")?,
            native_title: texts(f, t, p, "TitleUnicode")?,
            native_artist: texts(f, t, p, "ArtistUnicode")?,
            author: t.column(f, &p.node, "Author", 12)?,
        })
    });
    let mut creators = Cache::new(&users, |f, t, p| t.column(f, &p.node, "Username", 2));
    let mut save = db.prepare(&upsert())?;
    let related = !renamed.is_empty()
        || [&sets, &meta, &diffs, &rules]
            .iter()
            .any(|source| !source.dirty.0.is_empty());
    for page in maps.pages.values() {
        check_cancel(cancel)?;
        // 游玩记录更新一般只会替换包含该难度的一页，跳过其他页的整列读取。
        if !related
            && !maps
                .dirty
                .overlaps(page.keys[0], page.keys[page.keys.len() - 1])
        {
            continue;
        }
        let t = &maps.table;
        let links = t.column(f, &page.node, "BeatmapSet", 12)?;
        let metadata = t.column(f, &page.node, "Metadata", 12)?;
        let difficulty_links = t.column(f, &page.node, "Difficulty", 12)?;
        let rulesets = t.column(f, &page.node, "Ruleset", 12)?;
        let mut updates = Vec::new();
        for (i, &key) in page.keys.iter().enumerate() {
            let set = links.int(i)?;
            let m = metadata.int(i)?;
            let d = difficulty_links.int(i)?;
            let r = rulesets.int(i)?;
            if maps.dirty.contains(key)
                || sets.dirty.contains(set)
                || meta.dirty.contains(m)
                || diffs.dirty.contains(d)
                || rules.dirty.contains(r)
                || renamed.contains(&m)
            {
                updates.push((i, key, set, m, d, r));
            }
        }
        if updates.is_empty() {
            continue;
        }
        let hidden = t.column(f, &page.node, "Hidden", 1)?;
        let stars = t.column(f, &page.node, "StarRating", 10)?;
        let bpm = t.column(f, &page.node, "BPM", 10)?;
        let length = t.column(f, &page.node, "Length", 10)?;
        let online = t.column(f, &page.node, "OnlineID", 0)?;
        let status = t.column(f, &page.node, "Status", 0)?;
        let objects = t.column(f, &page.node, "TotalObjectCount", 0)?;
        let versions = texts(f, t, page, "DifficultyName")?;
        let hashes = t.column(f, &page.node, "Hash", 2)?;
        for (i, key, set, m, d, r) in updates {
            check_cancel(cancel)?;
            let Some((owner, j)) = owners.row(f, set)? else {
                remove.execute([key])?;
                continue;
            };
            if hidden.int(i)? != 0 || owner.pending.int(j)? != 0 {
                if !cold {
                    remove.execute([key])?;
                }
                continue;
            }
            // Hash 是逐行 blob 引用。只为可见的变更难度读取，避免解码整页哈希。
            let mut hash = hashes.text(f, i)?;
            let mode = modes
                .row(f, r)?
                .map(|(v, i)| v.int(i))
                .transpose()?
                .unwrap_or(-1);
            if !(0..=3).contains(&mode)
                || hash.len() != 64
                || !hash.bytes().all(|b| b.is_ascii_hexdigit())
            {
                remove.execute([key])?;
                continue;
            }
            let sid = owner.sid.int(j)?.max(0);
            let bid = online.int(i)?.max(0);
            let date = owner.added.int(j + 1)?;
            let added = if date == owner.added.int(0)? { 0 } else { date };
            let Some((info, j)) = titles.row(f, m)? else {
                remove.execute([key])?;
                continue;
            };
            let title = if info.title[j].is_empty() {
                &info.native_title[j]
            } else {
                &info.title[j]
            };
            let artist = if info.artist[j].is_empty() {
                &info.native_artist[j]
            } else {
                &info.artist[j]
            };
            let creator = if let Some((users, row)) = creators.row(f, info.author.int(j)?)? {
                short(&users.text(f, row)?)
            } else {
                String::new()
            };
            let version = &versions[i];
            let native_title = if title == &info.native_title[j] {
                ""
            } else {
                &info.native_title[j]
            };
            let native_artist = if artist == &info.native_artist[j] {
                ""
            } else {
                &info.native_artist[j]
            };
            let search = format!(
                "{title} {artist} {native_title} {native_artist} {creator} {version} {sid} {bid}"
            )
            .to_lowercase();
            let Some(([cs, ar, od, hp], j)) = params.row(f, d)? else {
                remove.execute([key])?;
                continue;
            };
            hash.make_ascii_lowercase();
            save.execute(params![
                key,
                hash,
                set,
                sid,
                bid,
                mode,
                title,
                artist,
                creator,
                version,
                search,
                finite(stars.number(i)?),
                finite(bpm.number(i)?),
                (finite(length.number(i)?) / 1000.).round() as i64,
                difficulty(cs, j)?,
                difficulty(ar, j)?,
                difficulty(od, j)?,
                difficulty(hp, j)?,
                status.int(i)?,
                added,
                objects.int(i)?.max(0)
            ])?;
        }
    }
    check_cancel(cancel)?;
    // 一次性构建索引，避免首次导入时逐条随机写入哈希索引。
    if cold {
        db.execute_batch(INDEXES)?;
    }
    Ok(count()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    // 保留上一版节点的地址，仅追加改变的列和根节点，模拟游戏提交的新快照。
    struct Fixture(Vec<u8>);

    impl Fixture {
        fn node(&mut self, flags: u8, n: usize, data: &[u8]) -> i64 {
            self.0.resize(self.0.len().next_multiple_of(8), 0);
            let offset = self.0.len() as i64;
            self.0.extend_from_slice(b"AAAA");
            self.0.push(flags);
            self.0.extend_from_slice(&(n as u32).to_be_bytes()[1..]);
            self.0.extend_from_slice(data);
            offset
        }

        fn ints(&mut self, values: &[i64]) -> i64 {
            let bytes: Vec<_> = values.iter().flat_map(|i| i.to_le_bytes()).collect();
            self.node(0x47, values.len(), &bytes)
        }

        fn names(&mut self, values: &[&str]) -> i64 {
            let mut bytes = vec![0; values.len() * 64];
            for (field, s) in bytes.as_chunks_mut::<64>().0.iter_mut().zip(values) {
                field[..s.len()].copy_from_slice(s.as_bytes());
            }
            self.node(0x0f, values.len(), &bytes)
        }

        fn table(&mut self, count: i64, fields: &[(&str, i64, i64)], version: i64) -> i64 {
            let keys = self.ints(&(0..fields.len() as i64).collect::<Vec<_>>());
            let labels = self.names(&fields.iter().map(|s| s.0).collect::<Vec<_>>());
            let types = self.ints(&fields.iter().map(|s| s.1).collect::<Vec<_>>());
            let spec = self.ints(&[types, labels, 0, 0, 0, keys]);
            let mut leaf = vec![2 * count + 1];
            leaf.extend(fields.iter().map(|s| s.2));
            let root = if count == 0 { 0 } else { self.ints(&leaf) };
            self.ints(&[spec, 0, root, 0, 0, 0, version])
        }

        fn refresh(&mut self, db: &Connection, refs: &[i64], rebuild: bool) -> Result<usize> {
            let names = self.names(&CLASSES);
            let tables = self.ints(refs);
            let mut f = tempfile::tempfile()?;
            f.write_all(&self.0)?;
            let names = Array::read(&mut f, names)?;
            let tables = Array::read(&mut f, tables)?;
            let tx = db.unchecked_transaction()?;
            let count = sync(
                &mut f,
                &names,
                &tables,
                &tx,
                rebuild,
                &AtomicBool::new(false),
            )?;
            tx.commit()?;
            Ok(count)
        }
    }

    #[test]
    fn dirty_ranges_cover_split_sparse_and_removed_leaves() {
        let mut changes = Changed(vec![(21, 48), (2, 4), (14, 20), (2, 8), (4, 5)]);
        changes.merge();
        assert_eq!(changes.0, [(2, 8), (14, 48)]);
        assert!(!changes.overlaps(9, 13));
        assert!(changes.overlaps(10, 14) && changes.contains(48));
        assert!(!changes.contains(0));
    }

    #[test]
    fn indexes_valid_maps_and_refreshes_only_changed_dependencies() -> Result<()> {
        let db = Connection::open_in_memory()?;
        let mut r = Fixture(vec![0; 24]);
        let ones = r.ints(&[1; 4]);
        let mut maps = [
            ("BeatmapSet", 12, r.ints(&[1, 1, 2, 1])),
            ("Metadata", 12, ones),
            ("Difficulty", 12, ones),
            ("Ruleset", 12, ones),
            ("Hidden", 1, r.ints(&[0, 1, 0, 0])),
            (
                "StarRating",
                10,
                r.node(0x0c, 4, &5.25_f64.to_le_bytes().repeat(4)),
            ),
            ("BPM", 10, r.node(0x0c, 4, &180_f64.to_le_bytes().repeat(4))),
            (
                "Length",
                10,
                r.node(0x0c, 4, &120_350_f64.to_le_bytes().repeat(4)),
            ),
            ("OnlineID", 0, r.ints(&[7, 8, 9, 10])),
            ("Status", 0, ones),
            ("TotalObjectCount", 0, r.ints(&[500; 4])),
            ("DifficultyName", 2, r.names(&["Insane"; 4])),
            (
                "Hash",
                2,
                r.names(&[&"A".repeat(64), &"b".repeat(64), &"c".repeat(64), "bad"]),
            ),
            ("LastPlayed", 8, ones),
        ];
        let seconds = r.ints(&[i64::MIN, 123456, i64::MIN]);
        let mut sets = [
            ("DeletePending", 1, r.ints(&[0, 1])),
            ("OnlineID", 0, r.ints(&[77, -1])),
            ("DateAdded", 8, r.ints(&[seconds, 0])),
        ];
        let metadata = [
            ("Title", 2, r.names(&["Song"])),
            ("TitleUnicode", 2, r.names(&["歌曲"])),
            ("Artist", 2, r.names(&[""])),
            ("ArtistUnicode", 2, r.names(&["歌手"])),
            ("Author", 12, r.ints(&[2])),
        ];
        let difficulty = [
            ("CircleSize", 9, r.node(0x0b, 1, &4.0_f32.to_le_bytes())),
            ("ApproachRate", 9, r.node(0x0b, 1, &9.5_f32.to_le_bytes())),
            (
                "OverallDifficulty",
                9,
                r.node(0x0b, 1, &8.5_f32.to_le_bytes()),
            ),
            ("DrainRate", 9, r.node(0x0b, 1, &6.0_f32.to_le_bytes())),
        ];
        let mut users = [
            ("Username", 2, r.names(&["Other", "Mapper"])),
            ("CountryCode", 2, r.names(&["CA", "US"])),
        ];
        let rules = [("OnlineID", 0, r.ints(&[3]))];
        let mut refs = [
            r.table(4, &maps, 1),
            r.table(2, &sets, 1),
            r.table(1, &metadata, 1),
            r.table(1, &difficulty, 1),
            r.table(2, &users, 1),
            r.table(1, &rules, 1),
        ];
        assert_eq!(r.refresh(&db, &refs, false)?, 1);
        let valid:bool = db.query_row(
            "SELECT key=1 AND hash=? AND set_key=1 AND sid=77 AND bid=7 AND mode=3
                AND title='Song' AND artist='歌手' AND creator='Mapper' AND version='Insane'
                AND search LIKE '%歌曲%' AND search LIKE '%mapper insane%' AND search NOT LIKE '%other%'
                AND stars=5.25 AND bpm=180 AND seconds=120 AND cs=4 AND ar=9.5 AND od=8.5 AND hp=6
                AND status=1 AND added=123456 AND objects=500 FROM maps",
            ["a".repeat(64)],|row|row.get(0))?;
        assert!(valid);
        // 升级前的缓存没有谱面集和难度 ID 索引，热启动也应补齐，不重建行。
        db.execute_batch("DROP INDEX maps_bid; DROP INDEX maps_sid;")?;
        let writes = db.total_changes();
        assert_eq!(r.refresh(&db, &refs, false)?, 1);
        assert_eq!(db.total_changes(), writes);
        assert_eq!(db.query_row(
            "SELECT count(*) FROM sqlite_master WHERE type='index' AND name IN ('maps_hash','maps_mode','maps_sid','maps_bid')",
            [],|row|row.get::<_,usize>(0))?,4);
        // LastPlayed 改变时只更新版本标记，连相同的页摘要也无需重写。
        maps.last_mut().unwrap().2 = r.ints(&[2; 4]);
        refs[0] = r.table(4, &maps, 3);
        assert_eq!(r.refresh(&db, &refs, false)?, 1);
        assert_eq!(db.total_changes(), writes + 1);
        // 非谱师名的用户字段变化，同样只更新表版本，不重新解析关联难度。
        users[1].2 = r.names(&["FR", "US"]);
        refs[4] = r.table(2, &users, 3);
        assert_eq!(r.refresh(&db, &refs, false)?, 1);
        assert_eq!(db.total_changes(), writes + 2);
        // 仅在关联表恢复一套图，Beatmap 表原样保留。
        sets[0].2 = r.ints(&[0, 0]);
        refs[1] = r.table(2, &sets, 3);
        assert_eq!(r.refresh(&db, &refs, false)?, 2);
        assert!(db.query_row(
            "SELECT sid=0 AND added=0 FROM maps WHERE key=3",
            [],
            |row| row.get::<_, bool>(0)
        )?);
        users[0].2 = r.names(&["Other", "New"]);
        refs[4] = r.table(2, &users, 5);
        assert_eq!(r.refresh(&db, &refs, false)?, 2);
        assert_eq!(
            db.query_row("SELECT count(*) FROM maps WHERE creator='New'", [], |row| {
                row.get::<_, usize>(0)
            })?,
            2
        );
        // 跨快照时地址可能已被复用。模拟同一列地址上的新数据。
        let start = users[0].2 as usize + 8 + 64;
        r.0[start..start + 3].copy_from_slice(b"Alt");
        refs[4] = r.table(2, &users, 9);
        assert_eq!(r.refresh(&db, &refs, false)?, 2);
        assert_eq!(
            db.query_row("SELECT count(*) FROM maps WHERE creator='Alt'", [], |row| {
                row.get::<_, usize>(0)
            })?,
            2
        );
        assert_eq!(r.refresh(&db, &refs, true)?, 2);
        refs[0] = r.table(0, &maps, 5);
        assert_eq!(r.refresh(&db, &refs, false)?, 0);
        assert_eq!(r.refresh(&db, &refs, false)?, 0);
        Ok(())
    }
}
