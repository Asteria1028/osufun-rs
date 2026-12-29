//! 只在加载回放时读取和解码采样。音频线程以谱面采样帧为单位混音，
//! 不依赖绘制帧率，也不会在暂停、跳转时收到过期的打击事件。
use super::{
    Beatmap, Reader,
    recording::judgement::{Judgements, Part},
};
use crate::{
    lazer::music::normalized, preferences::ReplayOptions, skin::Skin, storyboard::Storyboard,
};
use anyhow::{Result, ensure};
use rodio::{
    Source,
    conversions::{ChannelCountConverter, SampleRateConverter},
};
use rosu_map::section::hit_objects::{
    HitObjectKind,
    hit_samples::{HitSampleInfo, HitSampleInfoName},
};
use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

pub(super) const SAMPLE_RATE: rodio::SampleRate = rodio::SampleRate::new(44_100).unwrap();
pub(super) const CHANNELS: rodio::ChannelCount = rodio::ChannelCount::new(2).unwrap();
pub(super) const HZ: u32 = SAMPLE_RATE.get();
// 解码器逐包报告 span。固定格式的本机音轨应在所有包之间保留重采样相位，
// 否则 48 kHz → 44.1 kHz 每包分别舍入会在长曲里逐渐偏离打击音。
pub(super) fn stereo(source: impl Source<Item = f32>) -> impl Iterator<Item = f32> {
    let channels = source.channels();
    let rate = source.sample_rate();
    let frames = SampleRateConverter::new(source, rate, SAMPLE_RATE, channels);
    ChannelCountConverter::new(frames, channels, CHANNELS).fuse()
}
fn mono(source: impl Source<Item = f32>) -> impl Iterator<Item = f32> {
    let mut pcm = stereo(source);
    std::iter::from_fn(move || Some(0.5 * (pcm.next()? + pcm.next()?)))
}

const POLYPHONY: usize = 32;
const MAX_CUES: usize = 500_000;
fn frame(ms: impl Into<f64>) -> u64 {
    (ms.into() * f64::from(HZ) / 1000.).round() as u64
}

#[derive(Clone, Copy)]
struct Cue {
    start: u64,
    // 0 为一次性采样，非零表示需要持续到该采样帧。
    until: u64,
    sample: usize,
    gain: f32,
    story: bool,
}

// 同一采样帧的声音在混音前已全部入队。按开关和持续类型各保留最后一组声部，
// 防止大量重合的采样在音频回调里反复挤出彼此，拖慢播放时钟。
fn prepare_cues(cues: &mut Vec<Cue>) {
    cues.sort_by_key(|c| c.start);
    cues.reverse();
    let mut last = None;
    let mut counts = [0; 4];
    cues.retain(|cue| {
        if last != Some(cue.start) {
            counts = [0; 4];
            last = Some(cue.start);
        }
        let group = usize::from(cue.story) * 2 + usize::from(cue.until != 0);
        counts[group] += 1;
        counts[group] <= POLYPHONY
    });
    cues.reverse();
    cues.shrink_to_fit();
}

#[derive(Default)]
pub(super) struct Sounds {
    pcm: Vec<Vec<f32>>,
    cues: Vec<Cue>,
    // (持续音下标, 截至该处最晚的结束帧)，跳到后半段时跳过已结束的滑条。
    sustained: Vec<(usize, u64)>,
    hits: AtomicBool,
    story: AtomicBool,
}

pub(super) struct Timeline<'a> {
    pub map: &'a Beatmap,
    pub chart: &'a super::Chart,
    pub events: &'a Judgements,
    pub replay: &'a crate::replay::Replay,
}

