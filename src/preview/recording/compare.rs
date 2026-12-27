//! 双局共享同一条谱面时间轴。副局只持有操作帧与重演结果，不创建播放器或媒体资源。
use super::{
    from_archive,
    judgement::{self, Grade, Judgements, Part},
    layout, matches_chart,
    pp::{PpTimeline, TimelineCache},
    reconstruct, score, stack,
};
use crate::{
    lazer::replays::alternatives::same_play,
    preview::{Chart, Resources},
    replay::Replay,
};
use anyhow::{Context, Result, ensure};
use rosu_map::Beatmap;
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

const MAX_OBJECTS: usize = 120_000;
const MAX_EVENTS: usize = 250_000;
const BINS: usize = 1200;

pub struct Primary<'a> {
    pub source: &'a Resources,
    pub replay: &'a Replay,
    pub judgements: &'a Judgements,
    pub duration: f32,
    pub pp: &'a TimelineCache,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Difference {
    /// 两局都已结算这个节点的最早谱面时刻。
    pub ms: f32,
    pub object: usize,
    pub part: Part,
    pub primary: Grade,
    pub secondary: Grade,
}

pub struct Companion {
    pub data: Arc<Replay>,
    pub judgements: Arc<Judgements>,
    pub score: score::ScoreTimeline,
    pub mods_label: String,
    pub primary_pp: Arc<PpTimeline>,
    pub pp: PpTimeline,
    /// 副局光标映射到主局画布时的相对水平、垂直反射。
    pub relative_flip: (bool, bool),
    pub differences: Vec<Difference>,
    pub markers: Arc<[f32]>,
    /// 主局实际时间内差异最集中的 10 秒，保留谱面时间起止点和差异数。
    pub highlight: Option<(f32, f32, usize)>,
}

fn check(cancel: &AtomicBool) -> Result<()> {
    ensure!(!cancel.load(Ordering::Relaxed), "已取消对比");
    Ok(())
}

pub(super) fn read_chart(source: &Resources, hash: &str, cancel: &AtomicBool) -> Result<Vec<u8>> {
    check(cancel)?;
    let mut reader = source.open().context("无法读取当前回放的谱面")?;
    match source {
        Resources::Library(_) => {
            let raw = reader.read(&format!("{hash}.osu"), 16 * 1024 * 1024, cancel)?;
            ensure!(
                matches_chart(&raw, hash),
                "当前谱面文件已变化，请重新打开回放"
            );
            Ok(raw)
        }
        Resources::Archive(_) => from_archive(&mut reader, hash, cancel),
    }
}

pub(super) struct Guest {
    pub replay: Replay,
    pub score: score::ScoreTimeline,
    pub judgements: Judgements,
    pub label: String,
    pub flip: (bool, bool),
}

fn guest_chart(
    count: usize,
    replay: &Replay,
    raw: &[u8],
    cancel: &AtomicBool,
) -> Result<(Beatmap, Chart, super::Layout, score::Base)> {
    let mut map = crate::beatmap::decode::<Beatmap>(raw, cancel)?;
    ensure!(
        map.mode as u8 == 0 && map.hit_objects.len() == count,
        "谱面模式或物件数量不一致"
    );
    let base = score::Base::new(&map);
    let secondary = layout(&replay.mods, &mut map);
    let mut chart = Chart::new(&mut map, Some(replay.last_ms), cancel)?;
    stack::apply(
        &mut chart,
        &secondary,
        map.format_version,
        map.stack_leniency,
        cancel,
    )?;
    Ok((map, chart, secondary, base))
}

