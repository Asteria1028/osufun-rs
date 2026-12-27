//! Compact two-generation Realm fixture. No user files or network required.
use super::*;
use crate::{
    performance,
    profile::{self, Source},
};
use sha2::{Digest, Sha256};
use std::fs;
mod selection;

const CHART: &[u8] = b"osu file format v14\n[General]\nMode:0\n[Metadata]\nTitle:Offline\nVersion:Test\nBeatmapID:55\nBeatmapSetID:56\n[Difficulty]\nCircleSize:4\nOverallDifficulty:8\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n64,192,1000,1,0\n400,192,1180,1,0\n64,192,1360,1,0\n";

struct Fixture(Vec<u8>);

impl Fixture {
    fn node(&mut self, flags: u8, len: usize, data: &[u8]) -> i64 {
        self.0.resize(self.0.len().next_multiple_of(8), 0);
        let offset = self.0.len() as i64;
        self.0.extend_from_slice(b"AAAA");
        self.0.push(flags);
        self.0.extend_from_slice(&(len as u32).to_be_bytes()[1..]);
        self.0.extend_from_slice(data);
        offset
    }
    fn array(&mut self, values: &[i64]) -> i64 {
        self.node(
            0x47,
            values.len(),
            &values
                .iter()
                .flat_map(|n| n.to_le_bytes())
                .collect::<Vec<_>>(),
        )
    }
    fn list_branch(&mut self, values: &[i64]) -> i64 {
        let offset = self.array(values);
        self.0[offset as usize + 4] |= 0x80;
        offset
    }
    fn strings(&mut self, values: &[&str]) -> i64 {
        let mut content = vec![0; values.len() * 64];
        for (field, text) in content.chunks_mut(64).zip(values) {
            field[..text.len()].copy_from_slice(text.as_bytes());
        }
        self.node(0x0f, values.len(), &content)
    }
    fn table(&mut self, n: i64, fields: &[(&str, i64, i64)], version: i64) -> i64 {
        let keys = self.array(&(0..fields.len() as i64).collect::<Vec<_>>());
        let names = self.strings(&fields.iter().map(|f| f.0).collect::<Vec<_>>());
        let types = self.array(&fields.iter().map(|f| f.1).collect::<Vec<_>>());
        let spec = self.array(&[types, names, 0, 0, 0, keys]);
        let mut leaf = vec![2 * n + 1];
        leaf.extend(fields.iter().map(|f| f.2));
        let root = self.array(&leaf);
        self.array(&[spec, 0, root, 0, 0, 0, version])
    }
    fn commit(&mut self, hash: &str, version: i64) {
        self.commit_scores(hash, version, None);
    }
    fn commit_scores(&mut self, hash: &str, version: i64, replay: Option<&str>) {
        self.lineup(hash, version, replay, None);
    }
    fn lineup(&mut self, hash: &str, version: i64, replay: Option<&str>, personal: Option<i64>) {
        let zero = self.array(&[0]);
        let mode = self.table(1, &[("OnlineID", 0, zero)], 1);
        let usernames = self.strings(&["Me", "Other"]);
        let ids = self.array(&[88, 99]);
        let users = self.table(2, &[("OnlineID", 0, ids), ("Username", 2, usernames)], 1);

        // Only one own score at first. Saving the guest attempt publishes
        // row 1. Row 2 belongs to another account and row 3 is deleted.
        let zero = self.array(&[0; 4]);
        let users_col = self.array(&[1, i64::from(personal.is_some()), 2, 1]);
        let rules = self.array(&[1; 4]);
        let secs = self.array(&[i64::MIN, 1700000000, 1700000100, 1700000200, 1700000300]);
        let dates = self.array(&[secs, zero]);
        let deleted = self.array(&[0, i64::from(version == 1), 0, 1]);
        let hashes = self.strings(&[hash; 4]);
        let mods = self.strings(&[r#"[{"acronym":"HD"}]"#; 4]);
        let stats = self.strings(&[r#"{"great":3}"#; 4]);
        let grade = self.array(&[6; 4]);
        let combo = self.array(&[3; 4]);
        let points = self.array(&[
            personal.unwrap_or(1_000_000),
            1_000_000,
            1_000_000,
            1_000_000,
        ]);
        let acc = self.node(0x0c, 4, &1.0f64.to_le_bytes().repeat(4));
        let online = self.array(&[41, if version > 2 { 42 } else { 0 }, 0, 0]);
        let mut fields = vec![
            ("User", 12, users_col),
            ("Ruleset", 12, rules),
            ("Date", 8, dates),
            ("DeletePending", 1, deleted),
            ("IsLegacyScore", 1, zero),
            ("Rank", 0, grade),
            ("BeatmapHash", 2, hashes),
            ("Mods", 2, mods),
            ("Accuracy", 10, acc),
            ("TotalScore", 0, points),
            ("MaxCombo", 0, combo),
            ("OnlineID", 0, online),
            ("LegacyOnlineID", 0, zero),
            ("Statistics", 2, stats),
            ("MaximumStatistics", 2, stats),
        ];
        let mut names = vec!["class_Ruleset", "class_RealmUser"];
        let mut tables = vec![mode, users];
        if let Some(replay) = replay {
            let extra = self.array(&[0]);
            let osr = self.array(&[1]);
            let list = self.list_branch(&[3, extra, osr, 5]);
            fields.push(("Files", 12, self.array(&[0, list, 0, 0])));
            let links = self.array(&[1, 2]);
            let filenames = self.strings(&["extra.txt", "score.OSR"]);
            let hashes = self.strings(&[hash, replay]);
            names.extend(["class_RealmNamedFileUsage", "class_File"]);
            tables.push(self.table(2, &[("File", 12, links), ("Filename", 2, filenames)], 1));
            tables.push(self.table(2, &[("Hash", 2, hashes)], 1));
        }
        names.push("class_Score");
        tables.push(self.table(4, &fields, version));
        // 练习室增量同步也要打开谱面表。用空表模拟仅剩本机成绩、已移除原谱面的情况。
        for name in [
            "class_Beatmap",
            "class_BeatmapSet",
            "class_BeatmapMetadata",
            "class_BeatmapDifficulty",
        ] {
            names.push(name);
            tables.push(self.table(0, &[], 1));
        }
        let classes = self.strings(&names);
        let tables = self.array(&tables);
        let top = self.array(&[classes, tables]);
        let slot = (version % 2) as usize;
        self.0[slot * 8..slot * 8 + 8].copy_from_slice(&top.to_le_bytes());
        self.0[16..20].copy_from_slice(b"T-DB");
        self.0[20 + slot] = 24;
        self.0[23] = slot as u8;
    }
}

#[test]
fn music_uses_set_file_links_and_skips_pending_deletions() -> Result<()> {
    use crate::lazer::{Location, music};
    use std::sync::atomic::AtomicBool;
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    fs::create_dir(root.join("files"))?;
    let mut db = Fixture(vec![0; 24]);
    let sid = db.array(&[77, 78, -1]);
    let deleted = db.array(&[0, 1, 0]);
    let links = db.array(&[1, 0, 2]);
    // 多层 Files 列表。末尾的奇数是元素总数的编码，不是子节点地址。
    let art = db.array(&[1]);
    let alt = db.array(&[0]);
    let audio = db.array(&[2]);
    let first = db.list_branch(&[3, art, alt, 5]);
    let last = db.list_branch(&[3, audio, 3]);
    let branch = db.list_branch(&[5, first, last, 7]);
    let lists = db.array(&[branch, links, links]);
    let secs = db.array(&[i64::MIN, 1000, 2000, 3000]);
    let nanos = db.array(&[0; 3]);
    let dates = db.array(&[secs, nanos]);
    let sets = db.table(
        3,
        &[
            ("OnlineID", 0, sid),
            ("DeletePending", 1, deleted),
            ("Files", 12, lists),
            ("DateAdded", 8, dates),
        ],
        1,
    );
    let set_keys = db.array(&[1, 1, 1, 2, 3]);
    let metadata = db.array(&[1, 2, 3, 4, 5]);
    let maps = db.table(
        5,
        &[("BeatmapSet", 12, set_keys), ("Metadata", 12, metadata)],
        1,
    );
    let titles = db.strings(&["Song", "Song", "Alt", "Removed", "Offline"]);
    let artists = db.strings(&["Test"; 5]);
    let native = db.strings(&["测试"; 5]);
    let audio = db.strings(&[
        "track.mp3",
        "Track.mp3",
        "alt.ogg",
        "deleted.mp3",
        "track.mp3",
    ]);
    let art = db.strings(&[r"img\a.jpg"; 5]);
    let meta = db.table(
        5,
        &[
            ("Title", 2, titles),
            ("Artist", 2, artists),
            ("ArtistUnicode", 2, native),
            ("TitleUnicode", 2, native),
            ("AudioFile", 2, audio),
            ("BackgroundFile", 2, art),
        ],
        1,
    );
    let file_keys = db.array(&[3, 2, 1]);
    let filenames = db.strings(&["alt.ogg", "img/a.jpg", "track.mp3"]);
    let usages = db.table(3, &[("File", 12, file_keys), ("Filename", 2, filenames)], 1);
    let hashes = db.strings(&[&"a".repeat(64), &"b".repeat(64), &"c".repeat(64)]);
    let files = db.table(3, &[("Hash", 2, hashes)], 1);
    let classes = db.strings(&[
        "class_BeatmapSet",
        "class_Beatmap",
        "class_BeatmapMetadata",
        "class_RealmNamedFileUsage",
        "class_File",
    ]);
    let tables = db.array(&[sets, maps, meta, usages, files]);
    let top = db.array(&[classes, tables]);
    db.0[..8].copy_from_slice(&top.to_le_bytes());
    db.0[16..20].copy_from_slice(b"T-DB");
    db.0[20] = 24;
    let path = root.join("client.realm");
    fs::write(&path, &db.0)?;
    let location = Location {
        manual: Some(root.to_path_buf()),
        exe: None,
    };
    assert!(music::scan(location.clone(), &AtomicBool::new(true)).is_err());
    let library = music::scan(location.clone(), &AtomicBool::new(false))?;
    assert_eq!(library.tracks.len(), 3);
    assert_eq!(
        library.tracks.iter().map(|t| t.sid).collect::<Vec<_>>(),
        vec![77, 0, 77]
    );
    let song = &library.tracks[2];
    assert_eq!(song.added, 1000);
    assert_eq!(library.recent, [1, 0, 2]);
    assert_eq!(song.title, "Song");
    assert!(song.search.contains("测试"));
    let assets = song.files(root)?;
    assert_eq!(assets.audio, path_for(root, &"a".repeat(64))?);
    assert_eq!(assets.background, Some(path_for(root, &"b".repeat(64))?));
    assert_eq!(library.tracks[1].files(root)?.audio, assets.audio);
    let lookup = music::Lookup {
        location,
        index: Default::default(),
    };
    let entries = lookup.files(77, &AtomicBool::new(false))?;
    assert_eq!(entries.len(), 3);
    assert_eq!(entries["track.mp3"], assets.audio);
    assert_eq!(entries["alt.ogg"], path_for(root, &"c".repeat(64))?);
    assert_eq!(entries["img/a.jpg"], assets.background.unwrap());
    assert_eq!(fs::read(path)?, db.0);
    Ok(())
}

#[test]
fn offline_save_refresh_upload_and_merge() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    let db = root.join("client.realm");
    let hash = store(root, CHART)?;
    let path = path_for(root, &hash)?;
    let mut realm = Fixture(vec![0; 24]);
    realm.commit(&hash, 1);
    fs::write(&db, &realm.0)?;
    let (first, old) = recent(root, "Me", 0, None)?.unwrap();
    let before = Revision::current(root)?;
    assert_eq!(before, Revision(first.root, first.version));
    assert_eq!(old.len(), 1);
    assert_eq!(old[0].id, 41);
    assert!(!old[0].local.as_ref().unwrap().has_replay());
    assert!(recent(root, "Me", 0, Some(&first))?.is_none());
    assert!(recent(root, "Me", 3, None)?.unwrap().1.is_empty());

    realm.commit(&hash, 2);
    fs::write(&db, &realm.0)?;
    let (second, saved) = recent(root, "Me", 0, Some(&first))?.unwrap();
    let after = Revision::current(root)?;
    assert_ne!(before, after);
    assert_eq!(after, Revision(second.root, second.version));
    assert_eq!(saved.len(), 2);
    assert_eq!(saved[0].id, 0);
    assert_eq!(saved[0].mods_text(), "HD");
    assert_eq!(saved[0].beatmapset.title, "Offline");
    assert_eq!(saved[0].statistics.great, 3);
    assert!(profile::new_play(&old, &saved));
    let pp = performance::analyse_local(&saved[0], None, crate::preferences::Engine::Auto)?;
    assert!(pp.pp.is_finite() && pp.pp > 0.);
    let mut remote = profile::compose("Me", Source::Web, None, &[]);
    let mut uploaded = saved[0].clone();
    uploaded.local = None;
    uploaded.pp = Some(pp.pp);
    uploaded.id = 42;
    remote.plays.push(uploaded);
    let merged = profile::compose("Me", Source::Combined, Some(&remote), &saved);
    assert_eq!(merged.plays.len(), 2);
    assert_eq!(merged.plays[0].pp, Some(pp.pp));
    assert!(merged.plays[0].local.is_some());
    assert_eq!(
        profile::selected_index(&merged.plays, false, true, old.first()),
        Some(0)
    );
    assert_eq!(
        profile::selected_index(&merged.plays, false, false, old.first()),
        Some(1)
    );

    realm.commit(&hash, 3);
    fs::write(&db, &realm.0)?;
    let (_, synced) = recent(root, "Me", 0, Some(&second))?.unwrap();
    assert_eq!(synced[0].id, 42);
    assert!(!profile::new_play(&saved, &synced));
    assert_eq!(
        profile::compose("Me", Source::Combined, Some(&remote), &synced)
            .plays
            .len(),
        2
    );
    fs::write(path, b"wrong revision")?;
    assert!(
        performance::analyse_local(&synced[0], None, crate::preferences::Engine::Auto).is_err()
    );
    assert_eq!(fs::read(db)?, realm.0);
    Ok(())
}

#[test]
fn revision_checks_need_no_map_files_and_detect_a_new_commit() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    write_test_revision(root, 1)?;
    let before = Revision::current(root)?;
    let start = std::time::Instant::now();
    for _ in 0..128 {
        assert_eq!(Revision::current(root)?, before);
    }
    println!("128 score table checks: {:?}", start.elapsed());
    fs::write(root.join("client.realm"), b"incomplete")?;
    assert!(Revision::current(root).is_err());
    write_test_revision(root, 2)?;
    assert_ne!(Revision::current(root)?, before);
    assert_eq!(fs::read_dir(root)?.count(), 1);
    Ok(())
}

pub(crate) fn write_test_revision(root: &Path, version: i64) -> Result<()> {
    let mut realm = Fixture(vec![0; 24]);
    realm.lineup(&"a".repeat(64), version, None, Some(1_000_000));
    fs::write(root.join("client.realm"), realm.0)?;
    Ok(())
}

/// 仅含一张无音频谱面和三局不同操作的本机曲库。依次是本局、上一局和更早的高分。
#[cfg(feature = "ui-tests")]
pub(crate) fn write_test_attempts(root: &Path) -> Result<(String, [String; 3])> {
    use crate::replay::test_modded_frames;
    use md5::{Digest as _, Md5};

    let chart = store(root, CHART)?;
    let md5 = format!("{:x}", Md5::digest(CHART));
    let save = |x: u32| {
        let frames = format!(
            "0|0|0|0,1000|{x}|192|1,40|64|192|0,140|400|192|2,40|400|192|0,140|64|192|1,1000|64|192|0,"
        );
        store(root, &test_modded_frames(&md5, &frames, r#"{"mods":[]}"#))
    };
    let recordings = [save(64)?, save(194)?, save(60)?];
    let mut db = Fixture(vec![0; 24]);
    let zero = db.array(&[0]);
    let one = db.array(&[1]);
    let sets = db.table(1, &[("DeletePending", 1, zero), ("Files", 12, zero)], 1);
    let hash = db.strings(&[&chart]);
    let checksum = db.strings(&[&md5]);
    let maps = db.table(
        1,
        &[
            ("BeatmapSet", 12, one),
            ("Hash", 2, hash),
            ("MD5Hash", 2, checksum),
        ],
        1,
    );
    let ids = db.array(&[1, 2, 3]);
    let filenames = db.strings(&["main.osr", "last.osr", "high.osr"]);
    let usage = db.table(3, &[("File", 12, ids), ("Filename", 2, filenames)], 1);
    let hashes = db.strings(&recordings.each_ref().map(String::as_str));
    let files = db.table(3, &[("Hash", 2, hashes)], 1);
    let two = db.array(&[2]);
    let lists = db.array(&[zero, one, two]);
    let times = db.array(&[i64::MIN, 300, 200, 100]);
    let zeros = db.array(&[0; 3]);
    let dates = db.array(&[times, zeros]);
    let maps_for_scores = db.strings(&[chart.as_str(); 3]);
    let scores = db.table(
        3,
        &[
            ("Date", 8, dates),
            ("DeletePending", 1, zeros),
            ("BeatmapHash", 2, maps_for_scores),
            ("Files", 12, lists),
        ],
        1,
    );
    let names = db.strings(&[
        "class_BeatmapSet",
        "class_Beatmap",
        "class_RealmNamedFileUsage",
        "class_File",
        "class_Score",
    ]);
    let tables = db.array(&[sets, maps, usage, files, scores]);
    let top = db.array(&[names, tables]);
    db.0[..8].copy_from_slice(&top.to_le_bytes());
    db.0[16..20].copy_from_slice(b"T-DB");
    db.0[20] = 24;
    fs::write(root.join("client.realm"), db.0)?;
    Ok((chart, recordings))
}

fn store(root: &Path, data: &[u8]) -> Result<String> {
    let hash = Sha256::digest(data)
        .iter()
        .map(|v| format!("{v:02x}"))
        .collect::<String>();
    let path = path_for(root, &hash)?;
    fs::create_dir_all(path.parent().unwrap())?;
    fs::write(path, data)?;
    Ok(hash)
}

#[test]
fn replay_link_is_lazy_survives_web_merge_and_rejects_stale_or_corrupt_files() -> Result<()> {
    use crate::replay::{Replay, test_osr};
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    let db = root.join("client.realm");
    use md5::{Digest as _, Md5};
    let chart_hash = store(root, CHART)?;
    let md5 = format!("{:x}", Md5::digest(CHART));
    let osr = test_osr(&md5);
    let hash = store(root, &osr)?;
    let path = path_for(root, &hash)?;
    let mut realm = Fixture(vec![0; 24]);
    realm.commit_scores(&chart_hash, 2, Some(&hash));
    fs::write(&db, &realm.0)?;
    let (_, plays) = recent(root, "Me", 0, None)?.unwrap();
    assert!(!plays[1].local.as_ref().unwrap().has_replay());
    let mut web = profile::compose("Me", Source::Web, None, &[]);
    let mut uploaded = plays[0].clone();
    uploaded.local = None;
    uploaded.id = 42;
    web.plays.push(uploaded);
    let merged = profile::compose("Me", Source::Combined, Some(&web), &plays);
    let local = merged.plays[0].local.as_ref().unwrap();
    assert_eq!(merged.plays[0].id, 42);
    assert!(local.has_replay());
    let cancel = AtomicBool::new(false);
    assert!(local.replay_bytes(&AtomicBool::new(true)).is_err());
    assert_eq!(
        Replay::parse(&local.replay_bytes(&cancel)?)?.beatmap_md5,
        md5
    );
    // 不缓存回放内容。文件损坏或对应成绩被删除时，旧页面也不能读到错误回放。
    fs::write(&path, b"changed")?;
    assert!(local.replay_bytes(&cancel).is_err());
    fs::write(&path, &osr)?;
    realm.commit_scores(&chart_hash, 1, Some(&hash));
    fs::write(&db, &realm.0)?;
    assert!(local.replay_bytes(&cancel).is_err());
    assert_eq!(fs::read(db)?, realm.0);
    Ok(())
}

#[test]
fn replay_resolves_exact_installed_revision_and_prefers_complete_copy() -> Result<()> {
    use crate::lazer::{Location, replays::resolve};
    use md5::{Digest as _, Md5};
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    let chart = b"osu file format v14\n[General]\nAudioFilename: audio\\track.mp3\nMode:0\n[Events]\n0,0,\"pic/bg.png\",0,0\n";
    let hash = store(root, chart)?;
    let md5 = format!("{:x}", Md5::digest(chart));
    let audio = store(root, b"audio")?;
    let art = store(root, b"image")?;
    let deleted_audio = store(root, b"deleted")?;
    let mut db = Fixture(vec![0; 24]);
    // 三份相同文件。第一份待删除，第二份只有音频，第三份资源完整。
    let deleted = db.array(&[1, 0, 0]);
    let gone = db.array(&[2, 1]);
    let partial = db.array(&[0]);
    let full = db.array(&[0, 1]);
    let lists = db.array(&[gone, partial, full]);
    let sets = db.table(3, &[("DeletePending", 1, deleted), ("Files", 12, lists)], 1);
    let owners = db.array(&[1, 2, 3]);
    let hashes = db.strings(&[hash.as_str(); 3]);
    let checksums = db.strings(&[md5.to_ascii_uppercase().as_str(); 3]);
    let maps = db.table(
        3,
        &[
            ("BeatmapSet", 12, owners),
            ("Hash", 2, hashes),
            ("MD5Hash", 2, checksums),
        ],
        1,
    );
    let names = db.strings(&["Audio/Track.MP3", r"pic\bg.png", "audio/track.mp3"]);
    let usage = db.table(3, &[("File", 12, owners), ("Filename", 2, names)], 1);
    let hashes = db.strings(&[&audio, &art, &deleted_audio]);
    let files = db.table(3, &[("Hash", 2, hashes)], 1);
    let classes = db.strings(&[
        "class_BeatmapSet",
        "class_Beatmap",
        "class_RealmNamedFileUsage",
        "class_File",
    ]);
    let tables = db.array(&[sets, maps, usage, files]);
    let top = db.array(&[classes, tables]);
    db.0[..8].copy_from_slice(&top.to_le_bytes());
    db.0[16..20].copy_from_slice(b"T-DB");
    db.0[20] = 24;
    let database = root.join("client.realm");
    fs::write(&database, &db.0)?;
    let location = Location {
        manual: Some(root.to_owned()),
        exe: None,
    };
    let cancel = AtomicBool::new(false);
    assert!(resolve(location.clone(), &md5, &AtomicBool::new(true)).is_err());
    assert!(resolve(location.clone(), &"f".repeat(32), &cancel).is_err());
    let assets = resolve(location.clone(), &md5, &cancel)?;
    assert_eq!(assets.chart, chart);
    assert_eq!(assets.chart_path, path_for(root, &hash)?);
    assert_eq!(assets.audio, Some(path_for(root, &audio)?));
    assert_eq!(assets.background, Some(path_for(root, &art)?));
    fs::remove_file(path_for(root, &audio)?)?;
    let silent = resolve(location.clone(), &md5, &cancel)?;
    assert!(silent.audio.is_none());
    assert_eq!(silent.background, assets.background);
    fs::write(path_for(root, &hash)?, b"another version")?;
    assert!(resolve(location, &md5, &cancel).is_err());
    assert_eq!(fs::read(database)?, db.0);
    Ok(())
}

#[test]
fn historical_index_updates_deletions_and_uploads_in_place() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let db = rusqlite::Connection::open_in_memory()?;
    let hash = store(root, CHART)?;
    let mut realm = Fixture(vec![0; 24]);
    let sync = |fixture: &Fixture, force: bool, cancel: bool| {
        fs::write(root.join("client.realm"), &fixture.0)?;
        snapshot(root, |f, h| {
            let (names, tables) = catalog(f, h)?;
            let tx = db.unchecked_transaction()?;
            let data = history::sync(f, &names, &tables, &tx, force, &AtomicBool::new(cancel))?;
            tx.commit()?;
            Ok(data)
        })
    };
    realm.commit(&hash, 1);
    assert_eq!(sync(&realm, false, false)?.total, 2);
    assert_eq!(sync(&realm, false, false)?.changed, 0);
    let first = history::play(&db, root, 1)?;
    assert_eq!(first.user_id, 88);
    assert_eq!(first.beatmap.id, 0);
    assert_eq!(first.local.as_ref().unwrap().bytes()?, CHART);
    assert!(history::play(&db, root, 2).is_err());
    realm.commit(&hash, 2);
    assert_eq!(sync(&realm, false, false)?.total, 3);
    assert_eq!(history::play(&db, root, 2)?.id, 0);
    realm.commit(&hash, 3);
    assert!(sync(&realm, true, true).is_err());
    assert_eq!(history::play(&db, root, 2)?.id, 0);
    assert_eq!(sync(&realm, false, false)?.total, 3);
    assert_eq!(history::play(&db, root, 2)?.id, 42);
    assert_eq!(history::play(&db, root, 3)?.user_id, 99);
    // 还原旧快照时移除此前可见、现在已标为删除的行。
    let mut restored = Fixture(vec![0; 24]);
    restored.commit(&hash, 1);
    assert_eq!(sync(&restored, false, false)?.total, 2);
    assert!(history::play(&db, root, 2).is_err());
    Ok(())
}

#[test]
fn only_an_earlier_pass_by_the_same_owner_counts_as_personal_best() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let file = root.join("client.realm");
    let hash = store(root, CHART)?;
    let osr = store(root, b"fixture")?;
    let cancel = AtomicBool::new(false);
    for (previous, expected) in [
        (None, None),
        (Some(1_000_000), None),
        (Some(765432), Some((765432, 1_000_000))),
    ] {
        let mut realm = Fixture(vec![0; 24]);
        realm.lineup(&hash, 2, Some(&osr), previous);
        fs::write(&file, &realm.0)?;
        let (_, plays) = recent(root, "Me", 0, None)?.unwrap();
        let local = plays
            .iter()
            .filter_map(|p| p.local.as_ref())
            .find(|l| l.has_replay())
            .unwrap();
        assert_eq!(local.improvement(&cancel)?, expected);
        let mut old = local.clone();
        old.time += chrono::Duration::seconds(2);
        assert_eq!(old.improvement(&cancel)?, None);
    }
    Ok(())
}
