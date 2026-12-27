//! 只在显式运行此测试时构建 ReplayChecks。正式程序始终走原有的轻量计分路径。
//! 一次只重放一局，取真实录帧时刻的分数和连击。不输出曲名、路径、玩家信息或单局分数。
//! 官方重播与原局也可能有偏差，故区分「两种重演互相吻合」和「各自与原局结算吻合」。
use super::*;
mod bonuses;
mod clock;
mod ideal;
mod spins;
use crate::preview::recording::{fixtures, lanes, matches_chart, read_replay};
use std::{
    fs,
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, Instant},
};

#[derive(serde::Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Actual {
    object: String,
    start: f64,
    time: f32,
    kind: String,
    score: u64,
    current: u64,
    combo: u32,
    rate: Option<f32>,
}

struct Host {
    client: PathBuf,
    output: tempfile::TempDir,
}

impl Host {
    fn build() -> Result<Self> {
        let exe = crate::platform::default_client().context("未配置本机客户端")?;
        let client = crate::platform::rules_root(&exe).context("没有可用的规则集")?;
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("tools/ReplayChecks");
        // 测试可能并行跑不同批次。不要让后构建的程序集替换尚未完成的那一批。
        let output = tempfile::tempdir()?;
        let status = crate::platform::dotnet()?
            .args(["build", "ReplayChecks.csproj", "--nologo", "-c", "Release"])
            .arg("--output")
            .arg(output.path())
            .env("LazerRoot", &client)
            .current_dir(&src)
            .status()?;
        ensure!(status.success(), "请确认本机客户端包含无界面测试组件");
        let assembly = output.path().join("ReplayChecks.dll");
        ensure!(assembly.is_file(), "缺少无界面测试程序集");
        Ok(Self { client, output })
    }

    fn invoke(&self, mode: u8, raw: &[u8], osr: Option<&[u8]>) -> Result<tempfile::TempDir> {
        let tmp = tempfile::tempdir()?;
        let dir = tmp.path();
        fs::write(dir.join("local.osu"), raw)?;
        let mut command = crate::platform::dotnet()?;
        command
            .arg(self.output.path().join("ReplayChecks.dll"))
            .arg(&self.client)
            .arg(mode.to_string());
        if let Some(input) = osr {
            fs::write(dir.join("local.osr"), input)?;
        } else {
            command.arg("--legacy-perfect");
        }
        let mut task = command
            .current_dir(dir)
            .env("TEMP", dir)
            .env("TMP", dir)
            .env("SDL_VIDEODRIVER", "dummy")
            .env("SDL_AUDIODRIVER", "dummy")
            // 框架默认每个 UntilStep 只等 10 秒，长谱会中途失败。
            // 改用下面的整局限时，超时后由父进程负责结束并回收。
            .env("OSU_TESTS_NO_TIMEOUT", "true")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        let start = Instant::now();
        let status = loop {
            match task.try_wait() {
                Ok(Some(done)) => break done,
                Ok(None) if start.elapsed() < Duration::from_secs(90) => {
                    std::thread::sleep(Duration::from_millis(30))
                }
                _ => {
                    let _ = task.kill();
                    let _ = task.wait();
                    anyhow::bail!("无界面重播超时或已退出");
                }
            }
        };
        ensure!(status.success(), "官方回放未返回结果");
        Ok(tmp)
    }

    fn play(&self, replay: &Replay, raw: &[u8], osr: &[u8]) -> Result<Vec<Actual>> {
        let tmp = self.invoke(replay.mode, raw, Some(osr))?;
        let file = fs::File::open(tmp.path().join("events.jsonl"))?;
        ensure!(
            file.metadata()?.len() <= 20 * 1024 * 1024,
            "核对结果超过预算"
        );
        Self::read_points(BufReader::new(file), replay.last_ms)
    }

