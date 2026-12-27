//! 直接读取 Realm 的成绩表，无需建立游戏的数据库会话。
//! 关联字段保存的是 `ObjKey + 1`，解析后要按对象键查找，不能直接当成行号或模式编号。
use super::{
    File, Header, header,
    realm::{NamedFiles, Table, catalog, check_cancel, path_for, read_stored, snapshot},
};
use crate::profile::{Judgments, Map, Play, Song};
use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, Utc};
use std::{
    collections::HashMap,
    io::Read,
    path::{Path, PathBuf},
    sync::{Arc, atomic::AtomicBool},
};

pub(in crate::lazer) mod history;
mod personal;
mod selection;
const LIMIT: usize = 100;

pub(super) const MAX_CHART: usize = 16 * 1024 * 1024;

#[derive(Clone, Debug, Default)]
pub struct Local {
    pub time: DateTime<Utc>,
    pub hash: String,
    pub owner: String,
    pub legacy: bool,
    root: PathBuf,
    beatmap: i64,
    replay_score: Option<i64>,
}

impl Local {
    pub fn bytes(&self) -> Result<Vec<u8>> {
        read_stored(
            &self.root,
            &self.hash,
            "谱面",
            MAX_CHART,
            &AtomicBool::new(false),
        )
    }

    /// 只检查当前成绩是否有关联文件。文件是否仍在磁盘上，要在点开回放时确认。
    pub fn has_replay(&self) -> bool {
        self.replay_score.is_some()
    }

