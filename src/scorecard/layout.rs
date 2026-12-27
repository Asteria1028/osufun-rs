use super::{Card, Layout, Palette, Play, Template, WIDTH, art::AVATAR};
use anyhow::{Context, Result, ensure};
use std::fmt::Write;

mod emblem;
mod panels;
mod scene;

pub(super) fn atmosphere(card: &Card<'_>, photo: bool) -> String {
    scene::atmosphere(card, photo)
}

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
    light: &'static str,
}

pub(super) fn compose(card: &Card<'_>, has_photo: bool) -> Result<String> {
    ensure!(card.play.ruleset_id < 4, "无法识别游戏模式");
    let mut c = Canvas::new(card);
    c.header(card);
    // 标头、头像和页脚位置固定。内容区的图形整体换边，文本在写入时恢复正向。
    if card.layout == Layout::Mirrored {
        c.mirrored = true;
        write!(c.svg, "<g{FLIP}>").unwrap();
    }
    if !has_photo && card.template != Template::Compare {
        scene::lights(&mut c.svg, card);
    }
    match card.template {
        Template::Daily => panels::daily(&mut c, card)?,
        Template::Compare => panels::compare(&mut c, card)?,
        _ => {
            c.hero(card)?;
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
        song.title_unicode
            .as_deref()
            .filter(|t| !t.is_empty())
            .unwrap_or("未命名谱面")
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

/// 原曲名优先保留两行。西文尽量在单词间换行，连续的中日文可按字符断开。
/// 只扫描准备排版的前 160 个字符，避免极长元数据阻塞预览。
fn wrap_title(value: &str, width: u32, size: u32) -> Option<(&str, &str)> {
    let budget = width as f32 / size as f32;
    let total: f32 = value.chars().take(160).map(units).sum();
    if total <= budget {
        return None;
    }
    let target = (total * 0.55).min(budget);
    let mut width = 0.;
    let mut split = 0;
    let mut nearest = f32::MAX;
    for (i, c) in value.char_indices().take(160) {
        if width > budget {
            break;
        }
        if i > 0 && (c.is_whitespace() || !c.is_ascii() || width > budget - 1.) {
            let distance = (target - width).abs();
            if distance < nearest {
                nearest = distance;
                split = i;
            }
        }
        width += units(c);
    }
    // 不对剩余原串调用 trim，长度限制和字符清洗统一在 fit 中完成。
    (split != 0).then(|| value.split_at(split))
}

// 先限制进入排版引擎的字符数和字宽，再转义为 XML 文本节点。名称不进入属性或链接。
fn fit(value: &str, width: u32, size: u32) -> (String, u32) {
    let (clean, size) = fit_width(value, width, size, (size * 7 / 10).max(15).min(size));
    (html_escape::encode_text(&clean).into_owned(), size)
}

fn fit_width(value: &str, width: u32, size: u32, min: u32) -> (String, u32) {
    let clean: String = value.chars().take(160)
        .filter(|&c| !c.is_control() && !matches!(c, '\u{fffe}' | '\u{ffff}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        .collect();
    let clean = clean.trim();
    let weight = clean.chars().map(units).sum::<f32>().max(1.);
    let size = ((width as f32 / weight) as u32).clamp(min, size);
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
    (shown, size)
}

impl Canvas {
    fn new(card: &Card<'_>) -> Self {
        let scene::Theme {
            accent,
            light,
            panel,
            ..
        } = scene::theme(card);
        let svg = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="1600" height="900" font-family="sans-serif">
<defs>
 <linearGradient id="tone" x2="1" y2=".3"><stop stop-color="{light}"/><stop offset="1" stop-color="{accent}"/></linearGradient>
 <linearGradient id="badge" x2=".5" y2="1"><stop stop-color="#ff9aad"/><stop offset="1" stop-color="#f54191"/></linearGradient>
 <linearGradient id="panel" x2=".6" y2="1"><stop stop-color="#242438" stop-opacity=".95"/><stop offset="1" stop-color="#191b2a" stop-opacity=".97"/></linearGradient>
 <linearGradient id="feature" x2="1" y2=".42"><stop stop-color="{panel}"/><stop offset="1" stop-color="#211d34"/></linearGradient>
 <linearGradient id="edge" x2="0" y2="1"><stop stop-color="#fff" stop-opacity=".17"/><stop offset="1" stop-color="#fff" stop-opacity=".045"/></linearGradient>
</defs>"##
        );
        Self {
            svg,
            accent,
            light,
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
        let weight = if size >= 30 { 700 } else { 500 };
        let (value, size) = fit(value, w, size);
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
        self.surface(x, y, w, h, "panel");
    }

    fn surface(&mut self, x: u32, y: u32, w: u32, h: u32, paint: &str) {
        write!(self.svg,r##"<rect x="{x}" y="{y}" width="{w}" height="{h}" rx="28" fill="url(#{paint})" stroke="url(#edge)" stroke-width="1.5"/>"##).unwrap();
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
        self.svg.push_str(r##"<circle cx="91" cy="75" r="27" fill="url(#badge)"/><path d="M77 72v6M84 66v18M91 60v30M98 66v18M105 72v6" stroke="white" stroke-width="4" stroke-linecap="round"/>"##);
        self.text((134, 87), 149, 36, INK, "osu!fun");
        self.rule(300, 59, 0, 32);
        let heading = match card.template {
            Template::Simple => "单局速览",
            Template::Detailed => "单局详情",
            _ => card.template.label(),
        };
        self.text((326, 84), 147, 25, self.light, heading);
        self.pill((486, 54), 129, INK, mode(card.play));
        let name = if card.anonymous || card.username.trim().is_empty() {
            "匿名玩家"
        } else {
            card.username
        };
        self.right((1430, 72), 657, 32, INK, name);
        self.right((1430, 105), 657, 22, MUTED, &card.play.time());
        let (x, y, r) = AVATAR;
        write!(self.svg,r##"<circle cx="{x}" cy="{y}" r="38" fill="#141627" stroke="url(#tone)" stroke-width="3"/><circle cx="{x}" cy="{y}" r="{r}" fill="url(#feature)"/>"##).unwrap();
        self.svg.push_str(r##"<circle cx="1492" cy="69" r="10" fill="url(#tone)"/><path d="M1472 96a20 15 0 0 1 40 0Z" fill="url(#tone)"/>"##);
    }

    fn hero(&mut self, card: &Card<'_>) -> Result<()> {
        let p = card.play;
        let simple = matches!(card.template, Template::Simple | Template::Best);
        let top = if simple { 195 } else { 151 };
        let stars = card
            .analysis
            .map_or(p.beatmap.difficulty_rating, |a| a.stars);
        let rating = if stars.is_finite() && stars > 0. {
            format!("★ {stars:.2}")
        } else {
            "★ —".into()
        };
        self.pill((66, top), 129, GOLD, &rating);
        let mods = mods(p);
        let width = (mods.len() as u32 * 16 + 34).clamp(87, 350);
        self.pill((211, top), width, self.accent, &mods);
        self.text(
            (237 + width, top + 31),
            831 - width,
            26,
            INK,
            &p.beatmap.version,
        );

        let song = title(p);
        let max = if simple { 978 } else { 1050 };
        let split = wrap_title(song, max, if simple { 58 } else { 55 });
        let artist_y = if let Some((first, second)) = split {
            let first_y = top + if simple { 118 } else { 102 };
            let gap = if simple { 70 } else { 55 };
            // 两行沿用相同字号，避免末行被自动缩成副标题。
            let wide = |v: &str| v.chars().take(160).map(units).sum::<f32>();
            let width = wide(first).max(wide(second)).max(1.);
            let size = (max as f32 / width) as u32;
            let size = if simple {
                size.clamp(50, 62)
            } else {
                size.clamp(43, 50)
            };
            self.text((62, first_y), max, size, INK, first);
            let (second, _) = fit_width(second, max, size, size);
            self.text((62, first_y + gap), max, size, INK, &second);
            first_y + gap + 44
        } else {
            let y = if simple { top + 147 } else { top + 138 };
            self.text((62, y), max, if simple { 84 } else { 76 }, INK, song);
            y + 54
        };
        self.text((68, artist_y), max, 32, INK, &p.beatmapset.artist);
        let creator = &p.beatmapset.creator;
        if !creator.trim().is_empty() {
            self.text(
                (68, artist_y + 40),
                max,
                24,
                MUTED,
                &format!("谱师  {}", creator.chars().take(160).collect::<String>()),
            );
        }
        if card.template == Template::Best {
            let rank = card
                .best_rank
                .filter(|n| (1..=100).contains(n))
                .context("请先选择有 BP 名次的成绩")?;
            self.emblem(&format!("#{rank}"), "BEST PLAY", GOLD, p.accuracy, true);
        } else {
            let (rank, color) = grade(p);
            self.emblem(
                rank,
                if p.passed { "PASSED" } else { "FAILED" },
                color,
                p.accuracy,
                simple,
            );
        }
        Ok(())
    }

    fn footer(&mut self, card: &Card<'_>) {
        let p = card.play;
        let message = match card.template {
            Template::Daily => "仅统计已载入的当日成绩".into(),
            Template::Compare => card.compare.map_or_else(String::new, |other| {
                let delta = (p.accuracy - other.accuracy) * 100.;
                let combo = i64::from(p.max_combo) - i64::from(other.max_combo);
                format!("本局变化    ·    准确率 {delta:+.2} 个百分点    ·    最高连击 {combo:+}")
            }),
            Template::Fc => "单曲估算，未计入账号 PP 权重".into(),
            _ if p.beatmap.id > 0 => format!(
                "谱面 #{}    ·    {}",
                p.beatmap.id,
                if p.lazer() { "osu!lazer" } else { "osu!stable" }
            ),
            _ => "本机谱面".into(),
        };
        self.text((68, 865), 1080, 22, MUTED, &message);
        if let Some(a) = card.analysis.filter(|_| {
            matches!(
                card.template,
                Template::Simple | Template::Best | Template::Detailed | Template::Fc
            )
        }) {
            self.density(&a.density);
        }
    }

    /// 始终按时间从左到右，仅展示真实物件分布。按区间取峰值，避免漏掉短促的密集段。
    fn density(&mut self, values: &[u32]) {
        let Some(&peak) = values.iter().max().filter(|&&n| n != 0) else {
            return;
        };
        let count = values.len().min(96);
        if count < 2 {
            return;
        }
        self.right((1157, 865), 123, 21, MUTED, "物件密度");
        let mut line = String::with_capacity(count * 10);
        for i in 0..count {
            let group = &values[i * values.len() / count..(i + 1) * values.len() / count];
            let value = *group.iter().max().unwrap();
            let x = 1178 + i * 354 / (count - 1);
            let y = 872 - (33. * value as f64 / peak as f64).round() as u32;
            write!(line, "{x} {y} ").unwrap();
        }
        let color = self.accent;
        write!(self.svg, r##"<polyline points="{line}" fill="none" stroke="{color}" stroke-width="3" stroke-linecap="round" stroke-linejoin="round"/>"##).unwrap();
    }
}
