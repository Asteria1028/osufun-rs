//! 只在选择对比对象时扫描本机成绩。先由主录像的 MD5 找到精确谱面版本，
//! 再由谱面文件哈希匹配成绩。列表只保留少量摘要，真正选中后才读取录像内容。

use crate::{
    lazer::{
        Array, Location, file_id,
        realm::{NamedFiles, Table, catalog, check_cancel, path_for, read_stored, snapshot},
    },
    replay::{MAX_REPLAY_BYTES, Replay},
};
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Local, Utc};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

const LIMIT: usize = 12;

#[derive(Clone, Debug)]
pub struct Candidate {
    pub player: String,
    pub date: String,
    pub mods: String,
    pub score: u64,
    pub accuracy: f64,
    pub max_combo: u32,
    pub pp: Option<f64>,
    pub passed: bool,
    pub best: bool,
    pub same_player: bool,
    mode: u8,
    root: PathBuf,
    key: i64,
    time: DateTime<Utc>,
    chart: String,
    replay: String,
}

impl Candidate {
    pub(crate) fn matches_replay(&self, replay: &Replay) -> bool {
        self.mode == replay.mode && file_id(&self.replay) == Some(replay.file_hash)
    }

    pub fn replay_bytes(&self, cancel: &AtomicBool) -> Result<Vec<u8>> {
        check_cancel(cancel)?;
        snapshot(&self.root, |f, header| {
            let (names, tables) = catalog(f, header)?;
            let scores = Table::new(f, &names, &tables, "class_Score")?;
            let (node, i) = scores
                .lookup(f, self.key)
                .context("这局成绩已不在曲库中，请重新选择")?;
            // 从打开候选到实际选择期间，原成绩可能已被删除或重新关联。
            let rules = Table::new(f, &names, &tables, "class_Ruleset")?;
            let link = scores.column(f, &node, "Ruleset", 12)?.int(i)?;
            let (rule, row) = rules.lookup(f, link)?;
            ensure!(
                scores.column(f, &node, "DeletePending", 1)?.int(i)? == 0
                    && rules.column(f, &rule, "OnlineID", 0)?.int(row)? == i64::from(self.mode)
                    && (self.mode == 0
                        || scores.column(f, &node, "IsLegacyScore", 1)?.int(i)? == 0)
                    && scores
                        .column(f, &node, "BeatmapHash", 2)?
                        .text(f, i)?
                        .eq_ignore_ascii_case(&self.chart),
                "这局成绩已变化，请重新选择"
            );
            let files = NamedFiles::new(f, &names, &tables)?;
            let hash = recording(f, &scores, &node, i, &files, &self.root, cancel)?;
            ensure!(
                hash.as_deref() == Some(self.replay.as_str()),
                "这局录像已变化，请重新选择"
            );
            Ok(())
        })?;
        read_stored(&self.root, &self.replay, "回放", MAX_REPLAY_BYTES, cancel)
    }

    fn recent(&self) -> (bool, DateTime<Utc>, i64) {
        (self.same_player, self.time, self.key)
    }

    fn rank(&self) -> (u64, f64, DateTime<Utc>, i64) {
        (self.score, self.pp.unwrap_or(-1.), self.time, self.key)
    }
}

/// 原文件相同可直接判断。同一局重新导出时，容器和记录时间可能改变，
/// 只有玩家、谱面、Mods 和逐帧轨迹都一致才视作重复，不凭同分、同连击去重。
pub fn same_play(a: &Replay, b: &Replay) -> bool {
    if a.mode != b.mode {
        return false;
    }
    // mania 的完整键位图保存在 X 中，太鼓四键保存在原始按键位中。
    // 标准模式折叠后的左右键 buttons 无法区分所有操作。
    a.file_hash == b.file_hash
        || (a.beatmap_md5.eq_ignore_ascii_case(&b.beatmap_md5)
            && a.player.eq_ignore_ascii_case(&b.player)
            && a.mods == b.mods
            && a.frame_count() == b.frame_count()
            && a.frames()
                .iter()
                .zip(b.frames())
                .all(|(x, y)| x.ms == y.ms && x.x == y.x && x.y == y.y && x.same_actions(y)))
}

