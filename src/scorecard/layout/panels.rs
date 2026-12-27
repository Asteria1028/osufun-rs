use super::*;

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

fn score_row(c: &mut Canvas, card: &Card<'_>) {
    let p = card.play;
    let metrics = [
        (
            "表现分  PP",
            score_pp(p, card.analysis.map(|a| a.pp)),
            c.accent,
        ),
        ("准确率", acc(p), MINT),
        (combo_label(card), combo(card), INK),
        ("总分", grouped(p.total_score), INK),
    ];
    row(c, 486, &metrics);
}

fn row(c: &mut Canvas, y: u32, metrics: &[(&str, String, &str); 4]) {
    for (i, (name, value, color)) in metrics.iter().enumerate() {
        let x = 108 + i as u32 * 360;
        if i > 0 {
            c.rule(x - 36, y - 14, 0, 76);
        }
        c.text((x, y), 300, 23, MUTED, name);
        c.text((x, y + 65), 294, 54, color, value);
    }
}

pub(super) fn simple(c: &mut Canvas, card: &Card<'_>) {
    let p = card.play;
    let (rank, grade_color) = grade(p);
    c.text((120, 525), 480, 30, MUTED, "表现分  PP");
    c.text(
        (112, 674),
        535,
        128,
        c.accent,
        &score_pp(p, card.analysis.map(|a| a.pp)),
    );
    let subtitle = if card.template == Template::Best {
        format!("评级  {rank}    ·    BP 100")
    } else {
        format!(
            "{}    ·    {} Miss",
            if p.passed { "已通过" } else { "未通过" },
            misses(p)
        )
    };
    c.text((121, 741), 470, 29, grade_color, &subtitle);
    c.rule(668, 486, 0, 270);
    for (i, (label, value, color)) in [
        ("准确率", acc(p), MINT),
        (combo_label(card), combo(card), INK),
        ("总分", grouped(p.total_score), INK),
    ]
    .iter()
    .enumerate()
    {
        let y = 554 + 92 * i as u32;
        c.text((740, y - 6), 230, 28, MUTED, label);
        c.right((1465, y), 510, 51, color, value);
        if i < 2 {
            c.rule(740, y + 28, 725, 0);
        }
    }
}

pub(super) fn detailed(c: &mut Canvas, card: &Card<'_>) {
    score_row(c, card);
    c.rule(106, 586, 1388, 0);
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
    distribution(c, stats, 645);
    let b = &p.beatmap;
    let [cs, ar, od, hp] = card
        .analysis
        .map_or([b.cs, b.ar, b.accuracy, b.drain], |a| a.stats);
    let rate = card.analysis.map_or(1., |v| v.rate);
    let sec = (b.total_length as f64 / rate) as u32;
    let number = |v: f64| {
        if v.is_finite() && (0.0..100_000.).contains(&v) {
            format!("{v:.1}")
        } else {
            "—".into()
        }
    };
    let values = [
        (
            "BPM",
            if b.bpm > 0. {
                number(b.bpm * rate)
            } else {
                "—".into()
            },
        ),
        (
            "时长",
            if sec > 0 && rate.is_finite() && rate > 0. {
                format!("{}:{:02}", sec / 60, sec % 60)
            } else {
                "—".into()
            },
        ),
        ("CS", number(cs)),
        ("AR", number(ar)),
        ("OD", number(od)),
        ("HP", number(hp)),
    ];
    for (i, (name, value)) in values.iter().enumerate() {
        let x = 108 + i as u32 * 236;
        c.text((x, 765), 70, 22, MUTED, name);
        c.text((x + 72, 765), 135, 30, INK, value);
    }
}

fn distribution(c: &mut Canvas, stats: &[(&str, u64, &str)], y: u32) {
    let total = stats.iter().map(|s| s.1).sum::<u64>().max(1);
    let col = 1422 / stats.len() as u32;
    for (i, (name, count, color)) in stats.iter().enumerate() {
        let x = 108 + i as u32 * col;
        c.text((x, y), 81, 25, color, name);
        c.right((x + col - 40, y), col - 124, 36, INK, &grouped(*count));
        c.bar(
            (x, y + 25),
            col - 40,
            11,
            *count as f64 / total as f64,
            color,
        );
    }
}

