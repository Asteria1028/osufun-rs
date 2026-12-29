//! 给两种谱面解析器共用的流式资源限制。
//! rosu-map 会在生成 Beatmap 时计算滑条曲线，读取一行时还会为每次折返
//! 分配采样节点。因此要在转交该行之前检查，不能等整张图构造完才判断。
mod calculation;
mod path;

pub(crate) use calculation::{check_calculation, check_replay, slider_timing};

use anyhow::{Result, ensure};
use rosu_map::{DecodeBeatmap, DecodeState, section::hit_objects::HitObjectType};
use std::{
    io::{self, BufRead, Read},
    sync::atomic::{AtomicBool, Ordering},
};

const MAX_OBJECTS: usize = 250_000;
const MAX_TIMING: usize = 65_536;
const MAX_CONTROLS: usize = 1_048_576;
const MAX_SPANS: usize = 150_000;
// 有些接水果转谱用上万组重复锚点绘制折线。按段限制曲线阶数，
// 不能把整条路径的字符串长度等同于一条高阶贝塞尔曲线的开销。
const MAX_LINE: usize = 1024 * 1024;
const MAX_PATH_POINTS: usize = 65_536;
const MAX_DEGREE: usize = 1024;

/// 按 osu! 的文件标识格式输出 32 位小写十六进制，保留开头的零字节。
pub(crate) fn md5_hex(bytes: impl AsRef<[u8]>) -> String {
    use md5::{Digest, Md5};
    let digest: [u8; 16] = Md5::digest(bytes).into();
    format!("{:032x}", u128::from_be_bytes(digest))
}

#[derive(Default)]
struct Budget {
    objects: usize,
    timing: usize,
    spans: usize,
    points: usize,
    latest_time: Option<f64>,
    timing_moves: usize,
    vertices: usize,
    curve_work: usize,
}

impl Budget {
    fn timing(&mut self, line: &str) -> Result<()> {
        self.timing += 1;
        ensure!(self.timing <= MAX_TIMING, "谱面时间点过多");
        if let Some(time) = line
            .split(',')
            .next()
            .and_then(|s| s.trim().parse::<f64>().ok())
            .filter(|t| t.is_finite())
        {
            if self.latest_time.is_some_and(|last| time < last) {
                // 乱序插入需要在多个时间点数组里搬移已有数据。按最坏情况预留。
                self.timing_moves += self.timing - 1;
                ensure!(self.timing_moves <= 16_000_000, "谱面乱序时间点过多");
            } else {
                self.latest_time = Some(time);
            }
        }
        Ok(())
    }

    fn object(&mut self, line: &str) -> Result<()> {
        self.objects += 1;
        ensure!(self.objects <= MAX_OBJECTS, "谱面物件过多");
        let row = line.split_once("//").map_or(line, |(data, _)| data);
        ensure!(row.len() <= MAX_LINE, "谱面物件行过长");
        let mut fields = row.split(',');
        let x = fields.next().unwrap_or_default();
        let y = fields.next().unwrap_or_default();
        let Some(kind) = fields
            .nth(1)
            .and_then(|s| s.trim().parse::<HitObjectType>().ok())
        else {
            return Ok(());
        };
        if !kind.has_flag(HitObjectType::SLIDER) || kind.has_flag(HitObjectType::CIRCLE) {
            return Ok(());
        }
        let Some(path) = fields.nth(1) else {
            return Ok(());
        };
        let Some(count) = fields.next().and_then(|v| v.trim().parse::<i32>().ok()) else {
            return Ok(());
        };
        let spans = count.max(1) as usize;
        ensure!(spans <= 9000, "单条滑条折返过多");
        self.spans += spans;
        ensure!(self.spans <= MAX_SPANS, "谱面滑条折返总数过多");
        self.path(path, x, y)
    }
}

// 保留 rosu 对 BOM、编码、章节和旧版格式的处理。不扫描第二遍文本，也不
// 复制完整文件。取消通过读取错误传播，令解析器丢弃中间状态，跳过最终曲线计算。
struct Source<'a> {
    bytes: &'a [u8],
    cancel: &'a AtomicBool,
}
impl Read for Source<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.fill_buf()?;
        self.bytes.read(buf)
    }
}
impl BufRead for Source<'_> {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(io::Error::other("已取消读取谱面"));
        }
        Ok(self.bytes)
    }
    fn consume(&mut self, n: usize) {
        self.bytes.consume(n)
    }
}

struct Checked<D, const GAMEPLAY: bool = true>(Result<D>);
struct State<D: DecodeBeatmap> {
    inner: Result<D::State>,
    budget: Budget,
}

impl<D: DecodeBeatmap> DecodeState for State<D> {
    fn create(version: i32) -> Self {
        Self {
            inner: Ok(D::State::create(version)),
            budget: Budget::default(),
        }
    }
}
impl<D: DecodeBeatmap, const GAMEPLAY: bool> From<State<D>> for Checked<D, GAMEPLAY> {
    fn from(s: State<D>) -> Self {
        Self(s.inner.map(Into::into))
    }
}

