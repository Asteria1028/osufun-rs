//! 便携方案仅描述画面和编码。文件不包含头像路径、账号、谱面名、可执行文件或命令行。
//! 对其他工具的配置只按字段读取受支持的值，决不执行其中的编码器参数。
mod danser;
use super::{HEIGHTS, Settings, Style, layout::Layout};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    io::{Read, Write},
    path::Path,
};

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Speed {
    Fast,
    #[default]
    Balanced,
    Quality,
}
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Encoding {
    pub speed: Speed,
    /// 0 跟随编码器默认值。指定目标码率时优先使用码率。
    pub quality: u8,
    pub mbps: u16,
    /// GPU 工作用量预算。只限制本程序的离屏缓冲，不包括驱动和外部 FFmpeg。
    pub memory_mib: u16,
}
impl Encoding {
    pub fn validate(self) -> Result<()> {
        ensure!(
            self.quality <= 51
                && self.mbps <= 300
                && matches!(self.memory_mib, 0 | 128 | 256 | 512 | 1024),
            "视频编码配置超出范围"
        );
        Ok(())
    }
}

pub(crate) use crate::preview::standard::{Exposure, Look, Trail};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    osufun_movie: u8,
    settings: Settings,
}

impl Settings {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            HEIGHTS.contains(&self.height) && (1..=360).contains(&self.fps),
            "请选择有效分辨率和帧率"
        );
        self.encoding.validate()?;
        self.style.validate()
    }

    pub fn apply_live(&mut self) {
        self.style.overlay = Layout::preset(3);
        self.style.dim = 95;
        self.style.black_dim = true;
        self.style.rolling_score = true;
        self.style.rolling_accuracy = true;
        self.style.rolling_pp = true;
        self.style.look = Look {
            trail: Trail::Classic,
            exposure: Exposure::Linear,
            slider_width: 94,
            slider_border: 150,
            slider_light: 16,
            snake_in: true,
            snake_out: true,
            hidden_follow: true,
            follow_transition: true,
            live: true,
            hud_motion: true,
            result_ms: 1100,
            result_drift: false,
            tick_flash: false,
            skin_particles: true,
            shutter: 150,
            ..Default::default()
        };
    }

    pub fn save_profile(&self, path: &Path) -> Result<()> {
        self.validate()?;
        let file = File {
            osufun_movie: 1,
            settings: self.clone(),
        };
        let path = if path.extension().is_none() {
            path.with_extension("json")
        } else {
            path.to_owned()
        };
        ensure!(
            path.extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("json")),
            "方案文件请使用 .json 后缀"
        );
        let mut tmp = tempfile::NamedTempFile::new_in(path.parent().unwrap_or(Path::new(".")))?;
        tmp.write_all(&serde_json::to_vec_pretty(&file)?)?;
        tmp.as_file().sync_all()?;
        tmp.persist_noclobber(&path)
            .context("方案已存在或无法写入，请换一个文件名")?;
        Ok(())
    }

    pub fn read_profile(path: &Path) -> Result<(Self, bool)> {
        let file = std::fs::File::open(path)?;
        const LIMIT: u64 = 256 * 1024;
        let info = file.metadata()?;
        ensure!(
            info.is_file() && info.len() <= LIMIT,
            "请选择不超过 256 KiB 的 JSON 方案文件"
        );
        let mut bytes = Vec::new();
        file.take(LIMIT + 1).read_to_end(&mut bytes)?;
        ensure!(bytes.len() <= LIMIT as usize, "方案文件过大");
        Self::parse_profile(&bytes)
    }

    fn parse_profile(bytes: &[u8]) -> Result<(Self, bool)> {
        let doc: serde_json::Value =
            serde_json::from_slice(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes))?;
        let danser = doc.get("osufun_movie").is_none();
        let settings = if danser {
            danser::read(&doc)?
        } else {
            let file: File = serde_json::from_value(doc)?;
            ensure!(file.osufun_movie == 1, "暂不支持此方案版本");
            file.settings
        };
        settings.validate()?;
        Ok((settings, danser))
    }
}

