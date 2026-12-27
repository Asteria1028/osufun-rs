//! 在公开原生样本或显式提供的目录中检查相邻两局。测试只读 .osu 和 .osr，
//! 不打开客户端、不访问本机曲库。一次仅保留当前对照所需的录像。
use super::*;
use crate::preview::recording::lanes::{
    Inputs,
    compare::{Difference, Pair},
};
use std::{collections::HashMap, path::PathBuf};

struct Primary {
    data: Replay,
    bytes: Vec<u8>,
    inputs: Inputs,
    source: Resources,
}

impl Primary {
    fn open(path: &Path, cancel: &AtomicBool) -> Result<Self> {
        let bytes = read_bytes(path)?;
        let mut data = read_replay(&bytes, cancel)?;
        ensure!(
            data.is_lazer && (1..=3).contains(&data.mode),
            "仅使用原生操作回放"
        );
        let name = format!("{}.osu", data.beatmap_md5);
        let chart = loose_chart(path, &data.beatmap_md5).context("未找到同目录下的原谱")?;
        let source = Resources::Library(Arc::new(HashMap::from([(name, chart)])));
        let raw = super::super::compare::read_chart(&source, &data.beatmap_md5, cancel)?;
        let mut map = crate::beatmap::decode::<Beatmap>(&raw, cancel)?;
        drop(lanes::timeline(&mut map, &mut data, cancel)?);
        let inputs = Inputs::playable(&map, &raw, &mut data, None, cancel)?;
        Ok(Self {
            data,
            bytes,
            inputs,
            source,
        })
    }
}

#[test]
#[ignore = "指定一批同图原生 taiko、catch 或 mania 样本，比较相邻两局，无音频和游戏依赖"]
fn native_input_pair_fixtures() -> Result<()> {
    let root =
        PathBuf::from(std::env::var_os("OSUFUN_REPLAY_FIXTURES").context("请指定同图样本目录")?);
    let cancel = AtomicBool::new(false);
    let files = files(&root)?;
    ensure!(files.len() >= 2, "至少需要两份同图同模式录像");
    let mut verified = 0;
    let mut changes = 0;
    let mut peak = 0;
    let mut marks = 0;
    for pair in files.windows(2) {
        let a = Primary::open(&pair[0], &cancel)?;
        let b = Pair::load(
            &a.source,
            &a.data,
            &a.inputs,
            &read_bytes(&pair[1])?,
            None,
            &cancel,
        )?;
        let reversed = Pair::load(&a.source, &b.data, &b.inputs, &a.bytes, None, &cancel)?;
        assert_eq!(
            (b.start, b.end, b.comparable),
            (reversed.start, reversed.end, reversed.comparable)
        );
        assert_eq!(b.differences.len(), reversed.differences.len());
        if b.comparable {
            verified += 1;
        } else {
            assert!(b.differences.is_empty() && b.markers.is_empty());
        }
        changes += b.differences.len();
        peak = peak.max(b.differences.capacity() * size_of::<Difference>());
        marks = marks.max(std::mem::size_of_val(&*b.markers));
        for (l, r) in b.differences.iter().zip(&reversed.differences) {
            assert_eq!((l.ms, l.lane, l.other_lane), (r.ms, r.other_lane, r.lane));
            assert_ne!(l.primary_missed, r.primary_missed);
        }
        for part in [8, 3, 1, 5, 0, 7, 2, 4, 6] {
            let time = b.start + (b.end - b.start) * part as f32 / 8.;
            let direct = b.progress(&a.inputs, time);
            let swapped = reversed.progress(&b.inputs, time);
            assert_eq!(direct, swapped.map(|[left, right]| [right, left]));
            if let (Some(d), Some(s)) = (direct, swapped) {
                let [left, right] = b.accuracies(&a.inputs, d);
                assert_eq!(reversed.accuracies(&b.inputs, s), [right, left]);
                for v in [left, right].into_iter().flatten() {
                    assert!((0.0..=1.0).contains(&v));
                }
            }
            assert_eq!(
                b.range(&a.inputs, time, time + 2500.),
                reversed
                    .range(&b.inputs, time, time + 2500.)
                    .map(|[left, right]| [right, left])
            );
        }
        let left = Arc::downgrade(&reversed.data);
        let right = Arc::downgrade(&b.inputs);
        drop((b, reversed));
        assert!(left.upgrade().is_none() && right.upgrade().is_none());
    }
    println!(
        "相邻双局 {} 对，可逐项核对 {verified} 对，差异共 {changes} 处，单对差异最大 {peak} B，标记最大 {marks} B",
        files.len() - 1
    );
    Ok(())
}
