//! 兼容 osu!stable 与 lazer 共享的 .osr 容器。格式参照 ppy/osu 的
//! LegacyScoreDecoder 与 LegacyReplayFrame，两个 LZMA 区段独立限制内存和输出。

use super::{Frame, MAX_REPLAY_BYTES, Replay, key_presses};
use crate::profile::Judgments;
use anyhow::{Context, Result, bail, ensure};
use lzma_rust2::LzmaReader;
use rosu_mods::GameModsIntermode;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Read},
    sync::atomic::{AtomicBool, Ordering},
};

pub(super) const FIRST_LAZER: i32 = 30_000_000;
const MAX_METADATA: usize = 256 * 1024;
const MAX_TEXT: usize = 32 * 1024 * 1024;
const MAX_RECORDS: usize = 1_000_000;
const MAX_ROW: usize = 256;
// 限在 f32 能准确表达整数毫秒的范围内，保证逐帧跳转总能到达下一个时刻。
const MAX_TIME: i64 = 4 * 60 * 60 * 1000;

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let (bytes, rest) = self.0.split_at_checked(n).context("回放文件不完整")?;
        self.0 = rest;
        Ok(bytes)
    }

    fn int(&mut self) -> Result<i32> {
        Ok(i32::from_le_bytes(self.take(4)?.try_into()?))
    }

    fn blob(&mut self) -> Result<&'a [u8]> {
        let n = usize::try_from(self.int()?).context("回放数据长度无效")?;
        self.take(n)
    }

    fn string(&mut self) -> Result<&'a str> {
        // .NET 类型标记之后是 7 位变长编码的 UTF-8 字节数。
        match self.take(1)?[0] {
            0 => return Ok(""),
            11 => {}
            _ => bail!("无法识别回放文本字段"),
        }
        let mut len = 0u32;
        for shift in (0..=28).step_by(7) {
            let b = self.take(1)?[0];
            ensure!(shift < 28 || b <= 7, "回放文本长度无效");
            len |= u32::from(b & 127) << shift;
            if b & 128 == 0 {
                return std::str::from_utf8(self.take(len as usize)?).context("回放文本不是 UTF-8");
            }
        }
        bail!("回放文本长度无效")
    }
}

pub(super) fn parse(bytes: &[u8], mode: u8, cancel: &AtomicBool) -> Result<Replay> {
    ensure!(!cancel.load(Ordering::Acquire), "已取消回放读取");
    ensure!(bytes.len() <= MAX_REPLAY_BYTES, "回放文件不能超过 16 MiB");
    let mut reader = Reader(bytes);
    ensure!(
        mode <= 3 && reader.take(1)?[0] == mode,
        "录像的游戏模式不匹配"
    );
    let version = reader.int()?;
    ensure!(version > 0, "回放版本无效");
    let checksum = reader.string()?;
    ensure!(
        checksum.len() == 32 && checksum.bytes().all(|b| b.is_ascii_hexdigit()),
        "回放缺少有效的谱面校验值"
    );
    let player = reader.string()?.trim();
    ensure!(
        player.len() <= 512 && !player.chars().any(char::is_control),
        "回放玩家名无效"
    );
    reader.string()?; // 成绩校验值
    // stable 头部格式固定为 300、100、50、激、喝、Miss。
    let counts = reader.take(12)?;
    let count = |i: usize| u32::from(u16::from_le_bytes([counts[i], counts[i + 1]]));
    let mut recorded = Judgments {
        great: count(0),
        ok: count(2),
        meh: if mode == 1 { 0 } else { count(4) },
        perfect: if mode == 3 { count(6) } else { 0 },
        good: if mode == 3 || mode == 2 { count(8) } else { 0 },
        // stable 太鼓的激、喝分别是 300、150 的双打奖励；不产生额外准确率判定。
        large_bonus: if mode == 1 { count(6) + count(8) } else { 0 },
        miss: count(10),
        ..Default::default()
    };
    let score = reader.int()?.max(0) as u64;
    let max_combo = u16::from_le_bytes(reader.take(2)?.try_into()?) as u32;
    reader.take(1)?; // Perfect
    let bits = reader.int()? as u32;
    let health = read_health(reader.string()?);
    let ticks = i64::from_le_bytes(reader.take(8)?.try_into()?);
    let compressed = reader.blob()?;
    ensure!(!compressed.is_empty(), "该成绩没有保存回放帧");
    // stable 使用 YYYYMMDD 作为版本号，线上成绩 ID 早期是 32 位，再早则没有此字段。
    if version >= 20140721 {
        reader.take(8)?;
    } else if version >= 20121008 {
        reader.take(4)?;
    }

    // lazer 尾部 JSON 才包含自定义倍率等完整设置，优先使用它，避免重复套用 DT。
    let extra = if version > FIRST_LAZER {
        reader.blob()?
    } else {
        &[]
    };
    let Metadata {
        mods,
        has_statistics,
        client,
    } = if extra.is_empty() {
        Metadata {
            mods: GameModsIntermode::from_bits(bits)
                .iter()
                .map(|m| json!({"acronym": m.acronym().as_str()}))
                .collect(),
            ..Default::default()
        }
    } else {
        read_metadata(extra, &mut recorded)?
    };
    let timing = client.timing(version, ticks);
    let clock_rate = clock_rate(&mods)?;
    let frames = read_frames(compressed, mode, cancel)?;
    let first_ms = frames.first().context("回放没有可用的输入帧")?.ms;
    let last_ms = frames.last().unwrap().ms;
    ensure!(!cancel.load(Ordering::Acquire), "已取消回放读取");
    let (presses, smoke) = if mode == 0 {
        key_presses(&frames, clock_rate)
    } else {
        Default::default()
    };
    Ok(Replay {
        mode,
        file_hash: <sha2::Sha256 as sha2::Digest>::digest(bytes).into(),
        beatmap_md5: checksum.to_ascii_lowercase(),
        player: player.to_owned(),
        version,
        rebalanced_client: matches!(client, Client::Official(build) if build.rebalanced()),
        original_hit_windows: mode != 2 && timing.original_hit_windows,
        sparse_judgements: timing.sparse_judgements,
        graded_strict_tails: mode == 0
            && timing.graded_strict_tails
            && mods.iter().any(|m| m["acronym"] == "ST"),
        is_lazer: version >= FIRST_LAZER,
        max_combo,
        recorded,
        has_statistics,
        health,
        score,
        mods,
        clock_rate,
        curve: None,
        first_ms,
        last_ms,
        frames,
        presses,
        smoke,
    })
}