#[derive(Default)]
struct Selection {
    best: Option<Candidate>,
    current_best: Option<u64>,
    recent: Vec<Candidate>,
}

impl Selection {
    fn interested(&self, item: &Candidate) -> bool {
        self.recent.len() < LIMIT
            || self
                .recent
                .last()
                .is_some_and(|tail| item.recent() > tail.recent())
            || (item.same_player
                && item.passed
                && self
                    .best
                    .as_ref()
                    .is_none_or(|old| item.rank() > old.rank()))
    }

    fn consider(&mut self, item: Candidate, primary: bool) {
        if primary {
            if item.passed && item.same_player {
                self.current_best = Some(self.current_best.unwrap_or(0).max(item.score));
            }
            return;
        }
        if item.same_player
            && item.passed
            && self
                .best
                .as_ref()
                .is_none_or(|old| item.rank() > old.rank())
        {
            self.best = Some(item.clone());
        }
        if let Some(index) = self.recent.iter().position(|p| p.replay == item.replay) {
            if self.recent[index].recent() >= item.recent() {
                return;
            }
            self.recent.remove(index);
        }
        let index = self.recent.partition_point(|p| p.recent() > item.recent());
        if index < LIMIT {
            self.recent.insert(index, item);
            self.recent.truncate(LIMIT);
        }
    }

    fn finish(mut self) -> Vec<Candidate> {
        if let Some(mut best) = self.best.take() {
            // 主局本身是个人最高分时，仍提供次高分作比较，但不将其误标为最佳。
            best.best = self.current_best.is_none_or(|score| best.score >= score);
            self.recent.retain(|r| r.replay != best.replay);
            self.recent.insert(0, best);
            self.recent.truncate(LIMIT);
        }
        self.recent
    }
}

fn chart_hashes(
    f: &mut File,
    names: &Array,
    tables: &Array,
    md5: &str,
    cancel: &AtomicBool,
) -> Result<HashSet<String>> {
    let maps = Table::new(f, names, tables, "class_Beatmap")?;
    let sets = Table::new(f, names, tables, "class_BeatmapSet")?;
    let mut matches = HashSet::new();
    maps.visit(f, |f, node, keys| {
        check_cancel(cancel)?;
        let mut rows = Vec::new();
        maps.column(f, &node, "MD5Hash", 2)?
            .visit_strings(f, keys.len(), |i, hash| {
                if hash.eq_ignore_ascii_case(md5) {
                    rows.push(i);
                }
            })?;
        if rows.is_empty() {
            return Ok(());
        }
        let links = maps.column(f, &node, "BeatmapSet", 12)?;
        let hashes = maps.column(f, &node, "Hash", 2)?;
        for i in rows {
            check_cancel(cancel)?;
            let Ok((set, j)) = sets.lookup(f, links.int(i)?) else {
                continue;
            };
            if sets.column(f, &set, "DeletePending", 1)?.int(j)? != 0 {
                continue;
            }
            let hash = hashes.text(f, i)?.to_ascii_lowercase();
            if file_id(&hash).is_some() {
                matches.insert(hash);
                ensure!(matches.len() <= 512, "同版本谱面副本过多");
            }
        }
        Ok(())
    })?;
    Ok(matches)
}