impl Sounds {
    pub(super) fn build(
        timeline: Timeline<'_>,
        skin: Option<&Skin>,
        story: Option<&Storyboard>,
        reader: &mut Reader<'_>,
        cancel: &AtomicBool,
    ) -> Result<Self> {
        let Timeline {
            map,
            chart,
            events,
            replay,
        } = timeline;
        let mut bank = Bank {
            files: reader
                .names()?
                .into_iter()
                .filter(|n| n.len() <= 1024)
                .map(|n| (normalized(&n), n))
                .collect(),
            cache: HashMap::new(),
            pcm: Vec::new(),
            budget: 8 * 1024 * 1024,
            encoded_left: 96 * 1024 * 1024,
            skin,
            reader,
            cancel,
        };
        let mut cues = Vec::new();
        let mut spins = 0usize;
        for event in &events.events {
            ensure!(!cancel.load(Ordering::Relaxed), "已取消");
            if cues.len() >= MAX_CUES {
                break;
            }
            if matches!(
                event.result,
                super::recording::judgement::Grade::Miss | super::recording::judgement::Grade::Drop
            ) && events.at(event.ms.next_down()).combo >= 20
                && events.at(event.ms).combo == 0
                && let Some(sample) = bank.special("combobreak")
            {
                cues.push(Cue {
                    start: frame(event.ms),
                    until: 0,
                    sample,
                    gain: 0.55,
                    story: false,
                });
            }
            let obj = &map.hit_objects[event.object];
            if event.part == Part::Spinner
                && let Some(sample) = bank.special("spinnerspin")
            {
                let note = &chart.notes[event.object];
                let frames = replay.frames();
                let start = frames
                    .partition_point(|f| f.ms < note.start)
                    .saturating_sub(1);
                let mut hold = None;
                for input in frames[start..].iter().take_while(|f| f.ms < note.end) {
                    spins += 1;
                    if spins > 4_000_000 || cues.len() >= MAX_CUES {
                        break;
                    }
                    if input.buttons != 0 {
                        hold.get_or_insert(input.ms.max(note.start));
                    } else if let Some(ms) = hold.take() {
                        cues.push(Cue {
                            start: frame(ms),
                            until: frame(input.ms),
                            sample,
                            gain: 0.42,
                            story: false,
                        });
                    }
                }
                if let Some(ms) = hold {
                    cues.push(Cue {
                        start: frame(ms),
                        until: frame(note.end),
                        sample,
                        gain: 0.42,
                        story: false,
                    });
                }
            }
            if !event.sound {
                continue;
            }

            let tick = event.part == Part::Tick;
            let mut ms = event.ms;
            let samples = if let HitObjectKind::Slider(s) = &obj.kind {
                if event.part == Part::Tail {
                    ms = ms.max(chart.notes[event.object].end);
                }
                if tick {
                    &obj.samples
                } else {
                    s.node_samples
                        .get(event.node)
                        .filter(|v| !v.is_empty())
                        .unwrap_or(&obj.samples)
                }
            } else {
                &obj.samples
            };
            for info in samples.iter().take(if tick { 1 } else { 4 }) {
                if info.is_layered && skin.is_some_and(|s| !s.layered_hitsounds()) {
                    continue;
                }
                if let Some(sample) = bank.hit(info, tick) {
                    cues.push(Cue {
                        until: 0,
                        start: frame(ms),
                        sample,
                        gain: info.volume.clamp(0, 100) as f32 / 100.,
                        story: false,
                    });
                }
            }
        }
        // 只在重演器记录的跟随区间播放持续音，断手立即停止，重新跟上后重新起音。
        for &(object, start, end) in &events.tracking {
            ensure!(!cancel.load(Ordering::Relaxed), "已取消");
            if cues.len() >= MAX_CUES {
                break;
            }
            if frame(start) >= frame(end) {
                continue;
            }
            let samples = &map.hit_objects[object].samples;
            for (idx, info) in samples.iter().enumerate().take(4) {
                let kind = if info.name == HitSampleInfo::HIT_WHISTLE {
                    "sliderwhistle"
                } else if idx == 0 {
                    "sliderslide"
                } else {
                    continue;
                };
                if let Some(sample) = bank.standard(info, kind) {
                    cues.push(Cue {
                        start: frame(start),
                        until: frame(end),
                        sample,
                        gain: info.volume.clamp(0, 100) as f32 / 180.,
                        story: false,
                    });
                }
            }
        }
        if let Some(story) = story {
            for sound in story.samples() {
                ensure!(!cancel.load(Ordering::Relaxed), "已取消");
                if cues.len() >= MAX_CUES {
                    break;
                }
                if let Some(sample) = bank.decode(&normalized(&sound.name), None) {
                    cues.push(Cue {
                        until: 0,
                        start: frame(sound.ms),
                        sample,
                        gain: sound.volume.clamp(0., 1.),
                        story: true,
                    });
                }
            }
        }
        prepare_cues(&mut cues);
        let mut last = 0;
        let sustained = cues
            .iter()
            .enumerate()
            .filter_map(|(i, c)| {
                last = last.max(c.until);
                (c.until > 0).then_some((i, last))
            })
            .collect();
        let out = Self {
            pcm: bank.pcm,
            cues,
            sustained,
            ..Default::default()
        };
        Ok(out)
    }
    pub(super) fn apply(&self, options: &ReplayOptions) {
        self.hits.store(options.hits, Ordering::Relaxed);
        self.story.store(options.storyboard, Ordering::Relaxed);
    }
    pub(super) fn is_empty(&self) -> bool {
        self.cues.is_empty()
    }
    pub(super) fn count(&self) -> usize {
        self.cues.len()
    }

