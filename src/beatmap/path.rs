//! 按解析器实际使用的曲线段估算工作量。只保留最近两个点，避免再存一份路径。
use super::{Budget, MAX_CONTROLS, MAX_DEGREE, MAX_PATH_POINTS};
use anyhow::{Result, ensure};

type Point = [i32; 2];

fn coord(s: &str) -> i32 {
    s.trim()
        .parse::<f64>()
        .unwrap_or(0.)
        .clamp(-131072., 131072.) as i32
}

fn point(s: &str) -> Point {
    let mut fields = s.split(':');
    [
        coord(fields.next().unwrap_or_default()),
        coord(fields.next().unwrap_or_default()),
    ]
}

#[derive(Default)]
struct Segment {
    kind: u8,
    n: usize,
    prev: Point,
    last: Point,
    curvature: usize,
}

impl Segment {
    fn push(&mut self, p: Point) {
        if self.n >= 2 {
            let delta = |i: usize| (self.prev[i] - 2 * self.last[i] + p[i]).unsigned_abs() as usize;
            self.curvature = self.curvature.max(delta(0) + delta(1));
        }
        self.prev = self.last;
        self.last = p;
        self.n += 1;
    }

    fn count(&self, budget: &mut Budget) -> Result<()> {
        if self.n < 2 {
            return Ok(());
        }
        let (vertices, work) = match self.kind {
            b'L' => (self.n, self.n),
            b'C' => (100 * self.n, 100 * self.n),
            kind => {
                ensure!(self.n <= MAX_DEGREE + 1, "单段曲线过于复杂");
                // rosu-map 的平坦阈值为二阶差分长度 0.5。对照每层二分后
                // 理论上限缩小到四分之一，以两轴绝对值之和作保守估计。
                let mut leaves = 1;
                while leaves * leaves < self.curvature * 2 {
                    leaves *= 2;
                }
                // 三点 P 弧超过 999 个采样点时退回贝塞尔。两种路径取较大者。
                let arc = if kind == b'P' && self.n == 3 { 1000 } else { 0 };
                (
                    (self.n * leaves).max(arc),
                    (self.n * self.n * leaves).max(arc),
                )
            }
        };
        budget.vertices += vertices;
        budget.curve_work += work;
        ensure!(
            budget.vertices <= 4 * 1024 * 1024 && budget.curve_work <= 64 * 1024 * 1024,
            "谱面曲线过于复杂"
        );
        Ok(())
    }
}

impl Budget {
    pub(super) fn path(&mut self, path: &str, x: &str, y: &str) -> Result<()> {
        let mut tokens = path.split('|').peekable();
        let mut seg = Segment {
            kind: b'B',
            ..Default::default()
        };
        let mut first = true;
        let begin = self.points;
        while let Some(token) = tokens.next() {
            self.points += 1;
            ensure!(
                self.points - begin <= MAX_PATH_POINTS && self.points <= MAX_CONTROLS,
                "滑条控制点过多"
            );
            if let Some(&kind) = token.as_bytes().first().filter(|b| b.is_ascii_alphabetic()) {
                if first {
                    seg.kind = kind;
                    seg.push([coord(x), coord(y)]);
                } else {
                    // 下一段的首点也是上一段的末点。
                    if let Some(next) = tokens.peek() {
                        seg.push(point(next));
                    }
                    seg.count(self)?;
                    seg = Segment {
                        kind,
                        ..Default::default()
                    };
                }
                first = false;
                continue;
            }
            let p = point(token);
            if seg.n > 0
                && seg.last == p
                && seg.kind != b'C'
                && tokens
                    .peek()
                    .is_some_and(|s| !s.as_bytes().first().is_some_and(u8::is_ascii_alphabetic))
            {
                // 重复红点将曲线分段。解析器把坐标截断到整数后再比较。
                seg.count(self)?;
                seg = Segment {
                    kind: seg.kind,
                    ..Default::default()
                };
            }
            seg.push(p);
        }
        seg.count(self)
    }
}