    fn read_points(reader: impl BufRead, through: f32) -> Result<Vec<Actual>> {
        let mut rows = Vec::new();
        let mut last = f32::NEG_INFINITY;
        for (i, line) in reader.lines().enumerate() {
            let row: Actual = serde_json::from_str(&line?)?;
            ensure!(
                row.time.is_finite() && row.start.is_finite() && i < 100_000,
                "无效的判定记录"
            );
            // 测试宿主按步骤轮询结束标志，可能在最后一帧以后多跑几次自动 Miss。
            // 只做时间裁剪，真实录帧范围内的回退仍须报错，不能排序或补写判定。
            if row.time > through {
                continue;
            }
            // 不能丢掉 IgnoreMiss。滑条掉尾虽不断连，仍可能改变标准化分数。
            ensure!(row.time >= last, "录帧期间的判定时间发生倒退");
            last = row.time;
            rows.push(row);
        }
        ensure!(!rows.is_empty(), "无计分事件");
        Ok(rows)
    }
}

#[test]
fn replay_check_cutoff_keeps_same_frame_results_and_rejects_time_reversal() {
    let rows = |times: &[i32]| {
        let mut json = String::new();
        for &time in times {
            json.push_str(
                &serde_json::json!({
                    "Object":"SliderTailCircle", "Start":500, "Time":time,
                    "Kind":"IgnoreMiss", "Score":0, "Current":0, "Combo":0
                })
                .to_string(),
            );
            json.push('\n');
        }
        Host::read_points(json.as_bytes(), 600.)
    };
    let input = rows(&[501, 600, 600, 601, 602]).unwrap();
    assert_eq!(input.len(), 3);
    assert_eq!(input[2].kind, "IgnoreMiss");
    assert!(rows(&[501, 499, 600]).is_err());
    assert!(rows(&[601, 620]).is_err());
}

#[derive(Default)]
struct Timing {
    compared: usize,
    earlier: usize,
    later: usize,
    sub_ms: usize,
    long: usize,
}

impl Timing {
    /// 两次判定中间没有录帧时，即使时钟不同也不会影响按帧读数。
    /// 采用左闭右开区间，刚好在某一帧发生的判定已计入那一帧。
    fn observe(&mut self, replay: &Replay, local: f32, client: f32) {
        self.compared += 1;
        if local == client {
            return;
        }
        let frames = replay.frames();
        let i = frames.partition_point(|f| f.ms < local.min(client));
        if frames.get(i).is_some_and(|f| f.ms < local.max(client)) {
            self.earlier += usize::from(local < client);
            self.later += usize::from(local > client);
            let gap = (local - client).abs();
            self.sub_ms += usize::from(gap <= 1.);
            self.long += usize::from(gap > 20.);
        }
    }
}

#[test]
fn replay_check_counts_only_events_that_cross_an_input_timestamp() {
    let r = Replay::parse(&crate::replay::test_osr(&"0".repeat(32))).unwrap();
    let mut group = Timing::default();
    group.observe(&r, 500., 500.);
    group.observe(&r, 499.9, 500.);
    group.observe(&r, 500., 500.1);
    group.observe(&r, 700., 501.);
    group.observe(&r, 700.1, 680.);
    assert_eq!((group.compared, group.earlier, group.later), (5, 1, 1));
    assert_eq!((group.sub_ms, group.long), (1, 1));
}

