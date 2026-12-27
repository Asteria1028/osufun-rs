//! 仅分析玩家选中的 osu! 原谱。先用本地索引筛选，再逐个验证少量候选的实际配置。
//! 这些是按物件间距和节奏归类的练习提示，不参与星数、PP 或成绩判定。
use super::{Store, check_cancel};
use crate::lazer::realm::read_stored;
use anyhow::{Context, Result, ensure};
use rosu_pp::{Beatmap, model::hit_object::HitObjectKind};
use rusqlite::{OptionalExtension, params};
use std::sync::atomic::AtomicBool;

const SHORTLIST: usize = 6;
const MAX_CHART: usize = 4 * 1024 * 1024;
const MAX_CANDIDATE: usize = 1024 * 1024;
const MAX_OBJECTS: usize = 60_000;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    Jump,
    Stream,
    Burst,
    Tech,
}

impl Kind {
    pub const ALL: [Self; 4] = [Self::Jump, Self::Stream, Self::Burst, Self::Tech];
}

#[derive(Default, Clone, Copy, Debug)]
pub struct Segment {
    pub start: f64,
    pub end: f64,
    pub notes: usize,
    pub distance: f32,
    pub turns: usize,
    pub changes: usize,
    pub reverses: usize,
}

impl Segment {
    pub fn kps(self) -> f32 {
        self.notes.saturating_sub(1) as f32 * 1000. / (self.end - self.start).max(1.) as f32
    }

    fn push(&mut self, start: f64, end: f64, distance: f32) {
        if self.notes == 0 {
            self.start = start;
            self.notes = 1;
        }
        self.notes += 1;
        self.end = end;
        self.distance += distance;
    }

    fn cues(self) -> usize {
        self.changes + self.turns + self.reverses
    }
}

#[derive(Default, Debug)]
pub struct Pattern {
    pub count: usize,
    pub best: Option<Segment>,
    notes: usize,
}

#[derive(Default, Debug)]
pub struct Chart {
    pub sections: [Pattern; 4],
    pub jump_distance: f32,
    pub close_distance: f32,
    pub end: f64,
    pub heads: usize,
}

impl Chart {
    fn record(&mut self, kind: Kind, run: Segment) {
        let section = &mut self.sections[kind as usize];
        section.count += 1;
        section.notes += run.notes;
        let weight = |s: Segment| {
            let main = match kind {
                Kind::Tech => s.cues(),
                _ => s.notes,
            };
            (main, (s.kps() * 100.) as usize)
        };
        if section.best.is_none_or(|prev| weight(run) > weight(prev)) {
            section.best = Some(run);
        }
    }

    fn finish_jumps(&mut self, run: &mut Segment) {
        let run = std::mem::take(run);
        if run.notes >= 3 {
            self.record(Kind::Jump, run);
        }
    }

    fn finish_taps(&mut self, run: &mut Segment) {
        let run = std::mem::take(run);
        match run.notes {
            0..=2 => {}
            3..=7 => self.record(Kind::Burst, run),
            _ => self.record(Kind::Stream, run),
        }
    }

    fn finish_tech(&mut self, run: &mut Segment) {
        let run = std::mem::take(run);
        // 单一的反复横跳、折返或变拍不足以单独判为技术段。
        let kinds = [run.turns, run.changes, run.reverses]
            .into_iter()
            .filter(|n| *n > 0)
            .count();
        if run.notes >= 4 && run.cues() >= 3 && kinds >= 2 {
            self.record(Kind::Tech, run);
        }
    }

    fn focus(&self) -> Option<Kind> {
        Kind::ALL
            .into_iter()
            .filter(|k| self.sections[*k as usize].count > 0)
            .max_by_key(|k| self.sections[*k as usize].notes)
    }
}

#[derive(Debug)]
pub struct Map {
    pub key: i64,
    hash: String,
    pub title: String,
    pub artist: String,
    pub version: String,
    pub stars: f64,
    pub bpm: f64,
    pub attempts: u32,
    pub passed: bool,
    pub full: bool,
}

