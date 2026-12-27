use super::{Card, Layout, Palette, Play, Template, WIDTH, art::AVATAR};
use anyhow::{Context, Result, ensure};
use std::fmt::Write;

mod panels;

const INK: &str = "#f5f5fc";
const MUTED: &str = "#b8bccf";
const PINK: &str = "#ff80ac";
const MINT: &str = "#6ee5c4";
const GOLD: &str = "#ffcd78";
const BLUE: &str = "#68cdff";
const LILAC: &str = "#c5a4ff";
const RED: &str = "#ff818d";
const FLIP: &str = r#" transform="matrix(-1 0 0 1 1600 0)""#;

struct Canvas {
    svg: String,
    accent: &'static str,
    mirrored: bool,
}

pub(super) fn compose(card: &Card<'_>) -> Result<String> {
    ensure!(card.play.ruleset_id < 4, "无法识别游戏模式");
    let mut c = Canvas::new(card);
    c.header(card);
    // 标头、头像和页脚位置固定。内容区的图形整体换边，文本在写入时恢复正向。
    if card.layout == Layout::Mirrored {
        c.mirrored = true;
        write!(c.svg, "<g{FLIP}>").unwrap();
    }
    match card.template {
        Template::Daily => panels::daily(&mut c, card)?,
        Template::Compare => panels::compare(&mut c, card)?,
        _ => {
            c.hero(card)?;
            c.panel(64, 430, 1472, 380);
            match card.template {
                Template::Simple | Template::Best => panels::simple(&mut c, card),
                Template::Fc => panels::fc(&mut c, card)?,
                _ => panels::detailed(&mut c, card),
            }
        }
    }
    if c.mirrored {
        c.svg.push_str("</g>");
        c.mirrored = false;
    }
    c.footer(card);
    c.svg.push_str("</svg>");
    Ok(c.svg)
}

fn grade(play: &Play) -> (&'static str, &'static str) {
    if !play.passed {
        return ("F", RED);
    }
    match play.rank.as_str() {
        "XH" | "SSH" => ("SS", INK),
        "SH" => ("S", INK),
        "X" | "SS" => ("SS", GOLD),
        "S" => ("S", GOLD),
        "A" => ("A", MINT),
        "B" => ("B", BLUE),
        "C" => ("C", LILAC),
        "D" => ("D", PINK),
        _ => ("—", MUTED),
    }
}

fn title(p: &Play) -> &str {
    let song = &p.beatmapset;
    if !song.title.is_empty() {
        &song.title
    } else {
        song.title_unicode.as_deref().unwrap_or("未命名谱面")
    }
}

fn mods(p: &Play) -> String {
    let list = p
        .mods
        .iter()
        .take(12)
        .filter_map(|m| m["acronym"].as_str().or_else(|| m.as_str()))
        .filter(|s| !s.is_empty() && s.len() <= 8 && s.bytes().all(|b| b.is_ascii_alphanumeric()))
        .collect::<Vec<_>>();
    if list.is_empty() {
        "NM".into()
    } else {
        list.join(" + ")
    }
}

fn score_pp(p: &Play, estimate: Option<f64>) -> String {
    if let Some(v) = p.pp.filter(|v| v.is_finite() && *v >= 0.) {
        format!("{v:.1}")
    } else if let Some(v) = estimate.filter(|v| v.is_finite() && *v >= 0.) {
        format!("≈{v:.1}")
    } else {
        "—".into()
    }
}

fn acc(p: &Play) -> String {
    if (0.0..=1.).contains(&p.accuracy) {
        format!("{:.2}%", p.accuracy * 100.)
    } else {
        "—".into()
    }
}

fn grouped(n: u64) -> String {
    let num = n.to_string();
    let mut out = String::with_capacity(26);
    for (i, c) in num.chars().enumerate() {
        if i > 0 && (num.len() - i).is_multiple_of(3) {
            out.push(',')
        }
        out.push(c);
    }
    out
}

fn mode(p: &Play) -> &'static str {
    match p.ruleset_id {
        1 => "taiko",
        2 => "catch",
        3 => "mania",
        _ => "osu!",
    }
}