impl super::Recording {
    /// 只在导出工作线程重建 AS，对照录像排队期间无需常驻按键、判定和变速节点。
    pub(crate) fn restore_guest_clock(&self, data: &mut Replay, cancel: &AtomicBool) -> Result<()> {
        check(cancel)?;
        let notes = &self.media.chart.notes;
        ensure!(!notes.is_empty(), "当前回放不支持对照导出");
        if !data.mods.iter().any(|m| m["acronym"] == "AS") {
            data.configure_ramp(notes[0].start, notes.last().unwrap().latest_end);
            return Ok(());
        }
        let raw = read_chart(&self.media.archive, &data.beatmap_md5, cancel)?;
        let (map, chart, secondary, _) = guest_chart(notes.len(), data, &raw, cancel)?;
        drop(raw);
        super::restore_clock(&map, &chart, secondary.mods, data, cancel)
    }
}

/// 逐局释放原始谱面和轨迹采样，双局对比与多人观赏共用同一条判定路径。
pub(super) fn reconstruct_guest(
    primary: &Primary<'_>,
    mut replay: Replay,
    raw: &[u8],
    exe: Option<&Path>,
    cancel: &AtomicBool,
) -> Result<Guest> {
    let (map, chart, secondary, base) =
        guest_chart(primary.judgements.objects.len(), &replay, raw, cancel)?;
    // .osr 光标已经是各自玩家所见的坐标。只抵消两边不同的轴，
    // HR 与纵向 MR 叠加恰好抵消。叠打偏移仍由各自的物件判定独立处理。
    let first = layout(&primary.replay.mods, &mut Beatmap::default());
    let relative_flip = (
        first.mods.mirror ^ secondary.mods.mirror,
        first.mods.hard ^ first.vertical ^ secondary.mods.hard ^ secondary.vertical,
    );
    let (score, judgements) = reconstruct(
        &map,
        &chart,
        secondary.mods,
        &mut replay,
        base,
        exe.map(|exe| (raw, exe)),
        cancel,
    )?;
    // 不与后面的渐进难度解析器同时保留原始物件、滑条曲线和画布采样。
    drop(chart);
    drop(map);
    check(cancel)?;
    Ok(Guest {
        replay,
        score,
        judgements,
        label: secondary.label,
        flip: relative_flip,
    })
}

impl Companion {
    pub fn load(
        primary: Primary<'_>,
        secondary_bytes: &[u8],
        exe: Option<&Path>,
        cancel: &AtomicBool,
    ) -> Result<Self> {
        check(cancel)?;
        ensure!(
            primary.duration.is_finite() && primary.duration > 0.,
            "当前回放时长无效"
        );
        ensure!(
            primary.judgements.objects.len() <= MAX_OBJECTS
                && primary.judgements.events.len() <= MAX_EVENTS,
            "当前谱面过大，暂不支持双局对比"
        );
        let replay = Replay::parse_with_cancel(secondary_bytes, cancel)?;
        ensure!(
            replay
                .beatmap_md5
                .eq_ignore_ascii_case(&primary.replay.beatmap_md5),
            "请选择同一难度、同一版本谱面的回放"
        );
        ensure!(
            !same_play(primary.replay, &replay),
            "当前已在播放这局，请选择另一局回放"
        );
        ensure!(
            replay.last_ms.is_finite() && replay.last_ms > 0.,
            "对比回放缺少有效的播放时段"
        );
        ensure!(
            primary.replay.frame_count() + replay.frame_count() <= 1_000_000,
            "两局回放的操作帧过多，暂不支持对比"
        );
        let raw = read_chart(primary.source, &replay.beatmap_md5, cancel)?;
        check(cancel)?;
        let Guest {
            replay,
            score,
            judgements,
            label,
            flip: relative_flip,
        } = reconstruct_guest(&primary, replay, &raw, exe, cancel)?;
        let end = primary
            .duration
            .min(judgement::scoring_end(primary.replay))
            .min(judgement::scoring_end(&replay));
        ensure!(end > 0., "这两局没有可对比的播放区间");
        let differences = compare(primary.judgements, &judgements, end, cancel)?;
        let highlight = densest(primary.replay, &differences, end, cancel)?;
        let markers = markers(&differences, primary.duration);
        let primary_pp = primary.pp.resolve(cancel, || {
            PpTimeline::build(&raw, primary.replay, primary.judgements, cancel)
        })?;
        let pp = PpTimeline::build(&raw, &replay, &judgements, cancel)?;
        check(cancel)?;
        Ok(Self {
            data: Arc::new(replay),
            judgements: Arc::new(judgements),
            score,
            mods_label: label,
            primary_pp,
            pp,
            relative_flip,
            differences,
            markers,
            highlight,
        })
    }