#[derive(Debug)]
pub struct Last {
    pub misses: Option<u32>,
    pub drops: Option<u32>,
    pub mods: String,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Goal {
    Warmup,
    Focus,
    Challenge,
}

#[derive(Debug)]
pub struct Pick {
    pub map: Map,
    pub goal: Goal,
    pub kind: Kind,
    pub segment: Segment,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Adjustment {
    Unpassed,
    Misses,
    Speed,
}

#[derive(Debug)]
pub struct Skills {
    pub map: Map,
    pub chart: Chart,
    pub latest: Option<Last>,
    pub peak: Option<f32>,
    pub focus: Option<Kind>,
    pub adjustment: Option<Adjustment>,
    pub verified: usize,
    pub picks: Vec<Pick>,
}

// 整批候选的大小、时序行和物件限额比单局更小，滑条展开量由通用解析器检查。
fn inspect(raw: &[u8], cancel: &AtomicBool) -> Result<Chart> {
    check_cancel(cancel)?;
    ensure!(
        !raw.is_empty() && raw.len() <= MAX_CHART && !raw.contains(&0),
        "谱面大小或编码不支持配置分析"
    );
    let mut objects = false;
    let mut object_count = 0;
    let mut timing = false;
    let mut points = 0;
    for (i, line) in raw.split(|c| *c == b'\n').enumerate() {
        if i % 512 == 0 {
            check_cancel(cancel)?;
        }
        ensure!(
            i <= 100_000 && line.len() <= 64 * 1024,
            "谱面过大，无法分析"
        );
        let line = line.trim_ascii();
        if line.starts_with(b"[") {
            objects = line.starts_with(b"[HitObjects]");
            timing = line.starts_with(b"[TimingPoints]");
            continue;
        }
        if line.is_empty() || line.starts_with(b"//") {
            continue;
        }
        if timing {
            points += 1;
            ensure!(points <= 20_000, "时间点过多，无法分析");
        }
        if !objects {
            continue;
        }
        object_count += 1;
        ensure!(object_count <= MAX_OBJECTS, "物件过多，无法分析");
    }
    let map = crate::beatmap::decode::<Beatmap>(raw, cancel)?;
    check_cancel(cancel)?;
    ensure!(map.mode as u8 == 0, "仅支持 osu! 标准模式原谱");
    ensure!(
        (1..=MAX_OBJECTS).contains(&map.hit_objects.len()),
        "物件数量异常，无法分析"
    );
    let diameter = (54.4 - 4.48 * map.cs.clamp(0., 10.)) * 2.;
    let mut chart = Chart {
        jump_distance: (diameter * 2.2).max(116.),
        close_distance: (diameter * 1.55).clamp(72., 130.),
        ..Default::default()
    };
    let (mut jumps, mut taps, mut tech) =
        (Segment::default(), Segment::default(), Segment::default());
    let mut direction: Option<(f32, f32, f32, f64)> = None;
    for (i, obj) in map.hit_objects.iter().enumerate() {
        if i % 256 == 0 {
            check_cancel(cancel)?;
        }
        let time = obj.start_time;
        ensure!(
            time.is_finite() && obj.pos.x.is_finite() && obj.pos.y.is_finite(),
            "物件坐标或时间无效"
        );
        chart.end = chart.end.max(time);
        if obj.is_circle() || obj.is_slider() {
            chart.heads += 1;
        }
        let Some(prev) = i.checked_sub(1).map(|j| &map.hit_objects[j]) else {
            continue;
        };
        let dt = time - prev.start_time;
        // 跳转距离只计圆圈到下个圆圈或滑条头。滑条结束位置与起点并不等价。
        let head = obj.is_circle() || obj.is_slider();
        let valid = prev.is_circle() && head;
        let dx = obj.pos.x - prev.pos.x;
        let dy = obj.pos.y - prev.pos.y;
        let distance = dx.hypot(dy);
        if valid && (65.0..=350.).contains(&dt) && distance >= chart.jump_distance {
            jumps.push(prev.start_time, time, distance);
        } else {
            chart.finish_jumps(&mut jumps);
        }
        if valid && (40.0..=150.).contains(&dt) && distance <= chart.close_distance {
            if taps.notes > 1 {
                let mean = (taps.end - taps.start) / (taps.notes - 1) as f64;
                if (dt - mean).abs() > (mean * 0.15).max(8.) {
                    chart.finish_taps(&mut taps);
                }
            }
            taps.push(prev.start_time, time, distance);
        } else {
            chart.finish_taps(&mut taps);
        }

        // 最长 8 个连续起点形成一个技术段。跨滑条和休息段重置移动向量，
        // 避免把滑条时长当成变拍，或把前一组的朝向带到下一组。
        if !head || !(prev.is_circle() || prev.is_slider()) || !(40.0..=550.).contains(&dt) {
            chart.finish_tech(&mut tech);
            direction = None;
            continue;
        }
        tech.push(prev.start_time, time, 0.);
        let current = (valid && dt <= 350.).then_some((dx, dy, distance, dt));
        if let (Some((x, y, d, t)), Some(_)) = (direction, current) {
            tech.changes += usize::from(dt.max(t) >= 1.55 * dt.min(t));
            tech.turns += usize::from(
                d.min(distance) >= 0.9 * diameter && dx * x + dy * y <= -0.42 * d * distance,
            );
        }
        if let HitObjectKind::Slider(slider) = &obj.kind
            && slider.repeats > 0
            && slider
                .expected_dist
                .is_some_and(|d| d >= f64::from(diameter))
        {
            tech.reverses += 1;
        }
        direction = current;
        if tech.notes >= 8 {
            chart.finish_tech(&mut tech);
            direction = None;
        }
    }
    chart.finish_jumps(&mut jumps);
    chart.finish_taps(&mut taps);
    chart.finish_tech(&mut tech);
    ensure!(chart.heads > 0, "原谱没有可分析的圆圈或滑条头");
    check_cancel(cancel)?;
    Ok(chart)
}

impl Store {
    fn skill_map(&self, key: i64) -> Result<Map> {
        self.db
            .query_row(
                "SELECT m.hash,m.title,m.artist,m.version,m.stars,m.bpm,
               COALESCE(a.attempts,0),COALESCE(a.passed,0),COALESCE(a.full,0)
             FROM maps m LEFT JOIN summary a ON a.hash=m.hash WHERE m.mode=0 AND m.key=?1",
                [key],
                |row| {
                    Ok(Map {
                        key,
                        hash: row.get(0)?,
                        title: row.get(1)?,
                        artist: row.get(2)?,
                        version: row.get(3)?,
                        stars: row.get(4)?,
                        bpm: row.get(5)?,
                        attempts: row.get(6)?,
                        passed: row.get(7)?,
                        full: row.get(8)?,
                    })
                },
            )
            .optional()?
            .context("本机没有对应的 osu! 标准模式难度，请刷新练习室")
    }

