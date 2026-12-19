//! Read the Score cluster without opening a Realm session. The stored links
//! contain ObjKey + 1, not a row number or a ruleset ID.
use super::{Array, File, Header, header};
use crate::profile::{Judgments, Map, Play, Song};
use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, Utc};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    io::Read,
    path::{Path, PathBuf},
    sync::Arc,
};

const LIMIT: usize = 100;

const MAX_CHART: u64 = 16 * 1024 * 1024;

#[derive(Clone, Debug, Default)]
pub struct Local {
    pub time: DateTime<Utc>,
    pub hash: String,
    pub owner: String,
    pub legacy: bool,
    root: PathBuf,
    beatmap: i64,
}

impl Local {
    pub fn bytes(&self) -> Result<Vec<u8>> {
        let mut bytes = Vec::new();
        let file = File::open(path_for(&self.root, &self.hash)?)
            .context("本机已找不到该局对应版本的谱面")?;
        file.take(MAX_CHART + 1).read_to_end(&mut bytes)?;
        ensure!(
            !bytes.is_empty() && bytes.len() as u64 <= MAX_CHART,
            "本机谱面文件大小异常"
        );
        use std::fmt::Write;
        let mut actual = String::with_capacity(64);
        for b in Sha256::digest(&bytes) {
            write!(actual, "{b:02x}")?
        }
        ensure!(actual == self.hash, "本机谱面与成绩记录的版本不符");
        Ok(bytes)
    }

    // Resolve a background only for the selected play. The filename in an
    // .osu is for matching a set entry only, never a filesystem path.
    pub fn background(&self) -> Result<PathBuf> {
        ensure!(self.beatmap > 0, "成绩没有关联谱面");
        let events: rosu_map::section::events::Events = rosu_map::from_bytes(&self.bytes()?)?;
        let name = events.background_file.replace('\\', "/");
        ensure!(!name.is_empty(), "谱面未指定背景");
        let f = &mut File::open(self.root.join("client.realm"))?;
        let before = header(f)?;
        let (names, tables) = catalog(f, &before)?;
        let get = |f: &mut File, s: &str| Table::new(f, &names, &tables, s);
        let maps = get(f, "class_Beatmap")?;
        let (map, idx) = maps.lookup(f, self.beatmap)?;
        ensure!(
            maps.column(f, &map, "Hash", 2)?
                .text(f, idx)?
                .eq_ignore_ascii_case(&self.hash),
            "关联谱面已更新"
        );
        let sets = get(f, "class_BeatmapSet")?;
        let set_key = maps.column(f, &map, "BeatmapSet", 12)?.int(idx)?;
        let (set, idx) = sets.lookup(f, set_key)?;
        let list = sets.column(f, &set, "Files", 12)?.child(f, idx)?;
        let usages = get(f, "class_RealmNamedFileUsage")?;
        ensure!(
            list.flags & 0x80 == 0 && list.count <= 1024,
            "背景文件索引过大"
        );
        for i in 0..list.count {
            // Unlike a singular link, an entry in a link list holds a raw ObjKey.
            let key = list.int(i)?.checked_add(1).context("背景文件索引异常")?;
            let (entry, idx) = usages.lookup(f, key)?;
            let filename = usages.column(f, &entry, "Filename", 2)?.text(f, idx)?;
            if !filename.replace('\\', "/").eq_ignore_ascii_case(&name) {
                continue;
            }
            let files = get(f, "class_File")?;
            let key = usages.column(f, &entry, "File", 12)?.int(idx)?;
            let (record, i) = files.lookup(f, key)?;
            let hash = files
                .column(f, &record, "Hash", 2)?
                .text(f, i)?
                .to_ascii_lowercase();
            ensure!(header(f)? == before, "文件索引已更新");
            let path = path_for(&self.root, &hash)?;
            let mut file = File::open(&path)?;
            let mut h = [0_u8; 8];
            file.read_exact(&mut h)?;
            ensure!(
                file.metadata()?.len() <= 16 * 1024 * 1024
                    && (h.starts_with(&[255, 216, 255]) || h == *b"\x89PNG\r\n\x1a\n"),
                "不支持该背景格式"
            );
            return Ok(path);
        }
        bail!("没有找到谱面背景")
    }
}