fn units(c: char) -> f32 {
    match c {
        ' ' | '.' | ',' | ':' | '!' | 'i' | 'l' | '\'' | '|' => 0.37,
        'M' | 'W' | 'w' | 'm' | '%' | '@' => 1.02,
        'A'..='Z' => 0.8,
        _ if c.is_ascii() => 0.67,
        _ => 1.04,
    }
}

// 先限制进入排版引擎的字符数和字宽，再转义为 XML 文本节点。名称不进入属性或链接。
fn fit(value: &str, width: u32, size: u32) -> (String, u32) {
    let clean: String = value.chars().take(160)
        .filter(|&c| !c.is_control() && !matches!(c, '\u{fffe}' | '\u{ffff}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        .collect();
    let clean = clean.trim();
    let weight = clean.chars().map(units).sum::<f32>().max(1.);
    let size = ((width as f32 / weight) as u32).clamp((size * 7 / 10).max(15).min(size), size);
    let mut remain = width as f32 / size as f32;
    let mut shown = String::new();
    let shortened = weight > remain || value.chars().nth(160).is_some();
    if shortened {
        remain -= 1.1;
    }
    for c in clean.chars() {
        remain -= units(c);
        if remain < -0.01 {
            break;
        }
        shown.push(c);
    }
    if shortened {
        shown.push('…')
    }
    (html_escape::encode_text(&shown).into_owned(), size)
}

fn colors(card: &Card<'_>) -> (&'static str, &'static str, &'static str) {
    let automatic = match card.template {
        Template::Fc => MINT,
        Template::Best => GOLD,
        Template::Compare => LILAC,
        Template::Daily => BLUE,
        _ => PINK,
    };
    match card.palette {
        Palette::Auto => (automatic, "#232431", "#a88bff"),
        Palette::Rose => ("#ff8fb0", "#342434", "#ffa984"),
        Palette::Aqua => ("#66e0ef", "#1c3340", "#66a8ff"),
        Palette::Violet => ("#c5a4ff", "#2e2848", "#ff86cd"),
    }
}

// 整画布的柔和渐变只需四分之一边长，前景文字、边框和图表仍在原尺寸绘制。
pub(super) fn atmosphere(card: &Card<'_>) -> String {
    let (accent, _, _) = colors(card);
    let transform = if card.layout == Layout::Mirrored {
        FLIP
    } else {
        ""
    };
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="400" height="225" viewBox="0 0 1600 900">
<defs>
 <linearGradient id="shade" x1="0" y1="0" x2="1" y2="0">
   <stop stop-color="#0e101a" stop-opacity=".94"/><stop offset=".61" stop-color="#171623" stop-opacity=".72"/><stop offset=".76" stop-color="#151322" stop-opacity=".44"/><stop offset="1" stop-color="#11121b" stop-opacity=".78"/>
 </linearGradient>
 <linearGradient id="depth" x1="0" y1="0" x2="0" y2="1">
   <stop stop-color="#101117" stop-opacity=".64"/><stop offset=".32" stop-color="#101117" stop-opacity=".04"/><stop offset=".70" stop-color="#101117" stop-opacity=".9"/><stop offset="1" stop-color="#101117"/>
 </linearGradient>
 <radialGradient id="glow"><stop stop-color="{accent}" stop-opacity=".28"/><stop offset="1" stop-color="{accent}" stop-opacity="0"/></radialGradient>
</defs>
<g{transform}>
<rect width="1600" height="900" fill="url(#shade)"/>
<rect width="1600" height="900" fill="url(#depth)"/>
<ellipse cx="1230" cy="220" rx="650" ry="645" fill="url(#glow)"/>
<ellipse cx="36" cy="84" rx="550" ry="510" fill="url(#glow)" opacity=".56"/>
</g></svg>"##
    )
}

impl Canvas {
    fn new(card: &Card<'_>) -> Self {
        let (accent, panel, second) = colors(card);
        let transform = if card.layout == Layout::Mirrored {
            FLIP
        } else {
            ""
        };
        let svg = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="1600" height="900" font-family="sans-serif">
<defs>
 <linearGradient id="tone" x1="0" y1="0" x2="1" y2="1"><stop stop-color="{accent}"/><stop offset="1" stop-color="{second}"/></linearGradient>
 <linearGradient id="panel" x1="0" y1="0" x2="1" y2="1"><stop stop-color="{panel}" stop-opacity=".96"/><stop offset="1" stop-color="#191a24" stop-opacity=".98"/></linearGradient>
</defs>
<g{transform}>
<circle cx="1350" cy="270" r="475" fill="none" stroke="#fff" stroke-opacity=".06" stroke-width="2"/>
<circle cx="1350" cy="270" r="415" fill="none" stroke="#fff" stroke-opacity=".04" stroke-width="36"/>
</g>"##
        );
        Self {
            svg,
            accent,
            mirrored: false,
        }
    }

    fn text(&mut self, pos: (u32, u32), w: u32, size: u32, color: &str, value: &str) {
        self.write_text(pos, w, size, color, value, "start");
    }

    fn right(&mut self, pos: (u32, u32), w: u32, size: u32, color: &str, value: &str) {
        self.write_text(pos, w, size, color, value, "end");
    }

    fn center(&mut self, pos: (u32, u32), w: u32, size: u32, color: &str, value: &str) {
        self.write_text(pos, w, size, color, value, "middle");
    }

    fn write_text(
        &mut self,
        (x, y): (u32, u32),
        w: u32,
        size: u32,
        color: &str,
        value: &str,
        anchor: &str,
    ) {
        let (value, size) = fit(value, w, size);
        let weight = if size >= 30 { 700 } else { 500 };
        let (x, anchor, transform) = if self.mirrored {
            let opposite = match anchor {
                "start" => "end",
                "end" => "start",
                _ => "middle",
            };
            (WIDTH - x, opposite, FLIP)
        } else {
            (x, anchor, "")
        };
        write!(self.svg, r#"<text{transform} x="{x}" y="{y}" font-size="{size}" font-weight="{weight}" text-anchor="{anchor}" fill="{color}">{value}</text>"#).unwrap();
    }

    fn panel(&mut self, x: u32, y: u32, w: u32, h: u32) {
        write!(self.svg, r##"<rect x="{x}" y="{y}" width="{w}" height="{h}" rx="32" fill="url(#panel)" stroke="#ffffff" stroke-opacity=".13" stroke-width="1.5"/>"##).unwrap();
    }

    fn bar(&mut self, (x, y): (u32, u32), w: u32, h: u32, ratio: f64, color: &str) {
        let r = h / 2;
        write!(
            self.svg,
            r##"<rect x="{x}" y="{y}" width="{w}" height="{h}" rx="{r}" fill="#383947"/>"##
        )
        .unwrap();
        if ratio.is_finite() && ratio > 0. {
            let filled = (ratio.min(1.) * w as f64).max(2.);
            write!(self.svg, r#"<rect x="{x}" y="{y}" width="{filled:.1}" height="{h}" rx="{r}" fill="{color}"/>"#).unwrap();
        }
    }

    fn rule(&mut self, x: u32, y: u32, dx: u32, dy: u32) {
        write!(self.svg, r##"<path d="M{x} {y}l{dx} {dy}" stroke="#ffffff" stroke-opacity=".12" stroke-width="2"/>"##).unwrap();
    }

    fn pill(&mut self, (x, y): (u32, u32), w: u32, color: &str, value: &str) {
        write!(self.svg, r##"<rect x="{x}" y="{y}" width="{w}" height="43" rx="15" fill="#101117" fill-opacity=".62"/><rect x="{x}" y="{y}" width="{w}" height="43" rx="15" fill="{color}" fill-opacity=".12" stroke="{color}" stroke-opacity=".35"/>"##).unwrap();
        self.center((x + w / 2, y + 30), w - 18, 24, color, value);
    }

    fn header(&mut self, card: &Card<'_>) {
        self.svg.push_str(r##"<circle cx="94" cy="78" r="29" fill="#ff6699"/><path d="M79 75v7M86 69v18M94 63v30M102 69v18M109 75v7" stroke="white" stroke-width="4" stroke-linecap="round"/>"##);
        self.text((140, 91), 148, 38, INK, "osu!fun");
        self.rule(313, 59, 0, 38);
        let heading = match card.template {
            Template::Simple => "单局速览",
            Template::Detailed => "单局详情",
            _ => card.template.label(),
        };
        self.text((342, 87), 144, 26, self.accent, heading);
        self.pill((484, 56), 120, INK, mode(card.play));
        let name = if card.anonymous || card.username.trim().is_empty() {
            "匿名玩家"
        } else {
            card.username
        };
        self.right((1428, 74), 652, 31, INK, name);
        self.right((1428, 107), 652, 21, MUTED, &card.play.time());
        let (x, y, r) = AVATAR;
        write!(self.svg, r##"<circle cx="{x}" cy="{y}" r="{r}" stroke="#ffffff" stroke-opacity=".48" stroke-width="4" fill="#353744"/>"##).unwrap();
        self.svg.push_str(r##"<circle cx="1492" cy="69" r="10" fill="#c5c8d9"/><path d="M1472 96a20 15 0 0 1 40 0Z" fill="#c5c8d9"/>"##);
    }

    fn ring(&mut self, value: &str, subtitle: &str, color: &str, fraction: f64) {
        let n = if fraction.is_finite() {
            fraction.clamp(0., 1.)
        } else {
            0.
        };
        let length = n * 114. * std::f64::consts::TAU;
        write!(self.svg, r##"<circle cx="1350" cy="270" r="131" stroke="{color}" stroke-dasharray="2 8.29" stroke-opacity=".7" stroke-width="6" fill="none"/><circle cx="1350" cy="270" r="114" stroke="#414251" stroke-width="9" fill="#11121b" fill-opacity=".76"/><circle cx="1350" cy="270" r="114" stroke="{color}" stroke-width="9" stroke-linecap="round" transform="rotate(-90 1350 270)" stroke-dasharray="{length:.2} 720" fill="none"/>"##).unwrap();
        let size = match value.chars().count() {
            1 => 112,
            2 => 90,
            3 => 77,
            _ => 58,
        };
        self.center((1350, 254 + size / 3), 194, size, color, value);
        self.center((1350, 326), 163, 21, INK, subtitle);
    }

    fn hero(&mut self, card: &Card<'_>) -> Result<()> {
        let p = card.play;
        let stars = card
            .analysis
            .map_or(p.beatmap.difficulty_rating, |a| a.stars);
        let rating = if stars.is_finite() && stars > 0. {
            format!("★ {stars:.2}")
        } else {
            "★ —".into()
        };
        self.pill((72, 155), 145, GOLD, &rating);
        let mods = mods(p);
        let width = (mods.len() as u32 * 16 + 38).clamp(87, 350);
        self.pill((235, 155), width, self.accent, &mods);
        self.text((263 + width, 186), 838 - width, 27, INK, &p.beatmap.version);
        self.text((68, 291), 1080, 74, INK, title(p));
        self.text((73, 352), 1035, 35, INK, &p.beatmapset.artist);
        self.text(
            (74, 394),
            1035,
            24,
            MUTED,
            &format!(
                "谱师  {}",
                p.beatmapset.creator.chars().take(160).collect::<String>()
            ),
        );
        if card.template == Template::Best {
            let rank = card
                .best_rank
                .filter(|n| (1..=100).contains(n))
                .context("请先选择有 BP 名次的成绩")?;
            self.ring(&format!("#{rank}"), "BEST PLAY", GOLD, p.accuracy);
        } else {
            let (rank, color) = grade(p);
            self.ring(
                rank,
                if p.passed { "PASSED" } else { "FAILED" },
                color,
                p.accuracy,
            );
        }
        Ok(())
    }

    fn footer(&mut self, card: &Card<'_>) {
        let p = card.play;
        let message = match card.template {
            Template::Daily => "仅统计当前已载入的当日记录".into(),
            Template::Compare => card.compare.map_or_else(String::new, |other| {
                let delta = (p.accuracy - other.accuracy) * 100.;
                let combo = i64::from(p.max_combo) - i64::from(other.max_combo);
                format!("本局变化    ·    准确率 {delta:+.2} 个百分点    ·    最高连击 {combo:+}")
            }),
            Template::Fc => "预估变化仅针对这张谱面，账号总 PP 还会受成绩权重影响".into(),
            _ if p.beatmap.id > 0 => format!(
                "谱面 #{}    ·    {}",
                p.beatmap.id,
                if p.lazer() { "osu!lazer" } else { "osu!stable" }
            ),
            _ => "本机谱面".into(),
        };
        self.text((72, 864), 910, 22, MUTED, &message);
        self.right((1528, 864), 500, 21, MUTED, "osu!fun    /    SCORE CARD");
    }
}
