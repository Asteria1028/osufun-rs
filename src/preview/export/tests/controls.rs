//! 真实编码回归只用合成静音谱面。除了解码帧数也核对容器声明，防止自定义帧率被编码器改写。
use super::*;
use std::{
    process::Command,
    time::{Duration, Instant},
};

fn verify(ffmpeg: &Path, file: &Path, fps: u32, frames: u64) -> Result<()> {
    let mut cmd = Command::new(ffmpeg);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let result = cmd
        .args(["-nostdin", "-hide_banner", "-i"])
        .arg(file)
        .args(["-map", "0:v:0", "-f", "null", "-", "-progress", "pipe:1"])
        .output()?;
    let metadata = String::from_utf8_lossy(&result.stderr);
    ensure!(result.status.success(), "帧验证失败 {metadata}");
    let stream = metadata
        .lines()
        .find(|s| s.contains("Video:"))
        .context("无视频流")?;
    ensure!(
        stream.contains(&format!("{fps} fps")) && stream.contains("bt709"),
        "格式不符 {stream}"
    );
    let trace = String::from_utf8_lossy(&result.stdout);
    let actual = trace
        .lines()
        .filter_map(|line| line.strip_prefix("frame="))
        .next_back()
        .context("解码未完成")?
        .trim()
        .parse::<u64>()?;
    assert_eq!(actual, frames);
    println!("{frames} frames · {stream}");
    Ok(())
}

#[test]
#[ignore = "需要 FFmpeg。实际编码并回解高刷新率、质量、码率和显存回退"]
fn local_movie_export_controls() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let ffmpeg = ffmpeg()?;
    let recording = silent(&temp.path().join("chart.osz"))?;
    let clip = Clip {
        start: 1000.,
        end: 1280.,
    };
    let encoder = match std::env::var("OSUFUN_TEST_ENCODER").as_deref() {
        Ok("nvenc") => Encoder::Nvenc,
        Ok("qsv") => Encoder::Qsv,
        Ok("amf") => Encoder::Amf,
        _ => Encoder::Software,
    };
    for (fps, speed, mbps, quality) in [(160, Speed::Balanced, 32, 0), (320, Speed::Quality, 0, 17)]
    {
        let options = Settings {
            height: 720,
            fps,
            encoder,
            music: false,
            hits: false,
            encoding: Encoding {
                speed,
                mbps,
                quality,
                memory_mib: 128,
            },
            ..Default::default()
        };
        let target = temp.path().join(format!("custom-{fps}.mp4"));
        let clock = clip.clock(&recording.track.data, recording.media.chart.duration, fps)?;
        let progress = Progress::default();
        Export {
            options: &options,
            clip,
            target: &target,
            ffmpeg: &ffmpeg,
            progress: &progress,
        }
        .render(recording.clone(), None)?;
        assert_eq!(progress.current.load(Ordering::Acquire), clock.frames);
        verify(&ffmpeg, &target, fps, clock.frames)?;
    }

    // 4K 混帧的最低预算大于 128 MiB。明确选择显卡时提示，自动模式可用 CPU 完成。
    let mut options = Settings {
        height: 2160,
        fps: 10,
        music: false,
        hits: false,
        encoder: Encoder::Software,
        renderer: Renderer::Gpu,
        encoding: Encoding {
            memory_mib: 128,
            speed: Speed::Fast,
            ..Default::default()
        },
        ..Default::default()
    };
    options.style.effects.samples = 2;
    let target = temp.path().join("fallback.mp4");
    let run = |options: &Settings| {
        let p = Progress::default();
        Export {
            options,
            clip,
            target: &target,
            ffmpeg: &ffmpeg,
            progress: &p,
        }
        .render(recording.clone(), None)?;
        Ok::<_, anyhow::Error>(p.total.load(Ordering::Acquire))
    };
    let error = run(&options).expect_err("不足的显存预算必须被拒绝");
    assert!(error.is::<gpu::DrawError>(), "{error:#}");
    assert!(!target.exists());
    options.renderer = Renderer::Auto;
    let count = run(&options)?;
    verify(&ffmpeg, &target, options.fps, count)
}

#[test]
#[ignore = "需要 FFmpeg。开始写帧后取消，不得保留半成品和临时文件"]
fn local_movie_cancel_during_encoding() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path().join("render");
    std::fs::create_dir(&dir)?;
    let recording = silent(&temp.path().join("chart.osz"))?;
    let target = dir.join("cancel.mp4");
    let ffmpeg = ffmpeg()?;
    for renderer in [Renderer::Cpu, Renderer::Auto] {
        let p = Progress::default();
        let options = Settings {
            renderer,
            encoder: Encoder::Software,
            fps: 160,
            height: 720,
            music: false,
            hits: false,
            ..Default::default()
        };
        let export = Export {
            options: &options,
            clip: Clip::full(recording.media.chart.duration),
            target: &target,
            ffmpeg: &ffmpeg,
            progress: &p,
        };
        std::thread::scope(|scope| {
            let worker = scope.spawn(|| export.render(recording.clone(), None));
            let start = Instant::now();
            while p.current.load(Ordering::Acquire) < 2
                && !worker.is_finished()
                && start.elapsed() < Duration::from_secs(30)
            {
                std::thread::sleep(Duration::from_millis(2));
            }
            p.cancel.store(true, Ordering::Release);
            let error = worker.join().unwrap().expect_err("取消后不应写入成片");
            assert!(p.current.load(Ordering::Acquire) >= 2, "{error:#}");
            println!("cancel {renderer:?}: {error:#}");
        });
        assert!(!target.exists());
        assert_eq!(dir.read_dir()?.count(), 0);
    }
    Ok(())
}
