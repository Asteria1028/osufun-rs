//! 探索页只读取当前曲库快照与本地听歌记录。排序在打开歌单时进行，
//! 播放队列仍是用户点歌那一刻的快照，不跟着榜单重新排列。
use super::library::PlayerData;
use crate::lazer::music::Collection;
use chrono::{Days, NaiveDate};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Default, Serialize, Deserialize)]
pub(crate) struct Day {
    pub starts: u64,
    pub millis: u64,
}
impl Day {
    fn add(&mut self, starts: u64, millis: u64) {
        self.starts = self.starts.saturating_add(starts);
        self.millis = self.millis.saturating_add(millis);
    }
}

impl PlayerData {
    pub(crate) fn record_day(&mut self, date: NaiveDate, start: bool, millis: u64) {
        self.daily
            .entry(date)
            .or_default()
            .add(u64::from(start), millis);
        while self.daily.len() > 90 {
            self.daily.pop_first();
        }
    }

    pub(crate) fn week(&self, today: NaiveDate) -> [Day; 7] {
        std::array::from_fn(|i| {
            today
                .checked_sub_days(Days::new((6 - i) as u64))
                .and_then(|date| self.daily.get(&date))
                .copied()
                .unwrap_or_default()
        })
    }

    pub(crate) fn stats(&self, library: &Collection) -> Stats {
        let mut artists = HashMap::<&str, Day>::new();
        let mut totals = Day::default();
        let mut available = 0;
        for (&id, item) in self.history.iter() {
            totals.add(u64::from(item.plays), item.millis);
            if let Some(i) = library.find(id) {
                available += 1;
                let name = library.tracks[i].artist.trim();
                if !name.is_empty() {
                    artists
                        .entry(name)
                        .or_default()
                        .add(u64::from(item.plays), item.millis);
                }
            }
        }
        // 页面最多显示五位歌手。保留原有的时长、次数和同分名称顺序即可。
        let mut artists = artists.into_iter().collect::<Vec<_>>();
        fn rank<'a>(&(name, d): &(&'a str, Day)) -> (std::cmp::Reverse<(u64, u64)>, &'a str) {
            (std::cmp::Reverse((d.millis, d.starts)), name)
        }
        if artists.len() > 5 {
            artists.select_nth_unstable_by_key(5, rank);
            artists.truncate(5);
        }
        artists.sort_unstable_by_key(rank);
        Stats {
            totals,
            available,
            artists: artists
                .into_iter()
                .map(|(s, d)| (s.to_string(), d))
                .collect(),
        }
    }
}

#[derive(Default)]
pub(crate) struct Stats {
    pub totals: Day,
    pub available: usize,
    pub artists: Vec<(String, Day)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mix {
    Most,
    Longest,
    Newest,
    Unheard,
    Rediscover,
    Artists,
}
impl Mix {
    pub const ALL: [Self; 6] = [
        Self::Most,
        Self::Longest,
        Self::Newest,
        Self::Unheard,
        Self::Rediscover,
        Self::Artists,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Most => "常听排行",
            Self::Longest => "听得最久",
            Self::Newest => "新入曲库",
            Self::Unheard => "从没听过",
            Self::Rediscover => "久违的歌",
            Self::Artists => "喜欢的歌手",
        }
    }
    pub fn hint(self) -> &'static str {
        match self {
            Self::Most => "按播放次数取前 100 首",
            Self::Longest => "按听歌时长取前 100 首",
            Self::Newest => "最近入库的 100 首",
            Self::Unheard => "还没在播放器里听过",
            Self::Rediscover => "超过 30 天没再听",
            Self::Artists => "喜欢的歌手的其他作品",
        }
    }
    pub fn rows(self, data: &PlayerData, c: &Collection) -> Vec<usize> {
        let mut result = Vec::new();
        match self {
            Self::Most | Self::Longest | Self::Rediscover => {
                let before = chrono::Utc::now().timestamp_millis() - 30 * 86_400_000_i64;
                let mut rows = data
                    .history
                    .iter()
                    .filter_map(|(&key, play)| {
                        if self == Self::Rediscover && play.last >= before {
                            return None;
                        }
                        let i = c.find(key)?;
                        let plays = u64::from(play.plays);
                        let rank = match self {
                            Self::Most => (plays, play.millis),
                            Self::Longest => (play.millis, plays),
                            _ => (0, 0),
                        };
                        Some((std::cmp::Reverse(rank), play.last, i))
                    })
                    .collect::<Vec<_>>();
                rows.sort_unstable();
                result.extend(rows.into_iter().map(|(_, _, i)| i));
            }
            Self::Newest => result.extend_from_slice(&c.recent),
            Self::Unheard => result.extend(
                c.recent
                    .iter()
                    .copied()
                    .filter(|&i| !data.history.contains_key(&c.key(i))),
            ),
            Self::Artists => {
                let names = data
                    .liked
                    .keys()
                    .filter_map(|&id| Some(c.tracks[c.find(id)?].artist.trim().to_lowercase()))
                    .filter(|name| !name.is_empty())
                    .collect::<HashSet<_>>();
                if !names.is_empty() {
                    result.extend(c.recent.iter().copied().filter(|&i| {
                        names.contains(&c.tracks[i].artist.trim().to_lowercase())
                            && !data.liked.contains_key(&c.key(i))
                    }));
                }
            }
        }
        result
    }
    pub fn limited(self) -> bool {
        matches!(self, Self::Most | Self::Longest | Self::Newest)
    }
}

