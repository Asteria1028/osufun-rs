//! 只把同一份原始 .osu 转为按键参考区间，不复制背景、故事板或音频。
//! 不同版本的转谱并不总一致。调用方需在六档重演总数吻合后才展示它。
use super::Held;
use crate::replay::Replay;
use rosu_pp::model::hit_object::HitObjectKind;
use std::sync::atomic::{AtomicBool, Ordering};

pub(super) fn key_mod(name: &str) -> bool {
    matches!(name.as_bytes(), [b'1'..=b'9', b'K'])
}

pub(super) fn classic_windows(od: f32, factor: f64) -> [f64; 6] {
    let widths = if od.round_ties_even() > 4. {
        [16., 34., 67., 97., 121., 158.]
    } else {
        [16., 47., 77., 97., 121., 158.]
    };
    widths.map(|v| (v * factor).floor() + 0.5)
}

pub(crate) struct Converted {
    pub columns: Vec<Vec<Held>>,
    // 只在生成 ScoreV1 分数时借用，画面仍按实际按键列排列。
    pub order: Option<Vec<Vec<u32>>>,
}

pub(crate) fn convert(raw: &[u8], replay: &Replay, cancel: &AtomicBool) -> Option<Converted> {
    if replay.is_variable() || cancel.load(Ordering::Relaxed) {
        return None;
    }
    let mut keys = None;
    for m in &replay.mods {
        let id = m["acronym"].as_str()?;
        if key_mod(id) {
            if keys.replace(id).is_some() {
                return None;
            }
        } else if !matches!(
            id,
            "DT" | "NC"
                | "HT"
                | "DC"
                | "CL"
                | "NM"
                | "NF"
                | "MR"
                | "RD"
                | "DA"
                | "HD"
                | "FI"
                | "FL"
                | "SD"
                | "PF"
                | "V2"
                | "SV2"
        ) {
            return None;
        }
    }
    let mania = super::super::converted_chart(raw, replay, cancel)?;
    let count = mania.cs.round_ties_even() as usize;
    if !(1..=10).contains(&count) {
        return None;
    }
    let order = super::layout::order(count, replay)?;
    let mut columns = vec![Vec::<Held>::new(); count];
    let mut original = (!replay.is_lazer).then(|| vec![Vec::new(); count]);
    for (i, note) in mania.hit_objects.into_iter().enumerate() {
        if i.is_multiple_of(1024) && cancel.load(Ordering::Relaxed) {
            return None;
        }
        let lane = order[((note.pos.x / (512. / count as f32)) as usize).min(count - 1)];
        let from = note.start_time as f32;
        let to = match note.kind {
            HitObjectKind::Circle => from,
            HitObjectKind::Hold(h) => (note.start_time + h.duration) as f32,
            _ => return None,
        };
        if !from.is_finite()
            || !to.is_finite()
            || to < from
            || !note.pos.x.is_finite()
            || columns[lane]
                .last()
                .is_some_and(|prev| prev.to > from || prev.from == from)
        {
            return None;
        }
        columns[lane].push(Held { from, to });
        if let Some(indices) = &mut original {
            indices[lane].push(i as u32);
        }
    }
    Some(Converted {
        columns,
        order: original,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::preview::recording::lanes::Inputs;
    use serde_json::json;

    const RAW: &[u8] = b"osu file format v14\n[General]\nMode:0\n[Difficulty]\nCircleSize:4\nOverallDifficulty:5\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n64,192,500,1,0\n192,192,800,1,0\n320,192,1100,1,0\n448,192,1400,1,0\n";

    #[test]
    fn converted_columns_require_matching_outcomes_and_a_supported_layout() {
        let source = rosu_map::Beatmap::from_bytes(RAW).unwrap();
        let flag = AtomicBool::new(false);
        let mut r = Replay::test_mania_frames(&[(2200., 0.)]);
        r.mods = vec![json!({"acronym":"4K"})];
        let cols = convert(RAW, &r, &flag).unwrap().columns;
        assert_eq!(cols.len(), 4);
        let events = cols.iter().flatten().count();
        assert!(events >= 4);
        assert_eq!(classic_windows(4., 1.)[1], 47.5);
        assert_eq!(classic_windows(5., 1.)[1], 34.5);
        r.recorded.miss = events as u32;
        let data = Inputs::new(&source, RAW, &r, &flag).unwrap();
        assert!(data.converted && data.checked && data.reference.is_some());
        assert_eq!(data.missed.len(), events);
        r.recorded.miss -= 1;
        let mismatch = Inputs::new(&source, RAW, &r, &flag).unwrap();
        assert!(!mismatch.checked && mismatch.reference.is_none() && mismatch.missed.is_empty());
        r.mods.push(json!({"acronym":"MR"}));
        let flipped = convert(RAW, &r, &flag).unwrap().columns;
        assert!(flipped.iter().eq(cols.iter().rev()));
        for invalid in ["5K", "RD", "HO"] {
            r.mods.truncate(1);
            r.mods.push(json!({"acronym":invalid}));
            assert!(convert(RAW, &r, &flag).is_none());
        }
        r.mods.clear();
        flag.store(true, Ordering::Relaxed);
        assert!(convert(RAW, &r, &flag).is_none());
        assert!(Inputs::new(&source, RAW, &r, &flag).is_err());
    }
}
