//! 实况 HUD。和编辑器共用归一化锚点，皮肤素材按 768 高的设计坐标缩放。
//! 数值取自该帧的回放快照。缺少皮肤图片或数字时可单独回退，仍然能显示其余组件。
mod combo;
pub(super) mod graph;
mod lettering;
mod meters;
mod paint;
mod plate;
mod presses;
mod rolling;
mod strikes;
mod widgets;

use super::{Item, Scene, Target, escaped, svg};
use crate::{
    preview::{
        export::{field, gpu},
        recording::judgement::Snapshot,
    },
    skin::{self, Skin, Sprite, Typeface},
};
use anyhow::Result;
use resvg::tiny_skia::Pixmap;

const WHITE: u32 = 0xffffff;
const CYAN: u32 = 0x33ccff;
const GREEN: u32 = 0x70fa2e;
const GOLD: u32 = 0xd9ad45;
const RED: u32 = 0xfa1c03;

struct Badge {
    icon: Option<&'static str>,
    fallback: Pixmap,
}

#[derive(Clone, Copy)]
struct Area {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    scale: f32,
    opacity: f32,
    color: u32,
}

pub(super) struct Overlay {
    backup: skin::HudBackup,
    hud_font: lettering::Font,
    board_font: lettering::Font,
    images: field::Cache,
    plates: [plate::Plate; 2],
    palette: paint::Palette,
    marks: [Pixmap; 4],
    direction: Pixmap,
    plus: Pixmap,
    strikes: strikes::Timeline,
    pointer: Pixmap,
    presses: presses::Counts,
    player: Pixmap,
    curve: Option<graph::Curve>,
    badges: Vec<Badge>,
}

struct Frame<'a, 'p> {
    backup: &'a skin::HudBackup,
    out: &'a mut Target<'p>,
    images: &'a mut field::Cache,
    plates: &'a mut [plate::Plate; 2],
    palette: &'a mut paint::Palette,
    marks: &'a [Pixmap; 4],
    strikes: strikes::Sample<'a>,
    presses: &'a presses::Counts,
    hud_font: &'a lettering::Font,
    board_font: &'a lettering::Font,
    skin: Option<&'a Skin>,
    scene: &'a Scene<'a>,
    stats: Snapshot,
    ms: f32,
    unit: f32,
}

