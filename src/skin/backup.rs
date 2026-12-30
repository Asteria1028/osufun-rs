//! 备用皮肤只为录像 HUD 补缺。复用和主皮肤相同的目录 / 压缩包校验，不加载动画和音效。
//! 先读按键和玩家卡需要的 scoreentry，避免巨幅素材挤掉真正要补的数字。
use super::*;

const BUDGET: usize = 2 * MIB;
#[derive(Default)]
pub(crate) struct HudBackup {
    fonts: [Digits; 4],
    pub card: Option<Sprite>,
    pub circle: Option<Sprite>,
    pub overlay: Option<Sprite>,
    #[cfg(test)]
    pub bytes: usize,
}

impl HudBackup {
    pub fn load(path: &Path, cancel: &AtomicBool) -> Result<Self> {
        let mut files = Files::open(path, cancel)?;
        let ini = files.read("skin.ini", 256 * 1024);
        let settings = Settings::parse(ini.as_deref().unwrap_or_default());
        let mut left = BUDGET;
        let fonts = read_fonts(
            &mut files,
            &settings,
            &mut left,
            128 * 128 * 4,
            &[Typeface::Key, Typeface::Score, Typeface::Combo],
        )?;
        let card = sprite(
            &mut files,
            "menu-button-background",
            &mut left,
            1024 * 160 * 4,
        );
        let circle = sprite(&mut files, "hitcircle", &mut left, 256 * 256 * 4);
        let overlay = sprite(&mut files, "hitcircleoverlay", &mut left, 256 * 256 * 4);
        files.check()?;
        ensure!(left < BUDGET, "没有可补充的 HUD 数字、玩家卡或落点图素材");
        Ok(Self {
            fonts,
            card,
            circle,
            overlay,
            #[cfg(test)]
            bytes: BUDGET - left,
        })
    }
    pub fn font(&self, face: Typeface) -> &Digits {
        &self.fonts[face as usize]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    #[test]
    fn backup_is_limited_to_hud_assets_in_a_directory_or_archive() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let stop = AtomicBool::new(false);
        let dir = tmp.path().join("skin");
        std::fs::create_dir(&dir)?;
        let sample = dir.join("cursor.png");
        image::RgbaImage::from_pixel(20, 20, image::Rgba([150, 190, 170, 125])).save(&sample)?;
        assert!(HudBackup::load(&dir, &stop).is_err());
        let osk = tmp.path().join("extra.osk");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&osk)?);
        let data = std::fs::read(&sample)?;
        for file in [
            "scoreentry-5@2x.png",
            "scoreentry-x@2x.png",
            "menu-button-background.png",
        ] {
            std::fs::write(dir.join(file), &data)?;
            zip.start_file(file, zip::write::SimpleFileOptions::default())?;
            zip.write_all(&data)?;
        }
        drop(zip.finish()?);
        for path in [dir, osk] {
            let hud = HudBackup::load(&path, &stop)?;
            assert_eq!(hud.font(Typeface::Key).glyph('5').unwrap().width, 10.);
            assert!(hud.font(Typeface::Key).measure("55x").is_some());
            assert!(hud.font(Typeface::Score).measure("55").is_none());
            assert_eq!(hud.bytes, 3 * 20 * 20 * 4);
            assert!(hud.card.is_some() && hud.circle.is_none());
            assert!(HudBackup::load(&path, &AtomicBool::new(true)).is_err());
        }
        Ok(())
    }
}
