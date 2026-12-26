//! Compact two-generation Realm fixture. No user files or network required.
use super::*;
use crate::{
    performance,
    profile::{self, Source},
};
use std::fs;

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
        let zero = self.array(&[0]);
        let mode = self.table(1, &[("OnlineID", 0, zero)], 1);
        let usernames = self.strings(&["Me", "Other"]);
        let ids = self.array(&[88, 99]);
        let users = self.table(2, &[("OnlineID", 0, ids), ("Username", 2, usernames)], 1);

        // Only one own score at first. Saving the guest attempt publishes
        // row 1. Row 2 belongs to another account and row 3 is deleted.
        let zero = self.array(&[0; 4]);
        let users_col = self.array(&[1, 0, 2, 1]);
        let rules = self.array(&[1; 4]);
        let secs = self.array(&[i64::MIN, 1700000000, 1700000100, 1700000200, 1700000300]);
        let dates = self.array(&[secs, zero]);
        let deleted = self.array(&[0, i64::from(version == 1), 0, 1]);
        let hashes = self.strings(&[hash; 4]);
        let mods = self.strings(&[r#"[{"acronym":"HD"}]"#; 4]);
        let stats = self.strings(&[r#"{"great":3}"#; 4]);
        let grade = self.array(&[6; 4]);
        let combo = self.array(&[3; 4]);
        let points = self.array(&[1_000_000; 4]);
        let acc = self.node(0x0c, 4, &1.0f64.to_le_bytes().repeat(4));
        let online = self.array(&[41, if version > 2 { 42 } else { 0 }, 0, 0]);
        let scores = self.table(
            4,
            &[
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
            ],
            version,
        );
        let classes = self.strings(&["class_Ruleset", "class_RealmUser", "class_Score"]);
        let tables = self.array(&[mode, users, scores]);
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
    let chart=b"osu file format v14\n[General]\nMode:0\n[Metadata]\nTitle:Offline\nVersion:Test\nBeatmapID:55\nBeatmapSetID:56\n[Difficulty]\nCircleSize:4\nOverallDifficulty:8\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n64,192,1000,1,0\n400,192,1180,1,0\n64,192,1360,1,0\n";
    let hash = Sha256::digest(chart)
        .iter()
        .map(|n| format!("{n:02x}"))
        .collect::<String>();
    let path = path_for(root, &hash)?;
    fs::create_dir_all(path.parent().unwrap())?;
    fs::write(&path, chart)?;
    let mut realm = Fixture(vec![0; 24]);
    realm.commit(&hash, 1);
    fs::write(&db, &realm.0)?;
    let (first, old) = recent(root, "Me", 0, None)?.unwrap();
    assert_eq!(old.len(), 1);
    assert_eq!(old[0].id, 41);
    assert!(recent(root, "Me", 0, Some(&first))?.is_none());
    assert!(recent(root, "Me", 3, None)?.unwrap().1.is_empty());

    realm.commit(&hash, 2);
    fs::write(&db, &realm.0)?;
    let (second, saved) = recent(root, "Me", 0, Some(&first))?.unwrap();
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