    pub fn adjacent(&self, ms: f32, selected: Option<usize>, forward: bool) -> Option<usize> {
        let list = &self.differences;
        // 同一毫秒可能有多个不同判定，用已选序号逐个检查，不能直接跳过整组。
        if let Some(i) = selected
            && list.get(i).is_some_and(|d| d.ms == ms)
        {
            return if forward {
                (i + 1 < list.len()).then_some(i + 1)
            } else {
                i.checked_sub(1)
            };
        }
        if forward {
            let i = list.partition_point(|d| d.ms <= ms);
            (i < list.len()).then_some(i)
        } else {
            list.partition_point(|d| d.ms < ms).checked_sub(1)
        }
    }

    pub fn nearest(&self, ms: f32, radius: f32) -> Option<usize> {
        let list = &self.differences;
        let i = list.partition_point(|d| d.ms < ms);
        let distance = |idx: usize| (list[idx].ms - ms).abs();
        (i.saturating_sub(1)..(i + 1).min(list.len()))
            .min_by(|&a, &b| distance(a).total_cmp(&distance(b)))
            .filter(|&idx| distance(idx) <= radius)
    }
}

fn equivalent(part: Part, a: Grade, b: Grade) -> bool {
    let nested = |g| matches!(g, Grade::Hit | Grade::Drop);
    if part == Part::Head && nested(a) != nested(b) {
        // CL 只给滑条头命中或漏击，普通 lazer 还会给 300/100/50。
        // 不把计分规则造成的粒度差异当成玩家失误。
        let missed = |g| matches!(g, Grade::Miss | Grade::Drop);
        return missed(a) == missed(b);
    }
    a == b
}

/// 同一物件的节点按叠打后的时间顺序串成链。滑条多个 Tick 的 node 都是 0，
/// 不能仅按 (object, node) 建字典。跨物件时两局可能换序，整条事件流也不能直接 zip。
fn compare(
    a: &Judgements,
    b: &Judgements,
    end: f32,
    cancel: &AtomicBool,
) -> Result<Vec<Difference>> {
    ensure!(
        a.objects.len() == b.objects.len() && b.events.len() <= MAX_EVENTS,
        "对比回放判定数量异常"
    );
    // 只在加载阶段使用紧凑下标。两张临时表合计最多约 1.42 MiB。
    let mut heads = vec![u32::MAX; b.objects.len()];
    let mut next = vec![u32::MAX; b.events.len()];
    for (i, event) in b.events.iter().enumerate().rev() {
        if i.is_multiple_of(1024) {
            check(cancel)?
        }
        next[i] = std::mem::replace(&mut heads[event.object], i as u32);
    }
    let mut differences = Vec::new();
    for (i, first) in a.events.iter().enumerate() {
        if i.is_multiple_of(1024) {
            check(cancel)?
        }
        if first.ms > end {
            break;
        }
        let head = &mut heads[first.object];
        let Some(other) = b.events.get(*head as usize) else {
            continue;
        };
        if other.part != first.part || other.ms > end {
            // 仅比较两侧实际发生的同类判定。失败后未玩的节点和单侧 CL 总判定都跳过。
            continue;
        }
        *head = next[*head as usize];
        if !equivalent(first.part, first.result, other.result) {
            differences.push(Difference {
                ms: first.ms.max(other.ms).max(0.),
                object: first.object,
                part: first.part,
                primary: first.result,
                secondary: other.result,
            });
        }
    }
    drop(heads);
    drop(next);
    check(cancel)?;
    differences.sort_by(|a, b| a.ms.total_cmp(&b.ms));
    differences.shrink_to_fit();
    Ok(differences)
}

