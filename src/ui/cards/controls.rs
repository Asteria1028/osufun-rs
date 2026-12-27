//! 卡片侧栏只描述可选项。源数据、隐私保护和导出权限留在编辑器状态里。
use super::*;

fn choice(id: impl Into<ElementId>, selected: bool) -> Stateful<Div> {
    button(id)
        .relative()
        .h(px(32.))
        .flex_1()
        .min_w_0()
        .gap(px(5.))
        .text_size(px(12.5))
        .rounded(px(8.))
        .bg(rgb(CARD))
        .text_color(rgb(if selected { ACCENT } else { MUTED }))
        .child(motion::selection(selected, SOFT))
}

fn group(label: &'static str) -> Div {
    col()
        .gap(px(6.))
        .flex_shrink_0()
        .child(strong(label, 13., INK))
}

fn templates(c: &Editor, cx: &mut Context<Studio>) -> Div {
    let opts = &c.options;
    let mut group = group("模板");
    for (i, pair) in Template::ALL.chunks(2).enumerate() {
        let mut line = row().gap(px(6.));
        for (j, &t) in pair.iter().enumerate() {
            let why = c.unavailable(t);
            let glyph = match t {
                Template::Simple => I::Image,
                Template::Detailed => I::LayoutGrid,
                Template::Fc => I::Crosshair,
                Template::Best => I::Trophy,
                Template::Compare => I::Layers,
                Template::Daily => I::ChartColumn,
            };
            let label = match t {
                Template::Simple => "单局速览",
                Template::Detailed => "单局详情",
                _ => t.label(),
            };
            line = line.child(
                choice(("card-template", i * 2 + j), opts.template == t)
                    .h(px(35.))
                    .child(Icon::new(glyph).size(px(15.)))
                    .child(label)
                    .when_some(why, |b, hint| {
                        b.opacity(0.56)
                            .tooltip(move |w, cx| Tooltip::new(hint).build(w, cx))
                    })
                    .on_click(cx.listener(move |s, _, _, cx| s.edit_card(|o| o.template = t, cx)))
                    .test_support(),
            );
        }
        group = group.child(line);
    }
    if opts.template == Template::Compare
        && let Some(p) = c.other()
    {
        group = group.child(
            row()
                .id("choose-comparison")
                .rounded(px(9.))
                .gap(px(6.))
                .px(px(10.))
                .py(px(7.))
                .bg(rgb(BG))
                .hover(|s| s.bg(rgb(HOVER)))
                .cursor_pointer()
                .child(
                    col()
                        .flex_1()
                        .min_w_0()
                        .gap(px(2.))
                        .child(strong(p.beatmapset.title.clone(), 13., INK).truncate())
                        .child(
                            text(
                                format!("{}   {:.2}%", p.time(), p.accuracy * 100.),
                                11.5,
                                MUTED,
                            )
                            .truncate(),
                        ),
                )
                .child(strong("换一局", 12., ACCENT))
                .child(icon(I::ChevronRight, 14., ACCENT))
                .on_click(cx.listener(|s, _, _, cx| s.card_view(CardView::Compare, cx)))
                .test_support(),
        )
    } else if opts.template == Template::Daily {
        group = group.child(text(format!("已载入当日 {} 局", c.day_count()), 12., MINT));
    }
    group
}

fn privacy(c: &Editor, cx: &mut Context<Studio>) -> Div {
    let anon = c.options.anonymous;
    let avatar = anon || c.options.no_avatar;
    row()
        .gap(px(6.))
        .flex_shrink_0()
        .child(
            choice("card-anon", anon)
                .child(Icon::new(if anon { I::SquareCheck } else { I::Square }).size(px(15.)))
                .child("匿名展示")
                .tooltip(|w, cx| Tooltip::new("隐藏玩家名和头像").build(w, cx))
                .on_click(
                    cx.listener(|s, _, _, cx| s.edit_card(|o| o.anonymous = !o.anonymous, cx)),
                )
                .test_support(),
        )
        .child(
            choice("card-avatar", avatar)
                .child(Icon::new(if avatar { I::SquareCheck } else { I::Square }).size(px(15.)))
                .child("隐藏头像")
                .when(anon, |b| {
                    b.opacity(0.55)
                        .tooltip(|w, cx| Tooltip::new("匿名时会一并隐藏头像").build(w, cx))
                })
                .when(!anon, |b| {
                    b.on_click(
                        cx.listener(|s, _, _, cx| s.edit_card(|o| o.no_avatar = !o.no_avatar, cx)),
                    )
                })
                .test_support(),
        )
}