impl Overlay {
    pub fn new(scene: &Scene<'_>, cancel: &std::sync::atomic::AtomicBool) -> Result<Self> {
        let replay = &scene.track.data;
        let backup = scene
            .style
            .hud_skin
            .as_deref()
            .map(|p| {
                skin::HudBackup::load(p, cancel).unwrap_or_else(|err| {
                    eprintln!("录像 HUD 备用素材不可用 · {err}");
                    Default::default()
                })
            })
            .unwrap_or_default();
        super::check_frame(cancel)?;
        let name = if scene.style.anonymous || replay.player.trim().is_empty() {
            "匿名玩家"
        } else {
            replay.player.as_str()
        };
        let card = scene
            .track
            .skin
            .as_deref()
            .filter(|_| scene.style.skin)
            .and_then(|s| s.frame("menu-button-background", 0.))
            .or(backup.card.as_ref());
        let mut player = if let Some(picture) = card.and_then(lettering::player_plate) {
            picture
        } else {
            svg(
                404,
                180,
                r##"<defs><linearGradient id="bg" x2="1" y2=".32">
                <stop stop-color="#101017" stop-opacity=".25"/><stop offset="1" stop-color="#505156" stop-opacity=".59"/>
                </linearGradient></defs>
                <rect width="404" height="180" rx="9" fill="url(#bg)"/>
                <path d="M0 66Q215 120 318 0H397Q404 0 404 9V86Q233 184 0 160Z" fill="#d8dded" fill-opacity=".105"/>
                <path d="M0 104Q166 56 404 89V160Q161 96 0 169Z" fill="#b7c5d5" fill-opacity=".045"/>
                <rect x="387" y="30" width="4" height="116" rx="2" fill="#ffffff" fill-opacity=".24"/>"##,
            )?
        };
        if !lettering::player(&mut player, name)? {
            let name = escaped(name, 13);
            let line = svg(
                404,
                180,
                &format!(
                    r##"<text x="10" y="74" font-weight="500" font-size="46" fill="#ffffff">{name}</text>"##
                ),
            )?;
            super::stamp(&mut player, &line, 0., 0., 1., 0.88);
        }
        let mut badges = Vec::new();
        let mods = replay
            .mods
            .iter()
            .filter_map(|m| m["acronym"].as_str())
            .filter(|&m| !matches!(m, "NM" | "LZ"))
            .chain(replay.is_lazer.then_some("LZ"));
        for code in mods.take(6) {
            let badge = lettering::badge(if code == "LZ" { "Lazer" } else { code })?;
            badges.push(Badge {
                icon: skin::mod_icon(code),
                fallback: badge,
            });
        }
        Ok(Self {
            backup,
            hud_font: lettering::Font::hud()?,
            board_font: lettering::Font::board()?,
            images: Default::default(),
            plates: Default::default(),
            palette: Default::default(),
            marks: [CYAN, GREEN, GOLD, RED].map(meters::cross),
            strikes: Default::default(),
            direction: svg(
                256,
                256,
                r##"<path d="M2 2L254 254" stroke="#ccc" stroke-width="4" stroke-opacity=".7"/><path d="M2 254L254 2H233M254 2V23" stroke="#fff" fill="none" stroke-width="4"/>"##,
            )?,
            plus: svg(
                64,
                64,
                r##"<path d="M32 12V52M12 32H52" stroke="#fff" stroke-linecap="round" stroke-width="15"/>"##,
            )?,
            pointer: svg(24, 20, r##"<path d="M0 0H24L12 20Z" fill="#fff"/>"##)?,
            presses: presses::Counts::new(scene),
            player,
            curve: None,
            badges,
        })
    }

    #[cfg(test)]
    pub fn bytes(&self) -> usize {
        self.images.bytes()
            + self.backup.bytes
            + self.plates.iter().map(plate::Plate::bytes).sum::<usize>()
            + self.palette.bytes()
            + self.hud_font.bytes()
            + self.board_font.bytes()
            + self.pointer.data().len()
            + self.plus.data().len()
            + self.direction.data().len()
            + self.strikes.bytes()
            + self.marks.iter().map(|p| p.data().len()).sum::<usize>()
            + self.player.data().len()
            + self.curve.as_ref().map_or(0, graph::Curve::bytes)
            + self
                .badges
                .iter()
                .map(|b| b.fallback.data().len())
                .sum::<usize>()
    }

    pub fn trim_preview(&mut self) {
        if self.images.bytes() + self.plates.iter().map(plate::Plate::bytes).sum::<usize>()
            > 3 * 1024 * 1024
        {
            self.images = Default::default();
        }
    }

    pub fn paint(&mut self, out: &mut Target<'_>, scene: &Scene<'_>, ms: f32, stats: Snapshot) {
        let unit = out.width() as f32 / 1920.;
        let mut frame = Frame {
            backup: &self.backup,
            out,
            images: &mut self.images,
            plates: &mut self.plates,
            palette: &mut self.palette,
            marks: &self.marks,
            strikes: self.strikes.at(ms, scene.style.look),
            presses: &self.presses,
            hud_font: &self.hud_font,
            board_font: &self.board_font,
            skin: scene.track.skin.as_deref().filter(|_| scene.style.skin),
            scene,
            stats,
            ms,
            unit,
        };
        // 误差条和落点属于场地层。其上才是皮肤装饰、按键和数字，避免红点穿过按键底图。
        let layout = &scene.style.overlay;
        let under = [Item::Timing, Item::Ur, Item::Aim, Item::Health];
        for item in under
            .into_iter()
            .chain(Item::ALL.into_iter().filter(|i| !under.contains(i)))
        {
            let slot = layout.slots[item as usize];
            if !slot.enabled || !layout.live_layer(item) {
                continue;
            }
            let [x, y, w, h] = layout.rect(item);
            let area = Area {
                // 实况的投影宽度按 768 高取整。保留这半像素以内的差值，避免右侧细线错位。
                x: x * 1920.
                    * unit
                    * if layout.game {
                        (768. * 16. / 9.) / 1365.
                    } else {
                        1.
                    },
                y: y * 1080. * unit,
                w: w * 1920. * unit,
                h: h * 1080. * unit,
                scale: unit * 1080. / 768. * slot.scale,
                opacity: slot.opacity,
                color: slot.color,
            };
            match item {
                Item::Health => frame.health(area),
                Item::Score | Item::Combo | Item::Accuracy | Item::Pp | Item::Ur => {
                    frame.counter(area, item)
                }
                Item::Keys => frame.keys(area),
                Item::Player => frame.player(area, &self.player),
                Item::Mods => frame.mods(area, &self.badges),
                Item::Hits => frame.hits(area),
                Item::Aim => frame.aim(area, &self.direction, &self.plus),
                Item::Timing => frame.timing(area, &self.pointer),
                Item::Density => {
                    if let Some(curve) = &self.curve {
                        frame.density(area, curve)
                    }
                }
                Item::Pie => frame.progress(area),
                _ => {}
            }
        }
    }
}
