//! 已按各自 offset 校正的两条时间轴。原文决定同步、点击和滚动位置，
//! 译文只作补充。全程单向扫描，避免在密集时间标签中枚举所有行对。
use super::{LIMIT, LyricLine, Sheet};
use anyhow::{Result, ensure};
use std::path::Path;

// 两种导出的时间精度可能不同。仅允许很小的舍入或标注差异，不尝试猜整首歌的偏移。
const TOLERANCE: u64 = 80;
type Timed = (u64, LyricLine);

#[derive(Default)]
struct Matches {
    eligible: usize,
    aligned: usize,
    added: usize,
}

fn attach(lines: &mut [Timed], translated: Vec<Timed>) -> Matches {
    let mut stats = Matches::default();
    let mut i = 0;
    let mut previous = None;
    let mut translated = translated.into_iter().peekable();
    while let Some((at, other)) = translated.next() {
        let prev = previous.replace(at);
        if other.original == "//" && other.translation.is_none() {
            continue;
        }
        stats.eligible += 1;
        // 找到原文中第一行不早于 at 的位置。精确匹配优先，包括相邻密集的逐字行。
        while i < lines.len() && lines[i].0 < at {
            i += 1;
        }
        let target = if lines.get(i).is_some_and(|l| l.0 == at) {
            i
        } else {
            let near = |ms: u64| ms.abs_diff(at) <= TOLERANCE;
            let left = i.checked_sub(1).filter(|&j| near(lines[j].0));
            let right = lines.get(i).filter(|l| near(l.0)).map(|_| i);
            let Some(j) = left.xor(right) else {
                continue;
            };
            let time = lines[j].0;
            // 两个方向都要求唯一，相邻译文可能正好精确命中，不能提前占掉该行。
            if (j > 0 && near(lines[j - 1].0))
                || lines.get(j + 1).is_some_and(|l| near(l.0))
                || prev.is_some_and(|p| time.abs_diff(p) <= TOLERANCE)
                || translated
                    .peek()
                    .is_some_and(|l| time.abs_diff(l.0) <= TOLERANCE)
                || lines[j].1.translation.is_some()
            {
                continue;
            }
            j
        };
        stats.aligned += 1;
        let line = &mut lines[target].1;
        let empty = line.translation.is_none();
        line.merge(other);
        stats.added += usize::from(empty && line.translation.is_some());
    }
    stats
}

impl Sheet {
    pub(super) fn attach_translation(&mut self, data: &str) {
        if let Self::Synced(lines) = self
            && let Ok(Self::Synced(translations)) = Self::parse(data)
        {
            attach(lines, translations);
        }
    }

