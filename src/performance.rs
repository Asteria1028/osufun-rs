//! 单次成绩的 PP 分析。本机和线上成绩最终都转换为统一的游玩记录和谱面字节，
//! 再由同一条计算路径处理模式、Mods、判定和连击。

#[cfg(lazer_calculator)]
pub(crate) mod official;
pub(crate) mod planner;
pub mod practice;
use crate::preferences::Engine;
use crate::{
    api::Api,
    profile::{self, Play},
};
use anyhow::{Context, Result, ensure};
use md5::{Digest, Md5};
use rosu_map::section::general::GameMode;
use rosu_mods::serde::GameModsSeed;
use rosu_pp::{
    Beatmap, Difficulty, GameMods, Performance,
    any::{DifficultyAttributes, PerformanceAttributes, ScoreState},
};
use serde::{Deserialize, Serialize, de::DeserializeSeed};
use std::{
    fs,
    io::Read,
    sync::atomic::{AtomicBool, Ordering},
};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct FailTimes {
    pub fail: Vec<u32>,
    pub exit: Vec<u32>,
}

#[derive(Clone, Default, Debug)]
pub struct Analysis {
    pub engine: String,
    pub note: String,
    pub pp: f64,
    pub fc: f64,
    pub perfect: f64,
    pub stars: f64,
    pub max_combo: u32,
    pub parts: Vec<(&'static str, f64)>,
    pub rate: f64,
    pub stats: [f64; 4],
    pub density: Vec<u32>,
}

fn read_cache(path: &std::path::Path, limit: u64) -> Option<Vec<u8>> {
    let file = fs::File::open(path).ok()?;
    let info = file.metadata().ok()?;
    if !info.is_file() || info.len() > limit {
        return None;
    }
    // 同时限制读取量，以防检查文件大小后缓存又被写入。
    let mut data = Vec::with_capacity(info.len() as usize);
    file.take(limit + 1).read_to_end(&mut data).ok()?;
    (data.len() as u64 <= limit).then_some(data)
}

fn web_chart(api: &Api, play: &Play) -> Result<Vec<u8>> {
    let id = play.beatmap.id;
    let hash = play
        .beatmap
        .checksum
        .as_deref()
        .filter(|h| h.len() == 32 && h.bytes().all(|c| c.is_ascii_hexdigit()));
    let path = profile::cache(&format!("map-{id}.osu"));
    // osu! publishes this checksum to identify a particular difficulty revision.
    let matches = |bytes: &[u8]| {
        hash.is_none_or(|h| format!("{:x}", Md5::digest(bytes)).eq_ignore_ascii_case(h))
    };
    if hash.is_some()
        && let Some(bytes) = read_cache(&path, 16 * 1024 * 1024)
        && matches(&bytes)
    {
        return Ok(bytes);
    }
    let bytes = profile::get(
        api,
        format!("https://osu.ppy.sh/osu/{id}"),
        16 * 1024 * 1024,
    )?;
    ensure!(matches(&bytes), "谱面已更新，无法取得这次成绩对应的版本");
    let metadata: rosu_map::section::metadata::Metadata = rosu_map::from_bytes(&bytes)?;
    ensure!(
        metadata.beatmap_id == id as i32 || (hash.is_some() && metadata.beatmap_id <= 0),
        "谱面难度 ID 不一致"
    );
    let _ = profile::store(&path, &bytes);
    Ok(bytes)
}

pub fn cached_fail_times(bid: u32) -> Option<FailTimes> {
    let bytes = read_cache(&profile::cache(&format!("fails-{bid}.json")), 32 * 1024)?;
    serde_json::from_slice(&bytes).ok()
}

pub fn fail_times(api: &Api, bid: u32) -> Result<FailTimes> {
    let path = profile::cache(&format!("fails-{bid}.json"));
    if path
        .metadata()
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|age| age.as_secs() < 86400)
        && let Some(bytes) = read_cache(&path, 32 * 1024)
        && let Ok(old) = serde_json::from_slice(&bytes)
    {
        return Ok(old);
    }
    let html = profile::get(
        api,
        format!("https://osu.ppy.sh/beatmaps/{bid}"),
        6 * 1024 * 1024,
    )?;
    let data = std::str::from_utf8(&html)?
        .split_once("id=\"json-beatmapset\"")
        .and_then(|(_, s)| s.split_once('>'))
        .and_then(|(_, s)| s.split_once("</script>"))
        .context("未找到失败分布")?
        .0;
    let json: serde_json::Value = serde_json::from_str(data)?;
    let timings: FailTimes = json["beatmaps"]
        .as_array()
        .and_then(|v| v.iter().find(|v| v["id"] == bid))
        .and_then(|v| serde_json::from_value(v["failtimes"].clone()).ok())
        .context("该难度无重试数据")?;
    ensure!(
        timings.fail.len() == 100 && timings.exit.len() == 100,
        "重试分布格式错误"
    );
    let _ = profile::store(&path, &serde_json::to_vec(&timings)?);
    Ok(timings)
}