fn compressed(data: &[u8], limit: usize) -> Result<LzmaReader<&[u8]>> {
    let size = u64::from_le_bytes(data.get(5..13).context("回放压缩头不完整")?.try_into()?);
    // 未知输出长度用全 1 表示。即使头部声称长度正常，读取时也要再次限制。
    ensure!(
        size == u64::MAX || size <= limit as u64,
        "回放解压后的数据过大"
    );
    LzmaReader::new_mem_limit(data, 34 * 1024, None).context("回放压缩头损坏或字典过大")
}

fn read_health(raw: &str) -> Vec<(f32, f32)> {
    let mut samples = Vec::new();
    // 官方导出约每两秒一个样本。限制解析数量并忽略异常记录，兼容缺失血量的旧版回放。
    for pair in raw.split(',').take(32_768) {
        let Some((ms, hp)) = pair.split_once('|') else {
            continue;
        };
        let (Ok(ms), Ok(hp)) = (ms.parse::<f32>(), hp.parse::<f32>()) else {
            continue;
        };
        if ms.abs() <= MAX_TIME as f32
            && (0.0..=1.0).contains(&hp)
            && samples.last().is_none_or(|&(last, _)| ms >= last)
        {
            samples.push((ms, hp));
        }
    }
    samples
}

#[cfg(test)]
#[test]
fn health_skips_invalid_or_out_of_order_samples() {
    let hp = read_health("0|1,NaN|0,120.5|0.45,80|0.5,180|2,200|NaN,240|0,");
    assert_eq!(hp, [(0., 1.), (120.5, 0.45), (240., 0.)]);
    assert!(read_health("").is_empty());
}

/// 同一容器版本可能来自正式版或 tachyon 预览通道。只接受完整的官方版本格式。
#[derive(Clone, Copy)]
struct ClientBuild {
    date: (i32, u32, u32),
    tachyon: bool,
}