    /// 与 Mix 跳转时相同，一次性采样仅取区间内的新触发，持续音允许跨过起点。
    pub(super) fn audible_between(&self, start: f64, end: f64, story: bool) -> bool {
        let (start, end) = (frame(start), frame(end));
        if start >= end {
            return false;
        }
        let enabled = |cue: &Cue| cue.gain > 0. && (!cue.story || story);
        let lo = self.cues.partition_point(|cue| cue.start < start);
        let hi = self.cues.partition_point(|cue| cue.start < end);
        if self.cues[lo..hi].iter().any(enabled) {
            return true;
        }
        let before = self.sustained.partition_point(|&(index, _)| index < lo);
        self.sustained[..before]
            .iter()
            .rev()
            .take_while(|&&(_, latest)| latest > start)
            .any(|&(index, _)| self.cues[index].until > start && enabled(&self.cues[index]))
    }
}

struct Bank<'a, 'b> {
    files: HashMap<String, String>,
    cache: HashMap<String, Option<usize>>,
    pcm: Vec<Vec<f32>>,
    budget: usize,
    encoded_left: usize,
    skin: Option<&'a Skin>,
    reader: &'a mut Reader<'b>,
    cancel: &'a AtomicBool,
}
impl Bank<'_, '_> {
    fn hit(&mut self, info: &HitSampleInfo, tick: bool) -> Option<usize> {
        let sound = match &info.name {
            _ if tick => "slidertick",
            HitSampleInfoName::File(file) => return self.decode(&normalized(file), None),
            HitSampleInfoName::Default(name) => name.to_lowercase_str(),
        };
        self.standard(info, sound)
    }
    fn special(&mut self, name: &str) -> Option<usize> {
        self.decode(name, None)
            .or_else(|| self.decode(name, Some(name)))
    }
    fn standard(&mut self, info: &HitSampleInfo, sound: &str) -> Option<usize> {
        let base = format!("{}-{sound}", info.bank);
        let name = if let Some(suffix) = info.suffix {
            format!("{base}{suffix}")
        } else {
            base.clone()
        };
        if info.custom_sample_bank > 0
            && let Some(sample) = self.decode(&name, None)
        {
            return Some(sample);
        }
        self.decode(&base, Some(sound))
    }

    fn decode(&mut self, name: &str, fallback: Option<&str>) -> Option<usize> {
        if name.is_empty() || name.len() > 1024 {
            return None;
        }
        let key = if fallback.is_some() {
            format!("skin:{name}")
        } else {
            format!("map:{name}")
        };
        if let Some(&hit) = self.cache.get(&key) {
            return hit;
        }
        if fallback.is_none()
            && (self.cache.len() >= 512 || self.budget == 0 || self.encoded_left == 0)
        {
            return None;
        }
        let data = if fallback.is_some() {
            self.skin.and_then(|skin| skin.sample(name))
        } else {
            self.files
                .get(name)
                .or_else(|| {
                    ["wav", "ogg", "mp3"]
                        .iter()
                        .find_map(|ext| self.files.get(&format!("{name}.{ext}")))
                })
                .and_then(|path| {
                    self.reader
                        .read(
                            path,
                            self.encoded_left.min(4 * 1024 * 1024) as u64,
                            self.cancel,
                        )
                        .ok()
                })
                .inspect(|bytes| self.encoded_left -= bytes.len())
                .map(Arc::new)
        };
        let pcm = data
            .and_then(|bytes| {
                let source = crate::music::decoder::bytes(super::AudioData(bytes), None).ok()?;
                if !(8000..=192000).contains(&source.sample_rate().get())
                    || !(1..=8).contains(&source.channels().get())
                {
                    return None;
                }
                let limit = self.budget.min(HZ as usize * 12);
                let mut pcm = Vec::new();
                let mut source = mono(source);
                while pcm.len() <= limit {
                    if self.cancel.load(Ordering::Relaxed) {
                        return None;
                    }
                    let count = (limit + 1 - pcm.len()).min(4096);
                    let before = pcm.len();
                    pcm.extend(source.by_ref().take(count));
                    if pcm.len() - before < count {
                        break;
                    }
                }
                // 超长素材也消耗实际解码预算，避免对每个文件都重复解码 12 秒再丢弃。
                self.budget = self.budget.saturating_sub(pcm.len());
                if pcm.len() > limit || pcm.is_empty() {
                    return None;
                }
                pcm.shrink_to_fit();
                Some(pcm)
            })
            .or_else(|| fallback.map(|sound| percussion(name, sound)));
        let idx = pcm.map(|pcm| {
            self.pcm.push(pcm);
            self.pcm.len() - 1
        });
        self.cache.insert(key, idx);
        idx
    }
}