macro_rules! delegate {
    ($include:expr; $($section:ident),+ $(,)?) => {
        $(fn $section(s:&mut Self::State, line:&str)->Result<(),Self::Error> {
            if !$include { return Ok(()); }
            match &mut s.inner {
                Ok(decode) => D::$section(decode,line),
                Err(_) => Ok(()),
            }
        })+
    };
}

impl<D: DecodeBeatmap, const GAMEPLAY: bool> DecodeBeatmap for Checked<D, GAMEPLAY> {
    type State = State<D>;
    type Error = D::Error;
    fn should_skip_line(line: &str) -> bool {
        D::should_skip_line(line)
    }
    delegate!(true; parse_general, parse_metadata);
    delegate!(GAMEPLAY;
        parse_difficulty,
        parse_editor,
        parse_colors,
        parse_events,
        parse_variables,
        parse_mania,
        parse_catch_the_beat
    );
    fn parse_timing_points(s: &mut Self::State, line: &str) -> Result<(), Self::Error> {
        if let Ok(inner) = &mut s.inner {
            match s.budget.timing(line) {
                Ok(()) => return D::parse_timing_points(inner, line),
                Err(e) => s.inner = Err(e),
            }
        }
        Ok(())
    }
    fn parse_hit_objects(s: &mut Self::State, line: &str) -> Result<(), Self::Error> {
        if !GAMEPLAY {
            return Ok(());
        }
        if let Ok(inner) = &mut s.inner {
            // DecodeBeatmap 把单行解析错误当作可跳过的数据。预算错误须保存在
            // 最终结果中，否则会误将半张谱面当作完整谱面用于计分。
            match s.budget.object(line) {
                Ok(()) => return D::parse_hit_objects(inner, line),
                Err(e) => s.inner = Err(e),
            }
        }
        Ok(())
    }
}

pub(crate) fn decode<D: DecodeBeatmap>(bytes: &[u8], cancel: &AtomicBool) -> Result<D> {
    decode_sections::<D, true>(bytes, cancel)
}

/// 音乐模式只读取基本信息、元数据和节拍。不构造物件和滑条曲线。
/// 故事板解析器直接读原始事件行，即使开了故事板也不必再完整解码谱面。
pub(crate) fn music_metadata(bytes: &[u8], cancel: &AtomicBool) -> Result<rosu_map::Beatmap> {
    decode_sections::<rosu_map::Beatmap, false>(bytes, cancel)
}

