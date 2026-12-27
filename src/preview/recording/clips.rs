//! 复盘片段按难度文件和实际玩法归类。只保存谱面毫秒，不持有录像或音视频资源。
//! 同一份谱面的转谱玩法互不干扰，改变 Mods 和观看速度也不会移动收藏点。
use serde::{Deserialize, Serialize, Serializer};
use sha2::{Digest, Sha256};
use std::sync::Arc;

const PER_CHART: usize = 32;
const CAPACITY: usize = 1024;
const MAX_MS: f32 = 4. * 60. * 60. * 1000.;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub(crate) struct ChartKey {
    hash: [u8; 32],
    mode: u8,
}

impl ChartKey {
    /// 与 lazer 的文件索引使用同一份内容标识，历史记录无需解压 .osr 或重读谱面。
    pub(crate) fn paired(data: &[u8], replay: &crate::replay::Replay) -> Option<Self> {
        replay.is_lazer.then(|| Self {
            hash: Sha256::digest(data).into(),
            mode: replay.mode,
        })
    }

    pub(crate) fn new(hash: &str, mode: u8) -> Option<Self> {
        if mode > 3 {
            return None;
        }
        Some(Self {
            hash: crate::lazer::file_id(hash)?,
            mode,
        })
    }

    pub(crate) fn mode(self) -> u8 {
        self.mode
    }

    pub(crate) fn hash_hex(self) -> String {
        use std::fmt::Write;
        let mut hash = String::with_capacity(64);
        for b in self.hash {
            write!(&mut hash, "{b:02x}").unwrap();
        }
        hash
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub(crate) struct Clip {
    pub chart: ChartKey,
    pub start: f32,
    pub end: f32,
}

impl Clip {
    pub fn new(chart: ChartKey, start: f32, end: f32) -> Option<Self> {
        // 仅显示时取整毫秒。速率换算会产生小数时间，保存时取整会改变边界物件。
        (chart.mode < 4 && start >= 0. && end >= start + 100. && end <= MAX_MS).then_some(Self {
            chart,
            start: start.max(0.),
            end,
        })
    }

    fn order(&self, other: &Self) -> std::cmp::Ordering {
        self.chart
            .cmp(&other.chart)
            .then_with(|| self.start.total_cmp(&other.start))
            .then_with(|| self.end.total_cmp(&other.end))
    }

    pub fn within(self, duration: f32) -> Option<(f32, f32)> {
        (self.end <= duration && duration.is_finite()).then_some((self.start, self.end))
    }
}

/// 只在收藏、移除时写入。配置保存和回放窗口共享一份只读快照。
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(from = "Vec<Clip>")]
pub(crate) struct Clips(Arc<Vec<Clip>>);

impl Serialize for Clips {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.0.as_slice().serialize(s)
    }
}

impl From<Vec<Clip>> for Clips {
    fn from(mut entries: Vec<Clip>) -> Self {
        entries.truncate(CAPACITY);
        entries.sort_unstable_by(Clip::order);
        let mut clips = Self::default();
        for clip in entries {
            let _ = clips.add(clip);
        }
        clips
    }
}

impl Clips {
    pub(crate) fn all(&self) -> &[Clip] {
        self.0.as_slice()
    }