fn palette(c: &Editor, cx: &mut Context<Studio>) -> Div {
    let mut colors = row().gap(px(6.));
    for (i, palette) in Palette::ALL.into_iter().enumerate() {
        let (start, end) = match palette {
            Palette::Auto => (0xf2ae7b, 0x6bb1ff),
            Palette::Rose => (0xffd1bc, 0xff89aa),
            Palette::Aqua => (0xbcfaff, 0x62dcff),
            Palette::Violet => (0xedd2ff, 0xbb9aff),
        };
        let selected = palette == c.options.palette;
        colors = colors.child(
            choice(("card-color", i), selected)
                .h(px(33.))
                .child(
                    row()
                        .size(px(20.))
                        .rounded_full()
                        .justify_center()
                        .bg(linear_gradient(
                            125.,
                            linear_color_stop(rgb(start), 0.),
                            linear_color_stop(rgb(end), 1.),
                        ))
                        .when(selected, |r| r.child(icon(I::Check, 14., 0x161825))),
                )
                .tooltip(move |w, cx| Tooltip::new(palette.label()).build(w, cx))
                .on_click(cx.listener(move |s, _, _, cx| s.edit_card(|o| o.palette = palette, cx)))
                .test_support(),
        );
    }
    col()
        .flex_shrink_0()
        .gap(px(6.))
        .child(
            row()
                .child(strong("配色", 13., INK))
                .child(space())
                .child(text(c.options.palette.label(), 12., MUTED)),
        )
        .child(colors)
}

fn background(c: &Editor, cx: &mut Context<Studio>) -> Div {
    let photo = matches!(c.options.backdrop, Backdrop::Photo(_));
    let map = c.options.backdrop == Backdrop::Map;
    let missing = c.output.as_ref().is_some_and(|out| !out.used_photo);
    group("背景")
        .child(
            row()
                .gap(px(6.))
                .child(choice("card-map", map).child("谱面").on_click(
                    cx.listener(|s, _, _, cx| s.edit_card(|o| o.backdrop = Backdrop::Map, cx)),
                ))
                .child(
                    choice("card-gradient", c.options.backdrop == Backdrop::Gradient)
                        .child("暮景")
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.edit_card(|o| o.backdrop = Backdrop::Gradient, cx)
                        })),
                )
                .child(
                    choice("card-photo", photo)
                        .child(if photo {
                            "更换图片"
                        } else {
                            "自选图片"
                        })
                        .on_click(cx.listener(|s, _, _, cx| s.card_photo(cx))),
                ),
        )
        .when(missing && photo, |g| {
            g.child(text("无法读取图片，已使用暮景", 12., GOLD))
        })
        .when(missing && map, |g| {
            g.child(text("无谱面背景，已使用暮景", 12., MUTED))
        })
}

pub(super) fn options(c: &Editor, cx: &mut Context<Studio>) -> Div {
    let layout = Layout::ALL
        .into_iter()
        .enumerate()
        .fold(row().gap(px(6.)), |r, (i, v)| {
            r.child(
                choice(("card-layout", i), v == c.options.layout)
                    .child(v.label())
                    .on_click(cx.listener(move |s, _, _, cx| s.edit_card(|o| o.layout = v, cx))),
            )
        });
    col()
        .pr(px(14.))
        .gap(px(13.))
        .flex_shrink_0()
        .child(templates(c, cx))
        .child(privacy(c, cx))
        .child(rule())
        .child(palette(c, cx))
        .child(background(c, cx))
        .child(group("图文布局").child(layout))
}