fn path_for(root: &Path, hash: &str) -> Result<PathBuf> {
    ensure!(
        hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()),
        "成绩缺少有效的谱面文件标识"
    );
    Ok(root
        .join("files")
        .join(&hash[..1])
        .join(&hash[..2])
        .join(hash))
}

impl Array {
    fn number(&self, row: usize) -> Result<f64> {
        ensure!(
            self.flags & 24 == 8 && self.width == 8 && row < self.count,
            "浮点字段格式异常"
        );
        Ok(f64::from_le_bytes(
            self.data[row * 8..row * 8 + 8].try_into()?,
        ))
    }

    // Key offsets and string endpoints are unsigned, unlike Realm integers.
    fn offset(&self, i: usize) -> Result<usize> {
        let n = self.int(i)?;
        Ok(if n < 0 && self.width < 64 {
            (n + (1i64 << self.width)) as usize
        } else {
            usize::try_from(n)?
        })
    }
    fn text(&self, file: &mut File, row: usize) -> Result<String> {
        fn decode(data: &[u8]) -> Result<String> {
            let end = data.iter().position(|b| *b == 0).unwrap_or(data.len());
            Ok(std::str::from_utf8(&data[..end])?.to_owned())
        }
        match (self.flags & 24, self.flags & 0x60) {
            (8, _) if row < self.count => {
                decode(&self.data[row * self.width..(row + 1) * self.width])
            }
            (0, 0x60) if row < self.count => {
                if self.int(row)? == 0 {
                    return Ok(String::new());
                }
                let blob = self.child(file, row)?;
                ensure!(blob.flags & 24 == 16, "字符串引用类型异常");
                decode(&blob.data)
            }
            (0, 0x40) if self.count == 2 || self.count == 3 => {
                let ends = self.child(file, 0)?;
                let blob = self.child(file, 1)?;
                let start = if row > 0 { ends.offset(row - 1)? } else { 0 };
                let end = ends.offset(row)?;
                decode(blob.data.get(start..end).context("字符串范围异常")?)
            }
            (0, 0) if self.width == 0 => Ok(String::new()),
            _ => bail!("无法读取 Realm 文本字段"),
        }
    }
}

struct Table {
    slots: HashMap<String, (usize, i64)>,
    root: i64,
}
impl Table {
    fn new(file: &mut File, names: &Array, tables: &Array, name: &str) -> Result<Self> {
        let table = tables.child(file, names.find(name)?)?;
        let spec = table.child(file, 0)?;
        let keys = spec.child(file, 5)?;
        let fields = spec.child(file, 1)?;
        let types = spec.child(file, 0)?;
        let mut slots = HashMap::new();
        for i in 0..fields.count {
            slots.insert(
                fields.text(file, i)?,
                ((keys.int(i)? as usize & 0xffff) + 1, types.int(i)?),
            );
        }
        Ok(Self {
            slots,
            root: table.int(2)?,
        })
    }
    fn column(&self, file: &mut File, node: &Array, name: &str, ty: i64) -> Result<Array> {
        let &(slot, kind) = self
            .slots
            .get(name)
            .with_context(|| format!("缺少成绩字段 {name}"))?;
        ensure!(kind == ty, "数据列 {name} 类型不兼容");
        node.child(file, slot)
    }

    fn leaves(&self, file: &mut File) -> Result<Vec<Array>> {
        let mut leaves = Vec::new();
        let mut visited = HashSet::new();
        let mut pending = vec![self.root];
        while let Some(offset) = pending.pop() {
            if offset == 0 {
                continue;
            }
            ensure!(
                visited.len() < 65536 && visited.insert(offset),
                "成绩索引异常"
            );
            let node = Array::read(file, offset)?;
            if node.flags & 0x80 == 0 {
                leaves.push(node)
            } else {
                for i in 3..node.count {
                    pending.push(node.int(i)?)
                }
            }
        }
        Ok(leaves)
    }