// 只检查命中的回放关联、扩展名与文件元数据。谱面资源名不参与本机路径拼接。
fn recording(
    f: &mut File,
    scores: &Table,
    node: &Array,
    i: usize,
    files: &NamedFiles,
    root: &Path,
    cancel: &AtomicBool,
) -> Result<Option<String>> {
    check_cancel(cancel)?;
    let Ok(links) = scores.file_links(f, node, i, cancel) else {
        check_cancel(cancel)?;
        return Ok(None);
    };
    for link in links {
        check_cancel(cancel)?;
        let Ok(entry) = files.entry(f, link) else {
            continue;
        };
        if !Path::new(&entry.name)
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("osr"))
        {
            continue;
        }
        let Ok(hash) = entry.hash(f) else {
            continue;
        };
        let Ok(path) = path_for(root, &hash) else {
            continue;
        };
        if fs::symlink_metadata(path)
            .is_ok_and(|m| m.is_file() && (1..=MAX_REPLAY_BYTES as u64).contains(&m.len()))
        {
            return Ok(Some(hash));
        }
    }
    Ok(None)
}

fn mods_label(raw: &str) -> String {
    if raw.is_empty() {
        return "NM".into();
    }
    if raw.len() <= 8192
        && let Ok(mods) = serde_json::from_str::<Vec<serde_json::Value>>(raw)
    {
        if mods.is_empty() {
            return "NM".into();
        }
        let names: Vec<_> = mods
            .iter()
            .filter_map(|m| m["acronym"].as_str().or_else(|| m.as_str()))
            .filter(|name| {
                (1..=8).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_alphanumeric())
            })
            .take(16)
            .collect();
        if !names.is_empty() {
            return names.join(" ");
        }
    }
    "—".into()
}