type Timings = std::collections::BTreeMap<(&'static str, bool), Timing>;

#[derive(Default)]
struct Summary {
    screened: usize,
    attempts: usize,
    failures: usize,
    matching_round_frames: usize,
    matching_rounds_both: usize,
    frames: usize,
    both: usize,
    combo_frames: usize,
    combos: usize,
    without_score: usize,
    official: usize,
    current: usize,
    changed: usize,
    rust: usize,
    timings: Timings,
}

fn ratio(matched: usize, compared: usize) -> String {
    if compared == 0 {
        "无可核对数据".into()
    } else {
        format!("{matched}/{compared}")
    }
}

#[derive(Default)]
struct FrameComparison {
    matched: usize,
    compared: usize,
    combos: usize,
    combo_frames: usize,
}

fn compare_frames(
    r: &Replay,
    points: &[Actual],
    get: impl Fn(f32) -> (Option<u64>, Option<u32>),
) -> FrameComparison {
    let mut index = 0;
    let mut latest = (0, 0);
    let mut result = FrameComparison::default();
    for frame in r.frames() {
        while let Some(p) = points.get(index).filter(|p| p.time <= frame.ms) {
            latest = (p.score, p.combo);
            index += 1;
        }
        // 未提供的分数或连击都不进该项分母。部分长按和太鼓只能独立核对连击。
        let (score, combo) = get(frame.ms);
        if let Some(c) = combo {
            result.combo_frames += 1;
            result.combos += usize::from(c == latest.1);
            if let Some(value) = score {
                result.compared += 1;
                result.matched += usize::from((value, c) == latest);
            }
        }
    }
    result
}

fn blind_input(osr: &[u8], cancel: &AtomicBool) -> Result<Replay> {
    let mut r = read_replay(osr, cancel)?;
    r.score = 0;
    r.max_combo = 0;
    r.recorded = Default::default();
    Ok(r)
}

impl Summary {
    fn compare(
        &mut self,
        r: &Replay,
        points: &[Actual],
        get: impl Fn(f32) -> (Option<u64>, Option<u32>),
    ) -> bool {
        let FrameComparison {
            matched,
            compared,
            combos,
            combo_frames,
        } = compare_frames(r, points, get);
        let original = (r.score, r.max_combo);
        let native = (
            points.last().unwrap().score,
            points.iter().map(|p| p.combo).max().unwrap(),
        );
        // 最高连击可能只出现在同帧多次判定的中间，读取时间线的最高值而非帧末连击。
        self.official += usize::from(original == native);
        let current = (points.last().unwrap().current, native.1);
        self.current += usize::from(original == current);
        self.changed += usize::from(current != native);
        if original == native {
            self.matching_round_frames += compared;
            self.matching_rounds_both += matched;
        }
        self.attempts += 1;
        self.without_score += usize::from(compared == 0);
        self.frames += compared;
        self.both += matched;
        self.combos += combos;
        self.combo_frames += combo_frames;
        println!(
            "样本 {} · 模式 {}，分数及连击吻合 {}，连击吻合 {}，官方结算与原局相符 {}，当前实时倍率下相符 {}",
            self.attempts,
            r.mode,
            ratio(matched, compared),
            ratio(combos, combo_frames),
            original == native,
            original == current,
        );
        original == native
    }

    fn check(&mut self, host: &Host, osr: &[u8], raw: &[u8], r: Replay) {
        if self.inspect(host, osr, raw, r).is_err() {
            self.failures += 1;
            eprintln!("有一局未完成独立重播，累计失败 {} 局", self.failures);
        }
    }
    fn inspect(&mut self, host: &Host, osr: &[u8], raw: &[u8], mut r: Replay) -> Result<()> {
        let flag = AtomicBool::new(false);
        ensure!(matches_chart(raw, &r.beatmap_md5), "录像与谱面版本不同");
        if !r.is_lazer
            || r.last_ms > 900_000.
            || raw.len() > 8 * 1024 * 1024
            || osr.len() > 16 * 1024 * 1024
        {
            return Ok(());
        }
        let mut map = crate::beatmap::decode::<Beatmap>(raw, &flag)?;
        if map.mode as u8 != r.mode
            || !(1..=16_000).contains(&map.hit_objects.len())
            || !within_budget(&map, &flag)?
        {
            return Ok(());
        }
        // 不让已验证的谱面在官方无界面重演期间保留两份。
        if r.mode == 0 {
            if std::env::var_os("OSUFUN_CHECK_DIVERGENT_ONLY").is_some() {
                // 仅用结算筛选值得花时间交给客户端的样本。实际检查再读一遍原始录像，
                // 清除统计后独立重算，筛选时的判定、时间线和时钟都不会沿用。
                let mut candidate = read_replay(osr, &flag)?;
                let (score, j, bonuses) = evaluate(raw, &mut candidate)?;
                self.screened += 1;
                if j.aligned && bonuses && score.agrees(&candidate) == Some(true) {
                    return Ok(());
                }
                let state = j.at(candidate.last_ms);
                let delta = score
                    .at(candidate.last_ms)
                    .map(|p| i128::from(p) - i128::from(candidate.score));
                println!(
                    "独立对照 · 容器 {} 倍速 {}，连续窗口 {}，按判定额外录帧 {}，最高连击差 {}，总分差 {delta:?}，滑条差 {:?}",
                    r.version,
                    r.clock_rate,
                    r.original_hit_windows,
                    !r.sparse_judgements,
                    i64::from(state.max_combo) - i64::from(r.max_combo),
                    j.slider_differences
                );
            }
            drop(map);
            // 在计算自身时间线的过程中不提供结算。客户端也只拿解析出来的输入帧和原局 Mods。
            let mut blind = blind_input(osr, &flag)?;
            let (score, j) = run(raw, &mut blind)?;
            let points = host.play(&r, raw, osr)?;
            let end = crate::preview::recording::judgement::scoring_end(&r);
            let played = points.partition_point(|p| p.time <= end);
            if end < r.last_ms {
                // 这个截止位置可能由减速动画推断。仅附加诊断，不替换独立重播的结算。
                let stopped = &points[..played];
                let agrees = stopped.last().is_some_and(|p| p.score == r.score)
                    && stopped.iter().map(|p| p.combo).max() == Some(r.max_combo);
                println!(
                    "失败截止处的结算吻合 {agrees}，其后录帧内另有 {} 次判定",
                    points.len() - played
                );
            }
            let local_ok =
                score.agrees(&r) == Some(true) && j.at(r.last_ms).max_combo == r.max_combo;
            self.rust += usize::from(local_ok);
            let native_ok = self.compare(&r, &points, |t| (score.at(t), Some(j.at(t).combo)));
            compare_parts(
                &points[..played],
                &j,
                &r,
                (local_ok && native_ok).then_some(&mut self.timings),
            );
        } else {
            lanes::timeline(&mut map, &mut r, &flag)?;
            let input = lanes::Inputs::playable(&map, raw, &mut r, None, &flag)?;
            // 只按格式和资源上限筛样本。重演有差异的局更需要官方独立核验，
            // 不能因 Rust 没有公开过程分数就把它们排除。
            let points = host.play(&r, raw, osr)?;
            self.rust += usize::from(input.score_at(r.last_ms).is_some());
            compare_inputs(&r, &points);
            self.compare(&r, &points, |t| match input.score_at(t) {
                Some((c, s)) => (Some(u64::from(s)), Some(c)),
                None => (None, input.verified_combo(t)),
            });
            // 不可在界面展示的判定也可检验算法。单独统计这条盲测时间线，
            // 不把它并入上面的可见结果，避免用自己生成的结算验证自己。
            if r.mode == 3 && input.score_at(r.last_ms).is_none() {
                drop(input);
                let mut blind = blind_input(osr, &flag)?;
                lanes::timeline(&mut map, &mut blind, &flag)?;
                if let Some(history) = lanes::Inputs::blind_mania(&map, &blind, &flag)? {
                    let check = compare_frames(&blind, &points, |t| {
                        let (combo, score) = history.at(t);
                        (Some(score.into()), Some(combo))
                    });
                    println!(
                        "mania 独立盲测与客户端重播 · 分数及连击吻合 {}，连击吻合 {}",
                        ratio(check.matched, check.compared),
                        ratio(check.combos, check.combo_frames)
                    );
                }
            }
        }
        Ok(())
    }
}

/// 与 Inputs 的六档顺序一致。只对比原局和客户端独立产生的结果，
/// 连打、强击、长按中途断连和香蕉奖励均不属于这六档。
fn input_counts(mode: u8, points: &[Actual]) -> [i64; 6] {
    let mut counts = [0; 6];
    for p in points {
        let slot = match (mode, p.kind.as_str()) {
            (3, "Perfect") => 0,
            (_, "Great") => 1,
            (3, "Good") | (2, "SmallTickMiss") => 2,
            (1 | 3, "Ok") | (2, "LargeTickHit") => 3,
            (3, "Meh") | (2, "SmallTickHit") => 4,
            (_, "Miss") | (2, "LargeTickMiss") => 5,
            _ => continue,
        };
        counts[slot] += 1;
    }
    counts
}

fn compare_inputs(r: &Replay, points: &[Actual]) {
    let mut delta = input_counts(r.mode, points);
    let expected = if r.mode == 2 {
        let s = lanes::catch_statistics(r);
        [0, s.fruits, s.tiny_missed, s.droplets, s.tiny, s.missed]
    } else {
        let s = &r.recorded;
        [s.perfect, s.great, s.good, s.ok, s.meh, s.miss]
    };
    for (diff, n) in delta.iter_mut().zip(expected) {
        *diff -= i64::from(n);
    }
    let peak = points.iter().map(|p| p.combo).max().unwrap_or(0);
    println!(
        "官方重播六档差 {delta:?}，最高连击差 {}，总分差 {}",
        i64::from(peak) - i64::from(r.max_combo),
        i128::from(points.last().unwrap().score) - i128::from(r.score)
    );
}

#[test]
fn missing_scores_are_not_counted_as_successes_or_disagreements() {
    let mut r = Replay::parse(&crate::replay::test_osr(&"a".repeat(32))).unwrap();
    r.score = 0;
    r.max_combo = 0;
    let mut summary = Summary::default();
    let point = |kind: &str| Actual {
        object: String::new(),
        start: 0.,
        time: 0.,
        kind: kind.into(),
        score: 0,
        current: 0,
        combo: 0,
        rate: None,
    };
    let results = [
        "Great",
        "LargeTickHit",
        "SmallTickMiss",
        "SmallTickHit",
        "LargeTickMiss",
        "Miss",
        "ComboBreak",
        "LargeBonus",
    ]
    .map(point);
    assert_eq!(input_counts(2, &results), [0, 1, 1, 1, 1, 2]);
    assert_eq!(input_counts(1, &results), [0, 1, 0, 0, 0, 1]);
    assert_eq!(input_counts(3, &results), [0, 1, 0, 0, 0, 1]);
    summary.compare(&r, &results, |_| (None, Some(0)));
    summary.compare(&r, &results, |_| (None, None));
    assert_eq!(summary.attempts, 2);
    assert_eq!(summary.without_score, 2);
    assert_eq!((summary.frames, summary.matching_round_frames), (0, 0));
    assert_eq!(
        (summary.combos, summary.combo_frames),
        (r.frame_count(), r.frame_count())
    );
}

/// 只按物件类型和原谱顺序比较等级。物件数不同则报告数量，不把错位的两串判定硬配对。
fn compare_parts(
    rows: &[Actual],
    j: &Judgements,
    replay: &Replay,
    mut timings: Option<&mut Timings>,
) {
    for (name, part) in [
        ("HitCircle", Part::Circle),
        ("SliderHeadCircle", Part::Head),
        ("SliderRepeat", Part::Repeat(0)),
        ("SliderTick", Part::Tick),
        ("SliderTailCircle", Part::Tail),
        ("Slider", Part::Slider),
        ("Spinner", Part::Spinner),
    ] {
        let mut client = rows
            .iter()
            .filter(|p| p.object == name && (name != "Slider" || !p.kind.starts_with("Ignore")))
            .collect::<Vec<_>>();
        let mut local = j
            .events
            .iter()
            .filter(|e| {
                e.part == part || matches!((e.part, part), (Part::Repeat(_), Part::Repeat(_)))
            })
            .collect::<Vec<_>>();
        if client.len() != local.len() {
            println!(
                "{name} 数量不同 · 官方 {}，本机重演 {}",
                client.len(),
                local.len()
            );
            continue;
        }
        client.sort_by(|a, b| a.start.total_cmp(&b.start));
        local.sort_by_key(|e| e.object);
        let mut diff = 0;
        for (point, event) in client.into_iter().zip(local) {
            let grade = match point.kind.as_str() {
                "Great" => Grade::Great,
                "Ok" => Grade::Ok,
                "Meh" => Grade::Meh,
                "Miss" => Grade::Miss,
                v if v.ends_with("Miss") => Grade::Drop,
                v if v.ends_with("Hit") => Grade::Hit,
                _ => continue,
            };
            if grade != event.result {
                diff += 1;
                if diff <= 8 && std::env::var_os("OSUFUN_CHECK_DIVERGENT_ONLY").is_some() {
                    println!(
                        "物件序号 {} {name} · 官方 {grade:?} @ {:.2}，本机 {:?} @ {:.2}，目标 {:.2}",
                        event.object + 1,
                        point.time,
                        event.result,
                        event.ms,
                        point.start
                    );
                }
            } else if let Some(groups) = &mut timings {
                let hit = !matches!(grade, Grade::Miss | Grade::Drop);
                groups
                    .entry((name, hit))
                    .or_default()
                    .observe(replay, event.ms, point.time);
            }
        }
        if diff > 0 {
            println!("{name} 逐物件判定差异 {diff}");
        }
    }
}

#[test]
#[ignore = "只读指定的 .osr 样本，或显式启用的本机原生录像。每局启动临时的无界面官方回放"]
fn local_replay_check_frames() -> Result<()> {
    let flag = AtomicBool::new(false);
    let mut summary = Summary::default();
    let limit = std::env::var("OSUFUN_CHECK_LIMIT")
        .ok()
        .map(|s| s.parse::<usize>())
        .transpose()?
        .unwrap_or(8);
    ensure!((1..=4096).contains(&limit), "样本数应在 1 到 4096 之间");
    let folder = std::env::var_os("OSUFUN_REPLAY_FIXTURES");
    ensure!(
        folder.is_some() || std::env::var_os("OSUFUN_FIXTURE_LOCAL").is_some(),
        "请指定样本目录或显式选择本机曲库"
    );
    if let Some(folder) = folder {
        let host = Host::build()?;
        for path in fixtures::files(Path::new(&folder))? {
            let osr = fixtures::read_bytes(&path)?;
            let r = read_replay(&osr, &flag)?;
            if let Some(raw) = fixtures::paired(&path, &r.beatmap_md5, &flag)? {
                summary.check(&host, &osr, &raw, r);
            }
            if summary.attempts + summary.failures >= limit
                || summary.failures >= 5 && summary.attempts == 0
            {
                break;
            }
        }
    } else {
        let root = crate::lazer::Location::default().resolve()?;
        let failed_only = std::env::var("OSUFUN_CHECK_FAILED_ONLY").as_deref() == Ok("1");
        let mode = std::env::var("OSUFUN_CHECK_MODE")
            .ok()
            .map(|v| v.parse::<u8>())
            .transpose()?
            .unwrap_or(0);
        let candidates = crate::lazer::scores::mode_candidates::<1000>(&root, mode)?;
        let available = candidates.iter().filter(|p| {
            p.local
                .as_ref()
                .is_some_and(|s| !s.legacy && s.has_replay())
        });
        let count = available.clone().count();
        let adaptive = available
            .filter(|p| p.mods.iter().any(|m| m["acronym"] == "AS"))
            .count();
        println!(
            "模式 {mode}，最近 {} 局中有本机原生回放 {count} 局，含 AS {adaptive} 局",
            candidates.len()
        );
        if count == 0 {
            println!("跳过该模式，没有可读的原生回放");
            return Ok(());
        }
        let host = Host::build()?;
        for p in candidates {
            if failed_only && p.passed {
                continue;
            }
            let Some(local) = p.local.as_ref().filter(|s| !s.legacy && s.has_replay()) else {
                continue;
            };
            let Ok(osr) = local.replay_bytes(&flag) else {
                continue;
            };
            let Ok(r) = read_replay(&osr, &flag) else {
                continue;
            };
            if r.is_lazer
                && r.mode == mode
                && let Ok(raw) = local.bytes()
            {
                summary.check(&host, &osr, &raw, r);
            }
            if summary.attempts + summary.failures >= limit
                || summary.failures >= 5 && summary.attempts == 0
            {
                break;
            }
        }
    }
    if summary.attempts == 0 && summary.failures == 0 && summary.screened > 0 {
        println!("{} 局已核对，未发现需进一步重播的样本", summary.screened);
        return Ok(());
    }
    ensure!(summary.attempts > 0, "未找到可核对的原生 lazer 样本");
    println!(
        "共 {} 局，录帧分数及连击同时吻合 {}，官方结算吻合 {} 局，Rust 结算吻合 {} 局",
        summary.attempts,
        ratio(summary.both, summary.frames),
        summary.official,
        summary.rust
    );
    println!(
        "无可核对过程分数 {} 局，可核对连击的录帧吻合 {}",
        summary.without_score,
        ratio(summary.combos, summary.combo_frames)
    );
    println!(
        "官方回放与原局结算吻合的组中，录帧同时吻合 {}，另有 {} 局未完成核对",
        ratio(summary.matching_rounds_both, summary.matching_round_frames),
        summary.failures
    );
    println!(
        "按录像计分版本和当前实时倍率的结算不同 {} 局，直接使用当前实时倍率吻合 {} 局",
        summary.changed, summary.current
    );
    for ((name, hit), timing) in summary.timings {
        let kind = if hit { "命中" } else { "漏判" };
        println!(
            "{name} {kind} · 同结算同等级 {} 个，跨录帧提前 {}、延后 {}，其中偏差不超过 1 ms 有 {}，超过 20 ms 有 {}",
            timing.compared, timing.earlier, timing.later, timing.sub_ms, timing.long
        );
    }
    ensure!(summary.failures == 0, "有样本未能完成核对");
    // 原客户端重放同一条 .osr 也可能与原始游玩不同。实测只作诊断，严格门禁用独立 .checks.jsonl。
    Ok(())
}

#[test]
#[ignore = "只重播两份静音合成输入，核对导入迁移前后的 HD 倍率。需要本机无界面测试组件"]
fn replay_check_version_boundary() -> Result<()> {
    use md5::{Digest, Md5};
    const CHART: &[u8] = b"osu file format v14\n[General]\nMode:0\n[Metadata]\nTitle:Clock\nArtist:Test\nCreator:Test\nVersion:Silence\n[Difficulty]\nCircleSize:4\nOverallDifficulty:6\nApproachRate:7\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n100,50,500,1,0\n180,120,800,1,0\n240,180,1200,1,0\n256,192,1500,1,0\n";
    let host = Host::build()?;
    let mut input = crate::replay::test_modded_osr(
        &format!("{:x}", Md5::digest(CHART)),
        r#"{"mods":[{"acronym":"HD"}],"statistics":{"great":4},"maximum_statistics":{"great":4},"pauses":[]}"#,
    );
    // 相同四次输入只改文件头的版本。V1 HD 为 1.06，V2 HD 为 1.04。
    let mut latest = None;
    for (version, expected) in [(multiplier::V2 - 1, 1_060_000), (multiplier::V2, 1_040_000)] {
        input[1..5].copy_from_slice(&version.to_le_bytes());
        let mut r = Replay::parse(&input)?;
        r.score = 0;
        r.max_combo = 0;
        r.recorded = Default::default();
        let (score, j) = run(CHART, &mut r)?;
        let rows = host.play(&r, CHART, &input)?;
        assert_eq!(rows.len(), 4);
        for row in &rows {
            assert_eq!(Some(row.score), score.at(row.time));
            assert_eq!(row.combo, j.at(row.time).combo);
        }
        let final_point = rows.last().unwrap();
        assert_eq!(final_point.score, expected);
        assert_eq!(final_point.combo, 4);
        assert_eq!(
            *latest.get_or_insert(final_point.current),
            final_point.current
        );
    }
    // 下载的回放可能仍以旧版容器封装新版客户端的输入。独立宿主继续分别
    // 输出文件头倍率和当前倍率，确认选择依据与原始输入、结算字段无关。
    let mut mixed = crate::replay::test_modded_osr(
        &format!("{:x}", Md5::digest(CHART)),
        r#"{"mods":[{"acronym":"HD"}],"statistics":{"great":4},"maximum_statistics":{"great":4},"pauses":[],"client_version":"2026.726.0-lazer-windows"}"#,
    );
    mixed[1..5].copy_from_slice(&(multiplier::V2 - 1).to_le_bytes());
    let mut r = Replay::parse(&mixed)?;
    let rows = host.play(&r, CHART, &mixed)?;
    r.score = 0;
    r.recorded = Default::default();
    r.max_combo = 0;
    let (score, j) = run(CHART, &mut r)?;
    assert_eq!(rows.len(), 4);
    for row in &rows {
        assert_eq!(Some(row.current), score.at(row.time));
        assert_eq!(row.combo, j.at(row.time).combo);
    }
    assert_eq!(rows.last().unwrap().score, 1_060_000);
    assert_eq!(rows.last().unwrap().current, 1_040_000);
    Ok(())
}
