//! Windows 的本机视频解码器。每个实例只在创建它的解码线程上使用。
//! MF 是可选系统组件，所有 DLL 入口都从 System32 动态解析，避免影响 Windows N 启动。
use anyhow::{Context, Result, bail, ensure};
use image::RgbaImage;
use libloading::os::windows::{LOAD_LIBRARY_SEARCH_SYSTEM32, Library};
use std::{
    ffi::c_void,
    os::windows::ffi::OsStrExt,
    path::Path,
    ptr::null_mut,
    sync::atomic::{AtomicBool, Ordering},
};
use windows::{
    Win32::{
        Media::MediaFoundation::*,
        System::Com::{
            COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize, StructuredStorage::PROPVARIANT,
        },
    },
    core::{GUID, HRESULT, Interface},
};

const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
const SECOND: i64 = 10_000_000; // Media Foundation 用 100ns 计时
const FRAME: i64 = SECOND / super::FPS as i64;
const MAX_ADVANCE: usize = 384;

type Raw = *mut c_void;
type Start = unsafe extern "system" fn(u32, u32) -> HRESULT;
type Stop = unsafe extern "system" fn() -> HRESULT;
type CreateAttributes = unsafe extern "system" fn(*mut Raw, u32) -> HRESULT;
type CreateMediaType = unsafe extern "system" fn(*mut Raw) -> HRESULT;
type CreateReader = unsafe extern "system" fn(*const u16, Raw, *mut Raw) -> HRESULT;

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}

struct Runtime {
    platform: Library,
    readwrite: Library,
    shutdown: Stop,
    _com: Apartment,
}

impl Runtime {
    fn start() -> Result<Self> {
        // SAFETY: COM 和 MF 成功初始化后才创建各自的 RAII 守卫。函数签名与
        // Windows SDK 一致，调用期间对应的 DLL 始终由 Runtime 持有。
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
            let com = Apartment;
            let platform = Library::load_with_flags("mfplat.dll", LOAD_LIBRARY_SEARCH_SYSTEM32)?;
            let readwrite =
                Library::load_with_flags("mfreadwrite.dll", LOAD_LIBRARY_SEARCH_SYSTEM32)?;
            let start = *platform.get::<Start>(b"MFStartup\0")?;
            let shutdown = *platform.get::<Stop>(b"MFShutdown\0")?;
            start(MF_VERSION, MFSTARTUP_FULL).ok()?;
            Ok(Self {
                platform,
                readwrite,
                shutdown,
                _com: com,
            })
        }
    }

    fn reader(&self, path: &Path) -> Result<IMFSourceReader> {
        ensure!(path.is_absolute() && path.is_file(), "本机视频路径无效");
        let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
        // canonicalize() 返回的 \\?\C:\... 会被 URL 解析器当成网络地址。
        if matches!(path.components().next(),Some(std::path::Component::Prefix(p)) if matches!(p.kind(),std::path::Prefix::VerbatimDisk(_)))
        {
            wide.drain(..4);
        }
        ensure!(!wide.contains(&0), "视频路径无效");
        wide.push(0);
        // SAFETY: 每个成功的创建调用都返回一个拥有独立引用的 COM 接口。
        unsafe {
            let mut raw = null_mut();
            self.platform
                .get::<CreateAttributes>(b"MFCreateAttributes\0")?(&mut raw, 2)
            .ok()?;
            ensure!(!raw.is_null(), "无法创建视频属性");
            let attrs = IMFAttributes::from_raw(raw);
            attrs.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)?;
            attrs.SetUINT32(&MF_SOURCE_READER_DISABLE_DXVA, 1)?;
            let mut raw = null_mut();
            self.readwrite
                .get::<CreateReader>(b"MFCreateSourceReaderFromURL\0")?(
                wide.as_ptr(),
                attrs.as_raw(),
                &mut raw,
            )
            .ok()?;
            ensure!(!raw.is_null(), "无法打开本机视频");
            let reader = IMFSourceReader::from_raw(raw);
            // 仅选第一条视频流，背景视频内的音频绝不送到音频设备。
            reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
            reader.SetStreamSelection(VIDEO, true)?;
            dimensions(&reader.GetNativeMediaType(VIDEO, 0)?)?;
            let mut raw = null_mut();
            self.platform
                .get::<CreateMediaType>(b"MFCreateMediaType\0")?(&mut raw)
            .ok()?;
            ensure!(!raw.is_null(), "无法创建像素格式");
            let output = IMFMediaType::from_raw(raw);
            output.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            output.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
            reader.SetCurrentMediaType(VIDEO, None, &output)?;
            Ok(reader)
        }
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        // 此时 Source Reader 已释放，DLL 和 COM 守卫仍然有效。
        unsafe {
            let _ = (self.shutdown)();
        }
    }
}

