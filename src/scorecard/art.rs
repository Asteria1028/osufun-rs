//! 图片由 image 受限解码。SVG 层只接收程序生成的形状与文字，禁用 href 解析。
use super::{HEIGHT, WIDTH};
use image::{DynamicImage, ImageDecoder, ImageReader, Limits, RgbaImage};
use resvg::{
    tiny_skia::Pixmap,
    usvg::{
        self,
        fontdb::{Database, Family, Query},
    },
};
use std::{
    fs::File,
    io::{Cursor, Read},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
    time::SystemTime,
};

const MIB: u64 = 1024 * 1024;
pub(super) const AVATAR: (u32, u32, u32) = (1492, 78, 34);

struct Fonts {
    system: usvg::FontdbResolver,
    regular: OnceLock<Option<usvg::FontKey>>,
    bold: OnceLock<Option<usvg::FontKey>>,
}

impl usvg::FontResolver for Fonts {
    fn select_font(&self, font: &usvg::Font) -> Option<usvg::FontKey> {
        // 成绩卡和回放文字只用 sans-serif 的两种字重，避免逐字段遍历字体库。
        let slot = if font.weight() >= 600 {
            &self.bold
        } else {
            &self.regular
        };
        *slot.get_or_init(|| self.system.select_font(font))
    }

    fn select_fallback(
        &self,
        c: char,
        font: &usvg::Font,
        used: &[usvg::FontKey],
    ) -> Option<usvg::FontKey> {
        self.system.select_fallback(c, font, used)
    }
    fn load(&self, key: usvg::FontKey) -> Option<usvg::FontData> {
        self.system.load(key)
    }
}

pub(crate) fn resolvers() -> Option<usvg::Resolvers<'static>> {
    static FONTS: OnceLock<Option<Fonts>> = OnceLock::new();
    let fonts = FONTS
        .get_or_init(|| {
            let mut db = Database::new();
            db.load_system_fonts();
            let preferred = [
                "Microsoft YaHei UI",
                "Microsoft YaHei",
                "Noto Sans CJK SC",
                "Source Han Sans CN",
                "Noto Sans SC",
                "WenQuanYi Micro Hei",
                "PingFang SC",
                "Yu Gothic UI",
                "Noto Sans CJK JP",
                "Segoe UI",
                "Inter",
                "Noto Sans",
                "DejaVu Sans",
                "Liberation Sans",
            ];
            let name = preferred
                .into_iter()
                .find(|n| {
                    db.query(&Query {
                        families: &[Family::Name(n)],
                        ..Query::default()
                    })
                    .is_some()
                })
                .map(str::to_owned)
                .or_else(|| {
                    db.faces()
                        .find_map(|f| f.families.first().map(|v| v.0.clone()))
                });
            db.set_sans_serif_family(name?);
            Some(Fonts {
                system: usvg::FontdbResolver::new(move || db),
                regular: OnceLock::new(),
                bold: OnceLock::new(),
            })
        })
        .as_ref()?;
    Some(usvg::Resolvers {
        font: fonts,
        image_href: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _, _| None),
            resolve_string: Box::new(|_, _, _| None),
        },
    })
}

// 缓存只随这一份成绩卡编辑会话存活。最多一张裁好的背景和一张头像，合计约 5.52 MiB。
#[derive(Default)]
pub struct Cache {
    background: Slot,
    avatar: Slot,
}

type Slot = Mutex<Option<Loaded>>;

struct Loaded {
    path: PathBuf,
    len: u64,
    modified: SystemTime,
    image: Arc<RgbaImage>,
}

#[derive(Clone, Copy)]
enum Asset {
    Background,
    Avatar,
}

impl Asset {
    fn load(self, path: Option<&Path>, cache: Option<&Cache>) -> Option<Arc<RgbaImage>> {
        let slot = cache.map(|cache| match self {
            Self::Background => &cache.background,
            Self::Avatar => &cache.avatar,
        });
        let (w, h, max_file, max_pixels) = match self {
            Self::Background => (WIDTH, HEIGHT, 16 * MIB, 12 * MIB),
            Self::Avatar => (AVATAR.2 * 2, AVATAR.2 * 2, 4 * MIB, 4 * MIB),
        };
        let meta = path
            .and_then(|p| p.metadata().ok())
            .filter(|m| m.is_file() && (1..=max_file).contains(&m.len()));
        let modified = meta.as_ref().and_then(|m| m.modified().ok());
        // 锁内只读取或交换 Arc。文件访问、图像解码、缩放和旧缓存释放都在锁外完成。
        if let Some(slot) = slot
            && let Ok(mut current) = slot.try_lock()
        {
            if let Some(old) = current.as_ref()
                && Some(old.path.as_path()) == path
                && Some(old.modified) == modified
                && meta.as_ref().is_some_and(|m| m.len() == old.len)
            {
                return Some(old.image.clone());
            }
            let old = current.take();
            drop(current);
            drop(old);
        }
        let path = path?;
        let len = meta?.len();
        let mut image = cover(path, w, h, len, max_pixels)?;
        if matches!(self, Self::Background) {
            // 有透明通道的图只混合一次，以后切换模板时直接拷贝完整底图。
            for p in image.pixels_mut().filter(|p| p[3] != 255) {
                let mut opaque = [16, 17, 23, 255];
                blend(&mut opaque, &p.0, p[3].into());
                p.0 = opaque;
            }
        }
        let image = Arc::new(image);
        if let (Some(slot), Some(modified)) = (slot, modified)
            && let Ok(mut current) = slot.try_lock()
            && current.is_none()
        {
            *current = Some(Loaded {
                path: path.to_owned(),
                len,
                modified,
                image: image.clone(),
            });
        }
        Some(image)
    }
}