/// 只保存重复的组和可见索引。没有可靠 File 关联时，每一首都保留。
#[derive(Default)]
pub(crate) struct Copies {
    pub groups: Vec<Vec<usize>>,
    pub unresolved: HashSet<usize>,
    leaders: HashMap<usize, usize>,
    membership: HashMap<usize, usize>,
}
impl Copies {
    pub fn build(links: Vec<Option<i64>>) -> Self {
        let mut result = Self::default();
        let mut first = HashMap::with_capacity(links.len());
        for (i, file) in links.into_iter().enumerate() {
            let Some(file) = file else {
                result.unresolved.insert(i);
                continue;
            };
            let seed = *first.entry(file).or_insert(i);
            if seed == i {
                continue;
            }
            let group = *result.membership.entry(seed).or_insert_with(|| {
                result.groups.push(vec![seed]);
                result.groups.len() - 1
            });
            result.groups[group].push(i);
            result.membership.insert(i, group);
        }
        result
    }
    pub fn refresh(&mut self, c: &Collection, data: &PlayerData) {
        self.leaders.clear();
        for group in &self.groups {
            let Some(&leader) = group.iter().min_by_key(|&&i| {
                (
                    !data.preferred.contains(&c.key(i)),
                    !data.liked.contains_key(&c.key(i)),
                    std::cmp::Reverse(c.tracks[i].added),
                    i,
                )
            }) else {
                continue;
            };
            for &i in group {
                self.leaders.insert(i, leader);
            }
        }
    }
    pub fn group(&self, index: usize) -> Option<usize> {
        self.membership.get(&index).copied()
    }
    pub fn primary(&self, i: usize) -> usize {
        self.leaders.get(&i).copied().unwrap_or(i)
    }
    pub fn extra(&self) -> usize {
        self.membership.len() - self.groups.len()
    }
    /// 某个版本命中筛选时展示整组，才能比较所有版本并修改首选。
    pub fn matching(&self, library: &Collection, query: &str) -> Vec<usize> {
        let terms = query.split_whitespace().collect::<Vec<_>>();
        self.groups
            .iter()
            .filter(|group| {
                terms.is_empty()
                    || group.iter().any(|&i| {
                        terms
                            .iter()
                            .all(|word| library.tracks[i].search.contains(word))
                    })
            })
            .flatten()
            .copied()
            .collect()
    }
    pub fn choose(&mut self, i: usize, c: &Collection, data: &mut PlayerData) {
        let Some(group) = self.group(i) else { return };
        for &index in &self.groups[group] {
            data.preferred.remove(&c.key(index));
            self.leaders.insert(index, i);
        }
        data.preferred.insert(c.key(i));
    }
}