fn decode_sections<D: DecodeBeatmap, const GAMEPLAY: bool>(
    bytes: &[u8],
    cancel: &AtomicBool,
) -> Result<D> {
    ensure!(bytes.len() <= 16 * 1024 * 1024, "谱面文件超过 16 MiB");
    Checked::<D, GAMEPLAY>::decode(Source { bytes, cancel })?.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use rosu_map::Beatmap;

    #[test]
    fn beatmap_id_keeps_leading_zeroes() {
        assert_eq!(md5_hex(b"a"), "0cc175b9c0f1b6a831c399e269772661");
    }

    const HEADER: &str = "osu file format v14\n[General]\nMode:0\n[Metadata]\nTitle:测试\nVersion:Map\n[Difficulty]\nSliderMultiplier:1\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n";

    fn utf16(raw: &str) -> Vec<u8> {
        std::iter::once(0xfeff_u16)
            .chain(raw.encode_utf16())
            .flat_map(u16::to_le_bytes)
            .collect()
    }

    #[test]
    fn music_metadata_reads_timing_and_script_identity_without_constructing_objects() {
        let raw = format!("{HEADER}64,192,10,1,0\n128,192,20,2,0,L|132:160,2,100\n");
        let cancel = AtomicBool::new(false);
        for bytes in [raw.as_bytes().to_vec(), utf16(&raw)] {
            let music = music_metadata(&bytes, &cancel).unwrap();
            let game = decode::<Beatmap>(&bytes, &cancel).unwrap();
            assert_eq!(music.format_version, game.format_version);
            assert_eq!(music.title, game.title);
            assert_eq!(
                music.control_points.timing_points,
                game.control_points.timing_points
            );
            assert_eq!(game.hit_objects.len(), 2);
            assert!(music.hit_objects.is_empty());
        }
    }

    #[test]
    fn files_and_legacy_encodings_still_match_the_original_decoders() {
        let text = format!(
            "{HEADER}// comment\n256,192,500,1,0\n64,48,900,6,0,B|80:96|80:96|112:32,2,100\n256,192,3000,8,0,4000\n"
        );
        let cancel = AtomicBool::new(false);
        for bytes in [
            text.as_bytes().to_vec(),
            utf16(&text),
            text.replace('\n', "\r\n").into_bytes(),
        ] {
            let old = Beatmap::from_bytes(&bytes).unwrap();
            let checked = decode::<Beatmap>(&bytes, &cancel).unwrap();
            assert_eq!(checked.hit_objects, old.hit_objects);
            assert_eq!(checked.title, "测试");
            assert_eq!(checked.hit_objects.len(), 3);
            assert_eq!(checked.control_points.timing_points.len(), 1);
            let old = rosu_pp::Beatmap::from_bytes(&bytes).unwrap();
            let checked = decode::<rosu_pp::Beatmap>(&bytes, &cancel).unwrap();
            assert_eq!(checked.hit_objects, old.hit_objects);
            assert_eq!(checked.hit_sounds, old.hit_sounds);
        }
        cancel.store(true, Ordering::Relaxed);
        assert!(decode::<Beatmap>(text.as_bytes(), &cancel).is_err());
    }

    #[test]
    fn rejects_oversized_sliders_without_returning_partial_charts() {
        let flag = AtomicBool::new(false);
        let points = "|100:100".repeat(MAX_PATH_POINTS);
        for row in [
            format!("0,0,200,6,0,L{points},2,100"),
            "0,0,200,2,0,L|10:0,999999,20".into(),
        ] {
            let text = format!("{HEADER}64,192,10,1,0\n{row}\n");
            for bytes in [text.as_bytes().to_vec(), utf16(&text)] {
                assert!(decode::<Beatmap>(&bytes, &flag).is_err());
                assert!(decode::<rosu_pp::Beatmap>(&bytes, &flag).is_err());
            }
        }
        let mut budget = Budget::default();
        for _ in 0..15 {
            budget.object("0,0,200,2,0,L|32:64,9000,10").unwrap();
        }
        assert!(budget.object("0,0,200,2,0,L|32:64,9000,10").is_ok());
        assert!(budget.object("0,0,200,2,0,L|32:64,9000,10").is_err());
    }

    #[test]
    fn repeated_red_points_split_curve_work_and_linear_paths_are_cheap() {
        let mut text = String::from("B");
        for i in 0..1500 {
            text.push_str(&format!("|{i}:0"));
        }
        assert!(Budget::default().path(&text, "0", "0").is_err());
        assert!(
            Budget::default()
                .path(&text.replacen("B", "L", 1), "0", "0")
                .is_ok()
        );
        assert!(
            Budget::default()
                .path(&text.replace("|750:0", "|750:0|750.1:0.1"), "0", "0")
                .is_ok()
        );
    }

    #[test]
    fn subdivision_effort_depends_on_curvature_and_not_only_point_count() {
        let mut curved = String::from("B");
        for i in 0..700 {
            curved.push_str(if i % 2 == 0 { "|32000:0" } else { "|-32000:0" });
        }
        assert!(Budget::default().path(&curved, "0", "0").is_err());
        let mut budget = Budget::default();
        budget.path("P|50:40|100:0", "0", "0").unwrap();
        assert!(budget.vertices >= 1000);
        budget
            .path("L|10:20|B|30:40|50:200|60:10", "0", "0")
            .unwrap();
        assert!(budget.vertices > 1000);
        let sample = "a".repeat(2500);
        budget
            .object(&format!("0,0,200,2,0,L|32:64,9000,10,,,0:0:0:0:{sample}"))
            .unwrap();
    }

    #[test]
    fn timing_points_charge_unsorted_insertions_but_allow_equal_times() {
        let mut budget = Budget::default();
        for _ in 0..10_000 {
            budget.timing("100,500,4").unwrap();
        }
        assert_eq!(budget.timing_moves, 0);
        assert!((0..2000).any(|_| budget.timing("0,500,4").is_err()));
    }

    #[test]
    #[ignore = "合成谱面解析开销对照"]
    fn local_decode_cost() {
        use std::fmt::Write;
        use std::time::Instant;
        let mut text = String::from(HEADER);
        for i in 1..=6000 {
            let suffix = if i % 6 == 0 {
                "2,0,B|120:200|140:250,2,80"
            } else {
                "1,0"
            };
            writeln!(text, "100,100,{},{suffix}", i * 150).unwrap();
        }
        let bytes = text.as_bytes();
        let mut times = [Vec::new(), Vec::new()];
        let cancel = AtomicBool::new(false);
        for i in 0..24 {
            let start = Instant::now();
            let checked = i % 4 == 1 || i % 4 == 2;
            let n = if checked {
                decode::<Beatmap>(bytes, &cancel).unwrap().hit_objects.len()
            } else {
                Beatmap::from_bytes(bytes).unwrap().hit_objects.len()
            };
            assert_eq!(n, 6000);
            if i >= 4 {
                times[usize::from(checked)].push(start.elapsed())
            }
        }
        for series in &mut times {
            series.sort_unstable();
        }
        println!(
            "6,000 objects · raw {:?} · guarded {:?}",
            times[0][5], times[1][5]
        );
    }
}