    fn lookup(&self, file: &mut File, link: i64) -> Result<(Array, usize)> {
        ensure!(link > 0, "空的 Realm 关联");
        let mut key = usize::try_from(link - 1)?;
        let mut node = Array::read(file, self.root)?;
        for _ in 0..10 {
            let offsets = node.int(0)?;
            if node.flags & 0x80 == 0 {
                if offsets & 1 == 1 {
                    ensure!(key < (offsets as usize >> 1), "记录行号超出范围");
                    return Ok((node, key));
                }
                let values = node.child(file, 0)?;
                let row = lookup_offset(&values, key)?;
                ensure!(values.offset(row)? == key, "关联记录不存在");
                return Ok((node, row));
            }
            let child = if offsets == 0 {
                // In compact trees each level covers 256 times as many keys.
                let depth = usize::try_from(node.int(1)? >> 1)?;
                ensure!((1..=7).contains(&depth), "Realm 索引深度异常");
                let stride = 1usize
                    .checked_shl((depth * 8) as u32)
                    .context("Realm 索引宽度异常")?;
                let slot = key / stride;
                key %= stride;
                slot
            } else {
                let values = node.child(file, 0)?;
                let slot = lookup_offset(&values, key)?;
                key -= values.offset(slot)?;
                slot
            };
            node = node.child(file, child + 3)?;
        }
        bail!("Realm 关联层级异常")
    }
}

fn lookup_offset(values: &Array, key: usize) -> Result<usize> {
    let (mut l, mut r) = (0, values.count);
    while l < r {
        let mid = (l + r) / 2;
        if values.offset(mid)? <= key {
            l = mid + 1
        } else {
            r = mid
        }
    }
    l.checked_sub(1).context("Realm 关联键不存在")
}

#[derive(Clone, Debug)]
pub struct Stamp {
    path: PathBuf,
    root: i64,
    version: i64,
    charts: Arc<HashMap<String, (Map, Song)>>,
}

fn rank(code: i64) -> Result<&'static str> {
    ensure!((-1..=7).contains(&code), "未知的成绩评级");
    Ok(["F", "D", "C", "B", "A", "S", "SH", "X", "XH"][(code + 1) as usize])
}

fn judgements(s: &str) -> Result<Judgments> {
    if s.is_empty() {
        return Ok(Judgments::default());
    }
    serde_json::from_str(s).context("判定数据无法解析")
}

struct Candidate {
    time: DateTime<Utc>,
    leaf: usize,
    row: usize,
    user: i64,
    legacy: bool,
}

fn chart_info(local: &Local) -> Result<(Map, Song)> {
    let bytes = local.bytes()?;
    let meta: rosu_map::section::metadata::Metadata = rosu_map::from_bytes(&bytes)?;
    let chart = rosu_pp::Beatmap::from_bytes(&bytes)?;
    let first = chart
        .hit_objects
        .first()
        .context("谱面缺少物件")?
        .start_time;
    let last = chart.hit_objects.last().unwrap().start_time;
    let length = (last - first).max(0.);
    let mut map = Map {
        id: meta.beatmap_id.max(0) as u32,
        beatmapset_id: meta.beatmap_set_id.max(0) as u32,
        version: meta.version,
        status: "本机".into(),
        bpm: chart.bpm(),
        cs: chart.cs.into(),
        ar: chart.ar.into(),
        accuracy: chart.od.into(),
        drain: chart.hp.into(),
        hit_length: ((length - chart.total_break_time()).max(0.) / 1000.) as u32,
        total_length: (length / 1000.) as u32,
        ..Default::default()
    };
    for obj in &chart.hit_objects {
        map.count_circles += u32::from(obj.is_circle());
        map.count_sliders += u32::from(obj.is_slider());
        map.count_spinners += u32::from(obj.is_spinner());
    }
    Ok((
        map,
        Song {
            artist: meta.artist,
            title: meta.title,
            title_unicode: Some(meta.title_unicode),
            creator: meta.creator,
            ..Default::default()
        },
    ))
}

