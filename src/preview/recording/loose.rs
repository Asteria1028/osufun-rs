//! 单个难度文件与录像的只读配对。不修改谱面目录，也不把脚本里的资源名当磁盘路径。
use super::{Beatmap, Reader, Resources, matches_chart};
use crate::lazer::music::normalized;
use anyhow::{Context, Result, ensure};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

type Files = HashMap<String, PathBuf>;

/// 音轨、打击音和背景由本次 reader 读入。没有精灵需要重新解码时，
/// 后续复盘只会再读原谱和视频，不让整个下载目录的文件名跟随播放器常驻。
pub(super) fn playback(
    source: &Resources,
    hash: &str,
    story: Option<&super::Storyboard>,
) -> Resources {
    let Resources::Library(all) = source else {
        return source.clone();
    };
    if all.len() <= 2 || story.is_some_and(super::Storyboard::has_sprites) {
        return source.clone();
    }
    let mut files = Files::new();
    let mut keep = |name: String| {
        if let Some(path) = all.get(&name) {
            files.insert(name, path.clone());
        }
    };
    keep(format!("{hash}.osu"));
    if let Some(video) = story.and_then(super::Storyboard::video) {
        keep(normalized(&video.name));
    }
    Resources::Library(Arc::new(files))
}

/// 先验明难度版本，再收集同层素材的文件名。与曲库一样按名称表读取，
/// 避免恶意文件名向上访问，也不递归遍历用户的下载目录。
pub(super) fn open(
    path: &Path,
    hash: &str,
    cancel: &AtomicBool,
) -> Result<(Resources, Vec<u8>, Beatmap)> {
    ensure!(!cancel.load(Ordering::Relaxed), "已取消");
    let path = std::path::absolute(path).context("无法定位原谱文件")?;
    let info = fs::symlink_metadata(&path).context("无法读取原谱文件")?;
    ensure!(
        info.is_file() && (1..=crate::download::CHART_FILE_LIMIT).contains(&info.len()),
        "请选择不超过 16 MiB 的普通 .osu 文件"
    );
    let key = format!("{hash}.osu");
    let mut files = Files::from([(key.clone(), path.clone())]);
    let raw = Reader::Library(&files).read(&key, crate::download::CHART_FILE_LIMIT, cancel)?;
    ensure!(
        matches_chart(&raw, hash),
        "所选 .osu 与回放记录的版本不同，请选择游玩时的原始难度文件"
    );
    let map = crate::beatmap::decode::<Beatmap>(&raw, cancel)?;
    // 没有故事板时只需要一张背景。若途中发现同名外置脚本，再扩展到其他图片。
    let cover = normalized(&map.background_file);
    let sprites = needs_sprites(&raw);
    if assets(&path, &mut files, &cover, sprites, cancel)? {
        files.retain(|name, _| name.ends_with(".osu"));
        assets(&path, &mut files, &cover, true, cancel)?;
    }
    Ok((Resources::Library(Arc::new(files)), raw, map))
}

/// 这里只判断是否可能有精灵，具体解析仍由故事板负责。不确定时保留素材。
fn needs_sprites(raw: &[u8]) -> bool {
    let Ok(text) = std::str::from_utf8(raw) else {
        return true;
    };
    let mut in_events = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            if line == "[Variables]" {
                return true;
            }
            in_events = line == "[Events]";
        } else if in_events
            && line
                .split_once(',')
                .is_some_and(|(op, _)| matches!(op.trim(), "4" | "6" | "Sprite" | "Animation"))
        {
            return true;
        }
    }
    false
}