    /// 后台只生成一个候选。格式错误、切歌或译文时间不可靠时不改动已有歌词。
    pub fn with_translation(&self, path: &Path) -> Result<Self> {
        ensure!(
            path.extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("lrc")),
            "请选择带时间戳的 LRC 译文"
        );
        self.pair(Self::local(path)?)
    }

    fn pair(&self, translated: Self) -> Result<Self> {
        let (Self::Synced(lines), Self::Synced(other)) = (self, translated) else {
            anyhow::bail!("原文与译文都需要 LRC 时间戳");
        };
        ensure!(!self.has_translation(), "当前歌词已有译文");
        // 译文和原文共享单份缓存限额，限制多时间标签展开后的大小。
        let len = lines
            .iter()
            .chain(&other)
            .map(|(_, l)| l.original.len() + l.translation.as_ref().map_or(0, String::len))
            .sum::<usize>();
        ensure!(len <= LIMIT as usize, "原文与译文合计不能超过 512 KiB");
        let mut merged = lines.clone();
        let result = attach(&mut merged, other);
        ensure!(
            result.added > 0 && result.aligned * 2 >= result.eligible,
            "译文时间与原文不符，请选择同一版本的 LRC"
        );
        Ok(Self::Synced(merged))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn original_clock_and_seeking_survive_offsets_rounding_and_gaps() -> Result<()> {
        let src = Sheet::parse("[00:01.000]A\n[00:02.000]B\n[00:03.000]C\n[00:04.000]D")?;
        let extra = Sheet::parse("[offset:100]\n[00:03.180]丙\n[00:01.021]甲\n[00:04.181]错位")?;
        let Sheet::Synced(merged) = src.pair(extra)? else {
            unreachable!()
        };
        assert_eq!(
            merged.iter().map(|l| l.0).collect::<Vec<_>>(),
            [1000, 2000, 3000, 4000]
        );
        assert_eq!(
            merged
                .iter()
                .map(|l| l.1.translation.as_deref())
                .collect::<Vec<_>>(),
            [Some("甲"), None, Some("丙"), None]
        );
        assert_eq!(Sheet::index(&merged, 2999), Some(1));
        assert_eq!(Sheet::index(&merged, 3000), Some(2));
        assert!(!src.has_translation());
        Ok(())
    }

    #[test]
    fn exact_anchors_win_and_ambiguous_neighbours_are_skipped_in_both_directions() -> Result<()> {
        let mut s =
            Sheet::parse("[00:00.99]A\n[00:01.01]B\n[00:02]C\n[00:03]D\n[00:04]E\n[00:04.05]F")?;
        s.attach_translation(
            "[00:01]甲\n[00:01.01]乙\n[00:01.99]疑\n[00:02.01]似\n[00:02.99]丁\n[00:04.07]歧义",
        );
        let Sheet::Synced(data) = s else {
            unreachable!()
        };
        assert_eq!(
            data.iter()
                .map(|l| l.1.translation.as_deref())
                .collect::<Vec<_>>(),
            [None, Some("乙"), None, Some("丁"), None, None]
        );
        Ok(())
    }

    #[test]
    fn mismatched_versions_plain_text_and_repeated_imports_keep_the_original() -> Result<()> {
        let src = Sheet::parse("[00:01]A\n[00:02]B\n[00:03]C")?;
        for text in [
            "无时间戳",
            "[00:01]甲\n[00:05]乙\n[00:07]丙",
            "[00:01]A\n[00:02]//",
        ] {
            assert!(src.pair(Sheet::parse(text)?).is_err());
        }
        let joined = src.pair(Sheet::parse("[00:01]甲\n[00:02]B\n[00:03]C")?)?;
        assert!(joined.pair(Sheet::parse("[00:01]乙")?).is_err());
        assert!(joined.has_translation() && !src.has_translation());
        Ok(())
    }

    #[test]
    fn combined_budget_is_checked_before_copying_lines() -> Result<()> {
        let huge = Sheet::parse(&format!("[00:01]{}", "A".repeat(LIMIT as usize - 2)))?;
        assert!(huge.pair(Sheet::parse("[00:01]甲")?).is_err());
        assert!(!huge.has_translation());
        Ok(())
    }

    #[test]
    #[ignore = "本地两份各三千行的合成 LRC，多次配对并释放"]
    fn local_translation_pressure() -> Result<()> {
        use std::fmt::Write;
        let mut a = String::new();
        let mut b = String::new();
        for i in 0..3000 {
            writeln!(a, "[{:02}:{:02}.000]row {i}", i / 60, i % 60)?;
            writeln!(b, "[{:02}:{:02}.035]行 {i}", i / 60, i % 60)?;
        }
        let now = std::time::Instant::now();
        let base = Sheet::parse(&a)?;
        for _ in 0..64 {
            let Sheet::Synced(merged) = base.pair(Sheet::parse(&b)?)? else {
                unreachable!()
            };
            assert!(merged.iter().all(|l| l.1.translation.is_some()));
            for i in (0..3000).rev() {
                assert_eq!(Sheet::index(&merged, i * 1000), Some(i as usize));
            }
        }
        println!("64 x 3000 timed pairs + 192k seeks: {:?}", now.elapsed());
        Ok(())
    }
}