fn catalog(file: &mut File, header: &Header) -> Result<(Array, Array)> {
    let selector = (header[23] & 1) as usize * 8;
    let group = Array::read(
        file,
        i64::from_le_bytes(header[selector..selector + 8].try_into()?),
    )?;
    Ok((group.child(file, 0)?, group.child(file, 1)?))
}

fn load(
    file: &mut File,
    header: &Header,
    root: &Path,
    name: &str,
    mode: u8,
    previous: Option<&Stamp>,
) -> Result<Option<(Stamp, Vec<Play>)>> {
    let (names, tables) = catalog(file, header)?;
    let tab = tables.child(file, names.find("class_Score")?)?;
    let table_root = tab.int(2)?;
    let version = tab.int(6)?;
    if previous.is_some_and(|p| p.path == root && p.root == table_root && p.version == version) {
        return Ok(None);
    }
    let stamp = Stamp {
        path: root.to_owned(),
        root: table_root,
        version,
        charts: Arc::default(),
    };
    let get = |f: &mut File, n: &str| Table::new(f, &names, &tables, n);
    let scores = get(file, "class_Score")?;
    let users = get(file, "class_RealmUser")?;
    let rules = get(file, "class_Ruleset")?;
    let mut modes = HashMap::new();
    let mut rows = Vec::new();
    let leaves = scores.leaves(file)?;
    for (leaf, node) in leaves.iter().enumerate() {
        let dates = scores.column(file, node, "Date", 8)?;
        let seconds = dates.child(file, 0)?;
        let nanos = dates.child(file, 1)?;
        let pending = scores.column(file, node, "DeletePending", 1)?;
        let ruleset = scores.column(file, node, "Ruleset", 12)?;
        let links = scores.column(file, node, "User", 12)?;
        let legacy = scores.column(file, node, "IsLegacyScore", 1)?;
        ensure!(
            seconds.count == pending.count + 1 && nanos.count == pending.count,
            "成绩时间格式异常"
        );
        for row in 0..pending.count {
            if pending.int(row)? != 0 {
                continue;
            }
            let link = ruleset.int(row)?;
            if link <= 0 {
                continue;
            }
            let code = match modes.get(&link) {
                Some(&id) => id,
                None => {
                    let (node, i) = rules.lookup(file, link)?;
                    let id = rules.column(file, &node, "OnlineID", 0)?.int(i)?;
                    modes.insert(link, id);
                    id
                }
            };
            if code != mode as i64 {
                continue;
            }
            let sec = seconds.int(row + 1)?;
            if sec == seconds.int(0)? {
                continue;
            }
            if let Some(time) = DateTime::<Utc>::from_timestamp(sec, nanos.int(row)? as u32) {
                rows.push(Candidate {
                    time,
                    leaf,
                    row,
                    user: links.int(row)?,
                    legacy: legacy.int(row)? != 0,
                })
            }
        }
    }
    rows.sort_unstable_by_key(|r| std::cmp::Reverse((r.time, r.leaf, r.row)));
    let mut plays = Vec::new();
    // Avoid reading large strings for scores outside the visible history.
    let mut owners: HashMap<i64, (u32, String)> = HashMap::new();
    for c in rows {
        let (user_id, owner) = if let Some(owner) = owners.get(&c.user) {
            owner.clone()
        } else if c.user > 0 {
            let Ok((user, i)) = users.lookup(file, c.user) else {
                continue;
            };
            let id = users.column(file, &user, "OnlineID", 0)?.int(i)?.max(0) as u32;
            let owner = users.column(file, &user, "Username", 2)?.text(file, i)?;
            owners.insert(c.user, (id, owner.clone()));
            (id, owner)
        } else {
            (0, String::new())
        };
        if !name.is_empty() && !owner.eq_ignore_ascii_case(name) && (user_id > 1 || c.legacy) {
            continue;
        }
        let leaf = &leaves[c.leaf];
        let row = c.row;
        let col = |f: &mut File, k: &str, ty: i64| scores.column(f, leaf, k, ty);
        let number = |f: &mut File, k: &str| col(f, k, 0)?.int(row);
        let text = |f: &mut File, k: &str| col(f, k, 2)?.text(f, row);
        let hash = text(file, "BeatmapHash")?.to_ascii_lowercase();
        if path_for(root, &hash).is_err() {
            continue;
        }
        let local = Local {
            time: c.time,
            root: root.to_owned(),
            beatmap: col(file, "BeatmapInfo", 12)
                .and_then(|v| v.int(row))
                .unwrap_or_default(),
            hash,
            owner,
            legacy: c.legacy,
        };
        let rank = rank(number(file, "Rank")?)?;
        let mods = text(file, "Mods")?;
        let mods = if mods.is_empty() {
            vec![]
        } else {
            serde_json::from_str(&mods).context("Mods 数据无法解析")?
        };
        let accuracy = col(file, "Accuracy", 10)?.number(row)?;
        let legacy_total_score = if c.legacy {
            let col = col(file, "LegacyTotalScore", 0)?;
            let value = col.int(row + 1)?;
            (value != col.int(0)? && value > 0).then_some(value as u32)
        } else {
            None
        };
        let legacy_id = number(file, "LegacyOnlineID")?;
        let play = Play {
            id: number(file, "OnlineID")?.max(0) as u64,
            user_id,
            ruleset_id: mode,
            mods,
            passed: rank != "F",
            rank: rank.to_string(),
            ended_at: c.time.to_rfc3339(),
            accuracy,
            total_score: number(file, "TotalScore")?.max(0) as u64,
            max_combo: number(file, "MaxCombo")?.max(0) as u32,
            legacy_total_score,
            legacy_score_id: (legacy_id > 0).then_some(legacy_id as u64),
            statistics: judgements(&text(file, "Statistics")?)?,
            maximum_statistics: judgements(&text(file, "MaximumStatistics")?)?,
            local: Some(local),
            ..Default::default()
        };
        plays.push(play);
        if plays.len() == LIMIT {
            break;
        }
    }
    Ok(Some((stamp, plays)))
}