pub(super) fn fc(c: &mut Canvas, card: &Card<'_>) -> Result<()> {
    let p = card.play;
    let a = card
        .analysis
        .filter(|a| a.fc.is_finite() && a.fc > 0. && a.pp.is_finite() && a.pp >= 0.)
        .context("需要先完成这局的满连预估")?;
    let gain = a.fc - a.pp;
    for (i, (name, value, color)) in [
        ("本局估算 PP", format!("{:.1}", a.pp), INK),
        ("满连预估 PP", format!("{:.1}", a.fc), MINT),
        (
            "单曲预估变化",
            format!("{gain:+.1}"),
            if gain >= 0. { MINT } else { RED },
        ),
    ]
    .iter()
    .enumerate()
    {
        let x = 110 + i as u32 * 490;
        c.text((x, 495), 385, 26, MUTED, name);
        c.text((x, 583), 385, 75, color, value);
    }
    c.bar((108, 616), 1384, 17, a.pp / a.fc, "url(#tone)");
    let metrics = [
        ("准确率", acc(p), INK),
        (combo_label(card), combo(card), INK),
        ("MISS", misses(p).to_string(), RED),
        (
            "SS 预估 PP",
            if a.perfect > 0. && a.perfect.is_finite() {
                format!("{:.1}", a.perfect)
            } else {
                "—".into()
            },
            GOLD,
        ),
    ];
    row(c, 699, &metrics);
    Ok(())
}

pub(super) fn compare(c: &mut Canvas, card: &Card<'_>) -> Result<()> {
    let other = card.compare.context("请先选择对比成绩")?;
    ensure!(
        other.ruleset_id == card.play.ruleset_id
            && (0.0..=1.).contains(&card.play.accuracy)
            && (0.0..=1.).contains(&other.accuracy),
        "需要同模式且有准确率记录的两局成绩"
    );
    for (i, (label, p, accent)) in [("当前成绩", card.play, PINK), ("对比成绩", other, BLUE)]
        .iter()
        .enumerate()
    {
        let x = 64 + i as u32 * 752;
        c.panel(x, 156, 720, 654);
        let left = x + 42;
        let right = x + 678;
        c.pill((left, 193), 152, accent, label);
        c.right((right, 224), 414, 23, MUTED, &p.time());
        c.text((left, 309), 633, 45, INK, title(p));
        c.text((left, 359), 632, 26, MUTED, &p.beatmap.version);
        let (grade, color) = grade(p);
        c.pill((left, 390), 100, color, grade);
        c.text((left + 123, 421), 511, 25, accent, &mods(p));
        let estimated = if i == 0 {
            card.analysis.map(|a| a.pp)
        } else {
            None
        };
        let metrics = [
            ("表现分  PP", score_pp(p, estimated)),
            ("准确率", acc(p)),
            ("最高连击", format!("{}×", p.max_combo)),
            ("总分", grouped(p.total_score)),
            ("MISS", misses(p).to_string()),
        ];
        for (n, (name, value)) in metrics.iter().enumerate() {
            let y = 516 + 63 * n as u32;
            if n == 0 {
                c.rule(left, 463, 635, 0)
            }
            c.text((left, y), 197, 24, MUTED, name);
            c.right(
                (right, y),
                428,
                39,
                if n == 0 { accent } else { INK },
                value,
            );
        }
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
    c.text((76, 193), 920, 30, BLUE, &stamp);
    c.text((68, 304), 1030, 93, INK, &format!("{total} 次游玩"));
    c.text(
        (76, 378),
        980,
        32,
        MUTED,
        &format!("通过 {passed} 次    ·    未通过 {} 次", grades[5]),
    );
    c.ring(&format!("{:.1}%", ratio * 100.), "通过率", BLUE, ratio);
    c.panel(64, 430, 1472, 380);
    let metrics = [
        (
            "平均准确率",
            format!("{:.2}%", accuracy / total as f64 * 100.),
            MINT,
        ),
        ("最高连击", format!("{combo}×"), INK),
        (
            "最高单曲 PP",
            highest.map_or_else(|| "—".into(), |v| format!("{v:.1}")),
            PINK,
        ),
        ("S 及以上", grades[0].to_string(), GOLD),
    ];
    row(c, 500, &metrics);
    c.rule(106, 606, 1388, 0);
    let stats = [
        ("S / SS", grades[0], GOLD),
        ("A", grades[1], MINT),
        ("B", grades[2], BLUE),
        ("C", grades[3], LILAC),
        ("D", grades[4], PINK),
        ("F", grades[5], RED),
    ];
    distribution(c, &stats, 702);
    Ok(())
}
