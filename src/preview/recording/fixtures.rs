//! 开发时只读的离线回归。每次只留一份录像和相应谱面，不提取音乐、背景或玩家名。
mod checkpoints;
mod pairs;
use super::*;
use crate::preview::Chart;

fn loose_chart(path: &Path, hash: &str) -> Option<std::path::PathBuf> {
    [
        path.with_extension("osu"),
        path.with_file_name(format!("{hash}.osu")),
    ]
    .into_iter()
    .find(|p| std::fs::symlink_metadata(p).is_ok_and(|s| s.is_file()))
}

pub(super) fn paired(path: &Path, hash: &str, cancel: &AtomicBool) -> Result<Option<Vec<u8>>> {
    if let Some(file) = loose_chart(path, hash) {
        let key = format!("{hash}.osu");
        let raw = std::collections::HashMap::from([(key.clone(), file)]);
        let bytes = Reader::Library(&raw).read(&key, crate::download::CHART_FILE_LIMIT, cancel)?;
        ensure!(matches_chart(&bytes, hash), "样本旁的难度版本不符");
        return Ok(Some(bytes));
    }
    let archive = path.with_extension("osz");
    if std::fs::symlink_metadata(&archive).is_ok_and(|s| s.is_file()) {
        let source = Resources::Archive(archive);
        return from_archive(&mut source.open()?, hash, cancel).map(Some);
    }
    if std::env::var_os("OSUFUN_FIXTURE_LOCAL").is_some() {
        return Ok(replays::resolve(Location::default(), hash, cancel)
            .ok()
            .map(|s| s.chart));
    }
    Ok(None)
}