fn dimensions(media: &IMFMediaType) -> Result<(u32, u32)> {
    let size = unsafe { media.GetUINT64(&MF_MT_FRAME_SIZE) }?;
    let (w, h) = ((size >> 32) as u32, size as u32);
    ensure!(
        (1..=8192).contains(&w) && (1..=8192).contains(&h) && w * h <= 4096 * 4096,
        "视频尺寸超出限制"
    );
    Ok((w, h))
}

struct Format {
    w: u32,
    h: u32,
    columns: Vec<usize>,
    rows: Vec<i64>,
    stride: i32,
    duration: i64,
}

impl Format {
    fn current(reader: &IMFSourceReader) -> Result<Self> {
        unsafe {
            let ty = reader.GetCurrentMediaType(VIDEO)?;
            ensure!(
                ty.GetGUID(&MF_MT_SUBTYPE)? == MFVideoFormat_RGB32,
                "系统解码器未输出 RGB32"
            );
            let (w, h) = dimensions(&ty)?;
            // H.264 解码器可能把 180 行补齐到 192 行。按显示区域裁切后再缩放。
            let mut aperture = (0, 0, w, h);
            for key in [MF_MT_MINIMUM_DISPLAY_APERTURE, MF_MT_GEOMETRIC_APERTURE] {
                let mut data = [0u8; size_of::<MFVideoArea>()];
                let mut n = 0;
                if ty.GetBlob(&key, &mut data, Some(&mut n)).is_ok() && n as usize == data.len() {
                    // MFVideoArea 在 SDK 中仅包含整数坐标和尺寸。
                    let rect = data.as_ptr().cast::<MFVideoArea>().read_unaligned();
                    let (left, top) = (
                        u32::try_from(rect.OffsetX.value)?,
                        u32::try_from(rect.OffsetY.value)?,
                    );
                    let (width, height) =
                        (u32::try_from(rect.Area.cx)?, u32::try_from(rect.Area.cy)?);
                    ensure!(
                        width > 0 && height > 0 && left + width <= w && top + height <= h,
                        "视频显示区域无效"
                    );
                    aperture = (left, top, width, height);
                    break;
                }
            }
            let stride = ty
                .GetUINT32(&MF_MT_DEFAULT_STRIDE)
                .map_or(-(w as i32) * 4, |s| s as i32);
            let rate = ty.GetUINT64(&MF_MT_FRAME_RATE).unwrap_or(0);
            let (num, den) = ((rate >> 32) as i64, rate as u32 as i64);
            let duration = if num > 0 && den > 0 {
                (SECOND * den / num).max(1)
            } else {
                FRAME
            };
            // 尺寸变化时才计算采样坐标，逐帧只需查表，不做逐像素整数除法。
            let (left, top, visible_w, visible_h) = aperture;
            let (out_w, out_h) = super::scaled(visible_w, visible_h);
            ensure!(
                out_w > 0 && out_h > 0 && u64::from(out_w) * u64::from(out_h) <= super::MAX_PIXELS,
                "输出尺寸无效"
            );
            let columns = (0..out_w)
                .map(|x| ((left + x * visible_w / out_w) * 4) as usize)
                .collect();
            let rows = (0..out_h)
                .map(|y| i64::from(top + y * visible_h / out_h))
                .collect();
            Ok(Self {
                w,
                h,
                columns,
                rows,
                stride,
                duration,
            })
        }
    }
}

struct Cached {
    start: i64,
    end: i64,
    pixels: Option<RgbaImage>,
}

pub(super) struct Decoder {
    // Rust 按声明顺序释放字段。reader 必须在 Runtime 关闭 MF 前释放。
    reader: IMFSourceReader,
    format: Format,
    current: Option<Cached>,
    origin: Option<i64>,
    length: Option<u64>,
    eof: bool,
    _runtime: Runtime,
}