    pub fn chart_hashes(&self, mode: u8) -> Vec<String> {
        self.0
            .chunk_by(|a, b| a.chart == b.chart)
            .map(|v| v[0].chart)
            .filter(|key| key.mode == mode)
            .map(ChartKey::hash_hex)
            .collect()
    }
    pub fn for_chart(&self, key: ChartKey) -> &[Clip] {
        let start = self.0.partition_point(|c| c.chart < key);
        let rest = &self.0[start..];
        &rest[..rest.partition_point(|c| c.chart == key)]
    }
    pub fn contains(&self, clip: Clip) -> bool {
        self.0.binary_search_by(|v| v.order(&clip)).is_ok()
    }
    pub fn add(&mut self, clip: Clip) -> Result<bool, &'static str> {
        let Some(clip) = Clip::new(clip.chart, clip.start, clip.end) else {
            return Err("片段范围无效");
        };
        let Err(pos) = self.0.binary_search_by(|v| v.order(&clip)) else {
            return Ok(false);
        };
        if self.for_chart(clip.chart).len() >= PER_CHART {
            return Err("此难度已收藏 32 段，请先移除一段");
        }
        if self.0.len() >= CAPACITY {
            return Err("已收藏 1024 段，请先移除一些片段");
        }
        Arc::make_mut(&mut self.0).insert(pos, clip);
        Ok(true)
    }
    pub fn remove(&mut self, clip: Clip) -> bool {
        let Ok(pos) = self.0.binary_search_by(|v| v.order(&clip)) else {
            return false;
        };
        Arc::make_mut(&mut self.0).remove(pos);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(n: u128, mode: u8) -> ChartKey {
        ChartKey::new(&format!("{n:064x}"), mode).unwrap()
    }

    #[test]
    fn clips_never_cross_versions_or_converted_modes() {
        let chart = key(0x123ab, 0);
        assert_eq!(ChartKey::new(&format!("{:064X}", 0x123ab), 0), Some(chart));
        assert!(ChartKey::new(&"0".repeat(64), 4).is_none());
        assert!(ChartKey::new(&"a".repeat(65), 0).is_none());
        assert!(ChartKey::new(&"+".repeat(64), 0).is_none());
        let a = Clip::new(chart, 0.25, 3100.49).unwrap();
        let b = Clip::new(chart, 1000., 5000.).unwrap();
        let c = Clip::new(key(0x123ab, 3), 1000., 5000.).unwrap();
        let mut clips = Clips::default();
        for item in [c, b, a] {
            assert_eq!(clips.add(item), Ok(true));
        }
        assert_eq!(clips.add(a), Ok(false));
        assert_eq!(clips.for_chart(chart), &[a, b]);
        assert!(clips.for_chart(key(0x123ac, 0)).is_empty());
        assert_eq!(clips.for_chart(c.chart), &[c]);
        assert_eq!(a.within(3500.), Some((0.25, 3100.49)));
        assert_eq!(b.within(4999.), None);
        assert!(clips.remove(a) && !clips.remove(a));
        assert_eq!(clips.for_chart(chart), &[b]);
        assert_eq!(clips.for_chart(c.chart), &[c]);
    }

    #[test]
    fn invalid_or_duplicate_intervals_are_not_restored() {
        let chart = key(1, 0);
        for (a, b) in [
            (0., 0.),
            (-1., 100.),
            (0., 99.99),
            (56., 5.),
            (f32::NAN, 300.),
            (2., f32::INFINITY),
        ] {
            assert!(Clip::new(chart, a, b).is_none());
        }
        let c = Clip::new(chart, 20.7, 120.7).unwrap();
        assert!(c.within(f32::NAN).is_none());
        let (a, b) = c.within(120.7).unwrap();
        assert_eq!(b - a, 100.);
        let rows = [
            c,
            c,
            Clip {
                start: f32::MAX,
                ..c
            },
            Clip {
                end: MAX_MS + 1.,
                ..c
            },
        ];
        let restored: Clips = serde_json::from_str(&serde_json::to_string(&rows).unwrap()).unwrap();
        assert_eq!(restored.for_chart(chart), &[c]);
    }

    fn full_library() -> Clips {
        let mut clips = Clips::default();
        for i in (0..CAPACITY).rev() {
            let c = key((i / PER_CHART) as u128, 0);
            let a = (i % PER_CHART) as f32 * 100.;
            assert_eq!(clips.add(Clip::new(c, a, a + 1500.).unwrap()), Ok(true));
        }
        clips
    }

    #[test]
    fn full_clips_keep_existing_entries_and_share_a_read_only_snapshot() {
        let mut clips = full_library();
        let old = clips.clone();
        let full = key(0, 0);
        let fresh = Clip::new(key(1, 2), 0., 2000.).unwrap();
        assert!(clips.add(Clip::new(full, 10000., 10100.).unwrap()).is_err());
        assert!(clips.add(fresh).is_err());
        assert!(Arc::ptr_eq(&old.0, &clips.0));
        assert!(clips.remove(old.0[0]));
        assert_eq!(clips.add(fresh), Ok(true));
        assert!(!old.contains(fresh));
        assert_eq!(old.for_chart(full).len(), PER_CHART);
        assert!(clips.0.capacity() <= 2 * CAPACITY);
    }

    #[test]
    #[ignore = "合成满容量片段列表，测量回放刷新查找、保存快照及写入体积"]
    fn clip_memory_and_lookup_cost() {
        use std::{hint::black_box, time::Instant};
        let clips = full_library();
        let key = key(10, 0);
        let start = Instant::now();
        for _ in 0..100_000 {
            let s = black_box(clips.clone());
            let list = s.for_chart(black_box(key));
            assert_eq!(list.len(), PER_CHART);
            assert!(s.contains(black_box(list[3])));
        }
        let elapsed = start.elapsed();
        let json = serde_json::to_vec(&clips).unwrap();
        println!(
            "100k lookups+snapshots {elapsed:?}, {} B rows, {} B json",
            clips.0.capacity() * std::mem::size_of::<Clip>(),
            json.len()
        );
        assert_eq!(Arc::strong_count(&clips.0), 1);
        let restored: Clips = serde_json::from_slice(&json).unwrap();
        assert_eq!(clips.0, restored.0);
    }
}
