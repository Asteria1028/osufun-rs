//! osu!standard 回放只读时间轴。输入帧、谱面物件和播放器共用谱面毫秒。
//! 原局时钟负责画面推进和真实时间换算，观看时慢放不改变统计。

mod decode;
mod rate;

#[cfg(test)]
mod tests;
#[cfg(test)]
pub use tests::{test_modded_osr, test_osr};

use anyhow::Result;
use serde_json::Value;
use std::sync::atomic::AtomicBool;

pub const MAX_REPLAY_BYTES: usize = 16 * 1024 * 1024;

#[derive(Debug)]
pub struct Replay {
    pub beatmap_md5: String,
    pub player: String,
    pub version: i32,
    pub is_lazer: bool,
    pub max_combo: u32,
    /// 只用来核对重演结果，不能根据总数反推某次点击是否命中。
    pub(crate) recorded: crate::profile::Judgments,
    health: Vec<(f32, f32)>,
    pub score: u64,
    pub mods: Vec<Value>,
    pub clock_rate: f32,
    curve: Option<rate::Curve>,
    pub first_ms: f32,
    pub last_ms: f32,
    frames: Vec<Frame>,
    presses: Vec<Press>,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Frame {
    pub ms: f32,
    pub x: f32,
    pub y: f32,
    pub buttons: u8,
    raw_actions: u8,
}

impl Frame {
    pub(crate) fn same_actions(&self, other: &Self) -> bool {
        self.raw_actions == other.raw_actions
    }

    pub(crate) fn sample_interval(rate: f32) -> f32 {
        (1000. / 60.) * rate
    }

    /// lazer 的普通轨迹帧按 60 Hz 限流，按键和判定会强制录帧。
    /// 导出时两端绝对时间分别四舍五入，给间隔留足 1 ms 的不确定范围。
    /// 这里还要比较烟雾等非击打动作，单看左右键会把动作变化误判为判定事件。
    pub(crate) fn forced_after(&self, prev: &Self, rate: f32) -> bool {
        let gap = self.ms - prev.ms;
        self.same_actions(prev) && gap > 0. && gap + 1. < Self::sample_interval(rate)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Press {
    pub ms: f32,
    pub left: bool,
    left_total: u32,
    pub interval_ms: Option<f32>,
}

#[derive(Clone, Copy, Debug)]
pub struct Sample {
    pub x: f32,
    pub y: f32,
    pub left: bool,
    pub right: bool,
    pub kps: u32,
    pub press_count: usize,
    pub frame_index: usize,
}

impl Replay {
    #[cfg(test)]
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        Self::parse_with_cancel(bytes, &AtomicBool::new(false))
    }

    pub fn parse_with_cancel(bytes: &[u8], cancel: &AtomicBool) -> Result<Self> {
        decode::parse(bytes, cancel)
    }

    pub fn frame_count(&self) -> usize {
        self.frames.len()
    }

    /// 原始输入顺序，保留同一毫秒内的按下与松开。
    pub(crate) fn frames(&self) -> &[Frame] {
        &self.frames
    }

    /// .osr 仅存稀疏的血量采样。部分客户端没有写入此字段。
    pub fn health(&self) -> &[(f32, f32)] {
        &self.health
    }

    pub fn presses(&self) -> &[Press] {
        &self.presses
    }

    /// 同一毫秒可能有多条输入。绘制该时刻最后一帧，逐帧查看则跳到不同的时间点。
    pub fn step(&self, ms: f32, forward: bool) -> f32 {
        if !forward && ms < self.first_ms {
            return 0.;
        }
        let i = if forward {
            self.frames
                .partition_point(|f| f.ms <= ms)
                .min(self.frames.len() - 1)
        } else {
            self.frames.partition_point(|f| f.ms < ms).saturating_sub(1)
        };
        self.frames[i].ms
    }

    fn index(&self, ms: f32) -> usize {
        self.frames
            .partition_point(|f| f.ms <= ms)
            .saturating_sub(1)
    }

    fn position(&self, i: usize, ms: f32) -> (f32, f32) {
        let a = self.frames[i];
        let Some(b) = self.frames.get(i + 1).filter(|_| ms > a.ms) else {
            return (a.x, a.y);
        };
        let t = (ms - a.ms) / (b.ms - a.ms);
        (a.x + t * (b.x - a.x), a.y + t * (b.y - a.y))
    }

    /// 拖尾连续查询多个历史时刻，仅做光标插值。坐标已经是实际游玩位置。
    pub fn cursor(&self, ms: f32) -> (f32, f32) {
        self.position(self.index(ms), ms)
    }

    /// 左键按下次数存为前缀，右键次数由总数相减，在跳转时也无需回扫整场输入。
    pub fn key_counts(&self, ms: f32) -> (usize, usize) {
        let count = self.presses.partition_point(|p| p.ms <= ms);
        let left = self.presses[..count]
            .last()
            .map_or(0, |p| p.left_total as usize);
        (left, count - left)
    }

    pub fn sample(&self, ms: f32) -> Sample {
        let frame_index = self.index(ms);
        let (x, y) = self.position(frame_index, ms);
        // 光标位置可插值，按键只在录到的时刻切换，避免慢放时提前按下。
        let buttons = if (self.first_ms..=self.last_ms).contains(&ms) {
            self.frames[frame_index].buttons
        } else {
            0
        };
        let press_count = self.presses.partition_point(|p| p.ms <= ms);
        let start = self.map_ms(self.real_ms(ms) - 1000.);
        let before = self.presses[..press_count].partition_point(|p| p.ms <= start);
        Sample {
            x,
            y,
            left: buttons & 1 != 0,
            right: buttons & 2 != 0,
            kps: (press_count - before) as u32,
            press_count,
            frame_index,
        }
    }
}

fn key_presses(frames: &[Frame], rate: f32) -> Vec<Press> {
    let mut presses = Vec::new();
    let mut held = 0;
    let mut last = None;
    let mut left_total = 0;
    for frame in frames {
        let down = frame.buttons & !held;
        held = frame.buttons;
        for key in [1, 2] {
            if down & key != 0 {
                left_total += u32::from(key == 1);
                presses.push(Press {
                    left_total,
                    ms: frame.ms,
                    left: key == 1,
                    interval_ms: last.map(|at: f32| (frame.ms - at) / rate),
                });
                last = Some(frame.ms);
            }
        }
    }
    presses
}