fn state(play: &Play) -> ScoreState {
    let j = &play.statistics;
    let mut s = ScoreState::new();
    s.max_combo = play.max_combo;
    s.n300 = j.great;
    s.misses = j.miss;
    match play.ruleset_id {
        2 => {
            s.n100 = j.large_tick_hit;
            s.n50 = j.small_tick_hit;
            s.n_katu = j.small_tick_miss;
            s.misses += j.large_tick_miss;
        }
        3 => {
            s.n_geki = j.perfect;
            s.n_katu = j.good;
            s.n100 = j.ok;
            s.n50 = j.meh;
        }
        1 => s.n100 = j.ok,
        _ => {
            s.n100 = j.ok;
            s.n50 = j.meh;
            s.osu_large_tick_hits = j.large_tick_hit;
            s.osu_small_tick_hits = j.small_tick_hit;
            s.slider_end_hits = j.slider_tail_hit;
            s.legacy_total_score = play.legacy_total_score.filter(|&n| n > 0);
        }
    }
    s
}

fn density(chart: &Beatmap) -> Vec<u32> {
    let mut bins = vec![0; 96];
    let start = chart.hit_objects.first().map_or(0., |n| n.start_time);
    let length = (chart.hit_objects.last().map_or(0., |n| n.start_time) - start).max(1.);
    for note in &chart.hit_objects {
        let bin = ((note.start_time - start) * 96. / length) as usize;
        bins[bin.min(95)] += 1;
    }
    bins
}

pub fn analyse(
    api: &Api,
    play: &Play,
    exe: Option<&std::path::Path>,
    engine: Engine,
    cancel: &AtomicBool,
) -> Result<Analysis> {
    ensure!(!cancel.load(Ordering::Relaxed), "已取消");
    let bytes = if let Some(local) = &play.local {
        local.bytes()?
    } else {
        web_chart(api, play)?
    };
    calculate(play, &bytes, exe, engine, cancel)
}
#[cfg(test)]
pub fn analyse_local(
    play: &Play,
    exe: Option<&std::path::Path>,
    engine: Engine,
) -> Result<Analysis> {
    let bytes = play.local.as_ref().context("缺少本机成绩")?.bytes()?;
    calculate(play, &bytes, exe, engine, &AtomicBool::new(false))
}
pub fn self_test(exe: Option<&std::path::Path>) -> Result<String> {
    let bytes=b"osu file format v14\n[General]\nMode:0\n[Metadata]\nTitle:PP test\nArtist:osuFun\nCreator:Local\nVersion:Sample\n[Difficulty]\nHPDrainRate:5\nCircleSize:4\nOverallDifficulty:8\nApproachRate:9\nSliderMultiplier:1.4\nSliderTickRate:1\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n64,192,1000,1,0\n400,192,1180,1,0\n64,192,1360,1,0\n";
    let stats = profile::Judgments {
        great: 3,
        ..Default::default()
    };
    let play = Play {
        passed: true,
        accuracy: 1.,
        max_combo: 3,
        total_score: 1000000,
        statistics: stats.clone(),
        maximum_statistics: stats,
        ..Default::default()
    };
    let out = calculate(&play, bytes, exe, Engine::Official, &AtomicBool::new(false))?;
    ensure!(
        out.max_combo == 3 && (out.pp - out.perfect).abs() < 0.01,
        "测试成绩未通过校验"
    );
    Ok("样例计算通过".into())
}

