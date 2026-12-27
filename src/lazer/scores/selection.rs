//! 流式选出当前账号的最近成绩。Realm 按对象键组织，导入旧录像和补写成绩后，
//! 对象键的大小不再代表游玩时间，不能遇到第一批合格数据就提前结束。
use super::*;
use crate::lazer::{Array, realm::valid_hash};
use std::{collections::BTreeMap, rc::Rc};

// 时间相同按原有的叶序、行号倒序排列。同一叶只保留一份列索引。
type Order = (DateTime<Utc>, usize, usize);
type Owner = (u32, Rc<str>);
pub(super) struct Candidate {
    pub leaf: Rc<Array>,
    pub score_key: i64,
    pub user: Owner,
    pub hash: String,
    pub legacy: bool,
}

#[derive(Default)]
struct Index {
    modes: HashMap<i64, i64>,
    owners: HashMap<i64, Owner>,
}

impl Index {
    fn mode(&mut self, file: &mut File, rules: &Table, link: i64) -> Result<i64> {
        if let Some(id) = self.modes.get(&link) {
            return Ok(*id);
        }
        let (node, i) = rules.lookup(file, link)?;
        let id = rules.column(file, &node, "OnlineID", 0)?.int(i)?;
        if self.modes.len() < 64 {
            self.modes.insert(link, id);
        }
        Ok(id)
    }

    fn owner(&mut self, file: &mut File, users: &Table, link: i64) -> Result<Option<Owner>> {
        if link <= 0 {
            return Ok(Some((0, Rc::default())));
        }
        if let Some(owner) = self.owners.get(&link) {
            return Ok(Some(owner.clone()));
        }
        let Ok((user, i)) = users.lookup(file, link) else {
            return Ok(None);
        };
        let id = users.column(file, &user, "OnlineID", 0)?.int(i)?.max(0) as u32;
        let owner = users.column(file, &user, "Username", 2)?.text(file, i)?;
        ensure!(owner.len() <= 512, "玩家名过长");
        let result = (id, Rc::<str>::from(owner));
        // 导入大量其他玩家的回放也不长期持有所有用户名。
        if self.owners.len() >= 256 {
            self.owners.clear();
        }
        self.owners.insert(link, result.clone());
        Ok(Some(result))
    }
}

pub(super) fn latest<const LIMIT: usize>(
    file: &mut File,
    scores: &Table,
    users: &Table,
    rules: &Table,
    name: &str,
    mode: u8,
    cancel: &AtomicBool,
) -> Result<BTreeMap<Order, Candidate>> {
    ensure!(LIMIT != 0, "需要指定成绩数量");
    let mut best = BTreeMap::new();
    let mut index = Index::default();
    let mut leaf = 0;
    let mut rows = Vec::new();
    scores.visit(file, |file, node, keys| {
        check_cancel(cancel)?;
        let dates = scores.column(file, &node, "Date", 8)?;
        let seconds = dates.child(file, 0)?;
        let nanos = dates.child(file, 1)?;
        ensure!(
            seconds.count == keys.len() + 1 && nanos.count == keys.len(),
            "成绩时间格式异常"
        );
        let pending = scores.column(file, &node, "DeletePending", 1)?;
        let ruleset = scores.column(file, &node, "Ruleset", 12)?;
        let missing = seconds.int(0)?;
        let oldest = (best.len() == LIMIT).then(|| *best.first_key_value().unwrap().0);
        rows.clear();
        leaf += 1;
        for row in 0..keys.len() {
            if row.is_multiple_of(1024) {
                check_cancel(cancel)?;
            }
            if pending.int(row)? != 0 {
                continue;
            }
            let sec = seconds.int(row + 1)?;
            if sec == missing {
                continue;
            }
            let Some(time) = DateTime::<Utc>::from_timestamp(sec, nanos.int(row)? as u32) else {
                continue;
            };
            let key = (time, leaf, row);
            if oldest.is_some_and(|cut| key <= cut) {
                continue;
            }
            let link = ruleset.int(row)?;
            if link > 0 && index.mode(file, rules, link)? == i64::from(mode) {
                rows.push(key);
            }
        }
        if rows.is_empty() {
            return Ok(());
        }
        // 仅在一个叶内排序，先处理新记录。淘汰线随入选成绩向前移动。
        rows.sort_unstable();
        let links = scores.column(file, &node, "User", 12)?;
        let legacy = scores.column(file, &node, "IsLegacyScore", 1)?;
        let hashes = scores.column(file, &node, "BeatmapHash", 2)?;
        let node = Rc::new(node);
        for &key @ (_, _, row) in rows.iter().rev() {
            if best.len() == LIMIT && best.first_key_value().is_some_and(|(&cut, _)| key <= cut) {
                break;
            }
            check_cancel(cancel)?;
            let Some(user) = index.owner(file, users, links.int(row)?)? else {
                continue;
            };
            let legacy = legacy.int(row)? != 0;
            if !name.is_empty() && !user.1.eq_ignore_ascii_case(name) && (user.0 > 1 || legacy) {
                continue;
            }
            let mut hash = hashes.text(file, row)?;
            if !valid_hash(&hash) {
                continue;
            }
            hash.make_ascii_lowercase();
            // 先确认归属与谱面标识，再占一个位置，避免无效行挤掉真正的第 100 局。
            if best.len() == LIMIT {
                best.pop_first();
            }
            best.insert(
                key,
                Candidate {
                    score_key: keys[row],
                    leaf: node.clone(),
                    user,
                    hash,
                    legacy,
                },
            );
        }
        Ok(())
    })?;
    Ok(best)
}