pub fn recent(
    root: &Path,
    name: &str,
    mode: u8,
    previous: Option<&Stamp>,
) -> Result<Option<(Stamp, Vec<Play>)>> {
    let mut file = File::open(root.join("client.realm"))?;
    for _ in 0..3 {
        let before = header(&mut file)?;
        let result = load(&mut file, &before, root, name, mode, previous);
        if header(&mut file)? != before {
            continue;
        }
        let Some((mut stamp, mut plays)) = result? else {
            return Ok(None);
        };
        // Hash-addressed charts are immutable. Decode only after checking the
        // Realm transaction, and reuse metadata for repeated attempts.
        let previous = previous.filter(|p| p.path == root);
        let charts = Arc::make_mut(&mut stamp.charts);
        for play in &mut plays {
            let local = play.local.as_ref().unwrap();
            let (map, song) = charts.entry(local.hash.clone()).or_insert_with(|| {
                previous
                    .and_then(|p| p.charts.get(&local.hash))
                    .filter(|(m, _)| {
                        !m.status.is_empty()
                            && path_for(root, &local.hash).is_ok_and(|p| p.is_file())
                    })
                    .cloned()
                    .or_else(|| chart_info(local).ok())
                    .unwrap_or_else(|| {
                        (
                            Map::default(),
                            Song {
                                title: "本机谱面文件不可用".into(),
                                ..Default::default()
                            },
                        )
                    })
            });
            play.beatmap = map.clone();
            play.beatmapset = song.clone();
        }
        return Ok(Some((stamp, plays)));
    }
    bail!("lazer 正在更新成绩，稍后自动重试")
}