impl ClientBuild {
    fn parse(client: &str) -> Option<Self> {
        let (build, rest) = client.split_once('-')?;
        let mut parts = rest.split('-');
        let tachyon = match parts.next()? {
            "lazer" => false,
            "tachyon" => true,
            _ => return None,
        };
        if parts.any(|s| s.is_empty() || !s.bytes().all(|b| b.is_ascii_alphanumeric())) {
            return None;
        }
        let mut parts = build.split('.');
        let (year, day, patch) = (parts.next()?, parts.next()?, parts.next()?);
        if parts.next().is_some()
            || year.len() != 4
            || !(3..=4).contains(&day.len())
            || patch.is_empty()
            || ![year, day, patch]
                .iter()
                .all(|s| s.bytes().all(|b| b.is_ascii_digit()))
        {
            return None;
        }
        let year = year.parse::<i32>().ok()?;
        let day = day.parse::<u32>().ok()?;
        chrono::NaiveDate::from_ymd_opt(year, day / 100, day % 100)?;
        (year >= 2017).then_some(Self {
            date: (year, day / 100, day % 100),
            tachyon,
        })
    }

    fn rebalanced(self) -> bool {
        // ppy/osu 的这两个标签都指向 6047fc0d。倍率只依赖构建与容器版本，
        // 不用录制日期、成绩或无倍率总分猜测。
        self.date
            >= if self.tachyon {
                (2026, 6, 18)
            } else {
                (2026, 6, 20)
            }
    }
}

/// 早期原生回放常缺少 client_version。ScoreInfo.Date 是 .NET 自公元 1 年
/// 起的 100 ns 数，仅在未提供版本时用于区别判定规则，不参与计分倍率。
fn recorded_date(ticks: i64) -> Option<(i32, u32, u32)> {
    use chrono::{Datelike, NaiveDate};
    let days = ticks / 864_000_000_000 + 1;
    let date = NaiveDate::from_num_days_from_ce_opt(days.try_into().ok()?)?;
    let year = date.year();
    (2017..=9999)
        .contains(&year)
        .then(|| (year, date.month(), date.day()))
}

#[derive(Clone, Copy, Default)]
enum Client {
    #[default]
    Missing,
    Official(ClientBuild),
    Unknown,
}

#[derive(Default)]
struct Timing {
    original_hit_windows: bool,
    sparse_judgements: bool,
    graded_strict_tails: bool,
}

impl Client {
    fn from_metadata(value: &Value) -> Self {
        match value {
            Value::Null => Self::Missing,
            Value::String(s) if s.is_empty() => Self::Missing,
            Value::String(s) => ClientBuild::parse(s).map_or(Self::Unknown, Self::Official),
            _ => Self::Unknown,
        }
    }

    fn timing(self, version: i32, ticks: i64) -> Timing {
        if !(FIRST_LAZER..super::MOD_REBALANCE).contains(&version) {
            return Timing::default();
        }
        // 只对没有客户端标识的录像使用日期。无法识别的构建、非官方通道或
        // 损坏的字段不能凭录制时间认定为官方早期版本。
        let (date, rounded_from) = match self {
            Self::Official(build) if !build.tachyon => (build.date, (2025, 7, 10)),
            Self::Official(build) => (build.date, (2025, 7, 2)),
            Self::Missing if let Some(date) = recorded_date(ticks) => (date, (2025, 7, 2)),
            _ => return Timing::default(),
        };
        Timing {
            original_hit_windows: date < rounded_from,
            // ppy/osu 065fc446：直到 2025.702.0-tachyon 仍使用 OsuJudgement，
            // 2025.710.0-lazer 起尾失误按 LargeTickMiss 处理。
            graded_strict_tails: date < (2025, 7, 10),
            // ppy/osu 9f91c2e2 起每次判定都会请求录帧。之前的录像不能因为
            // 滑条尾没有额外帧，就把连续的跟随误认为断开。
            sparse_judgements: date < (2025, 5, 30),
        }
    }
}