#[derive(Default)]
struct Summary {
    paired: [usize; 4],
    matched: [usize; 4],
    scored: [usize; 4],
    adaptive: usize,
    rebalanced: usize,
    drumming_edges: usize,
    drumming_attempts: usize,
    drumming_combos: usize,
    checkpoints: usize,
}
impl Summary {
    fn inspect(
        &mut self,
        path: &Path,
        bytes: &[u8],
        raw: &[u8],
        cancel: &AtomicBool,
    ) -> Result<()> {
        let mut r = read_replay(bytes, cancel)?;
        ensure!(matches_chart(raw, &r.beatmap_md5), "录像与原谱不匹配");
        let mut map = crate::beatmap::decode::<Beatmap>(raw, cancel)?;
        let mode = r.mode as usize;
        ensure!(
            map.mode as usize == mode || map.mode as u8 == 0,
            "录像和谱面模式不符"
        );
        self.paired[mode] += 1;
        self.rebalanced += usize::from(r.multiplier_version() != r.version);
        self.adaptive += usize::from(r.mods.iter().any(|m| m["acronym"] == "AS"));
        if mode == 0 {
            let base = score::Base::new(&map);
            let config = layout(&r.mods, &mut map);
            let mut chart = Chart::new(&mut map, Some(r.last_ms), cancel)?;
            stack::apply(
                &mut chart,
                &config,
                map.format_version,
                map.stack_leniency,
                cancel,
            )?;
            let (score, j) = reconstruct(&map, &chart, config.mods, &mut r, base, None, cancel)?;
            self.matched[0] += usize::from(j.aligned);
            self.scored[0] += usize::from(score.agrees(&r) == Some(true));
            // 只记录差值，便于区分判定分歧与倍率分歧，不记录单局分数或身份。
            if !j.aligned || score.agrees(&r) != Some(true) {
                let end = j.at(r.last_ms);
                let given = &r.recorded;
                let delta = [
                    (end.great, given.great),
                    (end.ok, given.ok),
                    (end.meh, given.meh),
                    (end.miss, given.miss),
                    (end.max_combo, r.max_combo),
                ]
                .map(|(actual, expected)| i64::from(actual) - i64::from(expected));
                let spins = score.spinner_totals().map(|[small, large]| {
                    [
                        i64::from(small) - i64::from(given.small_bonus),
                        i64::from(large) - i64::from(given.large_bonus),
                    ]
                });
                let points = score
                    .at(r.last_ms)
                    .map(|v| i128::from(v) - i128::from(r.score));
                println!(
                    "四档及连击差 {delta:?}，滑条差异 {:?}，转盘差 {spins:?}，分数差 {points:?}",
                    j.slider_differences
                );
                if let Some((_, count)) = j.next_boundary(0.) {
                    println!("可受录帧精度影响的击打时刻 {count} 处");
                }
            }
            let mut blind = read_replay(bytes, cancel)?;
            clear(&mut blind);
            restore_clock(&map, &chart, config.mods, &mut blind, cancel)?;
            let independent = Judgements::build(&map, &chart, config.mods, &blind, cancel)?;
            ensure!(
                independent.events == j.events && independent.tracking == j.tracking,
                "清除结算后物件判定或跟随区间改变"
            );
            if blind.is_lazer {
                let other =
                    score::ScoreTimeline::build(&map, &chart, &blind, &independent, cancel, base)?;
                ensure!(
                    score.same_trace(&other),
                    "清除结算后计分事件或转盘奖励时刻改变"
                );
            }
            // 正式时间线会隐藏未通过核验的分数。仅在存在独立核对记录时，
            // 用已经清空结算的重演结果另算一条，绝不把它写回播放器。
            let native = if blind.is_lazer && path.with_extension("checks.jsonl").try_exists()? {
                Some(score::spinner_sample(&map, &chart, &blind, cancel)?)
            } else {
                None
            };
            let legacy = if !blind.is_lazer && path.with_extension("checks.jsonl").try_exists()? {
                score::legacy_sample(
                    &map,
                    &blind.mods,
                    &independent.events,
                    &independent.legacy_bonus,
                    cancel,
                )?
            } else {
                None
            };
            // 奖励按时刻排序，复用原数组保存累计大加分次数。总次数减它就是普通加分次数。
            let mut awards = independent.legacy_bonus;
            let mut count = 0;
            for (_, bonus) in &mut awards {
                count += u32::from(*bonus == 1100);
                *bonus = count;
            }
            self.checkpoints += checkpoints::compare(path, &r, |ms| {
                let s = j.at(ms);
                checkpoints::At {
                    combo: Some(s.combo),
                    accuracy: (s.great + s.ok + s.meh + s.miss > 0 || s.combo > 0)
                        .then_some(f64::from(s.accuracy)),
                    score: score.at(ms),
                    legacy_score: legacy.as_ref().and_then(|raw| raw.at(ms)),
                    drum_bonus: None,
                    hold_breaks: None,
                    spinner_awards: if r.is_lazer {
                        native.as_ref().and_then(|at| at(ms))
                    } else {
                        let end = awards.partition_point(|p| p.0 <= ms);
                        let large = end.checked_sub(1).map_or(0, |i| awards[i].1);
                        Some([end as u32 - large, large])
                    },
                    results: Some([0, s.great, 0, s.ok, s.meh, s.miss]),
                    rate: Some(r.rate_at(ms)),
                }
            })?;
        } else {
            // 与正式播放共用整谱变速、长按规则及 AS 的事件反馈。
            lanes::timeline(&mut map, &mut r, cancel)?;
            let input = lanes::Inputs::playable(&map, raw, &mut r, None, cancel)?;
            self.matched[mode] += usize::from(input.checked);
            if mode == 1 && !input.borders.is_empty() {
                self.drumming_edges += input.borders.len();
                self.drumming_attempts += 1;
                self.drumming_combos += usize::from(input.verified_combo(r.last_ms).is_some());
                ensure!(
                    !input.checked
                        && input.missed.is_empty()
                        && input.score_at(r.last_ms).is_none(),
                    "未核验的太鼓结果不应参与显示"
                );
            }
            self.scored[mode] += usize::from(input.score_at(r.last_ms).is_some());
            if mode == 3 && r.is_lazer && input.score_at(r.last_ms).is_none() {
                let s = &r.recorded;
                let counts = [s.perfect, s.great, s.good, s.ok, s.meh, s.miss];
                let delta = input.mania_counts.map(|v| {
                    std::array::from_fn::<_, 6, _>(|i| i64::from(v[i]) - i64::from(counts[i]))
                });
                let result = input.mania_result.map(|(combo, score)| {
                    (
                        i64::from(combo) - i64::from(r.max_combo),
                        i128::from(score) - i128::from(r.score),
                    )
                });
                println!("mania 六档差 {delta:?}，连击与分数差 {result:?}");
                if !input.borders.is_empty() {
                    ensure!(
                        !input.checked
                            && input.missed.is_empty()
                            && input.progress(r.last_ms).is_none(),
                        "临界尾判不能用于显示过程判定"
                    );
                    println!(
                        "可复查临界松键 {} 处，连击核对 {}",
                        input.borders.len(),
                        input.verified_combo(r.last_ms).is_some()
                    );
                }
            }
            self.checkpoints += checkpoints::compare(path, &r, |ms| {
                let score = input.score_at(ms);
                let results = input.progress(ms).map(|v| v.0);
                checkpoints::At {
                    combo: score.map(|v| v.0).or_else(|| input.verified_combo(ms)),
                    accuracy: results.and_then(|counts| input.accuracy(counts)),
                    score: score.map(|v| u64::from(v.1)),
                    legacy_score: None,
                    spinner_awards: None,
                    drum_bonus: if mode == 1 && r.is_lazer && input.checked {
                        input.drums.between(0., ms)
                    } else {
                        None
                    },
                    hold_breaks: if mode == 3 && r.is_lazer && score.is_some() {
                        Some(input.early_releases().partition_point(|p| p.0 <= ms) as u32)
                    } else {
                        None
                    },
                    results,
                    rate: (!input.map_clock()).then(|| r.rate_at(ms)),
                }
            })?;
            clear(&mut r);
            let blind = lanes::Inputs::new(&map, raw, &r, cancel)?;
            ensure!(
                input.mania_result == blind.mania_result
                    && input.mania_counts == blind.mania_counts,
                "清除结算后按键重算的判定、最高连击或分数改变"
            );
            ensure!(
                input.lanes == blind.lanes
                    && input.activity == blind.activity
                    && input.total == blind.total,
                "清除结算后原始按键改变"
            );
        }
        Ok(())
    }
}

