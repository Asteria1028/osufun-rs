//! 播放过程中只使用当前索引。重扫或写盘时才在曲目标识和下标之间转换。
use super::{Collection, Order};
use crate::music::library::SavedQueue;
use std::{collections::HashSet, sync::Arc};

#[derive(Default)]
pub(super) struct Queue {
    pub(super) dirty: bool,
    pub(super) original: Vec<usize>,
    pub(super) rows: Vec<usize>,
    pub(super) cursor: usize,
    pub(super) order: Order,
}

pub(super) const MAX_AUTO_FAILURES: usize = 5;

impl Queue {
    pub(super) fn begin(&mut self, rows: &[usize], index: usize) {
        // 顺序和单曲循环点选同一列表时只移动游标。队列文件不保存游标，
        // 因此也无需复制整份曲目标识、生成新版本或重写队列文件。
        if self.order != Order::Shuffle && self.rows == rows {
            self.cursor = rows.iter().position(|&i| i == index).unwrap_or(0);
            return;
        }
        self.original = rows.to_vec();
        self.reorder(index);
    }
    pub(super) fn reorder(&mut self, index: usize) {
        self.dirty = true;
        self.rows.clone_from(&self.original);
        self.cursor = self.rows.iter().position(|&i| i == index).unwrap_or(0);
        if self.order == Order::Shuffle && !self.rows.is_empty() {
            self.rows.swap(self.cursor, 0);
            self.cursor = 0;
            fastrand::shuffle(&mut self.rows[1..]);
        }
    }
    pub(super) fn step(&mut self, next: bool, auto: bool) -> Option<usize> {
        let n = self.rows.len();
        if n == 0 {
            return None;
        }
        if !auto || self.order != Order::One {
            self.cursor = (self.cursor + if next { 1 } else { n - 1 }) % n;
        }
        self.rows.get(self.cursor).copied()
    }

    pub(super) fn after_failure(&mut self, failures: usize) -> Option<usize> {
        // 按当前队列顺序跳过坏歌，不重新洗牌。最多尝试一轮，避免全坏时循环。
        if failures >= self.rows.len().min(MAX_AUTO_FAILURES) || self.order == Order::One {
            return None;
        }
        self.step(true, false)
    }

    pub(super) fn snapshot(&self, library: &Collection) -> SavedQueue {
        let keys = |rows: &[usize]| Arc::new(rows.iter().map(|&i| library.key(i)).collect());
        SavedQueue {
            original: keys(&self.original),
            shuffled: if self.order == Order::Shuffle {
                keys(&self.rows)
            } else {
                Arc::default()
            },
        }
    }

    pub(super) fn load(
        &mut self,
        saved: &SavedQueue,
        library: &Collection,
        current: Option<usize>,
    ) {
        let mut seen = HashSet::with_capacity(saved.original.len());
        self.original = saved
            .original
            .iter()
            .filter_map(|&key| library.find(key))
            .filter(|&i| seen.insert(i))
            .collect();
        if let Some(i) = current
            && !seen.contains(&i)
        {
            // 旧版续播没有队列，交给 restore 按当前筛选回退。
            self.original.clear();
        }
        if self.order == Order::Shuffle && !saved.shuffled.is_empty() && !self.original.is_empty() {
            self.rows = saved
                .shuffled
                .iter()
                .filter_map(|&key| library.find(key))
                .filter(|i| seen.remove(i))
                .collect();
            self.rows
                .extend(self.original.iter().copied().filter(|i| seen.contains(i)));
            self.cursor = current
                .and_then(|i| self.rows.iter().position(|&v| v == i))
                .unwrap_or(0);
        } else {
            self.reorder(
                current
                    .or_else(|| self.original.first().copied())
                    .unwrap_or_default(),
            );
        }
        self.dirty = false;
    }

    pub(super) fn enqueue(&mut self, indices: &[usize], current: Option<usize>, next: bool) {
        let mut added = HashSet::with_capacity(indices.len());
        let incoming: Vec<_> = indices
            .iter()
            .copied()
            .filter(|&i| Some(i) != current && added.insert(i))
            .collect();
        if incoming.is_empty() {
            return;
        }
        // 队列每首歌只出现一次。已在列表里的歌会移到指定位置，仍按选曲顺序排列。
        for rows in [&mut self.original, &mut self.rows] {
            rows.retain(|i| !added.contains(i));
            let pos = if next {
                current
                    .and_then(|i| rows.iter().position(|&v| v == i))
                    .map_or(0, |i| i + 1)
            } else {
                rows.len()
            };
            rows.splice(pos..pos, incoming.iter().copied());
        }
        self.anchor(current);
    }

    /// 热更新只替换下标，不复制保存快照，也不重新洗牌。若当前曲目被移走，
    /// 游标停在原来顺序中第一个还可用的后继，末尾则回到开头。
    pub(super) fn reindex(&mut self, old: &Collection, new: &Collection) {
        let before = self.rows.len();
        let mut cursor = 0;
        let remap = |i: &mut usize| {
            if let Some(index) = new.find(old.key(*i)) {
                *i = index;
                true
            } else {
                false
            }
        };
        let mut pos = 0;
        self.rows.retain_mut(|i| {
            let keep = remap(i);
            if keep && pos < self.cursor {
                cursor += 1;
            }
            pos += 1;
            keep
        });
        if self.order == Order::Shuffle {
            self.original.retain_mut(remap);
        } else {
            self.original.clone_from(&self.rows);
        }
        self.dirty |= self.rows.len() != before;
        self.cursor = if cursor < self.rows.len() { cursor } else { 0 };
    }

