//! 离线回放音轨。只读已加载的本机音频与判定音，不接触播放设备或实时播放器开关。
use crate::preview::{
    Media,
    audio::original::Original,
    recording::ReplayTrack,
    sounds::{HZ, Sounds},
};
use anyhow::{Context, Result, ensure};
use std::{
    io::Write,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

const CHANNELS: u16 = 2;
const FRAME_BYTES: u16 = CHANNELS * 4;
const MAX_SECONDS: f64 = 2. * 60. * 60.;
const BLOCK_FRAMES: usize = 4096;

pub(super) struct Spec<'a> {
    pub media: &'a Media,
    pub track: &'a ReplayTrack,
    pub start_ms: f64,
    pub duration_secs: f64,
    pub music: bool,
    pub hits: bool,
    pub path: &'a Path,
    pub cancel: &'a AtomicBool,
}

fn check(cancel: &AtomicBool) -> Result<()> {
    ensure!(!cancel.load(Ordering::Relaxed), "已取消音频导出");
    Ok(())
}

pub(super) fn write(spec: Spec<'_>) -> Result<bool> {
    check(spec.cancel)?;
    let replay = &spec.track.data;
    let last = f64::from(replay.last_ms);
    ensure!(
        spec.start_ms.is_finite() && (0.0..last).contains(&spec.start_ms),
        "音频起点超出回放范围"
    );
    ensure!(
        spec.duration_secs.is_finite()
            && spec.duration_secs > 0.
            && spec.duration_secs <= MAX_SECONDS,
        "音频导出最长支持两小时，请缩短片段"
    );
    if !spec.music && !spec.hits {
        return Ok(false);
    }
    // 起点是谱面时间，长度则来自实际视频帧数。只取整一次，避免动态变速逐段累积偏差。
    let frames = (spec.duration_secs * f64::from(HZ)).round().max(1.) as u32;
    let real_end = replay.real_time(spec.start_ms) + f64::from(frames) * 1000. / f64::from(HZ);
    let end_ms = replay.map_time(real_end).min(last);
    let story = spec.track.options.storyboard;
    let hits = spec.hits
        && spec
            .track
            .sounds
            .audible_between(spec.start_ms, end_ms, story);
    let bgm = match spec.media.audio.as_ref().filter(|_| spec.music) {
        Some(data) => crate::preview::audio::music(data, spec.start_ms, spec.cancel)?,
        None => None,
    };
    check(spec.cancel)?;
    if !hits && bgm.is_none() {
        return Ok(false);
    }
    let bank = if hits {
        spec.track.sounds.clone()
    } else {
        Arc::new(Sounds::default())
    };
    let source = Original::with_switches(
        replay.clone(),
        bank,
        spec.start_ms,
        bgm,
        Some((hits, hits && story)),
    );
    // 从临时文件原子交付。取消或磁盘写满时析构会清除半成品，已有的同名文件不会被覆盖。
    let dir = spec.path.parent().context("音频临时目录无效")?;
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    stream(file.as_file_mut(), source, frames, spec.cancel).context("无法写入回放音频")?;
    check(spec.cancel)?;
    file.persist_noclobber(spec.path)
        .context("无法保存回放音频")?;
    Ok(true)
}

