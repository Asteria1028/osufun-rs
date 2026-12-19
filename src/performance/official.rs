//! Run the user's installed osu!lazer calculator outside GPUI. The two embedded
//! files are our adapter only. Game assemblies stay in the client installation.
use super::*;
use std::{
    io::{Read, Write},
    os::windows::process::CommandExt,
    path::Path,
    process::{Command, Stdio},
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

pub(super) fn calculate(
    bytes: &[u8],
    play: &Play,
    exe: Option<&Path>,
    out: &mut Analysis,
) -> Result<()> {
    let root = exe
        .and_then(crate::preferences::environment::rules_root)
        .context("找不到客户端或官方规则集")?;
    let temp = tempfile::tempdir()?;
    let adapter = temp.path().join("LazerPerformance.dll");
    fs::write(
        &adapter,
        include_bytes!(concat!(env!("OUT_DIR"), "/LazerPerformance.dll")),
    )?;
    fs::write(
        temp.path().join("LazerPerformance.runtimeconfig.json"),
        include_bytes!(concat!(
            env!("OUT_DIR"),
            "/LazerPerformance.runtimeconfig.json"
        )),
    )?;
    let chart = temp.path().join("beatmap.osu");
    fs::write(&chart, bytes)?;
    let request = serde_json::json!({
        "ruleset_id":play.ruleset_id, "passed":play.passed, "mods":play.mods, "statistics":play.statistics,
        "maximum_statistics":play.maximum_statistics,"total_score":play.total_score,
        "max_combo":play.max_combo, "accuracy":play.accuracy, "legacy_total_score":play.legacy_total_score
    });
    let host = std::path::PathBuf::from(std::env::var_os("ProgramFiles").context("无法定位 .NET")?)
        .join("dotnet/dotnet.exe");
    let mut child = Command::new(host)
        .arg(adapter)
        .arg(root)
        .arg(chart)
        .current_dir(temp.path())
        .env("DOTNET_CLI_TELEMETRY_OPTOUT", "1")
        .creation_flags(0x08000000)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("需要 .NET 10 运行时")?;
    let start = Instant::now();
    let wrote = child
        .stdin
        .take()
        .unwrap()
        .write_all(request.to_string().as_bytes());
    loop {
        if let Some(status) = child.try_wait()? {
            ensure!(status.success(), "官方规则集未能处理此成绩");
            break;
        }
        if start.elapsed() > Duration::from_secs(15) || wrote.is_err() {
            let _ = child.kill();
            let _ = child.wait();
            anyhow::bail!("官方规则集计算超时或进程提前退出")
        }
        thread::sleep(Duration::from_millis(20));
    }
    let mut data = String::new();
    child
        .stdout
        .take()
        .unwrap()
        .take(8192)
        .read_to_string(&mut data)?;
    let result: Output = serde_json::from_str(data.lines().last().context("计算器未返回数据")?)?;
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
    out.note = "本机官方规则集计算。FC 和 SS 是假设成绩，不计入账号总 PP。".into();
    Ok(())
}
