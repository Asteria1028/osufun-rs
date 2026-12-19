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