fn header(frames: u32) -> Result<Vec<u8>> {
    // IEEE float WAV 保留混音余量和左右声道，fact 记录每声道的采样帧数。
    let bytes = frames
        .checked_mul(u32::from(FRAME_BYTES))
        .context("音频文件过大")?;
    let riff_size = bytes.checked_add(50).context("音频文件过大")?;
    let mut out = Vec::with_capacity(58);
    out.extend(b"RIFF");
    out.extend(riff_size.to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(18u32.to_le_bytes());
    out.extend(3u16.to_le_bytes());
    out.extend(CHANNELS.to_le_bytes());
    out.extend(HZ.to_le_bytes());
    out.extend((HZ * u32::from(FRAME_BYTES)).to_le_bytes());
    out.extend(FRAME_BYTES.to_le_bytes());
    out.extend(32u16.to_le_bytes());
    out.extend(0u16.to_le_bytes());
    out.extend(b"fact");
    out.extend(4u32.to_le_bytes());
    out.extend(frames.to_le_bytes());
    out.extend(b"data");
    out.extend(bytes.to_le_bytes());
    Ok(out)
}

fn stream(
    out: &mut impl Write,
    samples: impl Iterator<Item = f32>,
    frames: u32,
    cancel: &AtomicBool,
) -> Result<()> {
    check(cancel)?;
    out.write_all(&header(frames)?)?;
    let mut buffer = [0; BLOCK_FRAMES * FRAME_BYTES as usize];
    let mut remaining = frames as usize;
    let mut samples = samples.fuse();
    while remaining > 0 {
        check(cancel)?;
        let n = remaining.min(BLOCK_FRAMES);
        let block = &mut buffer[..n * usize::from(FRAME_BYTES)];
        // 视频末帧按帧率取整，超出音轨的不足一帧部分补静音，不加速或截短整条音轨。
        for dst in block.as_chunks_mut::<4>().0 {
            let sample = samples.next().unwrap_or_default();
            *dst = if sample.is_finite() {
                sample.to_le_bytes()
            } else {
                [0; 4]
            };
        }
        out.write_all(block)?;
        remaining -= n;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{lazer::Location, preview::recording::Recording, replay::test_modded_osr};
    use rodio::Source;
    use std::fs;

    // 自制 PCM16 方脉冲与静音。背景声左右反相，单声道打击音则左右同相。
    fn pulse(frames: u32, at: u32, right: i16) -> Vec<u8> {
        let mut bytes = b"RIFF".to_vec();
        bytes.extend((36 + frames * 4).to_le_bytes());
        bytes.extend(b"WAVEfmt ");
        bytes.extend(16u32.to_le_bytes());
        bytes.extend([1, 0, 2, 0]);
        bytes.extend(HZ.to_le_bytes());
        bytes.extend((HZ * 4).to_le_bytes());
        bytes.extend(b"\x04\0\x10\0data");
        bytes.extend((frames * 4).to_le_bytes());
        bytes.resize(44 + (at * 4) as usize, 0);
        for _ in 0..32 {
            bytes.extend(8192i16.to_le_bytes());
            bytes.extend(right.to_le_bytes());
        }
        bytes.resize(44 + (frames * 4) as usize, 0);
        bytes
    }

    fn fixture(mods: &str) -> Result<Recording> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("pulses.osz");
        let raw = b"osu file format v14\n[General]\nAudioFilename: pulse.wav\n[Difficulty]\nCircleSize:4\nOverallDifficulty:5\n[Events]\nSample,2200,0,\"click.wav\",100\n[TimingPoints]\n0,500,4,2,1,75,1,0\n[HitObjects]\n100,50,500,1,0,0:0:0:60:click.wav\n180,120,820,1,0,0:0:0:60:click.wav\n240,180,1230,1,0,0:0:0:60:click.wav\n256,192,1530,1,0,0:0:0:60:click.wav\n434,250,3900,1,0,0:0:0:60:click.wav\n";
        let mut zip = zip::ZipWriter::new(fs::File::create(&path)?);
        let opts = zip::write::SimpleFileOptions::default();
        zip.start_file("chart.osu", opts)?;
        zip.write_all(raw)?;
        zip.start_file("click.wav", opts)?;
        zip.write_all(&pulse(256, 0, 8192))?;
        zip.start_file("pulse.wav", opts)?;
        zip.write_all(&pulse(HZ, HZ / 4, -8192))?;
        zip.finish()?;
        let hash = crate::beatmap::md5_hex(raw);
        let bytes = test_modded_osr(&hash, mods);
        Recording::load(
            &bytes,
            Location::default(),
            Some(&path),
            &AtomicBool::new(false),
        )
    }

    fn samples(path: &Path) -> Result<Vec<f32>> {
        let source = crate::music::decoder::file(fs::File::open(path)?)?;
        assert_eq!(
            (source.channels().get(), source.sample_rate().get()),
            (2, HZ)
        );
        Ok(source.collect())
    }

    fn first_pulse(values: &[f32]) -> usize {
        values
            .as_chunks::<2>()
            .0
            .iter()
            .position(|[l, _]| l.abs() > 0.01)
            .expect("缺少脉冲")
    }

    #[test]
    fn variable_and_constant_rates_align_after_fractional_seek_without_a_device() -> Result<()> {
        let dir = tempfile::tempdir()?;
        for acronym in ["WU", "WD", "AS", "DT", "NC", "HT", "DC"] {
            let json = format!(r#"{{"mods":[{{"acronym":"{acronym}"}}]}}"#);
            let r = fixture(&json)?;
            let start_ms = 652.25;
            let path = dir.path().join(format!("{acronym}.wav"));
            assert!(write(Spec {
                media: &r.media,
                track: &r.track,
                start_ms,
                duration_secs: 0.8,
                music: false,
                hits: true,
                path: &path,
                cancel: &AtomicBool::new(false)
            })?);
            let output = samples(&path)?;
            let replay = &r.track.data;
            let ms = r.track.judgements.first_event(1).unwrap().ms;
            let expected = (replay.real_time(f64::from(ms)) - replay.real_time(start_ms))
                * f64::from(HZ)
                / 1000.;
            let actual = first_pulse(&output) as f64;
            assert!(
                (actual - expected).abs() < 3.,
                "{acronym} {actual} vs {expected}"
            );
            assert_eq!(output.len(), 70560);
            assert!(output.as_chunks::<2>().0.iter().all(|v| v[0] == v[1]));
        }
        Ok(())
    }

    #[test]
    #[ignore = "需要 FFmpeg，实际编码和回解带方脉冲的 MP4"]
    fn local_movie_audio_clock() -> Result<()> {
        use crate::preview::export::{Clip, Encoder, Export, Progress, Settings, ffmpeg};
        let dir = tempfile::tempdir()?;
        let ffmpeg = ffmpeg()?;
        for (acronym, fps) in [("DT", 120), ("HT", 30), ("WU", 60), ("WD", 60), ("AS", 60)] {
            let r = fixture(&format!(r#"{{"mods":[{{"acronym":"{acronym}"}}]}}"#))?;
            let target = dir.path().join(format!("{acronym}.mp4"));
            let clip = Clip {
                start: 652.25,
                end: 1800.,
            };
            let options = Settings {
                height: 720,
                fps,
                music: false,
                hits: true,
                encoder: Encoder::Software,
                ..Default::default()
            };
            Export {
                options: &options,
                clip,
                target: &target,
                ffmpeg: &ffmpeg,
                progress: &Progress::default(),
            }
            .render(r.clone(), None)?;
            // 一次回解音视频，验证实际封装后的帧数、AAC 起始延迟和片段内的时钟漂移。
            let decoded = std::process::Command::new(&ffmpeg)
                .args(["-nostdin", "-hide_banner", "-loglevel", "error", "-i"])
                .arg(&target)
                .args(["-map", "0:v:0", "-f", "null", "-", "-progress", "pipe:2"])
                .args([
                    "-map", "0:a:0", "-ac", "2", "-ar", "44100", "-f", "f32le", "pipe:1",
                ])
                .output()?;
            let log = String::from_utf8_lossy(&decoded.stderr);
            ensure!(decoded.status.success(), "{acronym}: {log}");
            let frames = log
                .lines()
                .filter_map(|s| s.strip_prefix("frame="))
                .next_back()
                .and_then(|s| s.trim().parse::<u64>().ok());
            let data = &r.track.data;
            let clock = clip.clock(data, r.media.chart.duration, fps)?;
            assert_eq!(frames, Some(clock.frames));
            let pcm = decoded.stdout.as_chunks::<8>().0;
            let length = (clock.frames * u64::from(HZ)).div_ceil(u64::from(fps));
            assert!(
                (pcm.len() as u64).abs_diff(length) <= 1024,
                "{acronym} 音频时长异常"
            );
            let mut last = None;
            let mut pulses = Vec::new();
            for (i, frame) in pcm.iter().enumerate() {
                let level = f32::from_le_bytes(frame[..4].try_into().unwrap()).abs();
                if level > 0.03 && last.is_none_or(|prev| i - prev > HZ as usize / 50) {
                    pulses.push(i);
                    last = Some(i);
                }
            }
            assert_eq!(pulses.len(), 3, "{acronym}: {pulses:?}");
            let mut max_delta = 0_f64;
            for (i, sample) in pulses.into_iter().enumerate() {
                let ms = r.track.judgements.first_event(i + 1).unwrap().ms;
                let expected =
                    data.real_time(f64::from(ms)) - data.real_time(f64::from(clip.start));
                let actual = sample as f64 * 1000. / f64::from(HZ);
                max_delta = max_delta.max((actual - expected).abs());
            }
            eprintln!(
                "{acronym} 720p{fps} · {} 帧 · 最大偏差 {max_delta:.3} ms",
                clock.frames
            );
            assert!(max_delta < 1000. / f64::from(fps));
        }
        Ok(())
    }

    #[test]
    fn background_and_hits_are_independent_and_disabled_intervals_leave_no_file() -> Result<()> {
        let mut r = fixture(r#"{"mods":[]}"#)?;
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("clip.wav");
        let run = |r: &Recording, start_ms, duration_secs, music, hits| {
            write(Spec {
                media: &r.media,
                track: &r.track,
                start_ms,
                duration_secs,
                music,
                hits,
                path: &path,
                cancel: &AtomicBool::new(false),
            })
        };
        assert!(!run(&r, 0., 1., false, false)?);
        assert!(!run(&r, 2500., 0.1, true, true)?);
        assert!(!path.exists());
        assert!(run(&r, 120., 0.8, true, false)?);
        let pcm = samples(&path)?;
        assert!(first_pulse(&pcm).abs_diff(5733) < 3);
        assert!(pcm.as_chunks::<2>().0.iter().all(|v| v[0] == -v[1]));
        fs::remove_file(&path)?;
        r.track.options.hits = false;
        r.track.options.storyboard = false;
        r.track.sync_effects();
        assert!(run(&r, 0., 1.25, true, true)?);
        let pcm = samples(&path)?;
        assert!(
            pcm.as_chunks::<2>()
                .0
                .iter()
                .any(|[l, r]| *l > 0.01 && *r > 0.01)
        );
        assert!(
            pcm.as_chunks::<2>()
                .0
                .iter()
                .any(|[l, r]| *l > 0.01 && *r < -0.01)
        );
        fs::remove_file(&path)?;
        assert!(!run(&r, 2100., 0.2, false, true)?);
        r.track.options.storyboard = true;
        assert!(run(&r, 2100., 0.2, false, true)?);
        assert!(first_pulse(&samples(&path)?).abs_diff(4410) < 3);
        Ok(())
    }

    #[test]
    fn invalid_cancelled_or_colliding_exports_never_replace_a_file() -> Result<()> {
        let r = fixture(r#"{"mods":[]}"#)?;
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("existing.wav");
        let run = |start_ms, duration_secs, cancel| {
            write(Spec {
                media: &r.media,
                track: &r.track,
                start_ms,
                duration_secs,
                music: false,
                hits: true,
                path: &path,
                cancel: &AtomicBool::new(cancel),
            })
        };
        assert!(run(0., 1., true).is_err());
        assert!(run(-1., 1., false).is_err());
        assert!(run(0., MAX_SECONDS + 0.01, false).is_err());
        assert!(run(0., f64::NAN, false).is_err());
        assert!(!path.exists());
        fs::write(&path, b"keep")?;
        assert!(run(0., 0.8, false).is_err());
        assert_eq!(fs::read(&path)?, b"keep");
        assert_eq!(fs::read_dir(dir.path())?.count(), 1);
        Ok(())
    }

    #[test]
    fn bounded_wave_blocks_preserve_length_and_pad_silence() -> Result<()> {
        let max_frames = (MAX_SECONDS * f64::from(HZ)) as u32;
        let h = header(max_frames)?;
        assert_eq!(h.len(), 58);
        assert_eq!(u32::from_le_bytes(h[54..58].try_into()?), max_frames * 8);
        assert!(header(u32::MAX).is_err());
        let mut bytes = Vec::new();
        let cancel = AtomicBool::new(false);
        stream(
            &mut bytes,
            [0.25, -0.25, f32::NAN, f32::INFINITY].into_iter(),
            7,
            &cancel,
        )?;
        assert_eq!(bytes.len(), 58 + 7 * 8);
        assert!(bytes[66..].iter().all(|v| *v == 0));
        bytes.clear();
        let samples = std::iter::from_fn(|| {
            cancel.store(true, Ordering::Relaxed);
            Some(0.)
        });
        assert!(stream(&mut bytes, samples, 100_000, &cancel).is_err());
        assert_eq!(bytes.len(), 58 + BLOCK_FRAMES * 8);
        Ok(())
    }
}
