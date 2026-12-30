//! 以应用可见的设备预算约束在途帧、图集和滑条遮罩。按任务分配，不在热路径轮询驱动。
//! 这里只计算显式分配的纹理与缓冲，不包含驱动内部资源和独立 FFmpeg 进程。
use super::super::{Effects, Glow};
use anyhow::{Result, ensure};
const MIB: usize = 1024 * 1024;

#[derive(Clone, Copy)]
pub(super) struct Budget {
    pub pages: usize,
    pub large: usize,
    pub slider_pixels: usize,
    pub frames: usize,
}
impl Default for Budget {
    fn default() -> Self {
        Self {
            pages: 3,
            large: 64 * MIB,
            slider_pixels: 16 * MIB,
            frames: 2,
        }
    }
}

impl Budget {
    pub fn plan(
        available: usize,
        requested: u16,
        [w, h]: [u32; 2],
        effects: Effects,
        video: bool,
    ) -> Result<Self> {
        let limit = if requested == 0 {
            available
        } else {
            available.min(usize::from(requested) * MIB)
        };
        let pixels = w as usize * h as usize;
        let read = pixels * 3 / 2;
        let mut fixed = 2 * MIB + pixels * 8 + read; // 实例、底图、合成目标和 NV12 工作缓冲。
        if video {
            fixed += 1920 * 1080 * 4;
        }
        if effects != Effects::default() {
            fixed += pixels * 4;
        }
        if effects.samples > 1 {
            fixed += pixels * 8;
        }
        if effects.glow != Glow::Off {
            fixed += pixels / 2;
        }
        // 4K 的单次回读接近 12 MiB，双缓冲已经能和编码交错。较小画面可多预取一帧。
        let max = if h > 1440 { 2 } else { 3 };
        let mut frames = max;
        while frames > 1 && fixed + frames * read + 48 * MIB > limit {
            frames -= 1;
        }
        ensure!(
            fixed + frames * read + 32 * MIB <= limit,
            "显存预算不足，请降低分辨率或采样倍数"
        );
        let spare = limit - fixed - frames * read;
        let pages = (spare / (48 * MIB)).clamp(1, 3);
        let rest = spare - pages * 16 * MIB;
        let slider_bytes = (rest / 3).clamp(8 * MIB, 32 * MIB);
        Ok(Self {
            pages,
            large: (rest - slider_bytes).min(64 * MIB),
            slider_pixels: slider_bytes / 2,
            frames,
        })
    }
}

pub(super) fn available(info: &wgpu::AdapterInfo) -> usize {
    let cap = match info.device_type {
        wgpu::DeviceType::DiscreteGpu => 1024 * MIB,
        wgpu::DeviceType::IntegratedGpu => 384 * MIB,
        _ => 256 * MIB,
    };
    // 保留一半余量给窗口、游戏和编码器。驱动不提供数据时使用保守的设备分类上限。
    system(info).map_or(cap, |bytes| (bytes / 2).min(cap))
}

#[cfg(windows)]
fn system(info: &wgpu::AdapterInfo) -> Option<usize> {
    use windows::{
        Win32::Graphics::Dxgi::{
            CreateDXGIFactory1, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, DXGI_QUERY_VIDEO_MEMORY_INFO,
            IDXGIAdapter3, IDXGIFactory1,
        },
        core::Interface,
    };
    // SAFETY: 枚举和查询均为同步只读调用。结构体由当前栈持有，接口由 windows-rs 管理引用计数。
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
        for i in 0..32 {
            let Ok(adapter) = factory.EnumAdapters1(i) else {
                break;
            };
            let desc = adapter.GetDesc1().ok()?;
            if desc.VendorId != info.vendor || desc.DeviceId != info.device {
                continue;
            }
            let local: IDXGIAdapter3 = adapter.cast().ok()?;
            let mut memory = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
            local
                .QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut memory)
                .ok()?;
            return (memory.Budget > 0)
                .then(|| memory.Budget.saturating_sub(memory.CurrentUsage) as usize);
        }
    }
    None
}

#[cfg(target_os = "linux")]
fn system(info: &wgpu::AdapterInfo) -> Option<usize> {
    use std::fs;
    // 支持导出显存信息的 DRM 驱动。通过厂商和设备 ID 筛选，避免读到核显的值。
    for card in fs::read_dir("/sys/class/drm").ok()?.flatten().take(128) {
        let root = card.path().join("device");
        let value = |name: &str| fs::read_to_string(root.join(name)).ok();
        let id = |name| u32::from_str_radix(value(name)?.trim().trim_start_matches("0x"), 16).ok();
        if id("vendor") != Some(info.vendor) || id("device") != Some(info.device) {
            continue;
        }
        let total = value("mem_info_vram_total")?.trim().parse::<usize>().ok()?;
        let used = value("mem_info_vram_used")?.trim().parse::<usize>().ok()?;
        return (total > 0).then(|| total.saturating_sub(used));
    }
    None
}

#[cfg(not(any(windows, target_os = "linux")))]
fn system(_: &wgpu::AdapterInfo) -> Option<usize> {
    None
}

#[test]
fn budget_caps_inflight_frames_and_rejects_oversized_effects() {
    let normal = Effects::default();
    let plan = |n, h, fx| Budget::plan(n * MIB, 0, [h * 16 / 9, h], fx, false);
    assert_eq!(plan(512, 1080, normal).unwrap().frames, 3);
    assert_eq!(plan(512, 2160, normal).unwrap().frames, 2);
    assert_eq!(plan(136, 2160, normal).unwrap().frames, 1);
    assert!(
        plan(
            128,
            2160,
            Effects {
                samples: 8,
                glow: Glow::Bright
            }
        )
        .is_err()
    );
    assert!(Budget::plan(64 * MIB, 512, [3840, 2160], normal, false).is_err());
}