/// 同名玩家优先。已通过的本机最高总分排首位，同分时先比较 PP 再比较时间。
/// 其余候选在同名、其他玩家两组内按时间倒序。无需打开练习室或建立索引。
pub fn find(location: Location, main: &Replay, cancel: &AtomicBool) -> Result<Vec<Candidate>> {
    check_cancel(cancel)?;
    ensure!(
        main.mode == 0 || ((1..=3).contains(&main.mode) && main.is_lazer),
        "操作对比仅支持 osu!lazer 录像"
    );
    ensure!(
        main.beatmap_md5.len() == 32 && main.beatmap_md5.bytes().all(|b| b.is_ascii_hexdigit()),
        "主录像缺少有效的谱面版本信息"
    );
    let root = location.resolve()?;
    snapshot(&root, |f, header| {
        let (names, tables) = catalog(f, header)?;
        let charts = chart_hashes(f, &names, &tables, &main.beatmap_md5, cancel)?;
        if charts.is_empty() {
            return Ok(Vec::new());
        }
        let scores = Table::new(f, &names, &tables, "class_Score")?;
        let rules = Table::new(f, &names, &tables, "class_Ruleset")?;
        let users = Table::new(f, &names, &tables, "class_RealmUser")?;
        let files = NamedFiles::new(f, &names, &tables)?;
        // 转谱与原谱共用哈希，实际玩法由成绩的 Ruleset 决定。Realm 关联键
        // 与 OnlineID 无直接对应关系，不能拿谱面模式或行号代替。
        let mut matching_rules = HashSet::new();
        rules.visit(f, |f, node, keys| {
            check_cancel(cancel)?;
            let ids = rules.column(f, &node, "OnlineID", 0)?;
            for (i, &key) in keys.iter().enumerate() {
                if ids.int(i)? == i64::from(main.mode) {
                    matching_rules.insert(key);
                }
            }
            Ok(())
        })?;
        if matching_rules.is_empty() {
            return Ok(Vec::new());
        }
        let mut selection = Selection::default();
        let mut owners = HashMap::<i64, String>::new();
        scores.visit(f, |f, node, keys| {
            check_cancel(cancel)?;
            let col = |f: &mut File, name, ty| scores.column(f, &node, name, ty);
            let mut matched = Vec::new();
            col(f, "BeatmapHash", 2)?.visit_strings(f, keys.len(), |i, s| {
                if s.len() != 64 {
                    return;
                }
                // 同页多局可共享查到的指纹。只有通过模式和记录状态检查后才复制。
                let hash = charts.get(s.as_ref()).or_else(|| {
                    if s.bytes().any(|c| c.is_ascii_uppercase()) {
                        charts.get(&s.to_ascii_lowercase())
                    } else {
                        None
                    }
                });
                if let Some(hash) = hash {
                    matched.push((i, hash));
                }
            })?;
            if matched.is_empty() {
                return Ok(());
            }
            let deleted = col(f, "DeletePending", 1)?;
            let modes = col(f, "Ruleset", 12)?;
            let legacy = (main.mode != 0)
                .then(|| col(f, "IsLegacyScore", 1))
                .transpose()?;
            let links = col(f, "Files", 12)?;
            let people = col(f, "User", 12)?;
            let dates = col(f, "Date", 8)?;
            let seconds = dates.child(f, 0)?;
            let nanos = dates.child(f, 1)?;
            let totals = col(f, "TotalScore", 0)?;
            let combos = col(f, "MaxCombo", 0)?;
            let grade = col(f, "Rank", 0)?;
            let accuracy = col(f, "Accuracy", 10)?;
            let points = col(f, "PP", 10).ok();
            let mods = col(f, "Mods", 2)?;
            for (i, chart) in matched {
                check_cancel(cancel)?;
                if deleted.int(i)? != 0
                    || !matching_rules.contains(&modes.int(i)?)
                    || legacy.as_ref().is_some_and(|v| v.int(i).ok() != Some(0))
                    || links.int(i)? == 0
                {
                    continue;
                }
                let sec = seconds.int(i + 1)?;
                let ns = nanos.int(i)?;
                if sec == seconds.int(0)? || !(0..1_000_000_000).contains(&ns) {
                    continue;
                }
                let Some(time) = DateTime::<Utc>::from_timestamp(sec, ns as u32) else {
                    continue;
                };
                let acc = accuracy.number(i)?;
                let rank = grade.int(i)?;
                if !(0.0..=1.).contains(&acc) || !(-1..=7).contains(&rank) {
                    continue;
                }
                let owner = people.int(i)?;
                let player = if owner <= 0 {
                    String::new()
                } else if let Some(name) = owners.get(&owner) {
                    name.clone()
                } else {
                    let Ok((user, row)) = users.lookup(f, owner) else {
                        continue;
                    };
                    let name = users.column(f, &user, "Username", 2)?.text(f, row)?;
                    let name: String = name
                        .trim()
                        .chars()
                        .filter(|c| !c.is_control())
                        .take(80)
                        .collect();
                    if owners.len() < 128 {
                        owners.insert(owner, name.clone());
                    }
                    name
                };
                let same_player = main.player.trim().eq_ignore_ascii_case(&player);
                let mut item = Candidate {
                    same_player,
                    player: if player.is_empty() {
                        "本机玩家".into()
                    } else {
                        player
                    },
                    date: String::new(),
                    mods: String::new(),
                    score: totals.int(i)?.max(0) as u64,
                    accuracy: acc,
                    max_combo: u32::try_from(combos.int(i)?).unwrap_or_default(),
                    pp: points
                        .as_ref()
                        .and_then(|a| a.number(i).ok())
                        .filter(|p| p.is_finite() && *p > 0.),
                    passed: rank >= 0,
                    best: false,
                    mode: main.mode,
                    root: root.clone(),
                    chart: chart.clone(),
                    key: keys[i],
                    time,
                    replay: String::new(),
                };
                if !selection.interested(&item) {
                    continue;
                }
                let Some(hash) = recording(f, &scores, &node, i, &files, &root, cancel)? else {
                    continue;
                };
                let primary = file_id(&hash) == Some(main.file_hash);
                item.replay = hash;
                if !primary {
                    item.date = time
                        .with_timezone(&Local)
                        .format("%Y-%m-%d %H:%M")
                        .to_string();
                    item.mods = mods_label(&mods.text(f, i)?);
                }
                selection.consider(item, primary);
            }
            Ok(())
        })?;
        check_cancel(cancel)?;
        Ok(selection.finish())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        lazer::scores,
        replay::{MAX_COLUMNS, test_modded_frames, test_modded_osr, test_osr},
    };
    use sha2::{Digest, Sha256};
    use std::time::Instant;

    const MAP: &str = "1234567890abcdef1234567890abcdef";

    fn candidate(n: i64, score: u64, same_player: bool, passed: bool) -> Candidate {
        Candidate {
            same_player,
            passed,
            score,
            player: String::new(),
            date: String::new(),
            mods: String::new(),
            accuracy: 0.99,
            max_combo: 1,
            pp: None,
            best: false,
            mode: 0,
            root: PathBuf::new(),
            key: n,
            time: DateTime::<Utc>::from_timestamp(n, 0).unwrap(),
            chart: String::new(),
            replay: n.to_string(),
        }
    }

    #[test]
    fn candidate_matches_the_exact_replay_not_just_the_chart_or_player() {
        let data = test_osr(MAP);
        let replay = Replay::parse(&data).unwrap();
        let other = Replay::parse(&test_modded_osr(MAP, r#"{"mods":[{"acronym":"HD"}]}"#)).unwrap();
        let mut entry = candidate(1, 420000, true, true);
        assert!(!entry.matches_replay(&replay));
        entry.replay = replay
            .file_hash
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        assert!(entry.matches_replay(&replay));
        assert!(!entry.matches_replay(&other));
        entry.mode = 2;
        assert!(!entry.matches_replay(&replay));
    }

    #[test]
    fn ranking_is_bounded_and_prefers_personal_scores_then_recent_attempts() {
        let mut pool = Selection::default();
        for n in 100..1000 {
            let item = candidate(n, 2000, false, true);
            if pool.interested(&item) {
                pool.consider(item, false);
            }
            assert!(pool.recent.len() <= LIMIT);
        }
        let mut older = candidate(1, 555, true, true);
        older.pp = Some(31.);
        let mut newer = candidate(2, 555, true, true);
        newer.pp = Some(30.);
        pool.consider(older, false);
        pool.consider(newer, false);
        pool.consider(candidate(3, 999, true, false), false);
        pool.consider(candidate(4, 310, true, true), true);
        let rows = pool.finish();
        assert_eq!(rows.len(), LIMIT);
        assert_eq!(
            rows.iter().take(4).map(|p| p.key).collect::<Vec<_>>(),
            [1, 3, 2, 999]
        );
        assert!(rows[0].best && rows[1..].iter().all(|p| !p.best));
        assert!(rows.iter().all(|p| p.key != 4));
    }

    #[test]
    fn primary_best_is_not_reattributed_and_reused_files_are_deduplicated() {
        let mut pool = Selection::default();
        pool.consider(candidate(1, 999, true, true), true);
        pool.consider(candidate(2, 700, true, true), false);
        let mut alias = candidate(4, 700, true, true);
        alias.replay = "2".into();
        pool.consider(alias, false);
        let rows = pool.finish();
        assert_eq!(rows.len(), 1);
        assert!(!rows[0].best);
        assert_eq!(rows[0].key, 4);
    }

    #[test]
    fn reexported_input_is_recognised_without_matching_only_total_score() -> Result<()> {
        let main = Replay::parse(&test_osr(MAP))?;
        let copy = Replay::parse(&test_modded_osr(MAP, r#"{"mods":[]}"#))?;
        assert_ne!(main.file_hash, copy.file_hash);
        assert!(same_play(&main, &copy));
        let other = Replay::parse(&test_modded_osr(MAP, r#"{"mods":[{"acronym":"HD"}]}"#))?;
        assert_eq!(other.score, main.score);
        assert!(!same_play(&main, &other));
        assert!(!same_play(
            &main,
            &Replay::parse(&test_osr(&"0".repeat(32)))?
        ));
        Ok(())
    }

    #[test]
    fn same_play_requires_the_mode_and_the_complete_recorded_input() -> Result<()> {
        let decode = |mode, x: u32, keys: u8, copy| {
            let frames = format!("0|0|0|0,400|{x}|0|{keys},100|0|0|0,");
            let extra = if copy {
                r#"{"mods":[],"statistics":{"great":1}}"#
            } else {
                r#"{"mods":[]}"#
            };
            let mut bytes = test_modded_frames(MAP, &frames, extra);
            bytes[0] = mode;
            Replay::for_mode(&bytes, mode, &AtomicBool::new(false))
        };
        for mode in 1..=3 {
            let main = decode(mode, 1, 1, false)?;
            let copy = decode(mode, 1, 1, true)?;
            assert_ne!(main.file_hash, copy.file_hash);
            assert!(same_play(&main, &copy));
            assert!(!same_play(&main, &decode(0, 1, 1, false)?));
        }
        // 太鼓四键中只松开任意一键，折叠成标准左右键后仍然是双按。
        let drums = decode(1, 0, 15, false)?;
        for k in 0..4 {
            let other = decode(1, 0, 15 ^ (1 << k), false)?;
            assert_eq!(drums.frames()[1].buttons, other.frames()[1].buttons);
            assert!(!same_play(&drums, &other));
        }
        let fruit = decode(2, 125, 1, false)?;
        assert!(!same_play(&fruit, &decode(2, 126, 1, false)?));
        assert!(!same_play(&fruit, &decode(2, 125, 0, false)?));
        let held = (1 << MAX_COLUMNS) - 1;
        let mania = decode(3, held, 0, false)?;
        for k in 0..MAX_COLUMNS {
            assert!(!same_play(&mania, &decode(3, held ^ (1 << k), 0, false)?));
        }
        Ok(())
    }

    struct Realm(Vec<u8>);
    impl Realm {
        fn node(&mut self, flags: u8, n: usize, data: &[u8]) -> i64 {
            self.0.resize(self.0.len().next_multiple_of(8), 0);
            let at = self.0.len() as i64;
            self.0.extend_from_slice(b"AAAA");
            self.0.push(flags);
            self.0.extend_from_slice(&(n as u32).to_be_bytes()[1..]);
            self.0.extend_from_slice(data);
            at
        }
        fn ints(&mut self, values: &[i64]) -> i64 {
            let data: Vec<_> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
            self.node(0x47, values.len(), &data)
        }
        fn replace(&mut self, column: i64, row: usize, value: i64) {
            let at = column as usize + 8 + row * 8;
            self.0[at..at + 8].copy_from_slice(&value.to_le_bytes());
        }
        fn texts(&mut self, values: &[&str]) -> i64 {
            let mut data = vec![0; values.len() * 64];
            for (chunk, text) in data.as_chunks_mut::<64>().0.iter_mut().zip(values) {
                chunk[..text.len()].copy_from_slice(text.as_bytes());
            }
            self.node(0x0f, values.len(), &data)
        }
        fn table(&mut self, n: i64, cols: &[(&str, i64, i64)]) -> i64 {
            let keys = self.ints(&(0..cols.len() as i64).collect::<Vec<_>>());
            let fields = self.texts(&cols.iter().map(|v| v.0).collect::<Vec<_>>());
            let types = self.ints(&cols.iter().map(|v| v.1).collect::<Vec<_>>());
            let spec = self.ints(&[types, fields, 0, 0, 0, keys]);
            let mut data = vec![n * 2 + 1];
            data.extend(cols.iter().map(|v| v.2));
            let root = self.ints(&data);
            self.ints(&[spec, 0, root, 0, 0, 0, 1])
        }
    }

    fn store(root: &Path, data: &[u8]) -> Result<String> {
        let hash: String = Sha256::digest(data)
            .iter()
            .map(|v| format!("{v:02x}"))
            .collect();
        let path = path_for(root, &hash)?;
        fs::create_dir_all(path.parent().unwrap())?;
        fs::write(path, data)?;
        Ok(hash)
    }

    #[test]
    fn scans_exact_version_and_resolves_selected_file_lazily() -> Result<()> {
        scan_fixture(0, false)
    }

    #[test]
    fn finds_same_mode_lazer_scores_for_native_and_converted_maps() -> Result<()> {
        for mode in 1..=3 {
            scan_fixture(mode, false)?;
            scan_fixture(mode, true)?;
        }
        Ok(())
    }

    fn scan_fixture(mode: u8, converted: bool) -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let location = Location {
            manual: Some(root.into()),
            exe: None,
        };
        let cancel = AtomicBool::new(false);
        let mut bytes = test_osr(MAP);
        bytes[0] = mode;
        let main = Replay::for_mode(&bytes, mode, &cancel)?;
        let mut other = test_modded_osr(MAP, r#"{"mods":[{"acronym":"HD"}]}"#);
        other[0] = mode;
        let a = store(root, &bytes)?;
        let b = store(root, &other)?;
        let c = store(root, b"only check this file on selection")?;
        let mut db = Realm(vec![0; 24]);
        let chart = "a".repeat(64);
        let wrong = "b".repeat(64);
        let gone = "c".repeat(64);
        let map_fields = [
            ("Hash", 2, db.texts(&[&chart, &wrong, &gone])),
            ("MD5Hash", 2, db.texts(&[MAP, &"0".repeat(32), MAP])),
            ("BeatmapSet", 12, db.ints(&[1, 1, 2])),
            ("Ruleset", 12, db.ints(&[if converted { 3 } else { 2 }; 3])),
        ];
        let maps = db.table(3, &map_fields);
        let zero = db.ints(&[0, 1]);
        let sets = db.table(2, &[("DeletePending", 1, zero)]);
        // 第二个关联才是回放玩法。第三个始终是标准谱，供转谱使用。
        let modes = db.ints(&[if mode == 3 { 2 } else { 3 }, i64::from(mode), 0]);
        let rules = db.table(3, &[("OnlineID", 0, modes)]);
        let players = db.texts(&["Player 测试", "Other"]);
        let users = db.table(2, &[("Username", 2, players)]);
        let file_hashes = db.texts(&[&a, &b, &c]);
        let files = db.table(3, &[("Hash", 2, file_hashes)]);
        let ids = db.ints(&[1, 2, 3]);
        let filenames = db.texts(&["main.osr", "game.OSR", "extra.osr"]);
        let usage = db.table(3, &[("Filename", 2, filenames), ("File", 12, ids)]);
        let links = [db.ints(&[0]), db.ints(&[1]), db.ints(&[2])];
        let sec = db.ints(&[i64::MIN, 101, 102, 103, 104, 105, 106, 107]);
        let nano = db.ints(&[0; 7]);
        let pending = db.ints(&[0, 0, 0, 1, 0, 0, 0]);
        let rule_links = db.ints(&[2, 2, 1, 2, 2, 2, 2]);
        let mut score_fields = vec![
            (
                "BeatmapHash",
                2,
                db.texts(&[&chart, &chart, &chart, &chart, &wrong, &gone, &chart]),
            ),
            ("DeletePending", 1, pending),
            ("Ruleset", 12, rule_links),
            (
                "Files",
                12,
                db.ints(&[
                    links[0], links[1], links[2], links[2], links[2], links[2], links[2],
                ]),
            ),
            ("User", 12, db.ints(&[1, 1, 1, 1, 1, 1, 2])),
            ("Date", 8, db.ints(&[sec, nano])),
            ("TotalScore", 0, db.ints(&[30, 50, 60, 70, 80, 90, 100])),
            ("MaxCombo", 0, db.ints(&[20; 7])),
            ("Rank", 0, db.ints(&[4; 7])),
            (
                "Accuracy",
                10,
                db.node(0x0c, 7, &0.95_f64.to_le_bytes().repeat(7)),
            ),
            ("Mods", 2, db.texts(&[r#"[{"acronym":"HD"}]"#; 7])),
        ];
        // 标准模式仍可读取没有此列的表。
        let legacy = (mode != 0).then(|| db.ints(&[0; 7]));
        if let Some(column) = legacy {
            score_fields.push(("IsLegacyScore", 1, column));
        }
        let scores = db.table(7, &score_fields);
        let classes = db.texts(&[
            "class_Beatmap",
            "class_BeatmapSet",
            "class_Ruleset",
            "class_RealmUser",
            "class_Score",
            "class_File",
            "class_RealmNamedFileUsage",
        ]);
        let tables = db.ints(&[maps, sets, rules, users, scores, files, usage]);
        let header = db.ints(&[classes, tables]);
        db.0[..8].copy_from_slice(&header.to_le_bytes());
        db.0[16..20].copy_from_slice(b"T-DB");
        db.0[20] = 24;
        let path = root.join("client.realm");
        fs::write(&path, &db.0)?;
        assert!(find(location.clone(), &main, &AtomicBool::new(true)).is_err());
        let rows = find(location.clone(), &main, &cancel)?;
        assert_eq!(rows.iter().map(|c| c.key).collect::<Vec<_>>(), [2, 7]);
        assert!(rows[0].best && rows[0].same_player);
        assert_eq!(rows[0].mods, "HD");
        assert!(rows[0].replay_bytes(&AtomicBool::new(true)).is_err());
        assert_eq!(rows[0].replay_bytes(&cancel)?, other);
        assert_eq!(fs::read(&path)?, db.0);
        if let Some(column) = legacy {
            // 变动只发生在成绩表，关联文件和谱面没有变。列表与选择时都必须拒绝。
            for (field, changed, original) in [(column, 1, 0), (rule_links, 3, 2)] {
                db.replace(field, 1, changed);
                fs::write(&path, &db.0)?;
                assert!(rows[0].replay_bytes(&cancel).is_err());
                let remaining = find(location.clone(), &main, &cancel)?;
                // 第七行是故意放入的非录像字节，列表阶段不能读取或解压。
                assert_eq!(remaining.iter().map(|r| r.key).collect::<Vec<_>>(), [7]);
                db.replace(field, 1, original);
            }
            fs::write(&path, &db.0)?;
        }
        fs::write(path_for(root, &b)?, b"modified")?;
        assert!(rows[0].replay_bytes(&cancel).is_err());
        fs::write(path_for(root, &b)?, other)?;
        db.replace(pending, 1, 1);
        fs::write(path, &db.0)?;
        assert!(rows[0].replay_bytes(&cancel).is_err());
        Ok(())
    }

    #[test]
    #[ignore = "只读本机曲库，抽查同一难度的两场标准模式回放，不输出玩家和歌曲信息"]
    fn local_replay_alternatives() -> Result<()> {
        let location = Location::default();
        let (_, plays) =
            scores::recent(&location.resolve()?, "", 0, None)?.context("需要本机成绩")?;
        let eligible: Vec<_> = plays
            .iter()
            .filter_map(|p| p.local.as_ref())
            .filter(|p| p.has_replay())
            .collect();
        let Some(original) = eligible
            .iter()
            .max_by_key(|p| eligible.iter().filter(|q| q.hash == p.hash).count())
        else {
            anyhow::bail!("找不到可供抽测的本机录像");
        };
        let cancel = AtomicBool::new(false);
        let main = Replay::parse(&original.replay_bytes(&cancel)?)?;
        for pass in 0..2 {
            let start = Instant::now();
            let rows = find(location.clone(), &main, &cancel)?;
            println!(
                "同版候选第 {pass} 轮，{} 局，耗时 {:?}",
                rows.len(),
                start.elapsed()
            );
            assert!(
                rows.len() <= LIMIT
                    && rows
                        .iter()
                        .all(|row| file_id(&row.replay) != Some(main.file_hash))
            );
            if pass == 0 {
                let first = rows.first().context("同一难度需有多场回放")?;
                let secondary = Replay::parse(&first.replay_bytes(&cancel)?)?;
                assert_eq!(secondary.beatmap_md5, main.beatmap_md5);
                assert!(!same_play(&main, &secondary));
            }
        }
        Ok(())
    }
}