    pub fn skills(&self, key: i64, peak_kps: Option<f32>, cancel: &AtomicBool) -> Result<Skills> {
        check_cancel(cancel)?;
        ensure!(
            self.scope.as_ref().is_some_and(|(_, mode)| *mode == 0),
            "请选择 osu! 标准模式"
        );
        let map = self.skill_map(key)?;
        let chart = inspect(
            &read_stored(&self.root, &map.hash, "谱面", MAX_CHART, cancel)?,
            cancel,
        )?;
        let latest = if map.attempts > 0 {
            self.db
                .query_row(
                    "SELECT p.misses,p.drops,p.mods FROM plays p INDEXED BY history_by_chart
                 JOIN mine t ON t.key=p.key WHERE p.hash=?1 AND p.mode=0
                 ORDER BY p.time DESC,p.nanos DESC,p.key DESC LIMIT 1",
                    [&map.hash],
                    |r| {
                        Ok(Last {
                            misses: r.get(0)?,
                            drops: r.get(1)?,
                            mods: r.get(2)?,
                        })
                    },
                )
                .optional()?
        } else {
            None
        };
        let peak = peak_kps.filter(|v| (1.0..=60.).contains(v));
        let focus = chart.focus();
        // 只用最近一局整体失误调低建议强度。没有录像，不能声称失误发生在某段。
        let adjustment = if map.attempts > 0 && !map.passed {
            Some(Adjustment::Unpassed)
        } else if !map.full
            && latest
                .as_ref()
                .is_some_and(|l| l.misses.unwrap_or(0).saturating_add(l.drops.unwrap_or(0)) >= 3)
        {
            Some(Adjustment::Misses)
        } else {
            None
        };
        let mut skills = Skills {
            map,
            chart,
            latest,
            peak,
            focus,
            adjustment,
            verified: 0,
            picks: Vec::new(),
        };
        if skills.map.stars > 0.
            && let Some(kind) = focus
        {
            self.suggest_skills(&mut skills, kind, cancel)?;
        }
        check_cancel(cancel)?;
        Ok(skills)
    }