pub(crate) fn game_mods(mode: u8, mods: &[serde_json::Value]) -> Result<GameMods> {
    Ok(GameModsSeed::Mode {
        mode: mode.into(),
        deny_unknown_fields: false,
    }
    .deserialize(serde_json::Value::Array(mods.to_vec()))
    .context("无法解析 Mods")?
    .into())
}

fn calculate(
    play: &Play,
    bytes: &[u8],
    _exe: Option<&std::path::Path>,
    engine: Engine,
    cancel: &AtomicBool,
) -> Result<Analysis> {
    ensure!(!cancel.load(Ordering::Relaxed), "已取消");
    let chart = crate::beatmap::decode::<Beatmap>(bytes, cancel)?;
    ensure!(
        play.ruleset_id < 4 && !chart.hit_objects.is_empty(),
        "无法识别谱面或模式"
    );
    let mode = GameMode::from(play.ruleset_id);
    crate::beatmap::check_calculation(&chart, mode)?;
    let mods = game_mods(play.ruleset_id, &play.mods)?;
    let map = chart.convert(mode, &mods).context("不支持该模式转换")?;
    let settings = Difficulty::new().mods(mods).lazer(play.lazer());
    let attributes = map.attributes().difficulty(&settings).build();
    let a = attributes.apply_clock_rate();
    let mut out = Analysis {
        engine: "Rust".into(),
        note: "本局 PP、FC 和 SS 为预估值，实际 PP 以游戏结算为准。".into(),
        rate: attributes.clock_rate(),
        stats: [a.cs as f64, a.ar, a.od, a.hp as f64],
        density: density(&map),
        ..Default::default()
    };
    // cfg 在编译时决定是否包含官方适配器，engine 是运行时的用户选择。
    // 自动模式允许回退到 Rust 估算，用户指定官方引擎时应明确返回失败。
    #[cfg(lazer_calculator)]
    let diagnostic = if engine != Engine::Rust && (play.passed || play.ruleset_id == 0) {
        match official::calculate(bytes, play, _exe, &mut out, cancel) {
            Ok(()) => None,
            Err(reason) => Some(crate::diagnostics::category(&reason)),
        }
    } else if engine == Engine::Rust {
        None
    } else {
        Some("此模式不支持未通过成绩的分段计算")
    };
    #[cfg(not(lazer_calculator))]
    let diagnostic = (engine != Engine::Rust).then_some("此构建未包含官方规则集适配器");
    ensure!(!cancel.load(Ordering::Relaxed), "已取消");
    if out.max_combo == 0 {
        if engine == Engine::Official {
            crate::diagnostics::calculation("pp", "unavailable", diagnostic);
            anyhow::bail!("无法计算这局 PP，请检查游戏安装位置，或在设置中选择自动计算")
        }
        rust_estimate(&map, play, settings, &mut out)?;
    }
    crate::diagnostics::calculation("pp", &out.engine, diagnostic);
    if !play.passed {
        out.note = "按已判定的物件计算本局 PP，FC 为按当前命中分布推算的整图表现。".into();
    }
    Ok(out)
}

