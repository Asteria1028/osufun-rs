//! 失误淘汰只是一种观赏方式，完全基于已保存的操作帧。时间轴回退时按时刻计算可见性，
//! 不维护逐帧淘汰状态，也不改动原局判定、血量或分数。
use super::{
    compare::{self, Primary},
    judgement::{Grade, Judgements},
};
use crate::{lazer::replays::alternatives::same_play, replay::Replay};
use anyhow::{Result, ensure};
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

pub const MAX: usize = 6;
const COLORS: [u32; MAX] = [0xff75a3, 0x67e4ff, 0x75e9b6, 0xffce68, 0xc7a7ff, 0xf8fbff];

pub struct Participant {
    pub input: Arc<Replay>,
    pub label: String,
    pub color: u32,
    pub flip: (bool, bool),
    pub exit: Option<(f32, &'static str)>,
}

impl Participant {
    pub fn active(&self, ms: f32) -> bool {
        self.exit.is_none_or(|(t, _)| t > ms)
    }
}

pub struct Match {
    pub group: Vec<Participant>,
    pub moments: Vec<f32>,
    pub markers: Arc<[f32]>,
    pub skipped: usize,
}

fn out(replay: &Replay, judgements: &Judgements, end: f32) -> Option<(f32, &'static str)> {
    let early = (replay.last_ms + 200. < end).then_some((replay.last_ms, "提前结束"));
    let lost = judgements
        .events
        .iter()
        .take_while(|e| e.ms <= end && e.ms <= replay.last_ms)
        .find_map(|e| match e.result {
            Grade::Miss => Some((e.ms, "Miss")),
            Grade::Drop => Some((e.ms, "漏点")),
            _ => None,
        });
    lost.or(early)
}

impl Match {
    pub fn build<I>(
        main: &Arc<Replay>,
        primary: Primary<'_>,
        label: String,
        end: f32,
        files: I,
        exe: Option<&Path>,
        cancel: &AtomicBool,
    ) -> Result<Self>
    where
        I: IntoIterator<Item = Result<Vec<u8>>>,
    {
        ensure!(
            primary.judgements.objects.len() <= 120_000
                && primary.judgements.events.len() <= 250_000,
            "谱面过大，暂不支持多人观赏"
        );
        let mut group = vec![Participant {
            input: main.clone(),
            label,
            color: COLORS[0],
            flip: (false, false),
            exit: out(main, primary.judgements, end),
        }];
        let raw = compare::read_chart(primary.source, &main.beatmap_md5, cancel)?;
        let mut frame_count = main.frame_count();
        let mut skipped = 0;
        for bytes in files.into_iter().take(MAX - 1) {
            ensure!(!cancel.load(Ordering::Acquire), "已取消");
            let attempt = || -> Result<Participant> {
                let data = Replay::parse_with_cancel(&bytes?, cancel)?;
                ensure!(
                    data.beatmap_md5.eq_ignore_ascii_case(&main.beatmap_md5)
                        && data.last_ms.is_finite()
                        && data.last_ms > 0.,
                    "版本不符"
                );
                ensure!(frame_count + data.frame_count() <= 750_000, "操作帧过多");
                ensure!(
                    !group.iter().any(|p| same_play(&p.input, &data)),
                    "录像重复"
                );
                let guest = compare::reconstruct_guest(&primary, data, &raw, exe, cancel)?;
                let exit = out(&guest.replay, &guest.judgements, end);
                Ok(Participant {
                    input: Arc::new(guest.replay),
                    label: guest.label,
                    color: COLORS[group.len()],
                    flip: guest.flip,
                    exit,
                })
            };
            match attempt() {
                Ok(entry) => {
                    frame_count += entry.input.frame_count();
                    group.push(entry)
                }
                Err(_) => skipped += 1,
            }
        }
        ensure!(!cancel.load(Ordering::Acquire), "已取消");
        ensure!(
            group.len() >= 2,
            "请至少选择另一局同版本的有效回放，重复录像会跳过"
        );
        let mut moments = group
            .iter()
            .filter_map(|p| p.exit.map(|e| e.0))
            .filter(|t| *t <= primary.duration)
            .collect::<Vec<_>>();
        moments.sort_unstable_by(f32::total_cmp);
        moments.dedup();
        let markers = moments
            .iter()
            .map(|t| (*t / primary.duration).clamp(0., 1.))
            .collect();
        Ok(Self {
            group,
            moments,
            markers,
            skipped,
        })
    }
    pub fn adjacent(&self, ms: f32, forward: bool) -> Option<usize> {
        let i = self
            .moments
            .partition_point(|&t| if forward { t <= ms } else { t < ms });
        if forward {
            (i < self.moments.len()).then_some(i)
        } else {
            i.checked_sub(1)
        }
    }
    pub fn nearest(&self, ms: f32, radius: f32) -> Option<usize> {
        self.moments
            .iter()
            .enumerate()
            .map(|(i, t)| (i, (t - ms).abs()))
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .filter(|&(_, v)| v <= radius)
            .map(|(i, _)| i)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        lazer::Location,
        preview::recording::{Recording, fixture},
        replay::test_modded_osr,
    };
    #[test]
    fn repeated_files_do_not_duplicate_players_and_seek_restores_visibility() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("set.osz");
        let first = fixture(&path);
        let flag = AtomicBool::new(false);
        let a = Recording::load(&first, Location::default(), Some(&path), &flag)?;
        let r = &a.track.data;
        let input = || Primary {
            source: &a.media.archive,
            replay: r,
            judgements: &a.track.judgements,
            duration: 5000.,
            pp: &a.track.pp_cache,
        };
        let b = test_modded_osr(&r.beatmap_md5, r#"{"mods":[{"acronym":"DT"}]}"#);
        let files = [
            Ok(first.clone()),
            Ok(b.clone()),
            Ok(b),
            Ok(crate::replay::test_osr(&"1".repeat(32))),
        ];
        let roster = Match::build(r, input(), "NM".into(), 5000., files, None, &flag)?;
        assert_eq!((roster.group.len(), roster.skipped), (2, 3));
        let time = roster.group[0].exit.unwrap().0;
        let i = roster.nearest(time, 0.).unwrap();
        assert_eq!(roster.adjacent(time - 1., true), Some(i));
        assert!(!roster.group[0].active(time));
        assert!(roster.group[0].active(time - 1.));
        assert_eq!(roster.adjacent(time + 1., false), Some(i));
        assert!(Match::build(r, input(), "NM".into(), 5000., [Ok(first)], None, &flag).is_err());
        Ok(())
    }
}