    fn suggest_skills(&self, out: &mut Skills, kind: Kind, cancel: &AtomicBool) -> Result<()> {
        let Some(reference) = out.chart.sections[kind as usize].best else {
            return Ok(());
        };
        let speed = reference.kps();
        let limit = if matches!(kind, Kind::Stream | Kind::Burst) {
            out.peak.map_or(speed, |v| v.min(speed))
        } else {
            speed
        };
        if limit < speed {
            out.adjustment = Some(Adjustment::Speed);
        }
        let easier = out.adjustment.is_some();
        let goals = [
            (Goal::Warmup, if easier { -1.12 } else { -0.76 }, 0.78),
            (Goal::Focus, if easier { -0.22 } else { 0. }, 0.98),
            (Goal::Challenge, if easier { 0.36 } else { 0.63 }, 1.10),
        ];

        // 每个档位只留 6 个键。索引扫描不取封面、谱面文本或整库标题，也无需全表排序。
        let mut lists: [Vec<(f64, i64)>; 3] =
            std::array::from_fn(|_| Vec::with_capacity(SHORTLIST));
        {
            let mut stmt = self.db.prepare(
                "SELECT m.key,m.stars,m.bpm,COALESCE(a.attempts,0),COALESCE(a.passed,0),COALESCE(a.full,0)
                 FROM maps m LEFT JOIN summary a ON a.hash=m.hash
                 WHERE m.mode=0 AND m.hash<>?1 AND m.stars>0 AND m.stars BETWEEN ?2 AND ?3"
            )?;
            let mut rows = stmt.query(params![
                &out.map.hash,
                out.map.stars - 1.55,
                out.map.stars + 1.1
            ])?;
            while let Some(row) = rows.next()? {
                check_cancel(cancel)?;
                let key: i64 = row.get(0)?;
                let delta = row.get::<_, f64>(1)? - out.map.stars;
                let bpm = row.get::<_, f64>(2)?;
                let played = row.get::<_, u32>(3)? > 0;
                let passed = row.get::<_, bool>(4)?;
                let full = row.get::<_, bool>(5)?;
                let band = if delta < -0.30 {
                    0
                } else if delta <= 0.30 {
                    1
                } else {
                    2
                };
                if band > 0 && full {
                    continue;
                }
                let (_, offset, ratio) = goals[band];
                let tempo = if out.map.bpm > 0. && bpm > 0. {
                    (bpm / out.map.bpm - ratio * f64::from(limit / speed))
                        .abs()
                        .min(1.)
                } else {
                    0.5
                };
                let preference = match band {
                    0 if passed => -0.18,
                    0 if played => 0.20,
                    1 if played => -0.20,
                    2 if !played => -0.12,
                    _ => 0.,
                };
                let rank = (delta - offset).abs() + tempo * 0.55 + preference;
                let list = &mut lists[band];
                let pos = list.partition_point(|v| *v < (rank, key));
                if pos < SHORTLIST {
                    if list.len() == SHORTLIST {
                        list.pop();
                    }
                    list.insert(pos, (rank, key));
                }
            }
        }
        for ((goal, _, ratio), list) in goals.into_iter().zip(lists) {
            let mut winner: Option<(f64, Pick)> = None;
            for (rank, key) in list {
                check_cancel(cancel)?;
                let map = self.skill_map(key)?;
                // 候选可能刚被游戏删除。略过缺失或损坏的候选，保留选中谱面的报告。
                let result = read_stored(&self.root, &map.hash, "谱面", MAX_CANDIDATE, cancel)
                    .and_then(|raw| inspect(&raw, cancel));
                check_cancel(cancel)?;
                let Ok(chart) = result else { continue };
                out.verified += 1;
                let Some(segment) = chart.sections[kind as usize].best else {
                    continue;
                };
                // 星数低不一定好热身。复核实际片段速度，避免要求的连打速度远高于手速测试。
                let ceiling = match goal {
                    Goal::Warmup => 1.05,
                    Goal::Focus => 1.2,
                    Goal::Challenge => 1.4,
                };
                if segment.kps() > limit * ceiling {
                    continue;
                }
                let effort = (segment.kps() / (limit * ratio as f32) - 1.).abs();
                let rank = rank + f64::from(effort) * 1.9;
                if winner.as_ref().is_none_or(|(old, _)| rank < *old) {
                    winner = Some((
                        rank,
                        Pick {
                            map,
                            goal,
                            kind,
                            segment,
                        },
                    ));
                }
            }
            if let Some((_, pick)) = winner {
                out.picks.push(pick);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::lazer::{
        practice::{
            fixture,
            query::{Page, Query},
        },
        realm::path_for,
    };
    use sha2::{Digest, Sha256};
    use std::{fmt::Write as _, fs, path::PathBuf};

    fn raw(notes: &str, id: i64) -> String {
        format!(
            "osu file format v14\n[General]\nMode:0\n[Metadata]\nBeatmapID:{id}\n[Difficulty]\nCircleSize:4\nOverallDifficulty:8\nSliderMultiplier:1.4\nSliderTickRate:1\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n{notes}"
        )
    }

    fn taps(start: u32, interval: u32, notes: u32, step: u32) -> String {
        let mut s = String::new();
        for i in 0..notes {
            writeln!(
                s,
                "{},192,{},1,0",
                96 + (i % 2) * step,
                start + i * interval
            )
            .unwrap();
        }
        s
    }

    #[test]
    fn durations_speeds_and_breaks_follow_head_positions() -> Result<()> {
        let notes = taps(1000, 125, 7, 32) + &taps(2600, 100, 8, 32) + &taps(4000, 200, 4, 260);
        let report = inspect(raw(&notes, 1).as_bytes(), &AtomicBool::new(false))?;
        let [jump, stream, burst, tech] = report.sections;
        assert_eq!(
            (jump.count, stream.count, burst.count, tech.count),
            (1, 1, 1, 0)
        );
        let s = stream.best.unwrap();
        assert_eq!((s.start, s.end, s.notes, s.kps()), (2600., 3300., 8, 10.));
        assert_eq!(burst.best.unwrap().notes, 7);
        assert_eq!(jump.best.unwrap().distance, 780.);
        Ok(())
    }

    #[test]
    fn tech_needs_mixed_signals_and_slider_tail_is_not_a_jump() -> Result<()> {
        let notes =
            "64,192,1000,1,0\n340,192,1100,1,0\n64,192,1300,1,0\n340,192,1400,2,0,L|80:192,2,260\n";
        let flag = AtomicBool::new(false);
        let report = inspect(raw(notes, 1).as_bytes(), &flag)?;
        let tech = report.sections[Kind::Tech as usize].best.unwrap();
        assert_eq!(
            (tech.notes, tech.changes, tech.turns, tech.reverses),
            (4, 2, 2, 1)
        );
        let notes = "64,192,1000,1,0\n340,192,1150,2,0,L|80:192,1,260\n64,192,1300,1,0\n";
        assert_eq!(inspect(raw(notes, 1).as_bytes(), &flag)?.focus(), None);
        Ok(())
    }

    #[test]
    fn mode_limits_and_cancellation_are_checked() {
        let text = raw(&taps(1000, 100, 8, 32), 1);
        let flag = AtomicBool::new(false);
        assert!(inspect(text.as_bytes(), &AtomicBool::new(true)).is_err());
        assert!(inspect(text.replace("Mode:0", "Mode:1").as_bytes(), &flag).is_err());
        assert!(inspect(&vec![b' '; MAX_CHART + 1], &flag).is_err());
        let bomb = "64,192,1000,2,0,L|80:192,9000,30\n".repeat(18);
        assert!(inspect(raw(&bomb, 1).as_bytes(), &flag).is_err());
    }

    pub(crate) fn install(db: &Store, key: i64, stars: f64, interval: u32) -> Result<PathBuf> {
        let data = raw(&taps(1000, interval, 9, 32), key);
        let hash = Sha256::digest(data.as_bytes())
            .iter()
            .map(|v| format!("{v:02x}"))
            .collect::<String>();
        let path = path_for(&db.root, &hash)?;
        fs::create_dir_all(path.parent().unwrap())?;
        fs::write(&path, data)?;
        db.db.execute(
            "UPDATE maps SET hash=?1, stars=?2,bpm=160 WHERE key=?3",
            params![&hash, stars, key],
        )?;
        db.db
            .execute("UPDATE plays SET hash=?1 WHERE key=?2", params![&hash, key])?;
        Ok(path)
    }

    #[test]
    fn picks_verify_the_exact_files_and_respect_account_history() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut db = fixture(dir.path())?;
        let flag = AtomicBool::new(false);
        let selected = install(&db, 1, 8.5, 100)?;
        install(&db, 2, 7.7, 125)?;
        install(&db, 3, 8.5, 104)?;
        let challenge = install(&db, 4, 9., 92)?;
        install(&db, 5, 8.65, 250)?; // 星数接近，但没有长串。
        db.db.execute("UPDATE plays SET misses=5 WHERE key=1", [])?;
        assert!(db.skills(1, None, &flag).is_err());
        let mut query = Query {
            actor: "id:42".into(),
            page: Page::Library,
            ..Default::default()
        };
        db.search(&query, &flag)?;
        let skills = db.skills(1, None, &flag)?;
        assert_eq!(skills.focus, Some(Kind::Stream));
        assert_eq!(skills.adjustment, Some(Adjustment::Misses));
        assert_eq!(skills.latest.unwrap().misses, Some(5));
        assert_eq!(
            skills
                .picks
                .iter()
                .map(|p| (p.goal, p.map.key))
                .collect::<Vec<_>>(),
            vec![(Goal::Warmup, 2), (Goal::Focus, 3), (Goal::Challenge, 4)]
        );
        assert!(skills.picks[0].map.full);
        fs::write(challenge, b"changed")?;
        query.actor = "id:51".into();
        db.search(&query, &flag)?;
        let other = db.skills(1, Some(f32::NAN), &flag)?;
        assert_eq!(
            (other.map.attempts, other.picks.len(), other.peak),
            (0, 2, None)
        );
        assert!(other.latest.is_none() && other.adjustment.is_none() && !other.picks[0].map.full);
        let reduced = db.skills(1, Some(7.), &flag)?;
        assert_eq!(reduced.adjustment, Some(Adjustment::Speed));
        assert!(reduced.picks.is_empty());
        fs::write(selected, b"changed")?;
        assert!(db.skills(1, None, &flag).is_err());
        Ok(())
    }

    #[test]
    fn equal_stars_use_only_a_bounded_shortlist() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut db = fixture(dir.path())?;
        let flag = AtomicBool::new(false);
        for key in 1..=24 {
            install(&db, key, 8.5, 100)?;
        }
        db.search(
            &Query {
                actor: "id:42".into(),
                page: Page::Library,
                ..Default::default()
            },
            &flag,
        )?;
        let report = db.skills(1, Some(10.), &flag)?;
        assert_eq!((report.verified, report.picks.len()), (SHORTLIST, 1));
        assert_eq!(report.picks[0].goal, Goal::Focus);
        assert_ne!(report.picks[0].map.key, 2);
        assert!(db.skills(1, None, &AtomicBool::new(true)).is_err());
        Ok(())
    }
}