impl Decoder {
    pub(super) fn open(path: &Path) -> Result<Self> {
        let runtime = Runtime::start().context("系统未提供 Media Foundation")?;
        let reader = runtime
            .reader(path)
            .context("系统无法打开此视频或不支持其编码")?;
        let format = Format::current(&reader)?;
        // 直接跳到短视频结尾之后时，部分源读器返回 MF_E_INVALID_POSITION。
        // 先比较容器声明的时长，避免把正常结束当作解码故障禁用后续回跳。
        let length = unsafe {
            reader.GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION)
        }
        .ok()
        .and_then(|v| u64::try_from(&v).ok())
        .filter(|&v| v > 0);
        Ok(Self {
            reader,
            format,
            current: None,
            origin: None,
            length,
            eof: false,
            _runtime: runtime,
        })
    }

    pub(super) fn frame(&mut self, slot: u32, cancel: &AtomicBool) -> Result<Option<RgbaImage>> {
        ensure!(!cancel.load(Ordering::Relaxed), "已取消");
        let fps = i64::from(super::FPS);
        // 带 B 帧的 MP4 首个显示时间可能从非零处开始。首次直接定位时也先确定原点。
        if self.origin.is_none() && slot != 0 && self.frame(0, cancel)?.is_none() {
            return Ok(None);
        }
        let target = (i64::from(slot) * SECOND + fps / 2) / fps;
        if self.length.is_some_and(|end| target as u64 >= end) {
            return Ok(None);
        }
        // MP4 时间基换算有取整误差，允许 0.1ms 的误差，不跳过高帧率素材。
        const EPS: i64 = 1000;
        if let Some(current) = &self.current
            && target + EPS >= current.start
            && target + EPS < current.end
            && let Some(pixels) = &current.pixels
        {
            return Ok(Some(pixels.clone()));
        }
        let seek = match &self.current {
            Some(f) => target + EPS < f.end || target > f.end.saturating_add(SECOND),
            None => target > SECOND || self.eof,
        };
        if seek {
            // SetCurrentPosition 落在目标之前的关键帧，继续读到覆盖目标时间的帧。
            if let Err(e) = unsafe {
                self.reader
                    .SetCurrentPosition(&GUID::zeroed(), &PROPVARIANT::from(target))
            } {
                if e.code() == MF_E_INVALID_POSITION && target > 0 {
                    self.eof = true;
                    self.current = None;
                    return Ok(None);
                }
                return Err(e.into());
            }
            self.current = None;
            self.eof = false;
        }
        for _ in 0..MAX_ADVANCE {
            ensure!(!cancel.load(Ordering::Relaxed), "已取消");
            if self.eof {
                return Ok(None);
            }
            let (mut flags, mut ts, mut sample) = (0, 0, None);
            unsafe {
                self.reader.ReadSample(
                    VIDEO,
                    0,
                    None,
                    Some(&mut flags),
                    Some(&mut ts),
                    Some(&mut sample),
                )?;
            }
            ensure!(
                flags & MF_SOURCE_READERF_ERROR.0 as u32 == 0,
                "系统视频解码出错"
            );
            if flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 as u32 != 0 {
                self.format = Format::current(&self.reader)?;
            }
            self.eof = flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0;
            let Some(sample) = sample else { continue };
            let duration = unsafe { sample.GetSampleDuration() }
                .ok()
                .filter(|&d| d > 0)
                .unwrap_or(self.format.duration);
            let ts = ts
                .checked_sub(*self.origin.get_or_insert(ts))
                .context("视频起点异常")?;
            let end = ts.checked_add(duration).context("视频帧时间异常")?;
            if end <= target + EPS {
                continue;
            }
            let buffer = unsafe { sample.ConvertToContiguousBuffer() }?;
            let pixels = self.format.copy(&buffer)?;
            self.current = Some(Cached {
                start: ts,
                end,
                // 只有低帧率源的同一画面跨多个输出时间片才需要额外保留一份。
                pixels: (end > target + FRAME + EPS).then(|| pixels.clone()),
            });
            return Ok(Some(pixels));
        }
        bail!("视频关键帧间隔过长，已停止追帧")
    }
}

enum Lock<'a> {
    Surface(IMF2DBuffer2),
    Linear(&'a IMFMediaBuffer),
}
impl Drop for Lock<'_> {
    fn drop(&mut self) {
        // SAFETY: 每个守卫只在对应 Lock 成功后构造。
        unsafe {
            let _ = match self {
                Self::Surface(b) => b.Unlock2D(),
                Self::Linear(b) => b.Unlock(),
            };
        }
    }
}

