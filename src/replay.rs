//! 录像只读时间轴。输入帧、谱面物件和播放器共用谱面毫秒。
//! 原局时钟负责画面推进和真实时间换算，观看时慢放不改变统计。

mod decode;
mod rate;

#[cfg(test)]
mod tests;
#[cfg(test)]
pub(crate) use tests::{
    test_frames_osr, test_modded_frames, test_modded_osr, test_osr, test_stable_spinner,
};
#[cfg(all(test, feature = "ui-tests"))]
pub(crate) use tests::{
    test_health_osr, test_input_osr, test_mania_regrab, test_mania_rounded_releases,
};

use anyhow::Result;
use serde_json::Value;
use std::sync::atomic::AtomicBool;

pub const MAX_REPLAY_BYTES: usize = 16 * 1024 * 1024;
pub(crate) const MOD_REBALANCE: i32 = 30_000_017;
/// ManiaRuleset 最多双舞台，每个舞台 10 键。所有合法按键掩码均能在 f32 中精确表示。
pub(crate) const MAX_COLUMNS: usize = 20;

/// 谱面的精确门槛是 f64，播放器按 f32 毫秒查询。向前取最近可用时刻，
/// 使播放头满足 t >= 门槛才触发，不把整数毫秒之后的事件舍入到该整数上。
pub(crate) fn first_time_at_or_after(ms: f64) -> f32 {
    let t = ms as f32;
    if f64::from(t) < ms { t.next_up() } else { t }
}

#[derive(Debug)]
pub struct Replay {
    /// 录像自身的玩法。转谱时它和原始 .osu 文件的模式不同。
    pub(crate) mode: u8,
    /// 匹配本机 .osr 的内容标识，列出同图候选时无须逐一解压。
    pub(crate) file_hash: [u8; 32],
    pub beatmap_md5: String,
    pub player: String,
    pub version: i32,
    rebalanced_client: bool,
    /// 原生标准模式、太鼓和 mania 在 2025 年 7 月前使用连续命中窗口。
    pub(crate) original_hit_windows: bool,
    /// 此原生回放早于判定额外录帧机制。
    pub(crate) sparse_judgements: bool,
    /// 原生 ST 早期把滑条尾当作独立的 300 / Miss。
    pub(crate) graded_strict_tails: bool,
    pub is_lazer: bool,
    pub max_combo: u32,
    /// 只用来核对重演结果，不能根据总数反推某次点击是否命中。
    pub(crate) recorded: crate::profile::Judgments,
    /// 旧头部没有分开记录接水果的香蕉等奖励。缺少扩展区时不能把缺失当成零。
    pub(crate) has_statistics: bool,
    health: Vec<(f32, f32)>,
    pub score: u64,
    pub mods: Vec<Value>,
    pub clock_rate: f32,
    curve: Option<rate::Curve>,
    pub first_ms: f32,
    pub last_ms: f32,
    frames: Vec<Frame>,
    presses: Vec<Press>,
    // 仅供皮肤 HUD 的第三个动作键。无烟雾时不分配，也不并入击打次数和 KPS。
    smoke: Box<[f32]>,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Frame {
    pub ms: f32,
    pub x: f32,
    pub y: f32,
    pub buttons: u8,
    pub(crate) raw_actions: u8,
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
    /// 画布、皮肤 HUD 和侧栏共用同一个采样时刻，包括拖动时的预览位置。
    pub ms: f32,
    pub x: f32,
    pub y: f32,
    pub left: bool,
    pub right: bool,
    pub kps: u32,
    pub key_counts: (usize, usize),
    smoke_down: bool,
}

impl Sample {
    pub fn press_count(&self) -> usize {
        self.key_counts.0 + self.key_counts.1
    }
}

impl Replay {
    /// 有些线上录像的容器版本仍是 30000016，实际录制客户端已经启用新版倍率。
    /// 只修正这一处已知冲突。物件规则、文件解析与日志仍保留原始版本。
    pub(crate) fn multiplier_version(&self) -> i32 {
        if self.version == MOD_REBALANCE - 1 && self.rebalanced_client {
            MOD_REBALANCE
        } else {
            self.version
        }
    }

    #[cfg(test)]
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        Self::parse_with_cancel(bytes, &AtomicBool::new(false))
    }

    pub fn parse_with_cancel(bytes: &[u8], cancel: &AtomicBool) -> Result<Self> {
        // 判定重演、双局比较等入口只允许标准模式，其他模式有独立的操作分析。
        decode::parse(bytes, 0, cancel)
    }

    pub(crate) fn for_mode(bytes: &[u8], mode: u8, cancel: &AtomicBool) -> Result<Self> {
        decode::parse(bytes, mode, cancel)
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

    /// 当前时刻已经记录的最后一笔血量。首个样本前留空，回退进度不会提前看到后面的失误。
    pub(crate) fn health_at(&self, ms: f32) -> Option<f32> {
        let i = self.health.partition_point(|&(time, _)| time <= ms);
        self.health[..i].last().map(|&(_, hp)| hp)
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

    pub fn frame_number(&self, ms: f32) -> usize {
        self.frames.partition_point(|f| f.ms <= ms)
    }

    fn index(&self, ms: f32) -> usize {
        self.frame_number(ms).saturating_sub(1)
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

    pub(crate) fn smoke_at(&self, sample: &Sample) -> (bool, usize) {
        (
            sample.smoke_down,
            self.smoke.partition_point(|&at| at <= sample.ms),
        )
    }

    pub fn sample(&self, ms: f32) -> Sample {
        let frame_index = self.index(ms);
        let (x, y) = self.position(frame_index, ms);
        // 光标位置可插值，按键只在录到的时刻切换，避免慢放时提前按下。
        let active = (self.first_ms..=self.last_ms).contains(&ms);
        let frame = &self.frames[frame_index];
        // 侧栏与皮肤按键栏共用左右键前缀，避免为了读累计次数再查一次输入时间。
        let key_counts = self.key_counts(ms);
        let press_count = key_counts.0 + key_counts.1;
        let start = self.map_ms(self.real_ms(ms) - 1000.);
        let before = self.presses[..press_count].partition_point(|p| p.ms <= start);
        Sample {
            ms,
            x,
            y,
            left: active && frame.buttons & 1 != 0,
            right: active && frame.buttons & 2 != 0,
            kps: (press_count - before) as u32,
            key_counts,
            smoke_down: active && frame.raw_actions & 16 != 0,
        }
    }
}

fn key_presses(frames: &[Frame], rate: f32) -> (Vec<Press>, Box<[f32]>) {
    let mut presses = Vec::new();
    let mut smoke = Vec::new();
    let mut smoking = false;
    let mut held = 0;
    let mut last = None;
    let mut left_total = 0;
    for frame in frames {
        let active = frame.raw_actions & 16 != 0;
        if active && !smoking {
            smoke.push(frame.ms);
        }
        smoking = active;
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
    (presses, smoke.into_boxed_slice())
}