fn markers(differences: &[Difference], duration: f32) -> Arc<[f32]> {
    let mut last = None;
    differences
        .iter()
        .filter_map(|d| {
            let fraction = (d.ms / duration).clamp(0., 1.);
            let bucket = ((fraction * BINS as f32) as usize).min(BINS - 1);
            (last.replace(bucket) != Some(bucket)).then_some(fraction)
        })
        .collect()
}

/// 每个差异只进出窗口一次。使用主局原始倍率换算实际秒数，观看倍速不影响结果。
fn densest(
    replay: &Replay,
    list: &[Difference],
    end: f32,
    cancel: &AtomicBool,
) -> Result<Option<(f32, f32, usize)>> {
    if list.is_empty() {
        return Ok(None);
    }
    let real = |i: usize| replay.real_time(f64::from(list[i].ms));
    let origin = replay.real_time(0.);
    let finish = replay.real_time(f64::from(end));
    let span = 10_000f64.min(finish - origin);
    let (mut left, mut best, mut count) = (0, 0, 0);
    for right in 0..list.len() {
        if right.is_multiple_of(1024) {
            check(cancel)?
        }
        let at = real(right);
        while left < right && at - real(left) > span {
            left += 1;
        }
        if right + 1 - left > count {
            best = left;
            count = right + 1 - left;
        }
    }
    let last = best + count - 1;
    let start = ((real(best) + real(last) - span) * 0.5).clamp(origin, (finish - span).max(origin));
    let map_start = (replay.map_time(start) as f32).min(list[best].ms).max(0.);
    let map_end = (replay.map_time(start + span) as f32)
        .max(list[last].ms)
        .min(end);
    Ok(Some((map_start, map_end, count)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        lazer::Location,
        preview::{
            Point2,
            recording::{Recording, fixture, judgement::Event},
        },
        replay::{test_modded_osr, test_osr},
    };
    use md5::{Digest, Md5};
    use std::{collections::HashMap, fs};

    fn event(object: usize, ms: f32, part: Part, result: Grade) -> Event {
        Event {
            object,
            ms,
            part,
            result,
            frame: 0,
            sound: false,
            legacy_end_value: false,
            offset_ms: None,
            pos: Point2(0., 0.),
            node: 0,
        }
    }

    fn differences(ms: f32) -> Difference {
        Difference {
            ms,
            object: 0,
            part: Part::Circle,
            primary: Grade::Great,
            secondary: Grade::Miss,
        }
    }

    #[test]
    fn same_version_is_required_and_archive_reuses_existing_pp() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("test.osz");
        let cancel = AtomicBool::new(false);
        let bytes = fixture(&path);
        let main = Recording::load(&bytes, Location::default(), Some(&path), &cancel)?;
        let hash = &main.track.data.beatmap_md5;
        let saved = main
            .track
            .pp_cache
            .resolve(&cancel, || Ok(PpTimeline::default()))?;
        let source = || Primary {
            source: &main.media.archive,
            replay: &main.track.data,
            judgements: &main.track.judgements,
            duration: main.media.chart.duration,
            pp: &main.track.pp_cache,
        };
        assert!(Companion::load(source(), &bytes, None, &cancel).is_err());
        assert!(Companion::load(source(), &test_osr(&"f".repeat(32)), None, &cancel).is_err());
        let other = test_modded_osr(hash, r#"{"mods":[{"acronym":"DT"},{"acronym":"HD"}]}"#);
        let pair = Companion::load(source(), &other, None, &cancel)?;
        assert!(pair.primary_pp.peak().is_none());
        assert!(Arc::ptr_eq(&saved, &pair.primary_pp));
        assert!(pair.pp.peak().is_some());
        assert_eq!(pair.data.clock_rate, 1.5);
        assert_eq!(pair.mods_label, "DT HD");
        assert_eq!(pair.relative_flip, (false, false));
        let standalone = Recording::load(&other, Location::default(), Some(&path), &cancel)?;
        assert_eq!(pair.judgements.events, standalone.track.judgements.events);
        for ms in [4250., 850., 2000., 5000.] {
            assert_eq!(pair.score.at(ms), standalone.track.score.at(ms));
            assert_eq!(pair.data.cursor(ms), standalone.track.data.cursor(ms));
        }
        cancel.store(true, Ordering::Relaxed);
        assert!(Companion::load(source(), &other, None, &cancel).is_err());
        Ok(())
    }

    #[test]
    fn queued_ghost_uses_the_same_trail_clock_as_live_comparison() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("test.osz");
        let cancel = AtomicBool::new(false);
        let main = Recording::load(&fixture(&path), Location::default(), Some(&path), &cancel)?;
        for acronym in ["AS", "WU", "WD", "DT"] {
            let bytes = test_modded_osr(
                &main.track.data.beatmap_md5,
                &format!(r#"{{"mods":[{{"acronym":"{acronym}"}}]}}"#),
            );
            let live = Recording::load(&bytes, Location::default(), Some(&path), &cancel)?;
            let mut queued = Replay::parse(&bytes)?;
            main.restore_guest_clock(&mut queued, &cancel)?;
            if acronym == "AS" {
                assert_ne!(queued.rate_at(4100.), queued.clock_rate);
            }
            for ms in [4300., 885., 2860., 5000.] {
                for offset in [-72., -4., 0.] {
                    assert_eq!(
                        queued.advance(ms, offset),
                        live.track.data.advance(ms, offset)
                    );
                }
            }
            assert!(
                main.restore_guest_clock(&mut queued, &AtomicBool::new(true))
                    .is_err()
            );
        }
        Ok(())
    }

    #[test]
    fn relative_axes_only_and_changed_local_file_is_rejected() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("chart");
        let raw=b"osu file format v14\n[Difficulty]\nCircleSize:4\nOverallDifficulty:5\n[TimingPoints]\n0,500,4,2,1,75,1,0\n[HitObjects]\n100,50,500,1,0\n180,120,800,1,0\n240,180,1200,1,0\n";
        fs::write(&path, raw)?;
        let hash = format!("{:x}", Md5::digest(raw));
        let files = Resources::Library(Arc::new(HashMap::from([(
            format!("{hash}.osu"),
            path.clone(),
        )])));
        let replay = Replay::parse(&test_osr(&hash))?;
        let cancel = AtomicBool::new(false);
        let mut map = Beatmap::from_bytes(raw)?;
        let chart = Chart::new(&mut map, Some(replay.last_ms), &cancel)?;
        let j = Judgements::build(&map, &chart, Default::default(), &replay, &cancel)?;
        let cache = TimelineCache::default();
        let main = || Primary {
            source: &files,
            replay: &replay,
            judgements: &j,
            duration: replay.last_ms,
            pp: &cache,
        };
        let other = test_modded_osr(
            &hash,
            r#"{"mods":[{"acronym":"HR"},{"acronym":"MR","settings":{"reflection":"both"}}]}"#,
        );
        let mut pair = Companion::load(main(), &other, None, &cancel)?;
        assert_eq!(pair.relative_flip, (true, false));
        assert_eq!(pair.data.cursor(500.), (100., 50.));
        assert!(pair.primary_pp.peak().is_some());
        let again = Companion::load(main(), &other, None, &cancel)?;
        assert!(Arc::ptr_eq(&pair.primary_pp, &again.primary_pp));
        drop(again);
        assert!(!pair.differences.is_empty() && !pair.markers.is_empty());
        assert_eq!(
            pair.highlight,
            Some((0., replay.last_ms, pair.differences.len()))
        );
        pair.differences = [500., 500., 750.].map(differences).into();
        assert_eq!(pair.adjacent(500., Some(0), true), Some(1));
        assert_eq!(pair.adjacent(500., Some(1), false), Some(0));
        assert_eq!(pair.adjacent(500., None, true), Some(2));
        assert_eq!(pair.adjacent(750., Some(2), true), None);
        assert_eq!(pair.nearest(739., 12.), Some(2));
        assert_eq!(pair.nearest(739., 10.), None);
        fs::write(&path, b"changed")?;
        assert!(Companion::load(main(), &other, None, &cancel).is_err());
        Ok(())
    }

    #[test]
    fn align_per_object_and_per_tick_even_at_same_time_without_faking_missing_events() -> Result<()>
    {
        let mut a = Judgements::default();
        let mut b = Judgements::default();
        a.objects = vec![None; 3];
        b.objects = vec![None; 3];
        a.events = vec![
            event(0, 100., Part::Head, Grade::Great),
            event(0, 110., Part::Tick, Grade::Hit),
            event(1, 115., Part::Circle, Grade::Ok),
            event(0, 120., Part::Tick, Grade::Drop),
            event(0, 135., Part::Repeat(1), Grade::Hit),
            event(0, 170., Part::Tail, Grade::Drop),
            event(2, 220., Part::Spinner, Grade::Miss),
        ];
        b.events = vec![
            event(1, 90., Part::Circle, Grade::Great),
            event(0, 105., Part::Head, Grade::Hit),
            event(0, 130., Part::Tick, Grade::Drop),
            event(0, 130., Part::Tick, Grade::Hit),
            event(0, 146., Part::Repeat(1), Grade::Drop),
            event(0, 200., Part::Tail, Grade::Hit),
            event(0, 201., Part::Slider, Grade::Ok),
        ];
        let cancel = AtomicBool::new(false);
        let rows = compare(&a, &b, 180., &cancel)?;
        assert_eq!(
            rows.iter().map(|d| d.ms).collect::<Vec<_>>(),
            [115., 130., 130., 146.]
        );
        assert_eq!((rows[0].object, rows[0].part), (1, Part::Circle));
        assert_eq!(
            (rows[1].primary, rows[1].secondary),
            (Grade::Hit, Grade::Drop)
        );
        assert_eq!(
            (rows[2].primary, rows[2].secondary),
            (Grade::Drop, Grade::Hit)
        );
        assert_eq!(markers(&rows, 500.).len(), 3);
        let reverse = compare(&b, &a, 400., &cancel)?;
        assert_eq!(reverse.len(), 5);
        assert_eq!(reverse.last().unwrap().part, Part::Tail);
        assert!(equivalent(Part::Head, Grade::Miss, Grade::Drop));
        assert!(!equivalent(Part::Head, Grade::Ok, Grade::Great));
        Ok(())
    }

    #[test]
    fn highlight_uses_original_real_time_and_markers_are_bounded() -> Result<()> {
        let mut r = Replay::parse(&test_modded_osr(
            &"a".repeat(32),
            r#"{"mods":[{"acronym":"WU"}]}"#,
        ))?;
        r.configure_ramp(0., 60_000.);
        let cancel = AtomicBool::new(false);
        let list =
            [1000., 11_001., 21_000., 24_750., 30_400., 59_000.].map(|t| differences(r.map_ms(t)));
        let (start, end, n) = densest(&r, &list, r.map_ms(65_000.), &cancel)?.unwrap();
        assert_eq!(n, 3);
        assert!(start <= list[2].ms && end >= list[4].ms && end - start > 10_000.);
        assert!((r.real_ms(end) - r.real_ms(start) - 10_000.).abs() < 0.01);
        assert_eq!(densest(&r, &[], 1200., &cancel)?, None);
        let crowded: Vec<_> = (0..=60_000).map(|ms| differences(ms as f32)).collect();
        assert_eq!(markers(&crowded, 60_000.).len(), BINS);
        cancel.store(true, Ordering::Relaxed);
        assert!(densest(&r, &list, r.last_ms, &cancel).is_err());
        Ok(())
    }
}
