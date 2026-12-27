use super::*;

// 图形均以 24×24 为基准，不把用户内容拼入路径。坐标翻转时文字由 Canvas 恢复方向。
enum Icon {
    Aim,
    Combo,
    Score,
    Curve,
    Hits,
    Map,
    Date,
}

impl Canvas {
    fn icon(&mut self, pos: (u32, u32), kind: Icon, color: &str) {
        let path = match kind {
            Icon::Aim => {
                "M3 12a9 9 0 1 0 18 0 9 9 0 1 0-18 0M9 12a3 3 0 1 0 6 0 3 3 0 1 0-6 0M12 1v4m11 7h-4M12 23v-4M1 12h4"
            }
            Icon::Combo => {
                "M10 6l2-2a6 6 0 0 1 8 8l-3 3a6 6 0 0 1-8-1m5 4-2 2a6 6 0 0 1-8-8l3-3a6 6 0 0 1 8 1"
            }
            Icon::Score => "M6 3h12v5a6 7 0 0 1-12 0ZM6 5H2q0 7 5 7M18 5h4q0 7-5 7M12 15v5m-5 1h10",
            Icon::Curve => "M2 18l6-7 5 4 8-10m-7 0h7v7",
            Icon::Hits => "M3 16V9m6 12V3m6 14V6m6 8V9",
            Icon::Map => {
                "M9 18V5l12-3v13M9 18a3 3 0 1 1-6 0 3 3 0 1 1 6 0M21 15a3 3 0 1 1-6 0 3 3 0 1 1 6 0M9 9l12-3"
            }
            Icon::Date => {
                "M3 6q0-2 2-2h14q2 0 2 2v13q0 2-2 2H5q-2 0-2-2ZM7 2v5m10-5v5M4 10h16M8 15h1m5 0h1"
            }
        };
        write!(self.svg,r#"<path d="{path}" transform="translate({} {})" fill="none" stroke="{color}" stroke-width="2.35" stroke-linecap="round" stroke-linejoin="round"/>"#,pos.0,pos.1).unwrap();
    }

    fn label(&mut self, x: u32, y: u32, icon: Icon, color: &str, name: &str) {
        self.icon((x, y - 21), icon, color);
        self.text((x + 36, y), 240, 23, MUTED, name);
    }
}

fn combo(card: &Card<'_>) -> String {
    let n = card.play.max_combo;
    match card.analysis.map(|v| v.max_combo) {
        Some(max) if max > 0 => format!("{n} / {max}"),
        _ => format!("{n}×"),
    }
}

fn combo_label(card: &Card<'_>) -> &'static str {
    if card.analysis.is_some_and(|a| a.max_combo > 0) {
        "连击 / 最大"
    } else {
        "最高连击"
    }
}

fn misses(p: &Play) -> u64 {
    let j = &p.statistics;
    u64::from(j.miss)
        + if p.ruleset_id == 2 {
            u64::from(j.large_tick_miss)
        } else {
            0
        }
}

fn metrics(c: &mut Canvas, card: &Card<'_>, x: u32, y: u32, width: u32) {
    let p = card.play;
    let column = width / 3;
    for (i, (icon, name, value, color)) in [
        (Icon::Aim, "准确率", acc(p), MINT),
        (Icon::Combo, combo_label(card), combo(card), LILAC),
        (Icon::Score, "总分", grouped(p.total_score), GOLD),
    ]
    .into_iter()
    .enumerate()
    {
        let left = x + column * i as u32;
        if i != 0 {
            c.rule(left, y + 39, 0, 93);
        }
        c.label(left + 32, y + 57, icon, color, name);
        c.text(
            (left + 30, y + 128),
            column - 57,
            if width >= 1250 { 60 } else { 50 },
            if i == 0 { color } else { INK },
            &value,
        );
    }
}

pub(super) fn simple(c: &mut Canvas, card: &Card<'_>) {
    let p = card.play;
    let (rank, color) = grade(p);
    let label = if card.template == Template::Best {
        format!("评级 {rank}   ·   {} Miss", misses(p))
    } else {
        format!("{} Miss", misses(p))
    };
    let score = score_pp(p, card.analysis.map(|a| a.pp));
    let width = score.chars().map(units).sum::<f32>().max(1.);
    let w = (width * 105.).min(470.) as u32;
    c.text((60, 587), 530, 119, "url(#tone)", &score);
    c.text((80 + w, 583), 102, 48, c.light, "PP");
    c.text((80 + w + 124, 582), 410, 28, color, &label);
    c.panel(64, 632, 1472, 177);
    metrics(c, card, 74, 632, 1452);
}

pub(super) fn detailed(c: &mut Canvas, card: &Card<'_>) {
    c.surface(64, 422, 421, 171, "feature");
    let accent = c.accent;
    write!(c.svg,r##"<path d="M363 581l86-146h26l-86 146zm-46 0 86-146h14l-86 146z" fill="{accent}" opacity=".067"/>"##).unwrap();
    c.label(100, 478, Icon::Curve, accent, "表现分 PP");
    c.text(
        (95, 563),
        351,
        84,
        "url(#tone)",
        &score_pp(card.play, card.analysis.map(|a| a.pp)),
    );
    c.panel(503, 422, 1033, 171);
    metrics(c, card, 510, 422, 1020);

    let p = card.play;
    let j = &p.statistics;
    let stats: &[(&str, u64, &str)] = match p.ruleset_id {
        1 => &[
            ("良", j.great.into(), GOLD),
            ("可", j.ok.into(), MINT),
            ("MISS", misses(p), RED),
        ],
        2 => &[
            ("水果", j.great.into(), BLUE),
            ("水滴", j.large_tick_hit.into(), MINT),
            ("小滴", j.small_tick_hit.into(), GOLD),
            ("漏滴", j.small_tick_miss.into(), LILAC),
            ("MISS", misses(p), RED),
        ],
        3 => &[
            ("MAX", j.perfect.into(), LILAC),
            ("300", j.great.into(), BLUE),
            ("200", j.good.into(), MINT),
            ("100", j.ok.into(), GOLD),
            ("50", j.meh.into(), "#ffab70"),
            ("MISS", misses(p), RED),
        ],
        _ => &[
            ("300", j.great.into(), BLUE),
            ("100", j.ok.into(), MINT),
            ("50", j.meh.into(), GOLD),
            ("MISS", misses(p), RED),
        ],
    };
    c.panel(64, 611, 825, 201);
    c.label(100, 662, Icon::Hits, c.accent, "判定分布");
    let total = stats.iter().map(|s| s.1).sum::<u64>();
    c.right(
        (854, 662),
        378,
        23,
        MUTED,
        &format!("{} 次", grouped(total)),
    );
    distribution(c, stats, 100, 686, 754);
    map_details(c, card);
}

fn distribution(c: &mut Canvas, stats: &[(&str, u64, &str)], x: u32, y: u32, width: u32) {
    let total = stats.iter().map(|s| s.1).sum::<u64>();
    let col = width / stats.len() as u32;
    // 各段按累计比例取边界，不单独四舍五入，也不把非常少的 Miss 放大到错误的比例。
    write!(c.svg,r##"<defs><clipPath id="dist"><rect x="{x}" y="{y}" width="{width}" height="12" rx="6"/></clipPath></defs><g clip-path="url(#dist)"><rect x="{x}" y="{y}" width="{width}" height="12" fill="#464659"/>"##).unwrap();
    let mut left = x as f64;
    let mut cumulative = 0;
    for &(_, count, color) in stats {
        if count == 0 {
            continue;
        }
        cumulative += count;
        let right = x as f64 + width as f64 * cumulative as f64 / total as f64;
        let w = right - left;
        write!(
            c.svg,
            r#"<rect x="{left:.2}" y="{y}" width="{w:.2}" height="12" fill="{color}"/>"#
        )
        .unwrap();
        left = right;
    }
    c.svg.push_str("</g>");
    for (i, &(name, count, color)) in stats.iter().enumerate() {
        let sx = x + i as u32 * col;
        write!(
            c.svg,
            r#"<circle cx="{}" cy="{}" r="5" fill="{color}"/>"#,
            sx + 6,
            y + 42
        )
        .unwrap();
        c.text((sx + 21, y + 50), col - 27, 22, color, name);
        c.text((sx, y + 98), col - 14, 38, INK, &grouped(count));
    }
}

fn map_details(c: &mut Canvas, card: &Card<'_>) {
    let b = &card.play.beatmap;
    let [cs, ar, od, hp] = card
        .analysis
        .map_or([b.cs, b.ar, b.accuracy, b.drain], |a| a.stats);
    let rate = card.analysis.map_or(1., |a| a.rate);
    let seconds = (f64::from(b.total_length) / rate) as u32;
    let number = |v: f64| {
        if v.is_finite() && (0.0..100000.).contains(&v) {
            format!("{v:.1}")
        } else {
            "—".into()
        }
    };
    let length = if seconds > 0 && rate.is_finite() && rate > 0. {
        format!("{}:{:02}", seconds / 60, seconds % 60)
    } else {
        "—".into()
    };
    let bpm = if b.bpm > 0. {
        number(b.bpm * rate)
    } else {
        "—".into()
    };
    c.panel(907, 611, 629, 201);
    c.label(941, 662, Icon::Map, c.accent, "谱面信息");
    c.right(
        (1501, 662),
        355,
        24,
        INK,
        &format!("{bpm} BPM     ·     {length}"),
    );
    c.rule(941, 688, 560, 0);
    for (i, (name, val)) in [("CS", cs), ("AR", ar), ("OD", od), ("HP", hp)]
        .into_iter()
        .enumerate()
    {
        let x = 941 + i as u32 * 146;
        c.text((x, 734), 120, 22, MUTED, name);
        c.text((x, 782), 122, 37, INK, &number(val));
    }
}

pub(super) fn fc(c: &mut Canvas, card: &Card<'_>) -> Result<()> {
    let p = card.play;
    let a = card
        .analysis
        .filter(|a| a.fc.is_finite() && a.fc > 0. && a.pp.is_finite() && a.pp >= 0.)
        .context("需要先完成这局的满连预估")?;
    let gain = a.fc - a.pp;
    c.surface(64, 422, 1472, 216, "feature");
    for (i, (name, value, color)) in [
        ("本局估算 PP", format!("{:.1}", a.pp), INK),
        ("满连预估 PP", format!("{:.1}", a.fc), c.accent),
        (
            "单曲预估变化",
            format!("{gain:+.1}"),
            if gain >= 0. { MINT } else { RED },
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let x = 108 + i as u32 * 506;
        c.text((x, 480), 380, 25, MUTED, name);
        c.text((x - 4, 564), 382, 78, color, &value);
    }
    c.svg.push_str(r##"<path d="M501 524h54m-21-21 21 21-21 21" stroke="#ffffff" opacity=".52" stroke-width="6" stroke-linejoin="round" stroke-linecap="round" fill="none"/>"##);
    c.bar((108, 594), 1384, 14, a.pp / a.fc, "url(#tone)");
    let ss = if a.perfect > 0. && a.perfect.is_finite() {
        format!("{:.1}", a.perfect)
    } else {
        "—".into()
    };
    c.panel(64, 656, 1472, 156);
    summary_row(
        c,
        656,
        [
            ("准确率", acc(p), MINT),
            (combo_label(card), combo(card), INK),
            ("MISS", misses(p).to_string(), RED),
            ("SS 预估 PP", ss, GOLD),
        ],
    );
    Ok(())
}

fn summary_row(c: &mut Canvas, y: u32, metrics: [(&str, String, &str); 4]) {
    for (i, (label, value, color)) in metrics.into_iter().enumerate() {
        let x = 74 + i as u32 * 363;
        if i > 0 {
            c.rule(x, y + 39, 0, 78);
        }
        c.text((x + 32, y + 53), 295, 24, MUTED, label);
        c.text((x + 30, y + 117), 302, 53, color, &value);
    }
}

pub(super) fn compare(c: &mut Canvas, card: &Card<'_>) -> Result<()> {
    let other = card.compare.context("请先选择对比成绩")?;
    ensure!(
        other.ruleset_id == card.play.ruleset_id
            && (0.0..=1.).contains(&card.play.accuracy)
            && (0.0..=1.).contains(&other.accuracy),
        "需要同模式且有准确率记录的两局成绩"
    );
    let first = card.play;
    let metrics = |t: &Play| {
        [
            acc(t),
            format!("{}×", grouped(t.max_combo.into())),
            grouped(t.total_score),
            grouped(misses(t)),
        ]
    };
    let left = metrics(first);
    let right = metrics(other);
    let a = c.accent;
    let b = if card.palette == Palette::Aqua {
        PINK
    } else {
        BLUE
    };
    let pp = [
        score_pp(first, card.analysis.map(|a| a.pp)),
        score_pp(other, None),
    ];
    for (i, (name, play, tint)) in [("本局", first, a), ("对照局", other, b)]
        .into_iter()
        .enumerate()
    {
        let x = 64 + i as u32 * 746;
        c.surface(x, 151, 726, 297, if i == 0 { "feature" } else { "panel" });
        let l = x + 36;
        let r = x + 689;
        c.pill((l, 180), 128, tint, name);
        c.right((r, 211), 437, 22, MUTED, &play.time());
        c.text((l, 283), 638, 49, INK, title(play));
        c.text((l, 327), 645, 24, MUTED, &play.beatmap.version);
        let (rank, color) = grade(play);
        c.pill((l, 368), 84, color, rank);
        c.text((l + 105, 400), 214, 23, INK, &mods(play));
        c.right((r, 410), 338, 53, tint, &format!("{} PP", pp[i]));
    }
    c.panel(64, 469, 1472, 343);
    // 只突出显示精度内的优胜项。MISS 与其他指标的比较方向相反。
    let accuracy = |p: &Play| (p.accuracy * 10_000.).round() as u32;
    for (i, (label, order)) in [
        ("准确率", accuracy(first).cmp(&accuracy(other))),
        ("最高连击", first.max_combo.cmp(&other.max_combo)),
        ("总分", first.total_score.cmp(&other.total_score)),
        ("MISS", misses(other).cmp(&misses(first))),
    ]
    .into_iter()
    .enumerate()
    {
        let y = 539 + 80 * i as u32;
        if i > 0 {
            c.rule(99, y - 52, 1402, 0);
        }
        c.text(
            (110, y),
            528,
            43,
            if order.is_gt() { a } else { INK },
            &left[i],
        );
        c.center((800, y - 6), 245, 25, MUTED, label);
        c.right(
            (1490, y),
            528,
            43,
            if order.is_lt() { b } else { INK },
            &right[i],
        );
    }
    Ok(())
}

pub(super) fn daily(c: &mut Canvas, card: &Card<'_>) -> Result<()> {
    let scores = card.daily;
    ensure!(!scores.is_empty(), "当日没有可统计的成绩");
    let mut grades = [0u64; 6];
    let mut highest = None::<f64>;
    let mut accuracy = 0.;
    let mut combo = 0;
    for p in scores {
        ensure!(
            p.ruleset_id == card.play.ruleset_id && (0.0..=1.).contains(&p.accuracy),
            "当日成绩数据不一致"
        );
        let idx = match grade(p).0 {
            "SS" | "S" => 0,
            "A" => 1,
            "B" => 2,
            "C" => 3,
            "D" => 4,
            "F" => 5,
            _ => anyhow::bail!("当日成绩缺少评级"),
        };
        grades[idx] += 1;
        combo = combo.max(p.max_combo);
        accuracy += p.accuracy;
        if let Some(pp) = p.pp.filter(|pp| p.passed && pp.is_finite() && *pp >= 0.) {
            highest = Some(highest.unwrap_or_default().max(pp));
        }
    }
    let total = scores.len() as u64;
    let passed = total - grades[5];
    let ratio = passed as f64 / total as f64;
    let stamp = chrono::DateTime::from_timestamp(card.play.timestamp(), 0)
        .filter(|date| date.timestamp() > 0)
        .map_or_else(
            || "当日记录".into(),
            |date| {
                date.with_timezone(&chrono::Local)
                    .format("%Y 年 %m 月 %d 日")
                    .to_string()
            },
        );
    c.label(69, 190, Icon::Date, c.accent, &stamp);
    c.text((62, 304), 999, 96, INK, &format!("{total} 次游玩"));
    c.text(
        (70, 375),
        978,
        32,
        c.light,
        &format!("通过 {passed} 次    ·    未通过 {} 次", grades[5]),
    );
    c.emblem(
        &format!("{:.1}%", ratio * 100.),
        "通过率",
        c.accent,
        ratio,
        false,
    );
    c.surface(64, 422, 1472, 167, "feature");
    summary_row(
        c,
        427,
        [
            (
                "平均准确率",
                format!("{:.2}%", accuracy / total as f64 * 100.),
                MINT,
            ),
            ("最高连击", format!("{}×", grouped(combo.into())), INK),
            (
                "最高单曲 PP",
                highest.map_or_else(|| "—".into(), |v| format!("{v:.1}")),
                PINK,
            ),
            ("S 及以上", grades[0].to_string(), GOLD),
        ],
    );
    c.panel(64, 609, 1472, 203);
    c.label(100, 661, Icon::Hits, c.accent, "评级分布");
    let stats = [
        ("S / SS", grades[0], GOLD),
        ("A", grades[1], MINT),
        ("B", grades[2], BLUE),
        ("C", grades[3], LILAC),
        ("D", grades[4], PINK),
        ("F", grades[5], RED),
    ];
    distribution(c, &stats, 100, 686, 1400);
    Ok(())
}