fn clear(r: &mut Replay) {
    r.score = 0;
    r.max_combo = 0;
    r.recorded = Default::default();
}

pub(super) fn files(root: &Path) -> Result<Vec<std::path::PathBuf>> {
    let mut files = std::fs::read_dir(root)?
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|f| f.is_file()))
        .map(|e| e.path())
        .filter(|p| {
            p.extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("osr"))
        })
        .take(4097)
        .collect::<Vec<_>>();
    ensure!(files.len() <= 4096, "一个批次最多核对 4096 份录像");
    files.sort_unstable();
    ensure!(!files.is_empty(), "样本目录中没有 .osr");
    Ok(files)
}

pub(super) fn read_bytes(path: &Path) -> Result<Vec<u8>> {
    let mut file = std::fs::File::open(path)?;
    let size = file.metadata()?.len();
    ensure!(
        size <= crate::replay::MAX_REPLAY_BYTES as u64,
        "回放样本过大"
    );
    let mut bytes = vec![0; size as usize];
    std::io::Read::read_exact(&mut file, &mut bytes)?;
    Ok(bytes)
}

#[test]
#[ignore = "从 OSUFUN_REPLAY_FIXTURES 指定的回放样本目录逐个检查，不要求本机安装原谱"]
fn local_input_fixtures() -> Result<()> {
    let root = std::env::var_os("OSUFUN_REPLAY_FIXTURES").context("请指定回放样本目录")?;
    let cancel = AtomicBool::new(false);
    let files = files(Path::new(&root))?;
    let mut failed = 0;
    let mut stats = Summary::default();
    for (n, path) in files.iter().enumerate() {
        let mut check = || -> Result<()> {
            let bytes = read_bytes(path)?;
            let recording = Recording::inputs_only(&bytes, &cancel)?;
            let lanes = recording.track.lanes.as_ref().unwrap();
            assert!(lanes.input_only && !lanes.checked && lanes.reference.is_none());
            assert!(recording.media.audio.is_none() && recording.track.mistakes.is_empty());
            let weak = Arc::downgrade(lanes);
            let data = &recording.track.data;
            let mods = mod_label(&data.mods);
            println!(
                "sample {n} mode {} version {} frames {} input {} columns {} mods {mods}",
                data.mode,
                data.version,
                data.frame_count(),
                lanes.total,
                lanes.lanes.len()
            );
            let hash = data.beatmap_md5.clone();
            let mut p = recording.into_player(true, false);
            for f in [0.9, 0.1, 0.5, 0., 1.] {
                p.seek(p.media.chart.duration * f);
                assert!(p.position().is_finite() && !p.has_audio());
            }
            drop(p);
            assert!(weak.upgrade().is_none());
            if let Some(raw) = paired(path, &hash, &cancel)? {
                stats.inspect(path, &bytes, &raw, &cancel)?;
            } else {
                ensure!(
                    !path.with_extension("checks.jsonl").try_exists()?,
                    "核对中途记录需要配对原谱"
                );
            }
            Ok(())
        };
        if let Err(e) = check() {
            failed += 1;
            println!("sample {n} · {e}");
        }
    }
    println!(
        "原谱配对 {} / {}，按模式核对通过 {:?}，已配对 {:?}，计分一致 {:?}，AS 样本 {}，新版客户端旧容器 {}，中途记录 {}",
        stats.paired.iter().sum::<usize>(),
        files.len(),
        stats.matched,
        stats.paired,
        stats.scored,
        stats.adaptive,
        stats.rebalanced,
        stats.checkpoints
    );
    if stats.drumming_attempts > 0 {
        println!(
            "太鼓临界击打可复查 {} 局共 {} 处，连击核对通过 {} 局",
            stats.drumming_attempts, stats.drumming_edges, stats.drumming_combos
        );
    }
    ensure!(failed == 0, "{failed} 个样本无法读取或配对");
    Ok(())
}