impl Format {
    fn copy(&self, buf: &IMFMediaBuffer) -> Result<RgbaImage> {
        let (mut base, mut top, mut length, mut pitch) = (null_mut(), null_mut(), 0, self.stride);
        // SAFETY: 只读已锁定的 RGB32 平面。二维缓冲区直接提供首行指针；
        // 线性 RGB 若为负步长，首行位于最后一条扫描线。
        unsafe {
            let _guard = if let Ok(surface) = buf.cast::<IMF2DBuffer2>() {
                surface.Lock2DSize(
                    MF2DBuffer_LockFlags_Read,
                    &mut top,
                    &mut pitch,
                    &mut base,
                    &mut length,
                )?;
                Lock::Surface(surface)
            } else {
                buf.Lock(&mut base, None, Some(&mut length))?;
                Lock::Linear(buf)
            };
            ensure!(
                !base.is_null() && (1..=128 * 1024 * 1024).contains(&length),
                "视频缓冲区无效"
            );
            let row = i64::from(self.w) * 4;
            let pitch = i64::from(pitch);
            ensure!(pitch.abs() >= row, "视频行宽不足");
            let span = pitch * (i64::from(self.h) - 1);
            let start = if matches!(_guard, Lock::Surface(_)) {
                ensure!(!top.is_null(), "视频首行无效");
                (top as usize)
                    .checked_sub(base as usize)
                    .filter(|&n| n < length as usize)
                    .context("视频首行越界")? as i64
            } else {
                (-span).max(0)
            };
            ensure!(
                start + span.min(0) >= 0 && start + span.max(0) + row <= i64::from(length),
                "视频像素越界"
            );
            let w = self.columns.len();
            let mut out = RgbaImage::new(w as u32, self.rows.len() as u32);
            for (&source_y, dst) in self.rows.iter().zip(out.chunks_exact_mut(w * 4)) {
                let line = base.add((start + pitch * source_y) as usize);
                for (&offset, pixel) in self.columns.iter().zip(dst.as_chunks_mut::<4>().0) {
                    let ptr = line.add(offset);
                    // RGB32 在小端内存中是 BGRX，保留蓝红顺序并丢弃未定义的 X。
                    *pixel = [*ptr, *ptr.add(1), *ptr.add(2), 255];
                }
            }
            Ok(out)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "需要 Windows Media Foundation 和 target/replay-video.mp4 合成无声视频"]
    fn native_video_seek_and_extensionless() -> Result<()> {
        let path = std::env::current_dir()?.join("target/replay-video.mp4");
        let folder = tempfile::tempdir()?;
        let raw = folder.path().join("a".repeat(64));
        std::fs::copy(&path, &raw)?;
        let cancel = AtomicBool::new(false);
        for path in [path, raw.canonicalize()?] {
            let mut decoder = Decoder::open(&path).context("无法打开测试视频")?;
            let first = decoder.frame(0, &cancel)?.context("首帧不存在")?;
            ensure!(
                first.dimensions() == (320, 180),
                "测试视频尺寸不符 {:?}",
                first.dimensions()
            );
            ensure!(first.pixels().all(|p| p[3] == 255), "RGB32 未填充 alpha");
            // testsrc2 首帧左下是红色，右上是蓝色。检查 BGR 通道与行方向。
            let (red, blue) = (first.get_pixel(35, 160), first.get_pixel(210, 21));
            ensure!(
                red[2] > 210 && red[0] < 40 && blue[0] > 210 && blue[2] < 40,
                "颜色或方向错误，红 {:?} 蓝 {:?}",
                red.0,
                blue.0
            );
            let mut linear = vec![first];
            for i in 1..144 {
                linear.push(decoder.frame(i, &cancel)?.context("提前结束")?);
            }
            ensure!(decoder.frame(144, &cancel)?.is_none(), "末帧后没有 EOF");
            ensure!(linear[0] != linear[73], "视频画面未更新");
            for i in [72, 0, 102, 101, 100, 24, 25, 143, 0] {
                let actual = decoder.frame(i, &cancel)?.context("定位后无帧")?;
                ensure!(
                    actual == linear[i as usize],
                    "跳转到第 {i} 帧时与顺序读取不符"
                );
            }
            ensure!(
                decoder.frame(0, &AtomicBool::new(true)).is_err(),
                "未响应取消"
            );
        }
        Ok(())
    }
}
