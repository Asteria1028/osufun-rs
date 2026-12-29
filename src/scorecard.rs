//! 离屏成绩卡。只接收已加载的成绩和可选的本地图片，导出不依赖窗口大小、缩放或显卡。
pub(crate) mod art;
mod layout;

pub use art::Cache;

#[cfg(test)]
mod tests;

use crate::{performance::Analysis, profile::Play};
use anyhow::{Context, Result};
use image::{
    ExtendedColorType, ImageEncoder,
    codecs::png::{CompressionType, FilterType, PngEncoder},
};
use resvg::{
    tiny_skia::{Color, FilterQuality, Pixmap, PixmapPaint, Transform},
    usvg,
};
use std::path::Path;

const WIDTH: u32 = 1600;
const HEIGHT: u32 = 900;
pub(crate) const PREVIEW_WIDTH: u32 = WIDTH / 2;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Template {
    Simple,
    #[default]
    Detailed,
    Fc,
    Best,
    Compare,
    Daily,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Palette {
    #[default]
    Auto,
    Rose,
    Aqua,
    Violet,
}

impl Palette {
    pub const ALL: [Self; 4] = [Self::Auto, Self::Rose, Self::Aqua, Self::Violet];

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "自动",
            Self::Rose => "樱粉",
            Self::Aqua => "青蓝",
            Self::Violet => "紫罗兰",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Layout {
    #[default]
    Standard,
    Mirrored,
}

impl Layout {
    pub const ALL: [Self; 2] = [Self::Standard, Self::Mirrored];

    pub fn label(self) -> &'static str {
        match self {
            Self::Standard => "原始",
            Self::Mirrored => "镜像",
        }
    }
}

impl Template {
    pub const ALL: [Self; 6] = [
        Self::Simple,
        Self::Detailed,
        Self::Fc,
        Self::Best,
        Self::Compare,
        Self::Daily,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Simple => "简洁",
            Self::Detailed => "详细",
            Self::Fc => "满连预估",
            Self::Best => "BP 纪念",
            Self::Compare => "双局对比",
            Self::Daily => "当日总结",
        }
    }
}

pub struct Card<'a> {
    pub cache: Option<&'a Cache>,
    pub template: Template,
    pub palette: Palette,
    pub layout: Layout,
    pub play: &'a Play,
    pub analysis: Option<&'a Analysis>,
    pub username: &'a str,
    pub avatar: Option<&'a Path>,
    pub background: Option<&'a Path>,
    pub anonymous: bool,
    pub best_rank: Option<usize>,
    pub compare: Option<&'a Play>,
    /// 对照成绩的本机估算不回写到原始 PP，展示时需要标记近似值。
    pub compare_estimate: Option<f64>,
    /// 调用方按玩家及本地日期筛选的记录，可能只有当前页的部分成绩。
    pub daily: &'a [Play],
}

pub struct Rendered {
    pub png: Vec<u8>,
    pub thumbnail: image::RgbaImage,
    pub original: Option<image::RgbaImage>,
    pub has_background: bool,
}

/// 缩略图用于小窗口和转场。大画布直接接管原始像素，避免每次修改都重新解码 PNG。
pub fn preview(card: &Card<'_>, full_size: bool) -> Result<Rendered> {
    let mut pixels = Pixmap::new(WIDTH, HEIGHT).context("无法创建成绩卡画布")?;
    let has_background = art::background(&mut pixels, card.background, card.cache);
    let svg = layout::compose(card, has_background)?;
    if !has_background {
        pixels.fill(Color::from_rgba8(16, 17, 23, 255));
    }
    let options = usvg::Options::default();
    let resolvers = art::resolvers().context("未找到可用的系统字体")?;
    {
        let shade = usvg::Tree::from_str(
            &layout::atmosphere(card, has_background),
            &options,
            &resolvers,
        )?;
        let mut overlay = Pixmap::new(WIDTH / 4, HEIGHT / 4).context("无法创建渐变底图")?;
        resvg::render(&shade, Transform::identity(), &mut overlay.as_mut());
        let paint = PixmapPaint {
            quality: FilterQuality::Bilinear,
            ..PixmapPaint::default()
        };
        pixels.draw_pixmap(
            0,
            0,
            overlay.as_ref(),
            &paint,
            Transform::from_scale(4., 4.),
            None,
        );
    }
    let tree = usvg::Tree::from_str(&svg, &options, &resolvers).context("无法绘制成绩卡文字")?;
    resvg::render(&tree, Transform::identity(), &mut pixels.as_mut());
    drop(tree);
    art::avatar(
        &mut pixels,
        card.avatar.filter(|_| !card.anonymous),
        card.cache,
    );
    let mut png = Vec::new();
    // 画布从不透明底色开始，只做上层叠加，预乘像素的 RGB 与编码所需值一致。
    PngEncoder::new_with_quality(&mut png, CompressionType::Fast, FilterType::Sub).write_image(
        pixels.data(),
        WIDTH,
        HEIGHT,
        ExtendedColorType::Rgba8,
    )?;
    let thumbnail = art::downsample(&pixels);
    let original = if full_size {
        Some(
            image::RgbaImage::from_raw(WIDTH, HEIGHT, pixels.take())
                .context("成绩卡像素尺寸不匹配")?,
        )
    } else {
        None
    };
    Ok(Rendered {
        png,
        thumbnail,
        original,
        has_background,
    })
}

#[cfg(test)]
fn render(card: &Card<'_>) -> Result<Vec<u8>> {
    Ok(preview(card, false)?.png)
}
