//! 用共享的只读列模拟大批导入。只构建索引需要的字段，不为每行复制谱面或成绩详情。
use super::*;

const ROWS: usize = 256;
const START: i64 = 1_700_000_000;

fn build(file: &Path, count: usize) -> Result<()> {
    let mut db = Fixture(vec![0; 24]);
    let mode_ids = db.array(&[0, 1]);
    let modes = db.table(2, &[("OnlineID", 0, mode_ids)], 1);
    let names = db.strings(&["Me", "Other"]);
    let ids = db.array(&[42, 99]);
    let users = db.table(2, &[("OnlineID", 0, ids), ("Username", 2, names)], 1);
    let zero = db.array(&[0; ROWS]);
    let mut owner = [1; ROWS];
    owner[254] = 2;
    owner[250] = 0;
    let valid = "E".repeat(64);
    let mut hash = [valid.as_str(); ROWS];
    hash[255] = "invalid";
    let mut pending = [0; ROWS];
    pending[253] = 1;
    let mut ruleset = [1; ROWS];
    ruleset[252] = 2;
    let columns = [
        ("User", 12, db.array(&owner)),
        ("IsLegacyScore", 1, zero),
        ("DeletePending", 1, db.array(&pending)),
        ("Ruleset", 12, db.array(&ruleset)),
        ("BeatmapHash", 2, db.strings(&hash)),
        ("Date", 8, 0),
    ];
    let table = db.table(0, &columns, 1);
    let mut branch = vec![0, 3, 0];
    for leaf in 0..count {
        // 两行同一时间，先按时间，再按叶序和行号。同一组的两叶时间也可能相同。
        let mut seconds = vec![i64::MIN];
        seconds.extend((0..ROWS).map(|row| START + ((leaf / 2) * ROWS + row / 2) as i64));
        let times = db.array(&seconds);
        let dates = db.array(&[times, zero]);
        let mut body = vec![2 * ROWS as i64 + 1];
        body.extend(columns.iter().take(5).map(|c| c.2));
        body.push(dates);
        branch.push(db.array(&body));
    }
    let index = db.list_branch(&branch);
    // table 的第三项是对象树根地址。
    let slot = table as usize + 8 + 2 * 8;
    db.0[slot..slot + 8].copy_from_slice(&index.to_le_bytes());
    let classes = db.strings(&["class_Score", "class_RealmUser", "class_Ruleset"]);
    let tables = db.array(&[table, users, modes]);
    let top = db.array(&[classes, tables]);
    db.0[..8].copy_from_slice(&top.to_le_bytes());
    db.0[16..20].copy_from_slice(b"T-DB");
    db.0[20] = 24;
    fs::write(file, db.0)?;
    Ok(())
}

fn selected(root: &Path, account: &str, cancel: &AtomicBool) -> Result<Vec<i64>> {
    snapshot(root, |file, header| {
        let (names, tables) = catalog(file, header)?;
        let scores = Table::new(file, &names, &tables, "class_Score")?;
        let users = Table::new(file, &names, &tables, "class_RealmUser")?;
        let rules = Table::new(file, &names, &tables, "class_Ruleset")?;
        let results = super::super::selection::latest::<LIMIT>(
            file, &scores, &users, &rules, account, 0, cancel,
        )?;
        assert!(results.values().all(|s| s.hash.bytes().all(|b| b == b'e')));
        Ok(results.into_values().rev().map(|r| r.score_key).collect())
    })
}

#[test]
fn rejected_rows_never_fill_the_page_and_tied_dates_keep_realm_order() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    build(&root.join("client.realm"), 6)?;
    let ok = AtomicBool::new(false);
    let guest = selected(root, "ME", &ok)?;
    let all = selected(root, "", &ok)?;
    assert_eq!(guest.len(), LIMIT);
    assert_eq!(all.len(), LIMIT);
    // 倒序遍历节点，叶 4 排在同时间的叶 5 之前。ObjKey 以加一形式表示。
    assert_eq!(&guest[..5], &[1276, 1275, 1532, 1531, 1274]);
    assert_eq!(&all[..4], &[1279, 1535, 1276, 1275]);
    assert!(selected(root, "ME", &AtomicBool::new(true)).is_err());
    assert!(recent_with_cancel(root, "Me", 0, None, &AtomicBool::new(true)).is_err());
    Ok(())
}

#[test]
#[ignore = "合成 524288 局成绩，验证只保留最近 100 局"]
fn local_large_recent_selection() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    build(&root.join("client.realm"), 2048)?;
    let start = std::time::Instant::now();
    let ok = AtomicBool::new(false);
    for _ in 0..4 {
        assert_eq!(selected(root, "Me", &ok)?.len(), LIMIT);
    }
    println!("4 × 524288 rows, {:?}", start.elapsed());
    Ok(())
}