    pub fn replay_bytes(&self, cancel: &AtomicBool) -> Result<Vec<u8>> {
        check_cancel(cancel)?;
        let score_key = self.replay_score.context("这局成绩没有保存本机回放")?;
        let hash = snapshot(&self.root, |f, version| {
            check_cancel(cancel)?;
            let (names, tables) = catalog(f, version)?;
            let scores = Table::new(f, &names, &tables, "class_Score")?;
            let (score, row) = scores
                .lookup(f, score_key)
                .context("本机成绩已变化，请刷新")?;
            // 游戏可能在加载成绩列表之后写入或删除数据。除了对象键，还需核对成绩的时间和谱面版本。
            let date = scores.column(f, &score, "Date", 8)?;
            ensure!(
                scores.column(f, &score, "DeletePending", 1)?.int(row)? == 0
                    && date.child(f, 0)?.int(row + 1)? == self.time.timestamp()
                    && date.child(f, 1)?.int(row)? == i64::from(self.time.timestamp_subsec_nanos())
                    && scores
                        .column(f, &score, "BeatmapHash", 2)?
                        .text(f, row)?
                        .eq_ignore_ascii_case(&self.hash),
                "本机成绩已变化，请刷新"
            );
            let files = NamedFiles::new(f, &names, &tables)?;
            for key in scores.file_links(f, &score, row, cancel)? {
                check_cancel(cancel)?;
                let entry = files.entry(f, key)?;
                if entry.name.to_ascii_lowercase().ends_with(".osr") {
                    return entry.hash(f);
                }
            }
            bail!("这局成绩没有保存本机回放")
        })?;
        read_stored(
            &self.root,
            &hash,
            "回放",
            crate::replay::MAX_REPLAY_BYTES,
            cancel,
        )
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
        let files = NamedFiles::new(f, &names, &tables)?;
        for key in sets.file_links(f, &set, idx, &AtomicBool::new(false))? {
            let entry = files.entry(f, key)?;
            if !entry.name.replace('\\', "/").eq_ignore_ascii_case(&name) {
                continue;
            }
            let hash = entry.hash(f)?;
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

#[derive(Clone, Debug)]
pub struct Stamp {
    path: PathBuf,
    root: i64,
    version: i64,
    charts: Arc<HashMap<String, (Map, Song)>>,
}

/// 个人数据和练习室共用成绩表的变更标记，只读表头即可发现新增或补传的成绩。
/// 它必须与索引在同一份 Realm 快照中取得，否则可能跳过刚好在建库时写入的新局。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Revision(i64, i64);

impl Revision {
    pub(in crate::lazer) fn read(
        f: &mut File,
        names: &super::Array,
        tables: &super::Array,
    ) -> Result<Self> {
        let table = tables.child(f, names.find("class_Score")?)?;
        Ok(Self(table.int(2)?, table.int(6)?))
    }

    pub(crate) fn current(root: &Path) -> Result<Self> {
        snapshot(root, |f, header| {
            let (names, tables) = catalog(f, header)?;
            Self::read(f, &names, &tables)
        })
    }
}

pub(super) fn rank(code: i64) -> Result<&'static str> {
    ensure!((-1..=7).contains(&code), "未知的成绩评级");
    Ok(["F", "D", "C", "B", "A", "S", "SH", "X", "XH"][(code + 1) as usize])
}

fn judgements(s: &str) -> Result<Judgments> {
    if s.is_empty() {
        return Ok(Judgments::default());
    }
    serde_json::from_str(s).context("判定数据无法解析")
}

fn chart_info(local: &Local, cancel: &AtomicBool) -> Result<(Map, Song)> {
    let bytes = read_stored(&local.root, &local.hash, "谱面", MAX_CHART, cancel)?;
    let meta: rosu_map::section::metadata::Metadata = rosu_map::from_bytes(&bytes)?;
    let chart = crate::beatmap::decode::<rosu_pp::Beatmap>(&bytes, cancel)?;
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

fn load<const ROWS: usize>(
    file: &mut File,
    header: &Header,
    root: &Path,
    name: &str,
    mode: u8,
    previous: Option<&Stamp>,
    cancel: &AtomicBool,
) -> Result<Option<(Stamp, Vec<Play>)>> {
    check_cancel(cancel)?;
    let (names, tables) = catalog(file, header)?;
    let Revision(table_root, version) = Revision::read(file, &names, &tables)?;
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
    let rows = selection::latest::<ROWS>(file, &scores, &users, &rules, name, mode, cancel)?;
    let mut plays = Vec::with_capacity(rows.len());
    // 只为最终选中的成绩解析 Mods、判定明细和录像关联。
    for ((time, _, row), c) in rows.into_iter().rev() {
        check_cancel(cancel)?;
        let (user_id, owner) = c.user;
        let leaf = &c.leaf;
        let col = |f: &mut File, k: &str, ty: i64| scores.column(f, leaf, k, ty);
        let number = |f: &mut File, k: &str| col(f, k, 0)?.int(row);
        let text = |f: &mut File, k: &str| col(f, k, 2)?.text(f, row);
        let local = Local {
            time,
            root: root.to_owned(),
            beatmap: col(file, "BeatmapInfo", 12)
                .and_then(|v| v.int(row))
                .unwrap_or_default(),
            // 仅为可见成绩检查文件列表入口。旧库可能缺少此列，不影响其余成绩与 PP。
            replay_score: col(file, "Files", 12)
                .and_then(|v| v.child(file, row))
                .is_ok_and(|v| v.count != 0)
                .then_some(c.score_key),
            hash: c.hash,
            owner: owner.to_string(),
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
            ended_at: time.to_rfc3339(),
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
    }
    Ok(Some((stamp, plays)))
}

/// 离线回归只读成绩关联，不额外加载数百张谱面的展示元数据。正常界面仍只取最近 100 条。
#[cfg(test)]
pub(crate) fn regression_candidates<const ROWS: usize>(root: &Path) -> Result<Vec<Play>> {
    mode_candidates::<ROWS>(root, 0)
}

#[cfg(test)]
pub(crate) fn mode_candidates<const ROWS: usize>(root: &Path, mode: u8) -> Result<Vec<Play>> {
    ensure!(mode <= 3, "未知玩法");
    snapshot(root, |file, header| {
        let (_, scores) =
            load::<ROWS>(file, header, root, "", mode, None, &AtomicBool::new(false))?
                .context("没有可复核的成绩")?;
        Ok(scores)
    })
}

#[cfg(test)]
pub fn recent(
    root: &Path,
    name: &str,
    mode: u8,
    previous: Option<&Stamp>,
) -> Result<Option<(Stamp, Vec<Play>)>> {
    recent_with_cancel(root, name, mode, previous, &AtomicBool::new(false))
}

pub fn recent_with_cancel(
    root: &Path,
    name: &str,
    mode: u8,
    previous: Option<&Stamp>,
    cancel: &AtomicBool,
) -> Result<Option<(Stamp, Vec<Play>)>> {
    check_cancel(cancel)?;
    let mut file = File::open(root.join("client.realm"))?;
    for _ in 0..3 {
        let before = header(&mut file)?;
        let result = load::<LIMIT>(&mut file, &before, root, name, mode, previous, cancel);
        check_cancel(cancel)?;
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
            check_cancel(cancel)?;
            let local = play.local.as_ref().unwrap();
            let (map, song) = charts.entry(local.hash.clone()).or_insert_with(|| {
                previous
                    .and_then(|p| p.charts.get(&local.hash))
                    .filter(|(m, _)| {
                        !m.status.is_empty()
                            && path_for(root, &local.hash).is_ok_and(|p| p.is_file())
                    })
                    .cloned()
                    .or_else(|| chart_info(local, cancel).ok())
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
        check_cancel(cancel)?;
        return Ok(Some((stamp, plays)));
    }
    bail!("lazer 正在更新成绩，稍后自动重试")
}

#[cfg(test)]
mod fixture;
#[cfg(all(test, feature = "ui-tests"))]
pub(crate) use fixture::{write_test_attempts, write_test_revision};

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    #[test]
    #[ignore = "只读本机最近成绩，测候选筛选与重复加载，不解析谱面或音频"]
    fn local_recent_selection() -> Result<()> {
        let location = crate::lazer::Location::default();
        let root = location.resolve()?;
        let name = crate::profile::detect(&location).name;
        for filter in [name.as_str(), ""] {
            let mut reference = None;
            let start = std::time::Instant::now();
            for _ in 0..8 {
                let plays = snapshot(&root, |file, header| {
                    let (_, records) = load::<LIMIT>(
                        file,
                        header,
                        &root,
                        filter,
                        0,
                        None,
                        &AtomicBool::new(false),
                    )?
                    .context("没有成绩")?;
                    Ok(records)
                })?;
                assert!(plays.len() <= LIMIT);
                assert!(
                    plays
                        .windows(2)
                        .all(|p| p[0].timestamp() >= p[1].timestamp())
                );
                let keys = plays
                    .iter()
                    .filter_map(|p| p.local.as_ref())
                    .map(|l| (l.time, l.beatmap, l.replay_score))
                    .collect::<Vec<_>>();
                ensure!(
                    reference.get_or_insert_with(|| keys.clone()).as_slice() == keys.as_slice(),
                    "测试期间本机成绩已变化"
                );
            }
            println!(
                "按账号筛选 {}，8 轮各 {} 局，耗时 {:?}",
                !filter.is_empty(),
                reference.unwrap().len(),
                start.elapsed()
            );
        }
        Ok(())
    }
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