fn rust_estimate(
    map: &Beatmap,
    play: &Play,
    settings: Difficulty,
    out: &mut Analysis,
) -> Result<()> {
    let mode = map.mode;
    let full = settings
        .checked_calculate(map)
        .map_err(|_| anyhow::anyhow!("谱面复杂度过高"))?;
    let s = state(play);
    let mut actual = if play.passed {
        Performance::new(full.clone()).difficulty(settings.clone())
    } else {
        Performance::new(map)
            .difficulty(settings.clone())
            .passed_objects(s.total_hits(mode))
    };
    actual = actual.state(s.clone());
    let result = actual.calculate();
    let mut parts = Vec::new();
    match &result {
        PerformanceAttributes::Osu(v) => {
            parts.extend([
                ("瞄准", v.pp_aim),
                ("速度", v.pp_speed),
                ("读谱", v.pp_reading),
                ("精度", v.pp_acc),
            ]);
            if v.pp_flashlight > 0.0 {
                parts.push(("手电", v.pp_flashlight))
            }
        }
        PerformanceAttributes::Taiko(v) => {
            parts.extend([("难度", v.pp_difficulty), ("精度", v.pp_acc)])
        }
        _ => {}
    }
    let maximum = Performance::new(full.clone())
        .difficulty(settings.clone())
        .calculate()
        .pp();
    // 假设满连时，按这次游玩中成功判定的比例估算未完成部分，并补全滑条判定。
    // 结果是对另一种打法的预测，不能当成本次成绩的实得 PP。
    let fc = Performance::new(full.clone())
        .difficulty(settings)
        .combo(full.max_combo())
        .misses(0);
    let hits = s.total_hits(mode).saturating_sub(s.misses).max(1);
    let projected = |n: u32, objects: u32| (n as f64 * objects as f64 / hits as f64).round() as u32;
    let fc = match &full {
        DifficultyAttributes::Osu(_) if play.passed => {
            let fc = fc.n100(s.n100).n50(s.n50);
            if play.maximum_statistics.slider_tail_hit > 0 {
                fc.slider_end_hits(s.slider_end_hits)
            } else {
                fc
            }
        }
        DifficultyAttributes::Osu(o) => {
            let n = o.n_circles + o.n_sliders + o.n_spinners;
            let n100 = projected(s.n100, n).min(n);
            fc.n100(n100).n50(projected(s.n50, n).min(n - n100))
        }
        DifficultyAttributes::Taiko(_) => fc.n100(projected(s.n100, full.max_combo())),
        DifficultyAttributes::Catch(c) => fc
            .n300(c.n_fruits)
            .n100(c.n_droplets)
            .n_katu(s.n_katu)
            .n50(c.n_tiny_droplets.saturating_sub(s.n_katu)),
        DifficultyAttributes::Mania(_) => fc.n300(s.n300).n100(s.n100).n50(s.n50).n_katu(s.n_katu),
    }
    .calculate()
    .pp();
    ensure!(
        [result.pp(), fc, maximum, full.stars(), out.rate]
            .iter()
            .all(|v| v.is_finite()),
        "此成绩的 PP 无法计算"
    );
    out.pp = result.pp();
    out.fc = fc;
    out.perfect = maximum;
    out.stars = full.stars();
    out.max_combo = full.max_combo();
    out.parts = parts;
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn bounded_cache_accepts_exact_size_and_skips_oversize_data() {
        let temp = tempfile::NamedTempFile::new().unwrap();
        temp.as_file().set_len(32).unwrap();
        assert_eq!(super::read_cache(temp.path(), 32).unwrap().len(), 32);
        assert!(super::read_cache(temp.path(), 31).is_none());
    }

    use super::*;
    use std::fmt::Write;

    fn sample(mode: u8) -> (String, Play) {
        let mut chart = format!(
            "osu file format v14\n[General]\nMode:{mode}\n[Metadata]\nTitle:Key test\nArtist:Example\nCreator:Local\nVersion:Test\nBeatmapID:1\n[Difficulty]\nHPDrainRate:5\nCircleSize:4\nOverallDifficulty:8\nApproachRate:9\nSliderMultiplier:1.4\nSliderTickRate:1\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n"
        );
        for i in 0..100 {
            writeln!(
                chart,
                "{},192,{},1,0,0:0:0:0:",
                64 + 128 * (i % 4),
                1000 + i * 180
            )
            .unwrap();
        }
        let mut play = Play {
            ruleset_id: mode,
            passed: true,
            accuracy: 1.,
            max_combo: 100,
            total_score: 1_000_000,
            ..Play::default()
        };
        if mode == 3 {
            play.statistics.perfect = 100
        } else {
            play.statistics.great = 100
        }
        play.maximum_statistics = play.statistics.clone();
        (chart, play)
    }

    #[test]
    fn cancelled_analysis_does_not_start_official_or_fallback_calculation() {
        let (chart, play) = sample(0);
        for engine in [Engine::Auto, Engine::Official, Engine::Rust] {
            let error = calculate(
                &play,
                chart.as_bytes(),
                None,
                engine,
                &AtomicBool::new(true),
            )
            .unwrap_err();
            assert_eq!(error.to_string(), "已取消");
        }
    }

    #[test]
    fn custom_clock_rate_and_perfect_score() {
        let (chart, mut play) = sample(0);
        play.mods
            .push(serde_json::json!({"acronym":"DT","settings":{"speed_change":1.25}}));
        let a = calculate(
            &play,
            chart.as_bytes(),
            None,
            Engine::Auto,
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(a.density.iter().sum::<u32>(), 100);
        assert!((a.rate - 1.25).abs() < 0.0001);
        assert_eq!(a.max_combo, 100);
        assert!(
            a.perfect > 0. && (a.pp - a.perfect).abs() < 0.01 && (a.fc - a.perfect).abs() < 0.01
        );
    }

    #[cfg(lazer_calculator)]
    #[test]
    #[ignore = "Runs official rulesets from the configured osu!lazer installation"]
    fn local_official_rulesets() {
        let lib = crate::download::Library::load().unwrap();
        for mode in 0..4 {
            let (chart, mut play) = sample(mode);
            if mode == 0 {
                play.mods
                    .push(serde_json::json!({"acronym":"DT","settings":{"speed_change":1.25}}));
            }
            let a = calculate(
                &play,
                chart.as_bytes(),
                lib.lazer.as_deref(),
                Engine::Auto,
                &AtomicBool::new(false),
            )
            .unwrap();
            println!(
                "mode {mode} {}  {:.3}*  {:.3} PP / {:.3} SS",
                a.engine, a.stars, a.pp, a.perfect
            );
            assert!(a.engine.starts_with("osu!lazer"), "mode {mode} {}", a.note);
            assert!((a.pp - a.perfect).abs() < 0.01);
        }
    }
    #[test]
    fn judgments_follow_ruleset() {
        let mut p = Play::default();
        p.statistics.great = 7;
        p.statistics.large_tick_hit = 3;
        p.statistics.small_tick_miss = 2;
        p.statistics.slider_tail_hit = 6;
        p.statistics.miss = 1;
        p.statistics.large_tick_miss = 2;
        assert_eq!(state(&p).slider_end_hits, 6);
        p.ruleset_id = 2;
        assert_eq!(
            (state(&p).n100, state(&p).n_katu, state(&p).misses),
            (3, 2, 3)
        );
        p.ruleset_id = 3;
        p.statistics.perfect = 8;
        p.statistics.good = 2;
        assert_eq!((state(&p).n_geki, state(&p).n_katu), (8, 2));
    }

    #[test]
    #[ignore = "Uses the configured public osu! profile and downloads a difficulty file"]
    fn live_profile() {
        let api = Api::new().unwrap();
        let user = profile::detect(&crate::lazer::Location::default());
        let overview = profile::overview(
            &api,
            &user.name,
            user.mode.unwrap_or_default(),
            &AtomicBool::new(false),
        )
        .unwrap();
        profile::fetch_avatar(&api, overview.user.id, overview.user.avatar_url.as_deref()).unwrap();
        println!(
            "profile {} plays {}",
            overview.user.username,
            overview.plays.len()
        );
        let play = overview.plays.first().unwrap();
        let lib = crate::download::Library::load().unwrap();
        let a = analyse(
            &api,
            play,
            lib.lazer.as_deref(),
            Engine::Auto,
            &AtomicBool::new(false),
        )
        .unwrap();
        println!("{} {}", a.engine, a.note);
        println!(
            "{} / {} {:.2}% / {:?} / fail bins {}",
            play.beatmap.id,
            play.total_score,
            100. * play.accuracy,
            (&a.pp, &a.fc, &a.perfect, &a.parts, &a.stars, &a.max_combo),
            fail_times(&api, play.beatmap.id).unwrap().fail.len()
        );
        assert!(a.pp >= 0. && a.perfect >= a.pp);
    }
}