#[cfg(test)]
mod fixture;

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    #[test]
    #[ignore = "Check all four score modes using local files only"]
    fn local_score_modes() {
        let location = crate::lazer::Location::default();
        let root = location.resolve().unwrap();
        let prefs = crate::profile::detect(&location);
        for mode in 0..4 {
            let (_, local) = recent(&root, &prefs.name, mode, None).unwrap().unwrap();
            assert!(
                local
                    .iter()
                    .all(|p| p.ruleset_id == mode && p.local.is_some())
            );
            let cached = crate::profile::cached(&prefs.name, mode);
            let merged = crate::profile::compose(
                &prefs.name,
                crate::profile::Source::Combined,
                cached.as_ref(),
                &local,
            );
            let online = cached.as_ref().map_or(0, |c| c.plays.len());
            let duplicates = local.len() + online - merged.plays.len();
            println!(
                "mode {mode} • {} local, {online} cached website, {duplicates} matched",
                local.len()
            );
            for (i, p) in merged.plays.iter().enumerate() {
                if p.id == 0 {
                    continue;
                }
                assert!(!merged.plays[..i].iter().any(|q| q.id == p.id));
            }
        }
    }

    #[test]
    #[ignore = "Reads the installed lazer score table, without a website or game session"]
    fn local_recent_scores() {
        let location = crate::lazer::Location::default();
        let root = location.resolve().unwrap();
        let prefs = crate::profile::detect(&location);
        let mode = prefs.mode.unwrap_or_default();
        let (stamp, plays) = recent(&root, &prefs.name, mode, None).unwrap().unwrap();
        assert!(
            recent(&root, &prefs.name, mode, Some(&stamp))
                .unwrap()
                .is_none()
        );
        assert!(
            plays
                .windows(2)
                .all(|p| p[0].timestamp() >= p[1].timestamp())
        );
        println!(
            "read {} local scores, {} without an online score ID",
            plays.len(),
            plays.iter().filter(|p| p.id == 0).count()
        );
        let lib = crate::download::Library::load().unwrap();
        for p in plays
            .iter()
            .take(1)
            .chain(plays.iter().filter(|p| p.id == 0).take(3))
        {
            let a = crate::performance::analyse_local(
                p,
                lib.lazer.as_deref(),
                crate::preferences::Engine::Auto,
            )
            .unwrap();
            println!(
                "local background available = {}",
                p.local.as_ref().unwrap().background().is_ok()
            );
            println!(
                "{} online={} {} {} [{}] {} {} x{} • {} {:.2} PP / {:.2} FC / {:.2} SS",
                p.time(),
                p.id > 0,
                p.beatmap.id,
                p.beatmapset.title,
                p.beatmap.version,
                p.mods_text(),
                p.total_score,
                p.max_combo,
                a.engine,
                a.pp,
                a.fc,
                a.perfect
            );
        }
    }

    #[test]
    #[ignore = "Opt-in check for a live save by the local client"]
    fn local_live_refresh() {
        let Ok(seconds) = std::env::var("OSUFUN_TEST_WATCH_SECONDS") else {
            return;
        };
        let location = crate::lazer::Location::default();
        let root = location.resolve().unwrap();
        let prefs = crate::profile::detect(&location);
        let mode = prefs.mode.unwrap_or_default();
        let (mut stamp, plays) = recent(&root, &prefs.name, mode, None).unwrap().unwrap();
        let start = std::time::Instant::now();
        let timeout = Duration::from_secs(seconds.parse().unwrap());
        let mut idle = 0;
        while start.elapsed() < timeout {
            std::thread::sleep(Duration::from_millis(
                crate::preferences::Preferences::default().refresh_ms,
            ));
            let check = std::time::Instant::now();
            let Some((next, updated)) = recent(&root, &prefs.name, mode, Some(&stamp)).unwrap()
            else {
                idle += 1;
                continue;
            };
            stamp = next;
            if let Some(p) = updated.first().filter(|new| {
                plays
                    .first()
                    .is_none_or(|old| new.timestamp() > old.timestamp())
            }) {
                let elapsed = check.elapsed();
                let lib = crate::download::Library::load().unwrap();
                let a = crate::performance::analyse_local(
                    p,
                    lib.lazer.as_deref(),
                    crate::preferences::Engine::Auto,
                )
                .unwrap();
                assert!(a.pp.is_finite() && a.pp >= 0.);
                println!(
                    "New local score detected in {elapsed:?} after {idle} idle polls, {:.2} PP from {}",
                    a.pp, a.engine
                );
                return;
            }
        }
        println!("No new saved score within {timeout:?}, {idle} idle polls");
    }
}