fn assets(
    chart: &Path,
    files: &mut Files,
    cover: &str,
    sprites: bool,
    cancel: &AtomicBool,
) -> Result<bool> {
    let Some(parent) = chart.parent() else {
        return Ok(false);
    };
    let Ok(entries) = fs::read_dir(parent) else {
        return Ok(false);
    };
    let stem = chart
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    let shared = stem
        .strip_suffix(']')
        .and_then(|s| s.rsplit_once(" ["))
        .map_or(stem, |p| p.0);
    let mut budget = 2 * 1024 * 1024usize;
    for entry in entries.take(8192).flatten() {
        ensure!(!cancel.load(Ordering::Relaxed), "已取消");
        let name = entry.file_name();
        let Some(text) = name.to_str() else { continue };
        if text.contains(['/', '\\', ':']) || text.trim() != text {
            continue;
        }
        let Some((base, ext)) = text.rsplit_once('.') else {
            continue;
        };
        match ext.to_ascii_lowercase().as_str() {
            "png" | "jpg" | "jpeg" | "webp" | "bmp" => {
                if !sprites
                    && !text.eq_ignore_ascii_case(cover)
                    && (text.is_ascii() || normalized(text) != cover)
                {
                    continue;
                }
            }
            "mp3" | "ogg" | "wav" | "flac" | "m4a" | "opus" | "mp4" | "avi" | "mkv" | "webm"
            | "mov" | "flv" | "m4v" | "wmv" => {}
            // 避免在下载目录里把另一首歌的唯一 .osb 误当作配套故事板。
            "osb" if base.eq_ignore_ascii_case(stem) || base.eq_ignore_ascii_case(shared) => {}
            _ => continue,
        }
        if !entry.file_type().is_ok_and(|t| t.is_file()) {
            continue;
        }
        if !sprites && ext.eq_ignore_ascii_case("osb") {
            return Ok(true);
        }
        let key = normalized(text);
        let path = entry.path();
        let Some(left) = budget.checked_sub(key.len() + path.as_os_str().len()) else {
            break;
        };
        budget = left;
        // Linux 目录允许同名不同大小写。冲突时保持确定的选择顺序。
        files
            .entry(key)
            .and_modify(|old| {
                if path < *old {
                    old.clone_from(&path)
                }
            })
            .or_insert(path);
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        lazer::Location,
        preview::recording::{Recording, compare},
        replay::test_osr,
    };
    use md5::{Digest, Md5};

    const RAW:&[u8]=b"osu file format v14\r\n[Metadata]\r\nTitle:Signal\r\nVersion:Hard\r\n[Difficulty]\r\nCircleSize:4\r\nOverallDifficulty:5\r\n[Events]\r\n0,0,\"Cover.png\",0,0\r\n[HitObjects]\r\n100,50,500,1,0\r\n";
    fn hash() -> String {
        format!("{:x}", Md5::digest(RAW))
    }

    #[test]
    #[ignore = "合成媒体目录和单难度，反复配对并验证关闭释放"]
    fn local_loose_inventory() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("Signal [Hard].osu");
        fs::write(&path, RAW)?;
        for i in 0..4096 {
            fs::write(tmp.path().join(format!("unused-{i:05}.jpg")), [])?;
        }
        let cancel = AtomicBool::new(false);
        let replay = test_osr(&hash());
        let mut files = 0;
        let started = std::time::Instant::now();
        for _ in 0..8 {
            let rec = Recording::load(&replay, Location::default(), Some(&path), &cancel)?;
            let Resources::Library(paths) = &rec.media.archive else {
                unreachable!()
            };
            files = paths.len();
            assert_eq!(files, 1);
            let weak = Arc::downgrade(paths);
            drop(rec);
            assert!(weak.upgrade().is_none());
        }
        println!(
            "4096 sibling files, retained {files}, eight opens {:?}",
            started.elapsed()
        );
        Ok(())
    }

    #[test]
    fn loose_map_requires_the_exact_file_and_rechecks_it_for_comparison() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("Signal [Hard].OSU");
        fs::write(&path, RAW)?;
        let png = tmp.path().join("cover.PNG");
        image::RgbaImage::new(9, 4).save_with_format(&png, image::ImageFormat::Png)?;
        let cancel = AtomicBool::new(false);
        let replay = test_osr(&hash());
        let rec = Recording::load(&replay, Location::default(), Some(&path), &cancel)?;
        assert_eq!(rec.track().title, "Signal");
        assert_eq!(rec.media.chart.notes.len(), 1);
        assert!(rec.media.background.is_some() && rec.media.audio.is_none());
        assert_eq!(
            compare::read_chart(&rec.media.archive, &hash(), &cancel)?,
            RAW
        );
        fs::write(&path, [RAW, b"\n"].concat())?;
        assert!(compare::read_chart(&rec.media.archive, &hash(), &cancel).is_err());
        let retry = Recording::load(&replay, Location::default(), Some(&path), &cancel);
        assert!(retry.err().unwrap().is::<super::super::MapUnavailable>());
        Ok(())
    }

    #[test]
    fn images_are_still_available_after_toggling_a_loose_storyboard() -> Result<()> {
        use crate::preferences::ReplayOptions;
        let root = tempfile::tempdir()?;
        let chart = root.path().join("scene.osu");
        let with_sprites = String::from_utf8(RAW.to_vec())?.replace(
            "[Events]",
            "[Events]\r\nSprite,Overlay,Centre,\"sprite.png\",320,240\r\n F,0,0,2000,1",
        );
        fs::write(&chart, &with_sprites)?;
        image::RgbaImage::new(2, 3).save(root.path().join("sprite.png"))?;
        fs::write(root.path().join("cover.png"), [])?;
        let r = test_osr(&format!("{:x}", Md5::digest(with_sprites.as_bytes())));
        let cancel = AtomicBool::new(false);
        let loaded = Recording::with_options(
            &r,
            Location::default(),
            Some(&chart),
            ReplayOptions {
                storyboard: false,
                ..Default::default()
            },
            &cancel,
        )?;
        let story = loaded.track().storyboard.as_ref().unwrap();
        assert!(!story.has_visuals() && story.has_sprites());
        let mut reader = loaded.media.archive.open()?;
        let active = story
            .without_images()
            .load_images(&mut reader, None, &cancel)?;
        assert!(active.has_visuals());
        Ok(())
    }

    #[test]
    fn only_sibling_assets_and_matching_storyboard_are_listed() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let dir = tmp.path().join("maps");
        fs::create_dir_all(dir.join("nested"))?;
        let path = dir.join("Creator - Signal (Demo) [Hard].osu");
        fs::write(&path, RAW)?;
        fs::write(tmp.path().join("other.wav"), [0; 2])?;
        for name in [
            "another.osu",
            "Creator - Signal (Demo).osb",
            "random.osb",
            "nested/frame.png",
            "cover.png",
            "settings.json",
            "effect.WAV",
        ] {
            fs::write(dir.join(name), [0; 2])?;
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(tmp.path().join("other.wav"), dir.join("linked.wav"))?;
        let cancel = AtomicBool::new(false);
        let (source, _, _) = open(&path, &hash(), &cancel)?;
        let mut reader = source.open()?;
        assert_eq!(reader.names().len(), 4);
        for name in [
            "../other.wav",
            "linked.wav",
            "settings.json",
            "random.osb",
            "nested/frame.png",
            "another.osu",
        ] {
            assert!(reader.read(name, 1024, &cancel).is_err(), "{name}");
        }
        assert_eq!(reader.read("effect.wav", 2, &cancel)?, [0; 2]);
        assert!(open(&dir, &hash(), &cancel).is_err());
        cancel.store(true, Ordering::Release);
        assert!(open(&path, &hash(), &cancel).is_err());
        Ok(())
    }
}
