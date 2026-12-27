//! 传给本机适配器的仅有谱面、Mods 和逐物件的动作，绝不传结算。
//! 先读完整个结果文件并核对连击，任何一步失败都从原始事件重新计算。
use super::{Point, Replay, Timeline};
use anyhow::{Context, Result, ensure};
use std::{
    fs,
    io::{BufReader, BufWriter, Read, Write},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

#[derive(serde::Deserialize)]
struct Receipt {
    #[serde(default)]
    mania: u8,
    #[serde(default)]
    other: u8,
    events: usize,
    highest: u32,
    version: String,
}

pub(in crate::preview::recording::lanes) trait Step {
    fn write(&self, out: &mut impl Write) -> std::io::Result<()>;
    fn at(&self) -> f32;
    fn next_combo(&self, combo: u32) -> u32;
}

pub(in crate::preview::recording::lanes) fn run(
    replay: &Replay,
    objects: usize,
    changes: &[impl Step],
    raw: &[u8],
    exe: &Path,
    cancel: &AtomicBool,
) -> Result<(Timeline, String)> {
    let count = changes.len();
    ensure!(!cancel.load(Ordering::Relaxed), "已取消计分");
    // 客户端会展开长按、连打和果汁流。沿用回放性能分析的原谱物件上限，
    // 超限时交给已经收集好操作的 Rust 路径，不启动子进程或解压 AppImage。
    ensure!(
        objects <= crate::preview::recording::pp::MAX_OBJECTS,
        "物件数超出规则集预算"
    );
    ensure!(
        !raw.is_empty()
            && raw.len() <= crate::download::CHART_FILE_LIMIT as usize
            && (1..=super::MAX_STEPS).contains(&count),
        "无法核对原谱"
    );
    let root = crate::preferences::environment::rules_root(exe).context("未配置客户端")?;
    let temp = tempfile::tempdir()?;
    let dir = temp.path();
    fs::write(dir.join("beatmap.osu"), raw)?;
    fs::write(dir.join("mods.json"), serde_json::to_vec(&replay.mods)?)?;
    {
        let mut out = BufWriter::new(fs::File::create(dir.join("events.bin"))?);
        for c in changes {
            ensure!(!cancel.load(Ordering::Relaxed), "已取消计分");
            c.write(&mut out)?;
        }
        out.flush()?;
    }
    let mut request = serde_json::json!({"events":count,"objects":objects,"version":replay.multiplier_version(),"mode":replay.mode});
    request[if replay.mode == 3 { "mania" } else { "other" }] = 1.into();
    if replay.mode == 2 {
        let until = crate::preview::recording::judgement::scoring_end(replay);
        if until < replay.last_ms {
            request["partial"] = true.into();
            request["until"] = until.into();
        }
    }
    let receipt: Receipt = crate::performance::official::run(dir, &root, request, cancel)?;
    let file = fs::File::open(dir.join("scores.bin"))?;
    ensure!(
        (if replay.mode == 3 {
            receipt.mania
        } else {
            receipt.other
        }) == 1
            && receipt.events == count
            && !receipt.version.is_empty()
            && receipt.version.len() <= 96
            && file.metadata()?.len() == 8 * count as u64,
        "计分结果不完整"
    );
    let mut input = BufReader::new(file);
    let mut points = Vec::with_capacity(count);
    let mut combo = 0;
    let mut max_combo = 0;
    for c in changes {
        ensure!(!cancel.load(Ordering::Relaxed), "已取消计分");
        let mut data = [0; 8];
        input.read_exact(&mut data)?;
        let score = u32::from_le_bytes(data[..4].try_into()?);
        let actual = u32::from_le_bytes(data[4..].try_into()?);
        combo = c.next_combo(combo);
        ensure!(combo == actual, "连击变化不一致");
        max_combo = max_combo.max(combo);
        Timeline::push(
            &mut points,
            Point {
                at: c.at(),
                combo,
                score,
            },
        );
    }
    ensure!(max_combo == receipt.highest, "最高连击不一致");
    Ok((Timeline::new(points, max_combo), receipt.version))
}
