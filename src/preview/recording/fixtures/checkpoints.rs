//! 可选的同名 .checks.jsonl。先重演，再读独立记录，不允许它参与计算。
//! 每一行指定谱面毫秒 ms 及至少一个预期值。允许倒序给出，方便复测回拖。
use super::{Path, Replay, Result, ensure};
use std::io::{BufRead, BufReader, Read};

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Check {
    ms: f32,
    score: Option<u64>,
    score_visible: Option<bool>,
    // 旧版标准模式专用的独立过程分数。
    legacy_score: Option<u64>,
    // 标准模式的转盘奖励累计次数，以清空结算后的录像独立重演。
    spinner_awards: Option<[u32; 2]>,
    // 太鼓两个档位依次对应连打点和大加分。mania 断按单列，不能把尾 Miss 当作断按。
    drum_bonus: Option<[u32; 2]>,
    hold_breaks: Option<u32>,
    combo: Option<u32>,
    accuracy: Option<f64>,
    rate: Option<f32>,
    // MAX、300、200、100、50、Miss。太鼓与接水果沿用操作回放的档位顺序。
    results: Option<[u32; 6]>,
}

pub(super) struct At {
    pub score: Option<u64>,
    pub legacy_score: Option<u64>,
    pub spinner_awards: Option<[u32; 2]>,
    pub drum_bonus: Option<[u32; 2]>,
    pub hold_breaks: Option<u32>,
    pub combo: Option<u32>,
    pub accuracy: Option<f64>,
    pub rate: Option<f32>,
    pub results: Option<[u32; 6]>,
}

pub(super) fn compare(path: &Path, replay: &Replay, read: impl Fn(f32) -> At) -> Result<usize> {
    let file = path.with_extension("checks.jsonl");
    let info = match file.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        other => other?,
    };
    const LIMIT: u64 = 2 * 1024 * 1024;
    ensure!(
        info.is_file() && info.len() <= LIMIT,
        "核对文件应为 2 MiB 以内的普通文件"
    );
    let mut input = BufReader::new(std::fs::File::open(file)?.take(LIMIT + 1));
    let count = check_lines(&mut input, replay.last_ms, read)?;
    ensure!(input.into_inner().limit() != 0, "核对文件超过读取上限");
    Ok(count)
}

fn check_lines(input: impl BufRead, last: f32, read: impl Fn(f32) -> At) -> Result<usize> {
    let mut rows = 0;
    for (i, line) in input.lines().enumerate() {
        let line = line?;
        let n = i + 1;
        ensure!(n <= 32768 && line.len() <= 1024, "核对行数或长度超限");
        if line.trim().is_empty() {
            continue;
        }
        let c = serde_json::from_str::<Check>(&line)
            .map_err(|_| anyhow::anyhow!("第 {n} 行核对记录格式无效"))?;
        ensure!(
            (0. ..=last).contains(&c.ms)
                && (c.score.is_some()
                    || c.score_visible.is_some()
                    || c.legacy_score.is_some()
                    || c.spinner_awards.is_some()
                    || c.drum_bonus.is_some()
                    || c.hold_breaks.is_some()
                    || c.combo.is_some()
                    || c.accuracy.is_some()
                    || c.results.is_some()
                    || c.rate.is_some()),
            "第 {n} 行时刻无效或缺少核对字段"
        );
        let value = read(c.ms);
        ensure!(
            c.score_visible.is_none_or(|v| v == value.score.is_some()),
            "第 {n} 行过程分数可见性不符"
        );
        ensure!(
            c.score.is_none() || value.score == c.score,
            "第 {n} 行分数有差异或不可核对"
        );
        ensure!(
            c.spinner_awards.is_none() || value.spinner_awards == c.spinner_awards,
            "第 {n} 行转盘奖励次数有差异或不可核对"
        );
        ensure!(
            c.drum_bonus.is_none() || value.drum_bonus == c.drum_bonus,
            "第 {n} 行太鼓奖励次数有差异或不可核对"
        );
        ensure!(
            c.hold_breaks.is_none() || value.hold_breaks == c.hold_breaks,
            "第 {n} 行长按断按次数有差异或不可核对"
        );
        ensure!(
            c.legacy_score.is_none() || value.legacy_score == c.legacy_score,
            "第 {n} 行旧版独立计分有差异或不可核对"
        );
        ensure!(
            c.combo.is_none() || value.combo == c.combo,
            "第 {n} 行连击有差异或不可核对"
        );
        ensure!(
            c.results.is_none() || value.results == c.results,
            "第 {n} 行判定有差异或不可核对"
        );
        if let Some(expected) = c.accuracy {
            ensure!(
                (0.0..=1.0).contains(&expected)
                    && value
                        .accuracy
                        .is_some_and(|v| (v - expected).abs() <= 0.000001),
                "第 {n} 行准确率有差异或不可核对"
            );
        }
        if let Some(rate) = c.rate {
            ensure!(
                rate > 0. && value.rate.is_some_and(|v| (v - rate).abs() <= 0.0001),
                "第 {n} 行倍率有差异或不可核对"
            );
        }
        rows += 1;
    }
    ensure!(rows > 0, "核对文件没有有效记录");
    Ok(rows)
}

#[test]
fn check_unordered_observations_without_filling_missing_values() {
    let run = |s: &str| {
        check_lines(s.as_bytes(), 2000., |ms| At {
            score: Some((ms * 2.) as u64),
            legacy_score: None,
            spinner_awards: None,
            drum_bonus: None,
            hold_breaks: None,
            combo: Some(2),
            accuracy: (ms > 0.).then_some(0.9875),
            rate: Some(1.25),
            results: None,
        })
    };
    let good = r#"{"ms":2000,"combo":2,"rate":1.25,"accuracy":0.9875}
{"ms":500,"score":1000}"#;
    assert_eq!(run(good).unwrap(), 2);
    for wrong in [
        "",
        r#"{"ms":2000}"#,
        r#"{"ms":900,"combo":1}"#,
        r#"{"ms":0,"accuracy":0}"#,
        r#"{"ms":500,"accuracy":98.75}"#,
        r#"{"ms":500,"accuracy":0.9876}"#,
        r#"{"ms":500,"score":999}"#,
        r#"{"ms":500,"score_visible":false}"#,
        r#"{"ms":500,"legacy_score":1000}"#,
        r#"{"ms":500,"spinner_awards":[0,0]}"#,
        r#"{"ms":500,"drum_bonus":[0,0]}"#,
        r#"{"ms":500,"hold_breaks":0}"#,
        r#"{"ms":500,"rate":1.24}"#,
        r#"{"ms":800,"results":[0,0,0,0,0,0]}"#,
        r#"{"ms":2001,"score":4002}"#,
        r#"{"ms":1000,"score":2000,"unexpected":5}"#,
    ] {
        assert!(run(wrong).is_err());
    }
}
