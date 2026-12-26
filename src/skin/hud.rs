//! lazer 的 HUD 文件只当作布局数据读取。Type 仅匹配已知的显示组件，
//! 不加载 JSON 声明的程序集，也不解释皮肤提供的脚本。

mod geometry;
mod paint;
use super::files::Files;
pub(crate) use paint::HudFrame;
use serde_json::Value;

const MAX_ITEMS: usize = 48;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Combo,
    Accuracy,
    Score,
    Health,
    Progress,
    Keys,
    Errors,
    Judgements,
    Kps,
    Ur,
}

impl Kind {
    fn parse(name: &str) -> Option<Self> {
        let name = name.split(',').next()?.trim().rsplit('.').next()?;
        if name.ends_with("ComboCounter") {
            Some(Self::Combo)
        } else if name.ends_with("AccuracyCounter") {
            Some(Self::Accuracy)
        } else if name.ends_with("ScoreCounter") {
            Some(Self::Score)
        } else if name.ends_with("HealthDisplay") || name.ends_with("HealthBar") {
            Some(Self::Health)
        } else if name.ends_with("SongProgress") || name.ends_with("ProgressBar") {
            Some(Self::Progress)
        } else if name.ends_with("KeyCounterDisplay") || name.ends_with("InputOverlay") {
            Some(Self::Keys)
        } else if name.ends_with("HitErrorMeter") {
            Some(Self::Errors)
        } else if name.ends_with("JudgementCounter") || name.ends_with("JudgementCountDisplay") {
            Some(Self::Judgements)
        } else if name.ends_with("ClicksPerSecondCounter") || name.ends_with("KeysPerSecondCounter")
        {
            Some(Self::Kps)
        } else if name.ends_with("UnstableRateCounter") {
            Some(Self::Ur)
        } else {
            None
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct V(f32, f32);

#[derive(Clone, Copy)]
pub(super) struct Component {
    pub(super) kind: Kind,
    anchor: V,
    origin: V,
    offset: V,
    scale: V,
    angle: f32,
    width: Option<f32>,
    height: Option<f32>,
    thickness: f32,
    colors: bool,
    average: bool,
    vertical: bool,
    circular: bool,
}

fn number(v: &Value) -> Option<f32> {
    let value = v.as_f64()? as f32;
    value.is_finite().then_some(value)
}

fn vector(v: &Value, default: f32) -> V {
    if let Some(scalar) = number(v) {
        return V(scalar, scalar);
    }
    V(
        number(&v["x"])
            .or_else(|| number(&v["X"]))
            .unwrap_or(default),
        number(&v["y"])
            .or_else(|| number(&v["Y"]))
            .unwrap_or(default),
    )
}

fn anchor(value: &Value, fallback: V) -> V {
    // osu!framework Anchor 是位标记，横向为 8/16/32，纵向为 1/2/4。
    if let Some(bits) = value.as_u64() {
        let axis = |v, default| match v {
            1 => 0.,
            2 => 0.5,
            4 => 1.,
            _ => default,
        };
        return V(
            axis((bits >> 3) & 7, fallback.0),
            axis(bits & 7, fallback.1),
        );
    }
    if let Some(s) = value.as_str() {
        let s = s.to_ascii_lowercase();
        let x = if s.contains("left") {
            0.
        } else if s.contains("right") {
            1.
        } else {
            0.5
        };
        let y = if s.contains("top") {
            0.
        } else if s.contains("bottom") {
            1.
        } else {
            0.5
        };
        return V(x, y);
    }
    fallback
}

impl Component {
    fn parse(v: &Value) -> Option<Self> {
        let kind = Kind::parse(v["Type"].as_str()?)?;
        if v["Visible"].as_bool() == Some(false) || number(&v["Alpha"]) == Some(0.) {
            return None;
        }
        let anchor_default = match kind {
            Kind::Combo => V(0., 1.),
            Kind::Health => V(0., 0.),
            Kind::Keys => V(1., 0.5),
            Kind::Errors => V(0.5, 1.),
            _ => V(1., 0.),
        };
        let a = anchor(&v["Anchor"], anchor_default);
        let offset = vector(&v["Position"], 0.);
        let scale = vector(&v["Scale"], 1.);
        if offset.0.abs() > 8192. || offset.1.abs() > 8192. || scale.0 <= 0. || scale.1 <= 0. {
            return None;
        }
        let dimension = |key: &str| number(&v[key]).filter(|v| *v > 0.).map(|v| v.min(2048.));
        let settings = &v["Settings"];
        let name = v["Type"].as_str()?.split(',').next()?;
        Some(Self {
            kind,
            anchor: a,
            origin: anchor(&v["Origin"], a),
            offset,
            scale: V(scale.0.clamp(0.1, 4.), scale.1.clamp(0.1, 4.)),
            angle: number(&v["Rotation"])
                .unwrap_or(0.)
                .rem_euclid(360.)
                .to_radians(),
            width: dimension("Width"),
            height: dimension("Height"),
            thickness: number(&settings["judgement_line_thickness"])
                .unwrap_or(3.)
                .clamp(1., 12.),
            colors: settings["colour_bar_visibility"].as_bool().unwrap_or(true),
            average: settings["show_moving_average"].as_bool().unwrap_or(true),
            vertical: !name.contains("LegacyBarHitErrorMeter"),
            circular: name.ends_with("SongProgress"),
        })
    }
}

pub(super) fn read(files: &mut Files<'_>) -> Vec<Component> {
    let mut items = Vec::new();
    if let Some(bytes) = files.read("mainhudcomponents.json", 512 * 1024) {
        parse(&bytes, &mut items);
    }
    items
}

fn parse(bytes: &[u8], items: &mut Vec<Component>) {
    let Ok(file) =
        serde_json::from_slice::<Value>(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes))
    else {
        return;
    };
    let data = &file["DrawableInfo"];
    // 老版使用直接数组。新版将跨模式元素和特定模式的元素分开存放。
    for list in [&file, data, &data["global"], &data["osu"]] {
        if let Some(array) = list.as_array() {
            items.extend(
                array
                    .iter()
                    .filter_map(Component::parse)
                    .take(MAX_ITEMS - items.len()),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{Bounds, point, px, size};
    use serde_json::json;

    #[test]
    fn filters_other_modes_unknown_types_and_hidden_elements() {
        let data = json!({
            "Version":1,
            "DrawableInfo":{
                "global":[{"Type":"osu.Game.Skinning.LegacyHealthDisplay, osu.Game, Version=1.0","Anchor":9}],
                "osu":[{"Type":"LegacySongProgress","Anchor":"TopRight","Origin":"CentreRight"},
                    {"Type":"Custom.NotSupported"},{"Type":"SpectatorList"},
                    {"Type":"LegacyAccuracyCounter","Alpha":0},{"Type":"LegacyScoreCounter","Visible":false}],
                "mania":[{"Type":"LegacyManiaComboCounter"}]
            }
        });
        let mut hud = Vec::new();
        parse(format!("\u{feff}{data}").as_bytes(), &mut hud);
        assert_eq!(hud.len(), 2);
        assert_eq!(hud[0].kind, Kind::Health);
        assert_eq!(hud[0].anchor, V(0., 0.));
        assert_eq!(hud[1].kind, Kind::Progress);
        assert_eq!(hud[1].anchor, V(1., 0.));
        assert_eq!(hud[1].origin, V(1., 0.5));
    }

    #[test]
    fn handles_older_arrays_and_caps_untrusted_dimensions() {
        let mut hud = Vec::new();
        let entry = json!({"Type":"LegacyBarHitErrorMeter","Scale":{"X":900,"Y":0.25},"Width":999999,"Settings":{"show_moving_average":false}});
        let data = serde_json::to_vec(&vec![entry; MAX_ITEMS + 5]).unwrap();
        parse(&data, &mut hud);
        assert_eq!(hud.len(), MAX_ITEMS);
        assert!(!hud[0].vertical);
        assert!(!hud[0].average);
        assert_eq!(hud[0].width, Some(2048.));
        assert_eq!(hud[0].scale, V(4., 0.25));
        assert!(Component::parse(&json!({"Type":"LegacyScoreCounter","Scale":{"X":0.}})).is_none());
    }

    #[test]
    fn reserved_edges_and_rotation_use_the_component_origin() {
        let bounds = Bounds::new(point(px(10.), px(20.)), size(px(1036.), px(875.)));
        let vp = geometry::Viewport::new(bounds).unwrap();
        assert_eq!(vp.mask.origin, point(px(16.), px(62.)));
        assert_eq!(vp.mask.size, size(px(1024.), px(768.)));
        let meter = Component::parse(
            &json!({"Type":"BarHitErrorMeter","Anchor":20,"Origin":10,"Rotation":-90}),
        )
        .unwrap();
        let meter = vp.place(&meter, V(24., 200.));
        let rect = meter.bounds(V(12., 100.), V(24., 200.));
        assert_eq!(rect.origin, point(px(428.), px(806.)));
        assert_eq!(rect.size, size(px(200.), px(24.)));
        let accuracy = Component::parse(
            &json!({"Type":"LegacyAccuracyCounter","Anchor":33,"Origin":33,
            "Position":{"x":-10,"y":60},"Scale":{"x":0.5,"y":0.75}}),
        )
        .unwrap();
        let p = vp.place(&accuracy, V(120., 60.));
        assert_eq!(p.point(0., 0.), point(px(970.), px(122.)));
        assert_eq!(p.point(120., 60.), point(px(1030.), px(167.)));
    }
}