// 没有谱面和皮肤采样时，用短促的衰减脉冲和噪声生成本工具自己的打击声。
fn percussion(bank: &str, kind: &str) -> Vec<f32> {
    let (freq, decay, noise) = match kind {
        "sliderslide" | "sliderwhistle" | "spinnerspin" => {
            let pitch = match kind {
                "sliderwhistle" => 910.,
                "spinnerspin" => 135.,
                _ => 250.,
            };
            return (0..HZ / 5)
                .map(|n| {
                    let phase = std::f32::consts::TAU * n as f32 / HZ as f32;
                    (phase * pitch + 0.65 * (phase * 40.).sin()).sin() * 0.09
                        + (phase * 2100.).sin() * 0.01
                })
                .collect();
        }
        "combobreak" => (260., 18., 0.7),
        "hitclap" => (1180., 45., 0.82),
        "hitfinish" => (480., 15., 0.61),
        "hitwhistle" => (1780., 36., 0.06),
        "slidertick" => (1500., 122., 0.14),
        _ => (740., 70., 0.21),
    };
    let pitch = if bank.starts_with("soft") {
        1.23
    } else if bank.starts_with("drum") {
        0.56
    } else {
        1.
    };
    let mut rng = 0x1cba8223u32;
    (0..(HZ as f32 * 6. / decay) as usize)
        .map(|i| {
            let t = i as f32 / HZ as f32;
            rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
            let random = (rng as i32) as f32 / i32::MAX as f32;
            let pulse =
                (std::f32::consts::TAU * freq * pitch * t + 2. * (1. - (-180. * t).exp())).sin();
            ((1. - noise) * pulse + noise * random) * (-t * decay).exp() * 0.79
        })
        .collect()
}

pub(super) struct Mix {
    bank: Arc<Sounds>,
    /// 固定为 (打击音，故事板音效) 时不修改或依赖播放器共享的原子开关。
    pub(super) switches: Option<(bool, bool)>,
    frame: u64,
    end: u64,
    next: usize,
    voices: Vec<Cue>,
    music: Option<Box<dyn Iterator<Item = f32> + Send>>,
    right: Option<f32>,
}

impl Mix {
    pub(super) fn new(
        bank: Arc<Sounds>,
        start: f64,
        end: f32,
        music: Option<Box<dyn Iterator<Item = f32> + Send>>,
    ) -> Self {
        let frame = frame(start);
        let next = bank.cues.partition_point(|c| c.start < frame);
        let mut voices = Vec::with_capacity(POLYPHONY);
        let prior = bank.sustained.partition_point(|&(i, _)| i < next);
        for &(i, last) in bank.sustained[..prior].iter().rev() {
            if last <= frame {
                break;
            }
            if bank.cues[i].until > frame {
                voices.push(bank.cues[i]);
            }
            if voices.len() == POLYPHONY {
                break;
            }
        }
        voices.reverse();
        Self {
            bank,
            switches: None,
            frame,
            end: self::frame(end),
            next,
            voices,
            music,
            right: None,
        }
    }
    fn music(&mut self) -> f32 {
        self.music.as_mut().and_then(|m| m.next()).unwrap_or(0.)
    }
}