    pub(super) fn move_song(&mut self, from: usize, to: usize, current: usize) {
        if from >= self.rows.len() || to >= self.rows.len() || from == to {
            return;
        }
        let index = self.rows.remove(from);
        self.rows.insert(to, index);
        if self.order != Order::Shuffle {
            self.original.clone_from(&self.rows);
        }
        self.anchor(Some(current));
    }

    pub(super) fn remove(&mut self, index: usize) {
        let Some(row) = self.rows.iter().position(|&v| v == index) else {
            return;
        };
        self.original.retain(|&v| v != index);
        self.rows.remove(row);
        if row < self.cursor {
            self.cursor -= 1;
        } else if self.cursor == self.rows.len() {
            self.cursor = 0;
        }
        self.dirty = true;
    }

    fn anchor(&mut self, current: Option<usize>) {
        self.cursor = current
            .and_then(|i| self.rows.iter().position(|&v| v == i))
            .unwrap_or(0);
        self.dirty = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lazer::music::Track;

    #[test]
    fn selecting_again_only_moves_the_cursor_unless_the_queue_changes() {
        let rows = (0..50_000).collect::<Vec<_>>();
        let mut q = Queue::default();
        q.begin(&rows, 7);
        assert!(q.dirty);
        q.begin(&rows, 42);
        assert!(q.dirty, "尚未保存的编辑必须保留");
        q.dirty = false;
        for order in [Order::Loop, Order::One] {
            q.order = order;
            q.begin(&rows, 49_999);
            assert!(!q.dirty);
            assert_eq!(q.cursor, 49_999);
        }
        q.begin(&rows[..30], 8);
        assert!(q.dirty);
        assert_eq!(q.rows, rows[..30]);
        q.dirty = false;
        q.order = Order::Shuffle;
        q.begin(&rows[..30], 8);
        assert!(q.dirty);
        assert_eq!(q.rows[q.cursor], 8);
    }

    fn library(ids: impl Iterator<Item = u32>) -> Collection {
        Collection::new(
            Default::default(),
            ids.map(|sid| {
                let mut song = Track::default();
                song.sid = sid;
                song
            })
            .collect(),
        )
    }

    #[test]
    fn queue_edits_move_the_cursor_without_restarting_or_duplicating_the_song() {
        let mut q = Queue::default();
        q.begin(&[2, 4, 1, 3], 1);
        q.enqueue(&[3, 2, 1, 5, 3], Some(1), true);
        assert_eq!(q.rows, [4, 1, 3, 2, 5]);
        assert_eq!(q.rows[q.cursor], 1);
        q.enqueue(&[4, 2], Some(1), false);
        assert_eq!(q.rows, [1, 3, 5, 4, 2]);
        q.move_song(0, 3, 1);
        assert_eq!(q.original, [3, 5, 4, 1, 2]);
        assert_eq!(q.cursor, 3);
        q.remove(3);
        assert_eq!(q.rows[q.cursor], 1);
        q.remove(1);
        assert_eq!(q.rows[q.cursor], 2);
        q.remove(2);
        assert_eq!(q.rows[q.cursor], 5);
        q.remove(5);
        q.remove(4);
        assert_eq!(q.step(true, false), None);
    }

    #[test]
    fn restored_shuffle_keeps_edited_order_and_skips_missing_files() {
        let old = library(10..22);
        let mut q = Queue {
            order: Order::Shuffle,
            ..Default::default()
        };
        q.begin(&[1, 8, 4, 2, 5, 7], 4);
        q.move_song(0, 2, 4);
        q.enqueue(&[9, 1], Some(4), true);
        let json = serde_json::to_vec(&q.snapshot(&old)).unwrap();
        let changed = library((10..22).rev().filter(|&id| id != 15));
        let mut loaded = Queue {
            order: Order::Shuffle,
            ..Default::default()
        };
        loaded.load(
            &serde_json::from_slice(&json).unwrap(),
            &changed,
            changed.find(old.key(4)),
        );
        assert_eq!(
            loaded
                .rows
                .iter()
                .map(|&i| changed.key(i))
                .collect::<Vec<_>>(),
            q.rows
                .iter()
                .filter(|&&i| i != 5)
                .map(|&i| old.key(i))
                .collect::<Vec<_>>()
        );
        let next = loaded.step(true, false).unwrap();
        assert_eq!(changed.key(next), old.key(9));
        loaded.order = Order::Loop;
        loaded.reorder(next);
        assert_eq!(
            loaded
                .rows
                .iter()
                .map(|&i| changed.tracks[i].sid)
                .collect::<Vec<_>>(),
            [18, 14, 19, 11, 12, 17]
        );
    }
}