fn cover(path: &Path, w: u32, h: u32, len: u64, max_pixels: u64) -> Option<RgbaImage> {
    let mut file = File::open(path).ok()?;
    let mut bytes = vec![0; len as usize];
    file.read_exact(&mut bytes).ok()?;
    if file.read(&mut [0]).ok()? != 0 {
        return None;
    }
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(max_pixels * 8);
    reader.limits(limits);
    let decoder = reader.into_decoder().ok()?;
    let (iw, ih) = decoder.dimensions();
    if iw == 0
        || ih == 0
        || u64::from(iw) * u64::from(ih) > max_pixels
        || decoder.total_bytes() > max_pixels * 4
    {
        return None;
    }
    let image = DynamicImage::from_decoder(decoder).ok()?.into_rgba8();
    // 先裁后缩，窄长图片不会在按短边放大时产生巨大的中间缓冲。
    let cw = iw.min(ih * w / h).max(1);
    let ch = ih.min(iw * h / w).max(1);
    let crop = image::imageops::crop_imm(&image, (iw - cw) / 2, (ih - ch) / 2, cw, ch);
    Some(image::imageops::thumbnail(&*crop, w, h))
}

fn blend(dst: &mut [u8], src: &[u8], alpha: u32) {
    for i in 0..3 {
        dst[i] =
            ((u32::from(src[i]) * alpha + u32::from(dst[i]) * (255 - alpha) + 127) / 255) as u8;
    }
}

pub(super) fn background(pixmap: &mut Pixmap, path: Option<&Path>, cache: Option<&Cache>) -> bool {
    let Some(image) = Asset::Background.load(path, cache) else {
        return false;
    };
    pixmap.data_mut().copy_from_slice(image.as_raw());
    true
}

// 一行预览像素对应两行原图，按 2×2 求平均。无需复制整张画布或重新解码 PNG。
pub(super) fn downsample(pixels: &Pixmap) -> RgbaImage {
    let mut image = RgbaImage::new(super::PREVIEW_WIDTH, HEIGHT / 2);
    let stride = WIDTH as usize * 4;
    for (rows, output) in pixels.data().chunks_exact(stride * 2).zip(image.rows_mut()) {
        let (a, b) = rows.split_at(stride);
        for ((top, bottom), dst) in a
            .as_chunks::<8>()
            .0
            .iter()
            .zip(b.as_chunks::<8>().0)
            .zip(output)
        {
            for i in 0..3 {
                let sum = u16::from(top[i])
                    + u16::from(top[i + 4])
                    + u16::from(bottom[i])
                    + u16::from(bottom[i + 4]);
                dst[i] = ((sum + 2) / 4) as u8;
            }
            dst[3] = 255;
        }
    }
    image
}

pub(super) fn avatar(pixmap: &mut Pixmap, path: Option<&Path>, cache: Option<&Cache>) {
    let (cx, cy, r) = AVATAR;
    let Some(image) = Asset::Avatar.load(path, cache) else {
        return;
    };
    let pixels = pixmap.data_mut();
    for (x, y, color) in image.enumerate_pixels() {
        let dx = x as f32 + 0.5 - r as f32;
        let dy = y as f32 + 0.5 - r as f32;
        let coverage = (r as f32 + 0.5 - dx.hypot(dy)).clamp(0., 1.);
        let start = ((cy - r + y) * WIDTH + cx - r + x) as usize * 4;
        // 透明头像自带的空白区域只露出底色，不透出无头像时使用的人形图标。
        let mut avatar = [53, 55, 68];
        blend(&mut avatar, &color.0, color[3].into());
        blend(
            &mut pixels[start..start + 4],
            &avatar,
            (coverage * 255.).round() as u32,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editing_reuses_only_unchanged_images_and_drops_them_with_the_session() -> anyhow::Result<()>
    {
        let temp = tempfile::tempdir()?;
        let one = temp.path().join("1.png");
        let two = temp.path().join("2.png");
        let cache = Cache::default();
        let source = Asset::Avatar;
        let read = |p: &Path| source.load(Some(p), Some(&cache));
        std::fs::write(&one, b"not a png")?;
        assert!(read(&one).is_none());
        RgbaImage::from_pixel(64, 64, image::Rgba([111, 22, 33, 255])).save(&one)?;
        std::fs::copy(&one, &two)?;
        let first = read(&one).unwrap();
        assert!(Arc::ptr_eq(&first, &read(&one).unwrap()));
        let next = read(&two).unwrap();
        assert!(!Arc::ptr_eq(&first, &next));
        assert!(Arc::ptr_eq(&next, &read(&two).unwrap()));
        std::fs::write(&two, b"invalid")?;
        assert!(read(&two).is_none());
        let last = Arc::downgrade(&read(&one).unwrap());
        assert!(last.upgrade().is_some());
        drop(cache);
        assert!(last.upgrade().is_none());
        Ok(())
    }
}