impl Iterator for Mix {
    type Item = f32;
    fn next(&mut self) -> Option<f32> {
        if let Some(right) = self.right.take() {
            return Some(right);
        }
        if self.frame >= self.end {
            return None;
        }
        let (hits, story) = self.switches.unwrap_or_else(|| {
            (
                self.bank.hits.load(Ordering::Relaxed),
                self.bank.story.load(Ordering::Relaxed),
            )
        });
        let active = |cue: &Cue| if cue.story { story } else { hits };
        while let Some(&cue) = self
            .bank
            .cues
            .get(self.next)
            .filter(|c| c.start <= self.frame)
        {
            self.next += 1;
            if !active(&cue) && cue.until == 0 {
                continue;
            }
            if self.voices.len() == POLYPHONY {
                // 保留顺序，优先淘汰最早的一次性音效，以免密集打击打断滑条持续音。
                let oldest = self
                    .voices
                    .iter()
                    .position(|v| v.until == 0 || !active(v))
                    .unwrap_or(0);
                self.voices.remove(oldest);
            }
            self.voices.push(cue);
        }
        let mut fx = 0.;
        self.voices.retain(|cue| {
            let pcm = &self.bank.pcm[cue.sample];
            let position = (self.frame - cue.start) as usize;
            let enabled = active(cue);
            if cue.until != 0 {
                if self.frame >= cue.until {
                    return false;
                }
                if enabled {
                    fx += pcm[position % pcm.len()] * cue.gain;
                }
                return true;
            }
            if !enabled {
                return false;
            }
            if let Some(&v) = pcm.get(position) {
                fx += v * cue.gain;
                true
            } else {
                false
            }
        });
        self.frame += 1;
        let left = self.music();
        let right = self.music();
        let mix = |s: f32| (s + fx * 0.8).clamp(-1.5, 1.5);
        self.right = Some(mix(right));
        Some(mix(left))
    }
}
impl Source for Mix {
    fn current_span_len(&self) -> Option<usize> {
        None
    }
    fn channels(&self) -> rodio::ChannelCount {
        CHANNELS
    }
    fn sample_rate(&self) -> rodio::SampleRate {
        SAMPLE_RATE
    }
    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{lazer::Location, preview::recording::Recording};
    use std::{fs::File, io::Write};

    #[test]
    fn packet_boundaries_do_not_reset_resampling_or_discard_right_channel() {
        // 250 个 48kHz 立体声包，合计 6 秒。只有右声道有值。
        struct Packets(usize);
        impl Iterator for Packets {
            type Item = f32;
            fn next(&mut self) -> Option<f32> {
                self.0 = self.0.checked_sub(1)?;
                Some(if self.0.is_multiple_of(2) { 1. } else { 0. })
            }
        }
        impl Source for Packets {
            fn current_span_len(&self) -> Option<usize> {
                Some(1152 * 2)
            }
            fn channels(&self) -> rodio::ChannelCount {
                CHANNELS
            }
            fn sample_rate(&self) -> rodio::SampleRate {
                rodio::SampleRate::new(48_000).unwrap()
            }
            fn total_duration(&self) -> Option<Duration> {
                None
            }
        }
        let mut audio = mono(Packets(250 * 1152 * 2));
        assert_eq!(audio.next(), Some(0.5));
        assert!((audio.count() + 1).abs_diff(6 * HZ as usize) <= 1);
    }

    #[test]
    fn simultaneous_cues_keep_latest_voices_without_starving_other_layers() {
        let template = Cue {
            start: 9,
            sample: 0,
            until: 0,
            gain: 1.,
            story: false,
        };
        let mut cues = vec![
            Cue {
                story: true,
                ..template
            },
            Cue {
                until: 700,
                ..template
            },
        ];
        cues.extend((0..5000).map(|sample| Cue { sample, ..template }));
        cues.push(Cue {
            start: 1,
            ..template
        });
        prepare_cues(&mut cues);
        assert_eq!(cues.len(), POLYPHONY + 3);
        assert_eq!(cues[0].start, 1);
        assert!(cues[1].story);
        assert_eq!(cues[2].until, 700);
        assert_eq!(cues[3].sample, 5000 - POLYPHONY);
        assert_eq!(cues.last().unwrap().sample, 4999);
    }