// 优先抽取近期没听的曲目。曲库不足 30 首时用最近听过的补齐，仍排除正在播放的版本。
pub(crate) fn roam(
    c: &Collection,
    data: &PlayerData,
    copies: Option<&Copies>,
    current: Option<usize>,
) -> Vec<usize> {
    let primary = |i| copies.map_or(i, |d| d.primary(i));
    let before = chrono::Utc::now().timestamp_millis() - 7 * 86_400_000;
    let recent = data
        .history
        .iter()
        .filter(|(_, play)| play.last >= before)
        .filter_map(|(&id, _)| c.find(id))
        .map(primary)
        .collect::<HashSet<_>>();
    let avoid = current.map(primary);
    let available = |&i: &usize| {
        primary(i) == i && Some(i) != avoid && copies.is_none_or(|d| !d.unresolved.contains(&i))
    };
    // 蓄水池抽样只保留 30 个候选。抽样不保证输出顺序随机，小曲库也要洗牌。
    let candidates = (0..c.tracks.len())
        .filter(available)
        .filter(|i| !recent.contains(i));
    let mut fresh = fastrand::choose_multiple(candidates, 30);
    fastrand::shuffle(&mut fresh);
    if fresh.len() < 30 {
        let mut rest =
            fastrand::choose_multiple(recent.into_iter().filter(available), 30 - fresh.len());
        fastrand::shuffle(&mut rest);
        fresh.extend(rest);
    }
    if fresh.is_empty()
        && let Some(i) = current.filter(|i| copies.is_none_or(|d| !d.unresolved.contains(i)))
    {
        fresh.push(i);
    }
    fresh
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lazer::music::Track;
    use std::sync::Arc;

    fn library(size: usize) -> Collection {
        let tracks = (0..size)
            .map(|i| {
                let mut t = Track::default();
                t.sid = (i + 1) as u32;
                t.artist = if i % 3 == 0 { "A" } else { "B" }.into();
                t.title = format!("Song {i}");
                t.added = i as i64;
                t
            })
            .collect();
        Collection::new(Default::default(), tracks)
    }
    #[test]
    fn collapse_is_reversible_and_missing_audio_becomes_its_own_song() {
        let c = library(6);
        let mut data = PlayerData::default();
        data.toggle_like(c.key(0));
        let mut d = Copies::build(vec![Some(1), Some(1), None, Some(3), Some(3), None]);
        d.refresh(&c, &data);
        assert_eq!((d.groups.len(), d.extra(), d.unresolved.len()), (2, 2, 2));
        assert_eq!(
            [d.primary(1), d.primary(2), d.primary(3), d.primary(5)],
            [0, 2, 4, 5]
        );
        d.choose(1, &c, &mut data);
        let saved = serde_json::to_vec(&data).unwrap();
        let mut restored: PlayerData = serde_json::from_slice(&saved).unwrap();
        d.refresh(&c, &restored);
        assert_eq!(d.primary(0), 1);
        d.choose(0, &c, &mut restored);
        assert_eq!(restored.preferred.len(), 1);
        assert_eq!(restored.liked, data.liked);
        let mut songs = roam(&c, &data, Some(&d), None);
        songs.sort_unstable();
        assert_eq!(songs, [0, 4]);
    }
    #[test]
    fn automatic_lists_and_totals_use_listens_instead_of_game_scores() {
        let c = library(5);
        let mut data = PlayerData::default();
        data.record(c.key(0), true, 5000);
        data.record(c.key(0), true, 2500);
        data.record(c.key(1), true, 12000);
        Arc::make_mut(&mut data.history)
            .get_mut(&c.key(0))
            .unwrap()
            .last = 1;
        data.toggle_like(c.key(0));
        assert_eq!(Mix::Artists.rows(&data, &c), [3]);
        assert_eq!(Mix::Most.rows(&data, &c), [0, 1]);
        assert_eq!(Mix::Longest.rows(&data, &c), [1, 0]);
        assert_eq!(Mix::Unheard.rows(&data, &c), [4, 3, 2]);
        assert_eq!(Mix::Rediscover.rows(&data, &c), [0]);
        let stats = data.stats(&c);
        assert_eq!(
            (stats.totals.starts, stats.totals.millis, stats.available),
            (3, 19500, 2)
        );
        assert_eq!(stats.artists[0].0, "B");
    }
    #[test]
    fn daily_history_has_zero_filled_gaps_and_a_fixed_retention_limit() {
        let mut data = PlayerData::default();
        let today = NaiveDate::from_ymd_opt(2026, 12, 30).unwrap();
        for i in 7..200 {
            data.record_day(today - Days::new(i), true, 12);
        }
        data.record_day(today - Days::new(1), true, 5000);
        data.record_day(today, false, 9000);
        let saved: PlayerData =
            serde_json::from_slice(&serde_json::to_vec(&data).unwrap()).unwrap();
        let week = saved.week(today);
        assert_eq!(week.map(|d| d.millis), [0, 0, 0, 0, 0, 5000, 9000]);
        assert_eq!(week[5].starts, 1);
        assert_eq!(week[6].starts, 0);
        assert_eq!(saved.daily.len(), 90);
    }
    #[test]
    fn large_roam_and_artist_chart_only_keep_the_displayed_results() {
        let mut c = library(10_000);
        let mut data = PlayerData::default();
        for i in 0..10_000 {
            Arc::make_mut(&mut c.tracks)[i].artist = format!("Artist {i:05}");
            data.record(c.key(i), true, i as u64 / 2);
        }
        let stats = data.stats(&c);
        assert_eq!(stats.available, 10_000);
        let names = stats
            .artists
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>();
        assert_eq!(
            names,
            [
                "Artist 09998",
                "Artist 09999",
                "Artist 09996",
                "Artist 09997",
                "Artist 09994"
            ]
        );
        for data in [&data, &PlayerData::default()] {
            let rows = roam(&c, data, None, Some(0));
            assert_eq!(rows.len(), 30);
            assert!(rows.capacity() <= 30);
            assert!(!rows.contains(&0));
            assert_eq!(rows.iter().collect::<HashSet<_>>().len(), 30);
        }
    }

    #[test]
    fn roam_avoids_current_copies_and_recent_songs_even_in_small_libraries() {
        let c = library(68);
        let mut data = PlayerData::default();
        data.record(c.key(2), true, 8000);
        let mut d = Copies::build((0..68).map(|n| Some(n / 2)).collect());
        d.refresh(&c, &data);
        for _ in 0..10 {
            let rows = roam(&c, &data, Some(&d), Some(0));
            assert_eq!(rows.len(), 30);
            assert_eq!(rows.iter().map(|i| i / 2).collect::<HashSet<_>>().len(), 30);
            assert!(rows.iter().all(|&i| i >= 4));
        }
        assert_eq!(roam(&library(1), &data, None, Some(0)), [0]);
        assert!(roam(&library(0), &data, None, None).is_empty());
    }
}
