//! 触发器由这局回放的判定和血量决定。每种触发条件只检查一次整局数据，
//! 同名触发器按各自时间窗口二分，避免逐帧遍历全部物件。

use crate::preview::recording::judgement::{Event, Grade, Judgements, Part};
use rosu_map::{
    Beatmap,
    section::hit_objects::{
        HitObjectKind,
        hit_samples::{HitSampleDefaultName as Name, HitSampleInfo, HitSampleInfoName, SampleBank},
    },
};
use std::{collections::HashMap, sync::Arc};

pub(super) struct Health {
    // 开局默认为通过。只保留状态翻转的时刻，旧回放或 lazer 未写血量时保持通过。
    changes: Vec<f32>,
}

impl Health {
    pub fn new(samples: &[(f32, f32)]) -> Self {
        let mut changes = Vec::new();
        let mut passing = true;
        for &(ms, hp) in samples {
            if passing != (hp >= 0.5) {
                changes.push(ms);
                passing = !passing;
            }
        }
        Self { changes }
    }

    pub fn passing(&self, ms: f32) -> bool {
        self.changes.partition_point(|&t| t <= ms).is_multiple_of(2)
    }
}

pub(super) struct Triggers<'a> {
    pub health: Health,
    map: &'a Beatmap,
    judgements: &'a Judgements,
    cache: HashMap<String, Arc<[f32]>>,
    checks_left: usize,
}

impl<'a> Triggers<'a> {
    pub fn new(map: &'a Beatmap, judgements: &'a Judgements, hp: &[(f32, f32)]) -> Self {
        Self {
            health: Health::new(hp),
            map,
            judgements,
            cache: HashMap::new(),
            checks_left: 4_000_000,
        }
    }

    pub fn events(&mut self, name: &str) -> Option<Arc<[f32]>> {
        if name.len() > 64 {
            return None;
        }
        let name = name.to_ascii_lowercase();
        if let Some(found) = self.cache.get(&name) {
            return Some(found.clone());
        }
        if self.cache.len() >= 128 {
            return None;
        }
        let mut times = Vec::new();
        match name.as_str() {
            "passing" | "failing" => {
                let skip = usize::from(name == "passing");
                times.extend(self.health.changes.iter().skip(skip).step_by(2).copied());
            }
            _ => {
                let filter = if name == "hitobjecthit" {
                    None
                } else {
                    Some(SoundFilter::parse(name.strip_prefix("hitsound")?)?)
                };
                self.checks_left = self.checks_left.checked_sub(self.judgements.events.len())?;
                for event in &self.judgements.events {
                    if matches!(event.result, Grade::Miss | Grade::Drop) {
                        continue;
                    }
                    if let Some(filter) = &filter {
                        if event.sound
                            && let Some(ms) = filter.time(self.map, event)
                        {
                            times.push(ms);
                        }
                    } else {
                        times.push(event.ms);
                    }
                }
                times.sort_unstable_by(f32::total_cmp);
                times.dedup();
            }
        }
        let times: Arc<[f32]> = times.into();
        self.cache.insert(name, times.clone());
        Some(times)
    }
}

struct SoundFilter {
    normal: Option<SampleBank>,
    addition: Option<SampleBank>,
    name: Option<Name>,
    suffix: Option<u32>,
}

impl SoundFilter {
    fn parse(mut text: &str) -> Option<Self> {
        let mut bank = || {
            for b in [
                SampleBank::Normal,
                SampleBank::Soft,
                SampleBank::Drum,
                SampleBank::None,
            ] {
                let token = if b == SampleBank::None {
                    "all"
                } else {
                    b.to_lowercase_str()
                };
                if let Some(rest) = text.strip_prefix(token) {
                    text = rest;
                    return Some(b);
                }
            }
            None
        };
        let mut normal = bank();
        let mut addition = bank();
        let name = [Name::Clap, Name::Whistle, Name::Finish]
            .into_iter()
            .find(|n| {
                if let Some(rest) = text.strip_prefix(&n.to_lowercase_str()[3..]) {
                    text = rest;
                    return true;
                }
                false
            });
        // HitSoundSoftClap 的 Soft 指附加音，HitSoundSoft 则指普通音。
        if name.is_some() && addition.is_none() {
            addition = normal.take();
        }
        Some(Self {
            normal: normal.filter(|b| *b != SampleBank::None),
            addition: addition.filter(|b| *b != SampleBank::None),
            name,
            suffix: if text.is_empty() {
                None
            } else {
                Some(text.parse().ok()?)
            },
        })
    }

    fn matches(&self, samples: &[HitSampleInfo]) -> bool {
        let mut name_ok = self.name.is_none();
        let mut bank_ok = self.addition.is_none();
        for sample in samples {
            if self.suffix.is_some() && self.suffix != sample.suffix.map(|s| s.get()) {
                return false;
            }
            if sample.name == HitSampleInfo::HIT_NORMAL {
                if self.normal.is_some_and(|b| b != sample.bank) {
                    return false;
                }
            } else {
                name_ok |= self
                    .name
                    .is_some_and(|n| sample.name == HitSampleInfoName::Default(n));
                bank_ok |= self.addition == Some(sample.bank);
            }
        }
        name_ok && bank_ok
    }

    fn time(&self, map: &Beatmap, event: &Event) -> Option<f32> {
        let mut ms = event.ms;
        let object = map.hit_objects.get(event.object)?;
        let mut samples = object.samples.as_slice();
        if let HitObjectKind::Slider(slider) = &object.kind {
            if event.part == Part::Tick {
                // 滑条小点使用自己的采样，不把节点的拍手/哨声继承给小点。
                return (self.name.is_none()
                    && self.normal.is_none()
                    && self.addition.is_none()
                    && self.suffix.is_none())
                .then_some(ms);
            }
            if let Some(node) = slider.node_samples.get(event.node) {
                samples = node;
            }
            // 经典尾判定可提前 36ms，声音仍在实际尾部。
            if event.part == Part::Tail
                && slider.velocity > 0.
                && let Some(length) = slider.path.expected_dist()
            {
                let duration = length * slider.span_count() as f64 / slider.velocity;
                ms = ms.max((object.start_time + duration) as f32);
            }
        }
        self.matches(samples).then_some(ms)
    }
}