    #[test]
    fn samples_at_exact_frames_gated_independently_and_no_stale_voice_on_seek() {
        let sounds = Arc::new(Sounds {
            pcm: vec![vec![1., 0.5, 0.25]],
            cues: vec![
                Cue {
                    until: 0,
                    start: 4410,
                    sample: 0,
                    gain: 0.5,
                    story: false,
                },
                Cue {
                    until: 0,
                    start: 4411,
                    sample: 0,
                    gain: 1.,
                    story: true,
                },
            ],
            ..Default::default()
        });
        let mut options = ReplayOptions::default();
        sounds.apply(&options);
        let mut out = Mix::new(sounds.clone(), 0., 200., None);
        assert!(out.by_ref().take(8820).all(|v| v == 0.));
        assert_eq!((out.next(), out.next()), (Some(0.4), Some(0.4)));
        options.hits = false;
        sounds.apply(&options);
        assert_eq!((out.next(), out.next()), (Some(0.8), Some(0.8)));
        options.storyboard = false;
        sounds.apply(&options);
        assert_eq!(out.next(), Some(0.));
        sounds.apply(&ReplayOptions::default());
        assert!(Mix::new(sounds.clone(), 101., 200., None).all(|v| v == 0.));
        assert_eq!(Mix::new(sounds, 100., 200., None).next(), Some(0.4));
    }

    #[test]
    fn sustained_samples_restore_their_phase_and_end_exactly_on_release() {
        let bank = Arc::new(Sounds {
            pcm: vec![vec![0.25, 0.75]],
            cues: vec![Cue {
                start: 0,
                until: 4412,
                sample: 0,
                gain: 1.,
                story: false,
            }],
            sustained: vec![(0, 4412)],
            ..Default::default()
        });
        bank.apply(&ReplayOptions::default());
        let mut mix = Mix::new(bank.clone(), 100., 110., None);
        assert_eq!((mix.next(), mix.next()), (Some(0.2), Some(0.2)));
        assert_eq!((mix.next(), mix.next()), (Some(0.6), Some(0.6)));
        assert!(mix.all(|v| v == 0.));
        assert!(Mix::new(bank, 105., 110., None).all(|v| v == 0.));
    }

    #[test]
    fn original_chart_and_embedded_samples_follow_hit_results() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("test.osz");
        let raw=b"osu file format v14\n[Difficulty]\nCircleSize:4\nOverallDifficulty:5\n[TimingPoints]\n0,500,4,2,1,75,1,0\n[HitObjects]\n100,50,500,1,0,0:0:0:40:click.wav\n180,120,800,1,10\n15,20,1400,1,0\n";
        let mut zip = zip::ZipWriter::new(File::create(&path)?);
        let options = zip::write::SimpleFileOptions::default();
        zip.start_file("test.osu", options)?;
        zip.write_all(raw)?;
        zip.start_file("CLICK.wav", options)?;
        let mut wav = b"RIFF".to_vec();
        wav.extend(164u32.to_le_bytes());
        wav.extend(b"WAVEfmt ");
        for n in [16u32, 65537, HZ, HZ * 2, 1048578] {
            wav.extend(n.to_le_bytes());
        }
        wav.extend(b"data");
        wav.extend(128u32.to_le_bytes());
        for _ in 0..64 {
            wav.extend(16384i16.to_le_bytes());
        }
        zip.write_all(&wav)?;
        zip.finish()?;
        let osr = crate::replay::test_osr(&crate::beatmap::md5_hex(raw));
        let replay = Recording::load(
            &osr,
            Location::default(),
            Some(&path),
            &AtomicBool::new(false),
        )?;
        let track = &replay.track;
        assert_eq!(track.judgements.at(5000.).miss, 1);
        let cues = &track.sounds.cues;
        assert_eq!(cues.len(), 4);
        assert_eq!((cues[0].start, cues[0].gain), (22050, 0.4));
        assert!(cues[1..].iter().all(|c| c.start == 35280 && c.gain == 0.75));
        let mixed = Mix::new(track.sounds.clone(), 500., 5000., None);
        assert!((mixed.take(2).sum::<f32>() - 0.32).abs() < 0.001);
        Ok(())
    }
}
