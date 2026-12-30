//! 窗口合成仍由 GPUI 管理。离屏录像和播放器动效只共享 wgpu 设备与队列，
//! 各自持有独立的命令、纹理和读回缓冲，最后一个任务退出时即可释放设备。
use anyhow::{Result, bail, ensure};
use std::sync::{
    Arc, Mutex, Weak,
    atomic::{AtomicBool, Ordering},
};

pub(crate) struct Gpu {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub info: wgpu::AdapterInfo,
    failed: Arc<AtomicBool>,
}

impl Gpu {
    /// 初始化包含适配器枚举和驱动调用，只能从后台线程进入。
    pub fn acquire() -> Result<Arc<Self>> {
        static CURRENT: Mutex<Weak<Gpu>> = Mutex::new(Weak::new());
        let mut state = CURRENT.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(gpu) = state.upgrade()
            && gpu.check().is_ok()
        {
            return Ok(gpu);
        }
        let gpu = Arc::new(Self::open()?);
        *state = Arc::downgrade(&gpu);
        Ok(gpu)
    }

    fn open() -> Result<Self> {
        let backends = wgpu::Backends::VULKAN | wgpu::Backends::DX12;
        #[cfg(test)]
        let backends = match std::env::var("OSUFUN_TEST_BACKEND").as_deref() {
            Ok("dx12") => wgpu::Backends::DX12,
            Ok("vulkan") => wgpu::Backends::VULKAN,
            _ => backends,
        };
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let mut adapters = pollster::block_on(instance.enumerate_adapters(backends));
        adapters.sort_by_key(|a| match a.get_info().device_type {
            wgpu::DeviceType::DiscreteGpu => 0,
            wgpu::DeviceType::IntegratedGpu => 1,
            _ => 2,
        });
        for adapter in adapters {
            let info = adapter.get_info();
            // 软件 Vulkan 驱动在无显卡的 Linux 机器上反而更慢，仅用于验证着色器。
            if info.device_type == wgpu::DeviceType::Cpu
                && !(cfg!(test) && std::env::var_os("OSUFUN_TEST_SOFTWARE_GPU").is_some())
            {
                continue;
            }
            let Ok((device, queue)) =
                pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
                    label: Some("osufun"),
                    ..Default::default()
                }))
            else {
                continue;
            };
            let failed = Arc::new(AtomicBool::new(false));
            let lost = failed.clone();
            device.set_device_lost_callback(move |_, _| lost.store(true, Ordering::Release));
            let error = failed.clone();
            device.on_uncaptured_error(Arc::new(move |_why: wgpu::Error| {
                #[cfg(test)]
                eprintln!("wgpu: {_why}");
                error.store(true, Ordering::Release);
            }));
            #[cfg(test)]
            eprintln!("offscreen gpu: {:?} {}", info.backend, info.name);
            return Ok(Self {
                info,
                device,
                queue,
                failed,
            });
        }
        bail!("未找到支持离屏绘制的显卡")
    }

    pub fn check(&self) -> Result<()> {
        ensure!(
            !self.failed.load(Ordering::Acquire),
            "显卡绘制失败或设备已断开"
        );
        Ok(())
    }
}
