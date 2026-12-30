//! 曲库播放器只取与当前音轨匹配的谱面。所有时间点都是原曲毫秒，
//! 变速时只换算 BPM，跳转、歌词与视频共用同一条时间轴。
use crate::{
    beatmap,
    lazer::music::{Track, normalized},
    preview::{Resources, video::Video},
    storyboard::Storyboard,
};
use anyhow::{Result, bail, ensure};
use rosu_map::section::timing_points::{ControlPoints, TimingPoint};
use serde::{Deserialize, Serialize};

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Page {
    #[default]
    Playback,
    Sound,
    Atmosphere,
}
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Visuals {
    pub ambience: super::ambience::Settings,
    pub rhythm: bool,
    pub video: bool,
    pub storyboard: bool,
    pub dim: u8,
}

impl Default for Visuals {
    fn default() -> Self {
        Self {
            ambience: Default::default(),
            rhythm: true,
            video: false,
            storyboard: false,
            dim: 65,
        }
    }
}

#[derive(Default)]
pub(crate) struct Presentation {
    pub rhythm: Rhythm,
    pub video: Option<Video>,
    pub story: Option<Arc<Storyboard>>,
    pub issue: Option<String>,
}

#[derive(Default)]
pub(crate) struct Rhythm {
    tempo: Vec<TimingPoint>,
    kiai: Vec<(f64, f64)>,
}

pub(crate) struct Beat {
    pub bpm: f64,
    pub phase: f32,
    pub downbeat: bool,
    pub kiai: bool,
}

impl Rhythm {
    pub(crate) fn new(points: ControlPoints) -> Self {
        let mut kiai = Vec::new();
        let mut since = None;
        for point in points.effect_points {
            if !point.time.is_finite() {
                continue;
            }
            if point.kiai {
                since.get_or_insert(point.time.max(0.));
            } else if let Some(start) = since.take()
                && start < point.time
            {
                kiai.push((start, point.time));
            }
        }
        if let Some(start) = since {
            kiai.push((start, f64::INFINITY));
        }
        let mut tempo = points.timing_points;
        tempo.retain(|p| p.time.is_finite() && p.beat_len.is_finite() && p.beat_len > 0.);
        Self { tempo, kiai }
    }

    pub fn beat(&self, ms: f64, speed: f32) -> Option<Beat> {
        let i = self.tempo.partition_point(|p| p.time <= ms);
        let tp = self.tempo.get(i.saturating_sub(1))?;
        let beats = (ms - tp.time) / tp.beat_len;
        let k = self.kiai.partition_point(|&(_, end)| end <= ms);
        Some(Beat {
            bpm: 60_000. / tp.beat_len * f64::from(speed),
            phase: beats.rem_euclid(1.) as f32,
            downbeat: beats
                .floor()
                .rem_euclid(f64::from(tp.time_signature.numerator.get()))
                == 0.,
            kiai: self.kiai.get(k).is_some_and(|&(start, _)| start <= ms),
        })
    }

    pub fn next_kiai(&self, ms: f64, duration: f64) -> Option<f64> {
        let i = self.kiai.partition_point(|&(start, _)| start <= ms);
        self.kiai
            .get(i)
            .filter(|&&(start, _)| start < duration)
            .or_else(|| self.kiai.first())
            .map(|&(start, _)| start)
            .filter(|&start| start < duration)
    }

    // 时间轴上宁可合并过密的标记，也不为每个极短的闪烁区间创建一个元素。
    pub fn marks(&self, duration: f64) -> Vec<(f32, f32)> {
        let mut marks: Vec<(f32, f32)> = Vec::new();
        for &(start, end) in &self.kiai {
            if start >= duration {
                break;
            }
            let left = (start / duration) as f32;
            let right = (end / duration).min(1.) as f32;
            if let Some(last) = marks.last_mut()
                && left - last.1 < 1. / 192.
            {
                last.1 = right;
            } else {
                marks.push((left, right));
            }
        }
        marks
    }
}

pub(crate) fn load(
    track: &Track,
    root: &Path,
    visuals: Visuals,
    cancel: &AtomicBool,
) -> Result<Presentation> {
    let paths = track.chart_files(root, visuals.video || visuals.storyboard, cancel)?;
    read(
        Resources::Library(Arc::new(paths)),
        track.audio_name(),
        visuals,
        cancel,
    )
}

