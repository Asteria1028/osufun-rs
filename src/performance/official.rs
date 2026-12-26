//! 在独立进程中运行 osu!lazer 的计算器。程序只嵌入自己的适配器和运行时配置，
//! 计算所需的游戏程序集从用户安装的客户端目录加载。
use super::*;
use std::{
    io::{BufWriter, Read, Seek, Write},
    path::Path,
    process::Stdio,
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};

#[derive(Deserialize)]
struct Output {
    version: String,
    stars: f64,
    combo: u32,
    pp: f64,
    fc: f64,
    perfect: f64,
    parts: Option<[f64; 5]>,
}

pub(crate) fn run<T: serde::de::DeserializeOwned>(
    dir: &Path,
    root: &Path,
    request: serde_json::Value,
    cancel: &AtomicBool,
) -> Result<T> {
    ensure!(!cancel.load(Ordering::Relaxed), "已取消");
    let adapter = dir.join("LazerPerformance.dll");
    fs::write(
        &adapter,
        include_bytes!(concat!(env!("OUT_DIR"), "/LazerPerformance.dll")),
    )?;
    fs::write(
        dir.join("LazerPerformance.runtimeconfig.json"),
        include_bytes!(concat!(
            env!("OUT_DIR"),
            "/LazerPerformance.runtimeconfig.json"
        )),
    )?;
    // 双向都用临时文件。即使运行时启动卡住，大请求也不会堵在写管道上，
    // 父进程仍能响应取消并回收子进程。
    let mut input = tempfile::tempfile_in(dir)?;
    {
        let mut writer = BufWriter::new(&mut input);
        serde_json::to_writer(&mut writer, &request)?;
        writer.flush()?;
    }
    drop(request);
    input.rewind()?;
    let output = dir.join("result.json");
    ensure!(!cancel.load(Ordering::Relaxed), "已取消");
    let mut child = crate::platform::dotnet()?
        .arg(adapter)
        .arg(root)
        .arg(dir)
        .current_dir(dir)
        .stdin(input)
        .stdout(fs::File::create(&output)?)
        .stderr(Stdio::null())
        .spawn()
        .context("需要 .NET 10 运行时")?;
    let start = Instant::now();
    loop {
        let error = match child.try_wait() {
            Ok(Some(status)) => {
                ensure!(status.success(), "官方规则集计算失败");
                break;
            }
            Err(error) => error.into(),
            Ok(None) if cancel.load(Ordering::Relaxed) => anyhow::anyhow!("已取消"),
            Ok(None) if start.elapsed() > Duration::from_secs(15) => {
                anyhow::anyhow!("官方规则集计算超时")
            }
            Ok(None) => {
                thread::sleep(Duration::from_millis(20));
                continue;
            }
        };
        let _ = child.kill();
        let _ = child.wait();
        return Err(error);
    }
    let mut data = String::new();
    fs::File::open(output)?
        .take(65536)
        .read_to_string(&mut data)?;
    Ok(serde_json::from_str(
        data.lines().last().context("计算器未返回数据")?,
    )?)
}

/// Start the installed rulesets once per set, never once per difficulty.
pub(crate) fn stars(
    charts: &[Option<(u8, Vec<u8>)>],
    mods: &[Vec<serde_json::Value>; 4],
    exe: Option<&Path>,
    cancel: &AtomicBool,
) -> Result<Vec<Option<[f32; 2]>>> {
    let root = exe
        .and_then(crate::preferences::environment::rules_root)
        .context("找不到客户端或官方规则集")?;
    let temp = tempfile::tempdir()?;
    let mut modes = Vec::with_capacity(charts.len());
    for (index, chart) in charts.iter().enumerate() {
        ensure!(!cancel.load(Ordering::Relaxed), "已取消");
        if let Some((_, bytes)) = chart {
            fs::write(temp.path().join(format!("{index}.osu")), bytes)?;
        }
        modes.push(chart.as_ref().map(|(mode, _)| *mode));
    }
    let request = serde_json::json!({"modes": modes, "mods": mods});
    run(temp.path(), &root, request, cancel)
}

pub(super) fn calculate(
    bytes: &[u8],
    play: &Play,
    exe: Option<&Path>,
    out: &mut Analysis,
    cancel: &AtomicBool,
) -> Result<()> {
    ensure!(!cancel.load(Ordering::Relaxed), "已取消");
    let root = exe
        .and_then(crate::preferences::environment::rules_root)
        .context("找不到客户端或官方规则集")?;
    let temp = tempfile::tempdir()?;
    fs::write(temp.path().join("beatmap.osu"), bytes)?;
    let request = serde_json::json!({
        "ruleset_id":play.ruleset_id, "passed":play.passed, "mods":play.mods, "statistics":play.statistics,
        "maximum_statistics":play.maximum_statistics,"total_score":play.total_score,
        "max_combo":play.max_combo, "accuracy":play.accuracy, "legacy_total_score":play.legacy_total_score
    });
    let result: Output = run(temp.path(), &root, request, cancel)?;
    ensure!(
        result.pp >= 0.
            && result.fc >= 0.
            && result.perfect >= 0.
            && result.stars > 0.
            && result.combo > 0,
        "计算结果不完整"
    );
    out.pp = result.pp;
    out.stars = result.stars;
    out.max_combo = result.combo;
    out.perfect = result.perfect;
    out.fc = result.fc;
    out.parts.clear();
    if let Some(parts) = result.parts {
        out.parts = ["瞄准", "速度", "读谱", "精度", "手电"]
            .into_iter()
            .zip(parts)
            .filter(|(_, v)| *v > 0.)
            .collect();
    }
    out.engine = format!("osu!lazer {}", result.version.trim_end_matches("-lazer"));
    out.note = "假设满连和全准度的成绩不会计入账号总 PP。".into();
    Ok(())
}