#[test]
fn native_hit_window_switch_depends_on_build_or_a_reliable_early_date() {
    use chrono::{Datelike, NaiveDate};
    let version = super::MOD_REBALANCE - 1;
    let day = |y, m, d| {
        i64::from(NaiveDate::from_ymd_opt(y, m, d).unwrap().num_days_from_ce() - 1)
            * 864_000_000_000
    };
    let early = day(2025, 3, 12);
    let late = day(2026, 1, 1);
    for (client, tick, expected) in [
        ("2025.625.0-tachyon-windows", late, true),
        ("2025.702.0-tachyon-windows", early, false),
        ("2025.710.0-lazer", early, false),
        ("2025.708.0-lazer", late, true),
        ("2025.708.0-tachyon", late, false),
        ("2025.605.3-lazer", 0, true),
        ("", early, true),
        ("", day(2025, 7, 2), false),
        ("", late, false),
        ("", 0, false),
        ("", -1, false),
        ("", i64::MAX, false),
    ] {
        assert_eq!(
            Client::from_metadata(&json!(client))
                .timing(version, tick)
                .original_hit_windows,
            expected,
            "{client} {tick}"
        );
    }
    let missing = Client::from_metadata(&Value::Null);
    assert!(
        !missing
            .timing(super::MOD_REBALANCE, early)
            .original_hit_windows
    );
    assert!(missing.timing(version, early).sparse_judgements);
    assert!(missing.timing(version, day(2025, 5, 29)).sparse_judgements);
    assert!(!missing.timing(version, day(2025, 5, 30)).sparse_judgements);
    assert!(!missing.timing(version, 0).sparse_judgements);
    for value in [
        json!("2025.710.0-lazer"),
        json!("2025.310.0-other"),
        json!("2025.231.0-lazer"),
        json!(" "),
        json!(20250312),
        json!({"version":"2025.310.0-lazer"}),
    ] {
        let t = Client::from_metadata(&value).timing(version, early);
        assert!(!t.original_hit_windows && !t.sparse_judgements, "{value}");
    }
}

#[derive(Default)]
struct Metadata {
    mods: Vec<Value>,
    has_statistics: bool,
    client: Client,
}

fn read_metadata(extra: &[u8], recorded: &mut Judgments) -> Result<Metadata> {
    #[derive(Deserialize)]
    struct Details {
        mods: Vec<Value>,
        statistics: Option<Judgments>,
        #[serde(default)]
        client_version: Value,
    }
    let mut data = String::new();
    compressed(extra, MAX_METADATA)?
        .take(MAX_METADATA as u64 + 1)
        .read_to_string(&mut data)
        .context("无法解压 lazer 回放设置")?;
    ensure!(data.len() <= MAX_METADATA, "lazer 回放设置过大");
    let details: Details = serde_json::from_str(data.trim_start_matches('\u{feff}'))
        .context("无法解析 lazer 回放设置")?;
    ensure!(details.mods.len() <= 64, "回放 Mods 数量过多");
    let client = Client::from_metadata(&details.client_version);
    // 扩展统计不受旧头部 u16 计数的限制。提前结束的 catch / taiko 录像
    // 也可能只有水滴或加分物件，不能只看六种基础判定。
    let has_statistics = if let Some(stats) = details.statistics
        && [
            stats.perfect,
            stats.great,
            stats.good,
            stats.ok,
            stats.meh,
            stats.miss,
            stats.large_tick_hit,
            stats.large_tick_miss,
            stats.small_tick_hit,
            stats.small_tick_miss,
            stats.slider_tail_hit,
            stats.large_bonus,
            stats.small_bonus,
        ]
        .iter()
        .any(|&n| n != 0)
    {
        *recorded = stats;
        true
    } else {
        false
    };
    Ok(Metadata {
        mods: details.mods,
        has_statistics,
        client,
    })
}

fn clock_rate(mods: &[Value]) -> Result<f32> {
    let mut speed = None;
    for m in mods {
        let name = m["acronym"].as_str().context("回放 Mods 缺少名称")?;
        ensure!(
            (1..=8).contains(&name.len()) && name.bytes().all(|c| c.is_ascii_alphanumeric()),
            "无效的回放 Mod 名称"
        );
        ensure!(
            m["settings"].is_null() || m["settings"].is_object(),
            "无效的回放 Mod 参数"
        );
        let default = match name {
            "DT" | "NC" => 1.5,
            "HT" | "DC" => 0.75,
            "WU" | "WD" | "AS" => 1.,
            _ => continue,
        };
        ensure!(speed.is_none(), "回放包含多个互斥的变速 Mods");
        let dynamic = matches!(name, "WU" | "WD" | "AS");
        if matches!(name, "WU" | "WD") && !m["settings"]["final_rate"].is_null() {
            let end = m["settings"]["final_rate"]
                .as_f64()
                .context("无效的结束倍率")?;
            ensure!((0.5..=2.).contains(&end), "结束倍率超出支持范围");
        }
        let value = &m["settings"][if dynamic {
            "initial_rate"
        } else {
            "speed_change"
        }];
        let rate = if value.is_null() {
            default
        } else {
            value.as_f64().context("回放倍率无效")?
        };
        ensure!((0.5..=2.).contains(&rate), "回放倍率超出支持范围");
        speed = Some(rate as f32);
    }
    Ok(speed.unwrap_or(1.))
}