#[test]
fn lazer_spinner_awards_are_independent_of_the_recorded_totals() -> Result<()> {
    use std::fs;
    let tmp = tempfile::tempdir()?;
    let raw = b"osu file format v14\n[Difficulty]\nOverallDifficulty:5\n[HitObjects]\n256,192,500,8,0,3500\n";
    let input = crate::replay::test_modded_frames(
        &format!("{:x}", Md5::digest(raw)),
        "0|0|0|0,493|0|0|0,17|0|0|0,391|0|0|0,17|0|0|0,6|0|0|0,17|0|0|0,",
        r#"{"mods":[{"acronym":"SO"}],"statistics":{"small_bonus":9,"large_bonus":8}}"#,
    );
    let path = tmp.path().join("spun.osr");
    let checks = path.with_extension("checks.jsonl");
    fs::write(
        &checks,
        r#"{"ms":924,"spinner_awards":[1,0]}
{"ms":923.99,"spinner_awards":[0,0]}
{"ms":941,"spinner_awards":[1,0]}"#,
    )?;
    let mut suite = Summary::default();
    let cancel = AtomicBool::new(false);
    suite.inspect(&path, &input, raw, &cancel)?;
    assert_eq!(suite.checkpoints, 3);
    fs::write(checks, r#"{"ms":923.99,"spinner_awards":[1,0]}"#)?;
    assert!(suite.inspect(&path, &input, raw, &cancel).is_err());
    Ok(())
}

#[test]
fn lazer_drum_checkpoints_use_real_hit_edges() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let raw = b"osu file format v14\n[General]\nMode:1\n[Difficulty]\nCircleSize:4\nOverallDifficulty:5\nSliderMultiplier:1\nSliderTickRate:1\n[TimingPoints]\n0,200,4,1,0,100,1,0\n[HitObjects]\n64,192,500,1,0\n256,192,1000,2,4,L|356:192,1,100\n";
    let mut bytes = crate::replay::test_modded_frames(
        &format!("{:x}", Md5::digest(raw)),
        "0|0|0|0,500|0|0|1,10|0|0|0,490|0|0|1,10|0|0|0,40|0|0|4,10|0|0|0,900|0|0|0,",
        r#"{"mods":[],"statistics":{"great":1,"small_bonus":2,"large_bonus":2}}"#,
    );
    bytes[0] = 1;
    let path = tmp.path().join("drums.osr");
    std::fs::write(
        path.with_extension("checks.jsonl"),
        r#"{"ms":1050,"drum_bonus":[2,2]}
{"ms":1049,"drum_bonus":[1,1]}
{"ms":999,"drum_bonus":[0,0]}"#,
    )?;
    let mut suite = Summary::default();
    suite.inspect(&path, &bytes, raw, &AtomicBool::new(false))?;
    assert_eq!(suite.checkpoints, 3);
    Ok(())
}