fn read(
    resources: Resources,
    audio: &str,
    visuals: Visuals,
    cancel: &AtomicBool,
) -> Result<Presentation> {
    let mut reader = resources.open()?;
    let mut charts = reader.charts()?;
    charts.sort_unstable();
    let mut budget = 48 * 1024 * 1024;
    for name in charts {
        ensure!(!cancel.load(Ordering::Relaxed), "已取消");
        let Ok(bytes) = reader.read(&name, budget.min(16 * 1024 * 1024), cancel) else {
            continue;
        };
        budget -= bytes.len() as u64;
        let Ok(mut map) = beatmap::music_metadata(&bytes, cancel) else {
            continue;
        };
        if normalized(&map.audio_file) != audio {
            continue;
        }
        let mut result = Presentation {
            rhythm: Rhythm::new(std::mem::take(&mut map.control_points)),
            ..Default::default()
        };
        if visuals.video || visuals.storyboard {
            // 故事板或视频损坏时仍可使用当前谱面的节拍信息。
            let mut load_media = || -> Result<()> {
                let script = Storyboard::for_music(&bytes, &map, &mut reader, cancel)?;
                if visuals.video
                    && let Some(spec) = script.video()
                {
                    // 视频线程只需一个已核验的本地路径。释放其余可能上万条的素材索引。
                    let source = match &resources {
                        Resources::Library(files) => {
                            let name = normalized(&spec.name);
                            let paths = files
                                .get(&name)
                                .map(|p| (name, p.clone()))
                                .into_iter()
                                .collect();
                            Resources::Library(Arc::new(paths))
                        }
                        Resources::Archive(_) => resources.clone(),
                    };
                    result.video = Some(Video::new(spec.clone(), source));
                }
                if visuals.storyboard && script.has_sprites() {
                    result.story = Some(Arc::new(script.load_images(&mut reader, None, cancel)?));
                }
                Ok(())
            };
            if let Err(e) = load_media() {
                result.issue = Some(e.to_string());
            }
        }
        ensure!(!cancel.load(Ordering::Relaxed), "已取消");
        return Ok(result);
    }
    bail!("未找到这首歌对应的谱面")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{collections::HashMap, fs};

    #[test]
    fn matching_song_controls_tempo_kiai_and_optional_layers() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let mut paths = HashMap::new();
        let script = "osu file format v14\n[General]\nAudioFilename: .\\Song.ogg\n\n[Events]\nVideo,100,\"movie.mp4\"\nSprite,Background,Centre,\"sprite.png\",320,240\n F,0,0,10000,1,1\n\n[TimingPoints]\n100,500,4,2,1,100,1,0\n600,-100,4,2,1,100,0,1\n2100,400,3,2,1,100,1,0\n3300,-100,3,2,1,100,0,1\n";
        for (name, content) in [
            (
                "a.osu",
                script.replace("Song", "other").replace(",500,", ",200,"),
            ),
            ("b.osu", script.into()),
        ] {
            let p = temp.path().join(name);
            fs::write(&p, content)?;
            paths.insert(name.to_string(), p);
        }
        let p = temp.path().join("sprite.png");
        image::RgbaImage::new(2, 2).save(&p)?;
        paths.insert("sprite.png".into(), p);
        let source = Resources::Library(Arc::new(paths));
        let cancel = AtomicBool::new(false);
        let basic = read(source.clone(), "song.ogg", Visuals::default(), &cancel)?;
        assert!(basic.story.is_none() && basic.video.is_none());
        let beat = |ms| basic.rhythm.beat(ms, 1.).unwrap();
        assert_eq!(beat(100.).bpm, 120.);
        assert!(beat(100.).downbeat && !beat(599.).kiai);
        assert!(beat(600.).kiai && !beat(2100.).kiai);
        assert_eq!(beat(800.).phase, 0.4);
        assert!(beat(3300.).kiai && beat(3300.).downbeat);
        assert_eq!(basic.rhythm.beat(2100., 1.5).unwrap().bpm, 225.);
        assert_eq!(basic.rhythm.next_kiai(600., 5000.), Some(3300.));
        assert_eq!(basic.rhythm.next_kiai(700., 3000.), Some(600.));
        assert_eq!(basic.rhythm.next_kiai(700., 500.), None);
        assert_eq!(basic.rhythm.marks(5000.), vec![(0.12, 0.42), (0.66, 1.)]);
        let visuals = Visuals {
            video: true,
            storyboard: true,
            ..Default::default()
        };
        let loaded = read(source.clone(), "song.ogg", visuals, &cancel)?;
        assert!(loaded.issue.is_none(), "{:?}", loaded.issue);
        assert!(loaded.story.unwrap().has_visuals());
        assert!(loaded.video.unwrap().missing_local());
        assert!(read(source.clone(), "absent.ogg", visuals, &cancel).is_err());
        cancel.store(true, Ordering::Relaxed);
        assert!(read(source, "song.ogg", visuals, &cancel).is_err());
        Ok(())
    }

    #[test]
    fn dense_markers_have_a_fixed_render_budget() {
        let data = Rhythm {
            kiai: (0..25_000)
                .map(|i| (f64::from(i) * 2., f64::from(i) * 2. + 1.))
                .collect(),
            ..Default::default()
        };
        assert!(data.marks(50000.).len() <= 192);
        assert_eq!(data.next_kiai(405., 50000.), Some(406.));
        assert!(data.beat(500., 1.).is_none());
    }

    #[test]
    #[ignore = "Read timing and optional background assets from the local lazer library"]
    fn local_music_effects() -> Result<()> {
        let cancel = AtomicBool::new(false);
        let library = crate::lazer::music::scan(Default::default(), &cancel)?;
        let mut checked = 0;
        let mut found = (false, false);
        for t in library.tracks.iter().take(180) {
            let Ok(basic) = load(t, &library.root, Visuals::default(), &cancel) else {
                continue;
            };
            checked += 1;
            assert!(basic.story.is_none() && basic.video.is_none());
            let paths = t.chart_files(&library.root, true, &cancel)?;
            let video = !found.0
                && paths
                    .keys()
                    .any(|s| s.ends_with(".mp4") || s.ends_with(".avi"));
            let storyboard = !found.1 && paths.keys().any(|s| s.ends_with(".osb"));
            if !video && !storyboard {
                continue;
            }
            let loaded = read(
                Resources::Library(Arc::new(paths)),
                t.audio_name(),
                Visuals {
                    video,
                    storyboard,
                    ..Default::default()
                },
                &cancel,
            )?;
            let movie = loaded.video.is_some_and(|v| !v.missing_local());
            let board = loaded.story.is_some_and(|s| s.has_visuals());
            if movie || board {
                println!(
                    "sid={} video={movie} story={board} tempo={} kiai={}",
                    t.sid,
                    loaded.rhythm.tempo.len(),
                    loaded.rhythm.kiai.len()
                );
                found.0 |= movie;
                found.1 |= board;
            }
            if found.0 && found.1 && checked >= 12 {
                break;
            }
        }
        println!("{checked} songs checked");
        ensure!(checked > 0, "no playable charts");
        Ok(())
    }
}