fn parse_frame(record: &str, time: &mut i64, mode: u8) -> Result<Option<Frame>> {
    let mut fields = record.split('|');
    let delta = fields.next().unwrap();
    // -12345 是随机种子标记，不能计入画面时间。
    if record.is_empty() || delta == "-12345" {
        return Ok(None);
    }
    // 部分早期 lazer 写入了小数毫秒，官方解码器会将每段时间差分别就近取整。
    let diff = if let Ok(integer) = delta.parse::<i32>() {
        integer
    } else {
        let value = delta.parse::<f32>().context("回放帧时间无效")?;
        ensure!(value.is_finite(), "回放帧时间无效");
        value.round_ties_even() as i32
    };
    *time += i64::from(diff);
    ensure!(
        (-MAX_TIME..=MAX_TIME).contains(time),
        "回放时长超出支持范围"
    );
    let mut field = || fields.next().context("回放帧字段不完整");
    let x = if mode == 3 {
        // mania 的 X 存储按键位图。先检验整数，再转换，避免小数误差变成一次虚假按键。
        let mask = field()?.parse::<f64>().context("无效的轨道按键掩码")?;
        ensure!(
            (0. ..(1 << super::MAX_COLUMNS) as f64).contains(&mask) && mask.fract() == 0.
                || (*time <= 0 && (-131072. ..0.).contains(&mask)),
            "无效的轨道按键掩码"
        );
        mask as f32
    } else {
        let x = field()?.parse::<f32>().context("回放横坐标无效")?;
        ensure!(x.abs() <= 131072., "回放坐标超出范围");
        x
    };
    let y = field()?.parse::<f32>().context("回放纵坐标无效")?;
    ensure!(y.abs() <= 131072., "回放坐标超出范围");
    let state = field()?.parse::<u8>().context("回放按键无效")?;
    // stable 的键盘可能同时设置鼠标标志位，lazer 则只保证逻辑上的左右动作。
    // 位 0、2 表示左键，位 1、3 表示右键，位 4（烟雾轨迹）不计入按键统计。
    let buttons = (state | (state >> 2)) & 3;
    Ok(Some(Frame {
        ms: *time as f32,
        raw_actions: state,
        x,
        y,
        buttons,
    }))
}

fn read_frames(data: &[u8], mode: u8, cancel: &AtomicBool) -> Result<Vec<Frame>> {
    // 逐条解压，不额外保存一份整局原始文本。每条记录也限长，防止缺失逗号导致无限增长。
    let mut input = BufReader::new(compressed(data, MAX_TEXT)?);
    let mut row = Vec::with_capacity(64);
    let mut frames = Vec::new();
    let mut bytes = 0;
    let mut time = 0i64;
    for i in 0..=MAX_RECORDS {
        ensure!(!cancel.load(Ordering::Relaxed), "已取消回放读取");
        row.clear();
        let len = input
            .by_ref()
            .take(MAX_ROW as u64 + 1)
            .read_until(b',', &mut row)
            .context("无法解压回放轨迹")?;
        if len == 0 {
            break;
        }
        bytes += len;
        ensure!(
            bytes <= MAX_TEXT && len <= MAX_ROW && i < MAX_RECORDS,
            "回放数据过大或帧数过多"
        );
        let record = std::str::from_utf8(&row)
            .context("回放帧编码异常")?
            .trim_start_matches('\u{feff}')
            .trim_end_matches(',')
            .trim();
        if let Some(frame) = parse_frame(record, &mut time, mode)? {
            frames.push(frame);
        }
    }

    // 兼容 stable 开场的跳过标记和负时间差。倒退帧仍参与累计，但不交给时间轴采样。
    if frames.len() >= 2 && frames[1].ms < frames[0].ms {
        frames[1].ms = frames[0].ms;
        frames[0].ms = 0.;
    }
    if frames.len() >= 3 && frames[0].ms > frames[2].ms {
        frames[0].ms = frames[2].ms;
        frames[1].ms = frames[2].ms;
    }
    let mut prev = f32::NEG_INFINITY;
    let mut i = 0;
    frames.retain(|f| {
        i += 1;
        if (i <= 2 && f.x == 256. && f.y == -500.) || f.ms < prev {
            return false;
        }
        prev = f.ms;
        true
    });
    Ok(frames)
}