#[cfg(feature = "ui-tests")]
#[test]
fn lazer_hold_checkpoints_do_not_count_repeated_releases_twice() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let raw = b"osu file format v14\n[General]\nMode:3\n[Difficulty]\nCircleSize:4\nOverallDifficulty:5\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n64,192,1000,128,0,2000:0:0:0:0:\n192,192,1300,1,0\n192,192,1700,1,0\n64,192,2500,128,0,2500:0:0:0:0:\n";
    let bytes = crate::replay::test_mania_regrab(&format!("{:x}", Md5::digest(raw)), 100);
    let path = tmp.path().join("holds.osr");
    std::fs::write(
        path.with_extension("checks.jsonl"),
        r#"{"ms":2000,"hold_breaks":1}
{"ms":1100,"combo":0,"hold_breaks":1}
{"ms":1099,"combo":1,"hold_breaks":0}"#,
    )?;
    let mut suite = Summary::default();
    suite.inspect(&path, &bytes, raw, &AtomicBool::new(false))?;
    assert_eq!(suite.checkpoints, 3);
    Ok(())
}

#[test]
fn pair_by_hash_or_archive_without_loading_audio() -> Result<()> {
    use std::fs;
    let tmp = tempfile::tempdir()?;
    let cancel = AtomicBool::new(false);
    let path = tmp.path().join("demo.osr");
    let bytes = fixture(&path.with_extension("osz"));
    let hash = read_replay(&bytes, &cancel)?.beatmap_md5;
    let raw = paired(&path, &hash, &cancel)?.unwrap();
    let mut suite = Summary::default();
    fs::write(
        path.with_extension("checks.jsonl"),
        r#"{"ms":0,"rate":1.0,"combo":0,"results":[0,0,0,0,0,0]}"#,
    )?;
    suite.inspect(&path, &bytes, &raw, &cancel)?;
    assert_eq!(suite.checkpoints, 1);
    let hashed = tmp.path().join(format!("{hash}.osu"));
    fs::write(&hashed, &raw)?;
    fs::remove_file(path.with_extension("osz"))?;
    assert_eq!(paired(&path, &hash, &cancel)?, Some(raw));
    fs::write(path.with_extension("osu"), b"wrong")?;
    assert!(paired(&path, &hash, &cancel).is_err());
    assert_eq!(suite.paired, [1, 0, 0, 0]);
    Ok(())
}

#[test]
fn legacy_spinner_observations_work_in_reverse_even_when_the_score_is_hidden() -> Result<()> {
    use std::fs;
    let tmp = tempfile::tempdir()?;
    let path = tmp.path().join("turn.osr");
    let raw=b"osu file format v14\n[General]\nMode:0\n[Difficulty]\nOverallDifficulty:5\nCircleSize:4\nSliderMultiplier:1\nSliderTickRate:1\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n256,192,500,8,0,1900\n";
    let hash = format!("{:x}", Md5::digest(raw));
    let frames = format!(
        "0|256|192|0,500|256|192|0,{}400|256|192|0,",
        "10|256|192|0,".repeat(140)
    );
    let cancel = AtomicBool::new(false);
    for (v2, early, end) in [(false, 200, 1900), (true, 180, 900900)] {
        // SO 每毫秒 0.03 弧度。累计 12 个半圈首次超过 7 + 3 的门槛并得到大加分。
        // 1759 ms → 1760 ms 从 11 个半圈跨到 12 个。录制头故意填了其他结算。
        let osr = crate::replay::test_stable_spinner(&hash, &frames, v2);
        let rows = format!(
            r#"{{"ms":1900,"score_visible":false,"legacy_score":{end},"combo":1,"spinner_awards":[5,1]}}
{{"ms":1760,"spinner_awards":[5,1]}}
{{"ms":1759,"spinner_awards":[5,0]}}
{{"ms":1000,"legacy_score":{early},"spinner_awards":[2,0]}}
{{"ms":500,"legacy_score":0,"spinner_awards":[0,0]}}"#
        );
        let checks = path.with_extension("checks.jsonl");
        fs::write(&checks, &rows)?;
        let mut summary = Summary::default();
        summary.inspect(&path, &osr, raw, &cancel)?;
        assert_eq!(summary.checkpoints, 5);
        assert_eq!(summary.scored, [0; 4]);
        fs::write(&checks, rows.replacen("[5,0]", "[5,1]", 1))?;
        let err = summary
            .inspect(&path, &osr, raw, &cancel)
            .unwrap_err()
            .to_string();
        assert!(err.contains("第 3 行转盘奖励"), "{err}");
    }
    Ok(())
}