impl Style {
    pub fn validate(&self) -> Result<()> {
        self.effects.validate()?;
        self.look.validate()?;
        self.overlay.validate()?;
        ensure!(
            (0.5..=2.).contains(&self.cursor_scale)
                && self.dim <= 100
                && self.intro_dim.is_none_or(|v| v <= 100)
                && self.break_dim.is_none_or(|v| v <= 100)
                && self.cursor_color <= 0xffffff,
            "画面参数有误"
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::preview::export::{Codec, Encoder, layout::Item};
    use serde_json::json;

    #[test]
    fn imported_movie_is_portable_and_rejects_unsafe_values() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("preset.json");
        let mut s = Settings::default();
        s.apply_live();
        s.fps = 160;
        s.encoding.quality = 19;
        s.style.avatar = Some(dir.path().join("private.png"));
        s.style.hud_skin = Some(dir.path().join("private.osk"));
        s.style.effects.samples = 16;
        s.style.look.zoom = 135;
        s.style.look.shift_x = -19;
        s.style.look.ripples = true;
        s.style.look.long_length = 4096;
        s.style.look.long_density = 185;
        s.style.look.aim_normalize = true;
        s.style.look.aim_ur = true;
        s.style.look.aim_cap = false;
        s.style.look.timing_pointer = false;
        s.style.look.timing_seconds = 5;
        s.style.look.show_great = true;
        s.style.look.aim_size = 160;
        s.style.look.pp_decimals = 1;
        s.style.look.ur_decimals = 2;
        s.save_profile(&path)?;
        assert!(s.save_profile(&path).is_err());
        assert!(!std::fs::read_to_string(&path)?.contains("private.png"));
        assert!(!std::fs::read_to_string(&path)?.contains("private.osk"));
        s.style.avatar = None;
        s.style.hud_skin = None;
        assert_eq!(Settings::read_profile(&path)?, (s.clone(), false));
        let mut bad = serde_json::to_value(File {
            osufun_movie: 1,
            settings: s,
        })?;
        bad["settings"]["style"]["hud_skin"] = json!("unexpected.osk");
        assert!(Settings::parse_profile(&serde_json::to_vec(&bad)?).is_err());
        bad["settings"]["style"]
            .as_object_mut()
            .unwrap()
            .remove("hud_skin");
        bad["settings"]["fps"] = json!(361);
        assert!(Settings::parse_profile(&serde_json::to_vec(&bad)?).is_err());
        bad["settings"]["fps"] = json!(60);
        bad["settings"]["style"]["look"]["zoom"] = json!(255);
        assert!(Settings::parse_profile(&serde_json::to_vec(&bad)?).is_err());
        bad["settings"]["style"]["look"]["zoom"] = json!(100);
        bad["settings"]["style"]["look"]["aim_size"] = json!(260);
        assert!(Settings::parse_profile(&serde_json::to_vec(&bad)?).is_err());
        for (k, v) in [
            ("long_length", 0),
            ("long_length", 10_001),
            ("long_density", 301),
            ("aim_ur_scale", 0),
            ("aim_ur_decimals", 3),
            ("timing_miss_scale", 301),
        ] {
            let mut invalid = serde_json::to_value(Look::default())?;
            invalid[k] = json!(v);
            bad["settings"]["style"]["look"] = invalid;
            assert!(
                Settings::parse_profile(&serde_json::to_vec(&bad)?).is_err(),
                "{k} = {v}"
            );
        }
        bad["settings"]["style"]["look"] = json!({"zoom":105});
        let restored = Settings::parse_profile(&serde_json::to_vec(&bad)?)?.0;
        assert!(restored.style.look.timing_pointer);
        assert_eq!(restored.style.look.aim_size, 100);
        bad["settings"]["style"]["look"]["pp_decimals"] = json!(3);
        assert!(Settings::parse_profile(&serde_json::to_vec(&bad)?).is_err());
        bad["settings"]["style"]["look"]["pp_decimals"] = json!(2);
        bad["settings"]["encoding"]["extra_args"] = json!("ignored");
        assert!(Settings::parse_profile(&serde_json::to_vec(&bad)?).is_err());
        std::fs::write(&path, vec![0; 262145])?;
        assert!(Settings::read_profile(&path).is_err());
        Ok(())
    }

    #[test]
    fn translates_danser_values_without_copying_files_or_command_lines() -> Result<()> {
        let raw = json!({
            "Recording":{
                "FrameHeight":2160,"FPS":60,"Encoder":"libx265",
                "libx265":{"CRF":18,"RateControl":"crf","AdditionalOptions":"do-not-copy"},
                "MotionBlur":{"Enabled":true,"OversampleMultiplier":16,"BlendFrames":24,"BlendFunctionID":1},
                "OutputDir":"do-not-copy","Filters":"do-not-copy"
            },
            "Skin":{"CurrentSkin":"do-not-copy","Cursor":{"UseSkinCursor":true,"ForceLongTrail":true,
                "LongTrailLength":3210,"LongTrailDensity":2.35}},
            "Gameplay":{"Score":{"Show":true,"Scale":1.2},"KeyOverlay":{"Show":false},
              "HitCounter":{"Show300":true,"FontScale":0.8},
              "HitErrorMeter":{"PointFadeOutTime":4,"UnstableRateDecimals":2,"UnstableRateScale":1.5,
                  "ScaleWithSpeed":true,"ShowPositionalMisses":false,"PositionalMissScale":2.0},
              "ComboCounter":{"Static":true},
              "Mods":{"ShowLazerMod":false,"AdditionalSpacing":6,"FoldInReplays":true},
              "PPCounter":{"Decimals":1,"Color":{"Hue":60,"Saturation":1,"Value":1}},
              "AimErrorMeter":{"DotScale":1.5,"PointFadeOutTime":3,"ShowUnstableRate":true,
                  "AngleNormalized":true,"CapPositionalMisses":false,"UnstableRateDecimals":1}},
            "Playfield":{"Scale":0.9,"Background":{"LoadVideos":false,"Dim":{"Normal":0.95}}},
            "Objects":{"DrawApproachCircles":false,"Sliders":{"BorderWidth":1.3}}
        });
        let (s, converted) = Settings::parse_profile(&serde_json::to_vec(&raw)?)?;
        assert!(converted && !serde_json::to_string(&s)?.contains("do-not-copy"));
        assert_eq!(
            (s.height, s.fps, s.codec, s.encoder, s.encoding.quality),
            (2160, 60, Codec::Hevc, Encoder::Software, 18)
        );
        assert!(
            s.style.overlay.game && s.style.black_dim && !s.style.video && !s.style.look.approach
        );
        assert_eq!(
            (s.style.dim, s.style.look.zoom, s.style.look.slider_border),
            (95, 90, 195)
        );
        assert_eq!(
            (
                s.style.effects.samples,
                s.style.look.exposure,
                s.style.look.shutter
            ),
            (16, Exposure::Linear, 150)
        );
        assert!(!s.style.overlay.slots[Item::Keys as usize].enabled);
        assert_eq!(s.style.overlay.slots[Item::Score as usize].scale, 1.2);
        assert!(s.style.look.show_great);
        let look = s.style.look;
        assert!(look.live && look.hud_motion && !look.combo_pulse);
        assert!(look.skin_particles && !look.particles && !look.lazer_badge && look.mod_fold);
        assert_eq!(look.mod_spacing, 6);
        assert_eq!(look.result_ms, 1100);
        assert_eq!(
            (look.trail, look.long_length, look.long_density),
            (Trail::Long, 3210, 235)
        );
        assert!(look.aim_ur && look.aim_normalize && !look.aim_cap);
        assert_eq!(look.aim_ur_decimals, 1);
        assert!(look.timing_speed && !look.timing_misses);
        assert_eq!(look.timing_miss_scale, 200);
        assert_eq!(s.style.overlay.slots[Item::Hits as usize].scale, 0.8);
        assert_eq!(s.style.overlay.slots[Item::Pp as usize].color, 0xffff00);
        assert_eq!(s.style.overlay.slots[Item::Ur as usize].scale, 1.5);
        assert_eq!((s.style.look.pp_decimals, s.style.look.ur_decimals), (1, 2));
        assert_eq!(
            (
                s.style.look.aim_seconds,
                s.style.look.aim_size,
                s.style.look.timing_seconds
            ),
            (3, 150, 4)
        );
        assert!(Settings::parse_profile(b"{}").is_err());
        Ok(())
    }
}
