//! 只导入视觉选项和常见的编码参数。账号、资源目录、滤镜与自定义命令一概不读取。
use super::*;
use crate::preview::export::{Codec, Encoder, Glow, SAMPLES, layout::Item};
use serde_json::Value;

fn flag(value: &Value, default: bool) -> bool {
    value.as_bool().unwrap_or(default)
}
fn value(v: &Value, default: f32) -> f32 {
    v.as_f64()
        .map(|n| n as f32)
        .filter(|n| n.is_finite())
        .unwrap_or(default)
}
fn percent(v: &Value) -> u16 {
    (value(v, 1.) * 100.).round() as u16
}

pub(super) fn read(doc: &Value) -> Result<Settings> {
    let rec = &doc["Recording"];
    let play = &doc["Playfield"];
    let objects = &doc["Objects"];
    let cursor = &doc["Cursor"];
    let skin = &doc["Skin"]["Cursor"];
    let game = &doc["Gameplay"];
    ensure!(
        rec.is_object() && play.is_object() && game.is_object(),
        "请选择 osu!fun 录像方案或 danser 的画面配置 JSON"
    );
    let mut out = Settings::default();
    out.apply_live();
    let height = value(&rec["FrameHeight"], 1080.) as u32;
    out.height = *HEIGHTS.iter().min_by_key(|h| h.abs_diff(height)).unwrap();
    out.fps = (value(&rec["FPS"], 60.).round() as u32).clamp(1, 360);
    let name = rec["Encoder"].as_str().unwrap_or("");
    out.codec = if name.contains("265") || name.contains("hevc") {
        Codec::Hevc
    } else if name.contains("av1") {
        Codec::Av1
    } else {
        Codec::H264
    };
    out.encoder = match name {
        "libx264" | "libx265" | "libsvtav1" | "libaom-av1" => Encoder::Software,
        _ if name.ends_with("_nvenc") => Encoder::Nvenc,
        _ if name.ends_with("_qsv") => Encoder::Qsv,
        _ if name.ends_with("_amf") => Encoder::Amf,
        _ => Encoder::Auto,
    };
    let enc = &rec[name];
    out.encoding.speed = match enc["Preset"].as_str().unwrap_or("") {
        "p1" | "p2" | "ultrafast" | "superfast" | "veryfast" | "faster" => Speed::Fast,
        "p6" | "p7" | "medium" | "slow" | "slower" | "veryslow" => Speed::Quality,
        _ => Speed::Balanced,
    };
    if enc["RateControl"].as_str() == Some("crf") {
        out.encoding.quality = (value(&enc["CRF"], 0.) as u8).min(51);
    } else if enc["RateControl"].as_str() == Some("vbr")
        || enc["RateControl"].as_str() == Some("cbr")
    {
        out.encoding.mbps = enc["Bitrate"]
            .as_str()
            .and_then(|s| s.strip_suffix(['M', 'm']))
            .and_then(|v| v.parse().ok())
            .unwrap_or(0)
            .min(300);
    }
    let s = &mut out.style;
    s.cursor_scale = value(&skin["Scale"], 1.).clamp(0.5, 2.);
    let background = &play["Background"];
    let shade = |key: &str| {
        background["Dim"][key]
            .as_f64()
            .map(|v| (v * 100.).round().clamp(0., 100.) as u8)
    };
    s.dim = shade("Normal").unwrap_or(s.dim);
    s.intro_dim = shade("Intro");
    s.break_dim = shade("Breaks");
    s.rolling_score = !flag(&game["Score"]["StaticScore"], false);
    s.rolling_accuracy = !flag(&game["Score"]["StaticAccuracy"], false);
    s.rolling_pp = !flag(&game["PPCounter"]["StaticPP"], false);
    s.story = flag(&background["LoadStoryboards"], true);
    s.video = flag(&background["LoadVideos"], true);
    s.effects.glow = if !flag(&play["Bloom"]["Enabled"], false) {
        Glow::Off
    } else if value(&play["Bloom"]["Power"], 0.5) > 0.6 {
        Glow::Bright
    } else {
        Glow::Soft
    };
    let limits = &mut s.look;
    limits.aim_seconds = value(&game["AimErrorMeter"]["PointFadeOutTime"], 10.)
        .round()
        .clamp(1., 30.) as u8;
    limits.aim_size = percent(&game["AimErrorMeter"]["DotScale"]).clamp(25, 250);
    let aim = &game["AimErrorMeter"];
    limits.aim_cap = flag(&aim["CapPositionalMisses"], true);
    limits.aim_normalize = flag(&aim["AngleNormalized"], false);
    limits.aim_fallback = flag(&aim["UseFallbackSkin"], false);
    limits.aim_ur = flag(&aim["ShowUnstableRate"], false);
    limits.aim_ur_scale = percent(&aim["UnstableRateScale"]).clamp(25, 250);
    limits.aim_ur_decimals = value(&aim["UnstableRateDecimals"], 0.)
        .round()
        .clamp(0., 2.) as u8;
    limits.aim_ur_static = flag(&aim["StaticUnstableRate"], false);
    let timing = &game["HitErrorMeter"];
    limits.timing_misses = flag(&timing["ShowPositionalMisses"], true);
    limits.timing_miss_scale = (value(&timing["PositionalMissScale"], 1.5) * 100.)
        .round()
        .clamp(25., 300.) as u16;
    limits.timing_speed = flag(&timing["ScaleWithSpeed"], false);
    limits.ur_static = flag(&timing["StaticUnstableRate"], false);
    limits.combo_pulse = !flag(&game["ComboCounter"]["Static"], false);
    limits.solo_number = flag(&game["ScoreBoard"]["Show"], false);
    limits.lazer_badge = flag(&game["Mods"]["ShowLazerMod"], true);
    limits.mod_spacing = value(&game["Mods"]["AdditionalSpacing"], 0.)
        .round()
        .clamp(-15., 80.) as i16;
    limits.mod_fold = flag(&game["Mods"]["FoldInReplays"], false);
    limits.timing_seconds = value(&game["HitErrorMeter"]["PointFadeOutTime"], 10.)
        .round()
        .clamp(1., 30.) as u8;
    limits.show_great = flag(&game["HitCounter"]["Show300"], false);
    limits.pp_decimals = value(&game["PPCounter"]["Decimals"], 0.)
        .round()
        .clamp(0., 2.) as u8;
    limits.ur_decimals = value(&game["HitErrorMeter"]["UnstableRateDecimals"], 0.)
        .round()
        .clamp(0., 2.) as u8;
    let blur = &rec["MotionBlur"];
    if flag(&blur["Enabled"], false) {
        let n = value(&blur["OversampleMultiplier"], 4.).clamp(2., 16.) as u8;
        s.effects.samples = *SAMPLES.iter().min_by_key(|s| s.abs_diff(n)).unwrap();
        limits.shutter = (100. * value(&blur["BlendFrames"], n as f32) / n as f32)
            .round()
            .clamp(25., 200.) as u16;
        limits.exposure = match blur["BlendFunctionID"].as_u64() {
            Some(0) => Exposure::Center,
            Some(1) => Exposure::Linear,
            _ => Exposure::Gaussian,
        };
    }
    limits.objects = flag(&play["DrawObjects"], true);
    limits.cursor = flag(&play["DrawCursors"], true);
    limits.zoom = percent(&play["Scale"]).clamp(50, 150);
    limits.shift_x = value(&play["ShiftX"], 0.).round().clamp(-128., 128.) as i16;
    limits.shift_y = value(&play["ShiftY"], 0.).round().clamp(-96., 96.) as i16;
    limits.skin_cursor = flag(&skin["UseSkinCursor"], true);
    limits.trail_scale = percent(&skin["TrailScale"]).clamp(25, 200);
    limits.long_length = value(&skin["LongTrailLength"], 2048.)
        .round()
        .clamp(1., 10_000.) as u16;
    limits.long_density = percent(&skin["LongTrailDensity"]).clamp(10, 300);
    if flag(&skin["ForceLongTrail"], false) {
        limits.trail = Trail::Long;
    }
    limits.ripples = flag(&cursor["CursorRipples"], false);
    limits.numbers = flag(&objects["DrawComboNumbers"], true);
    limits.approach = flag(&objects["DrawApproachCircles"], true);
    limits.follow_points = flag(&objects["DrawFollowPoints"], true);
    limits.hit_light = flag(&game["ShowHitLighting"], false);
    let slider = &objects["Sliders"];
    limits.reverse_arrows = flag(&slider["DrawReverseArrows"], true);
    limits.slider_end = flag(&slider["DrawEndCircles"], true);
    limits.slider_ticks = flag(&slider["DrawScorePoints"], true);
    limits.slider_follow = flag(&slider["DrawSliderFollowCircle"], true);
    limits.slider_border = (value(&slider["BorderWidth"], 1.) * 150.)
        .round()
        .clamp(0., 200.) as u16;
    limits.snake_in = flag(&slider["Snaking"]["In"], true);
    limits.snake_out = flag(&slider["Snaking"]["Out"], true);
    let layout = &mut s.overlay;
    for (item, key) in [
        (Item::Score, "Score"),
        (Item::Accuracy, "Score"),
        (Item::Pie, "Score"),
        (Item::Combo, "ComboCounter"),
        (Item::Health, "HpBar"),
        (Item::Player, "ScoreBoard"),
        (Item::Keys, "KeyOverlay"),
        (Item::Pp, "PPCounter"),
        (Item::Hits, "HitCounter"),
        (Item::Mods, "Mods"),
        (Item::Density, "StrainGraph"),
        (Item::Aim, "AimErrorMeter"),
        (Item::Timing, "HitErrorMeter"),
        (Item::Ur, "HitErrorMeter"),
    ] {
        let f = &game[key];
        let slot = &mut layout.slots[item as usize];
        let tint = match item {
            Item::Density => hsv(&f["FgColor"]),
            Item::Pp => hsv(&f["Color"]),
            _ => None,
        };
        if let Some(color) = tint {
            slot.color = color;
        }
        let alpha = value(&f["Opacity"], 1.);
        slot.enabled = flag(&f["Show"], true) && alpha > 0.;
        if item == Item::Ur {
            slot.enabled &= flag(&f["ShowUnstableRate"], true);
        }
        if item == Item::Pie {
            slot.enabled &= f["ProgressBar"].as_str().is_none_or(|v| v == "Pie");
        }
        if item == Item::Mods {
            slot.enabled &= !flag(&f["HideInReplays"], false);
        }
        slot.opacity = alpha.clamp(0.1, 1.);
        let text_scale = match item {
            Item::Hits => value(&f["FontScale"], 1.),
            Item::Ur => value(&f["UnstableRateScale"], 1.),
            _ => 1.,
        };
        slot.scale = (value(&f["Scale"], 1.) * text_scale).clamp(0.5, 1.8);
        let [mut x, mut y, w, h] = layout.rect(item);
        let align = f["Align"].as_str().unwrap_or("").to_ascii_lowercase();
        if f["XPosition"].is_number() {
            x = value(&f["XPosition"], 0.) / (768. * 16. / 9.)
                - if align.contains("right") {
                    w
                } else if align.contains("left") {
                    0.
                } else {
                    w * 0.5
                };
        }
        if f["YPosition"].is_number() {
            y = value(&f["YPosition"], 0.) / 768.
                - if align.contains("bottom") {
                    h
                } else if align.contains("top") {
                    0.
                } else {
                    h * 0.5
                };
        }
        layout.place(
            item,
            x + value(&f["XOffset"], 0.) / (768. * 16. / 9.),
            y + value(&f["YOffset"], 0.) / 768.,
        );
    }
    Ok(out)
}

fn hsv(doc: &Value) -> Option<u32> {
    let h = doc["Hue"].as_f64()?.rem_euclid(360.) / 60.;
    let s = doc["Saturation"].as_f64()?.clamp(0., 1.);
    let v = doc["Value"].as_f64()?.clamp(0., 1.);
    let channel = |n: f64| {
        let t = (n + h) % 6.;
        let intensity = v * (1. - s * t.min(4. - t).clamp(0., 1.));
        (intensity * 255.).round() as u32
    };
    Some(channel(5.) << 16 | channel(3.) << 8 | channel(1.))
}
