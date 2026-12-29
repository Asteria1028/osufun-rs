use super::*;
use crate::lyrics::{LyricLine, Sheet, Source};

pub(super) fn lyric_width_em(text: &str) -> f32 {
    text.chars()
        .map(|c| if c.is_ascii() { 0.56 } else { 1. })
        .sum()
}

impl Studio {
    pub(super) fn lyric_tools(&self, cx: &mut Context<Self>) -> Div {
        let on = self.library.settings.online_lyrics;
        let mode = self.library.settings.lyric_mode();
        let hint = if on {
            "关闭在线歌词并清除在线歌词缓存".to_owned()
        } else if mode == Source::Auto {
            "开启后向网易云、酷狗和 LRCLIB 查询当前歌曲的歌词".to_owned()
        } else {
            format!("开启后向{}查询当前歌曲的歌词", mode.label())
        };
        row()
            .gap(px(4.))
            .child(
                button("lyric-network")
                    .px(px(9.))
                    .h(px(30.))
                    .when(on, |b| b.bg(rgba(0x68efcb15)))
                    .child(icon(
                        if on { I::Globe } else { I::CloudOff },
                        14.,
                        if on { MINT } else { MUTED },
                    ))
                    .child(strong(
                        if on { "在线" } else { "联网" },
                        12.,
                        if on { MINT } else { MUTED },
                    ))
                    .tooltip(move |w, cx| Tooltip::new(hint.clone()).build(w, cx))
                    .on_click(cx.listener(|s, _, _, cx| s.enable_lyrics(cx)))
                    .test_support(),
            )
            .child(
                tool("lyric-file", I::FolderOpen, "载入本地 LRC 或 TXT 歌词")
                    .on_click(cx.listener(|s, _, _, cx| s.import_lyrics(cx)))
                    .test_support(),
            )
    }

    fn synchronized(
        &self,
        lines: &[(u64, LyricLine)],
        width: f32,
        height: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let m = &self.music;
        let current = Sheet::index(lines, m.lyric_time(cx));
        let middle = m
            .words
            .cursor
            .or(current)
            .unwrap_or_default()
            .min(lines.len() - 1);
        let bilingual = m.words.has_translation && self.library.settings.lyric_translation;
        let spacious = m.immersive && height >= 460.;
        let mut step = if spacious {
            (height * 0.135).clamp(84., 116.)
        } else if height < 410. {
            64.
        } else {
            78.
        };
        if bilingual {
            step += 22.;
        }
        // 让沉浸页围绕当前行显示奇数个完整行，避免视口边缘只露出半句译文。
        if m.immersive {
            let slots = ((height / step).floor() as usize).max(3);
            let slots = if slots.is_multiple_of(2) {
                slots - 1
            } else {
                slots
            };
            step = height / slots as f32;
        }
        let available = width - 68.;
        let translation_size = if spacious {
            (width / 36.).clamp(16., 22.).floor()
        } else if width < 480. || height < 410. {
            14.
        } else {
            16.
        };
        let radius = (height / step / 2.).ceil() as usize + 1;
        let count = lines.len();
        let mut body = div()
            .id("synced-lines")
            .relative()
            .w_full()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .on_scroll(cx.listener(move |s, e: &ScrollEvent, _, cx| {
                let delta = f32::from(e.delta.pixel_delta(px(20.)).y);
                if delta.abs() >= 1. {
                    let cursor = if delta < 0. {
                        (middle + 1).min(count - 1)
                    } else {
                        middle.saturating_sub(1)
                    };
                    s.music.words.cursor = Some(cursor);
                    cx.notify();
                    cx.stop_propagation();
                }
            }));
        for (i, (time, line)) in lines
            .iter()
            .enumerate()
            .take(middle + radius + 1)
            .skip(middle.saturating_sub(radius))
        {
            let time = *time;
            let focused = Some(i) == current;
            let distance = middle.abs_diff(i);
            let light = if focused {
                INK
            } else if distance <= 1 {
                0xc7bed0
            } else {
                0xafa5bb
            };
            let alpha = if focused || distance == 0 {
                1.
            } else if distance == 1 {
                0.78
            } else if distance == 2 {
                0.49
            } else {
                0.27
            };
            let desired: f32 = if focused {
                if spacious {
                    (width / 17.).clamp(28., 42.)
                } else if width < 480. {
                    21.
                } else {
                    25.
                }
            } else if spacious {
                (width / 28.).clamp(19., 26.)
            } else if width < 480. {
                16.
            } else {
                19.
            };
            // 原文和译文各自最多换行一次。整首歌保持相同的行距，缺译时也不会跳动。
            let translation = line.translation.as_deref().filter(|_| bilingual);
            let rows = if translation
                .is_some_and(|t| lyric_width_em(t) * translation_size > available * 0.9)
            {
                2
            } else {
                1
            };
            let reserved = if translation.is_some() {
                translation_size * 1.28 * rows as f32 + 2.
            } else {
                0.
            };
            // GPUI 会按精确字号缓存字形。逐帧插值字号会让同一句歌词留下大量
            // 不可复用的字形。用整数选定排版字号，滚动、明暗和强调条仍连续过渡。
            let size = desired
                .min((available * 1.85 / lyric_width_em(&line.original).max(1.)).max(14.))
                .min((step - 3. - reserved) / 2.56)
                .floor()
                .max(1.);
            let y = height / 2. - step / 2. + (i as f32 - middle as f32) * step;
            let mut tip = line.original.clone();
            let mut phrase = col().flex_1().min_w_0().gap(px(2.)).child(
                strong(line.original.clone(), size, light)
                    .line_height(px(size * 1.28))
                    .line_clamp(2)
                    .text_ellipsis()
                    .when(focused, |s| s.font_weight(FontWeight::BOLD))
                    .id(("lyric-original", i))
                    .test_support(),
            );
            if let Some(translation) = translation {
                tip.push('\n');
                tip.push_str(translation);
                phrase = phrase.child(
                    text(
                        translation.to_owned(),
                        translation_size,
                        if focused { 0xd6cfe0 } else { MUTED },
                    )
                    .line_height(px(translation_size * 1.28))
                    .line_clamp(rows)
                    .text_ellipsis()
                    .id(("lyric-translation", i))
                    .test_support(),
                );
            }
            // 只显示当前行在两个时间戳之间的进度，不推测逐字时间。
            let interval = lines
                .get(i + 1)
                .map_or_else(
                    || m.duration.map_or(time, |d| d.as_millis() as u64),
                    |(next, _)| *next,
                )
                .saturating_sub(time);
            let progress = (m.lyric_time(cx).saturating_sub(time) as f32 / interval.max(1) as f32)
                .clamp(0., 1.);
            let content = row()
                .id(("lyric-line", i))
                .size_full()
                .cursor_pointer()
                .gap(px(11.))
                .px(px(13.))
                .rounded(px(10.))
                .hover(|s| s.bg(rgba(0xffffff12)))
                .overflow_hidden()
                .child(motion::spring(
                    ("lyric-accent", i),
                    div().w(px(4.)).rounded_full().bg(rgb(PINK)).flex_shrink_0(),
                    if focused { 1. } else { 0. },
                    None,
                    |bar, v| bar.h(px(23. * v.clamp(0., 1.))),
                ))
                .child(phrase)
                .when(focused && m.immersive && interval > 0, |r| {
                    r.relative().child(
                        div()
                            .absolute()
                            .bottom_0()
                            .left(px(28.))
                            .right(px(22.))
                            .h(px(2.))
                            .rounded_full()
                            .bg(rgba(0xffffff0e))
                            .child(
                                div()
                                    .rounded_full()
                                    .h_full()
                                    .w(relative(progress))
                                    .bg(rgb(ACCENT).opacity(0.76)),
                            ),
                    )
                })
                .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                .on_click(cx.listener(move |s, _, w, cx| {
                    w.focus(&s.focus, cx);
                    s.music.jump_line(time);
                    s.remember_music(cx);
                    cx.notify();
                }))
                .test_support();
            let el = div()
                .absolute()
                .left(px(12.))
                .right(px(12.))
                .h(px(step - 2.))
                .child(motion::spring(
                    ("lyric-light", i),
                    div().size_full().child(content),
                    alpha,
                    None,
                    |d, v| d.opacity(v.clamp(0., 1.)),
                ));
            body = body.child(motion::spring(("lyric-y", i), el, y, None, |d, v| {
                d.top(px(v))
            }));
        }
        div().flex_1().min_h_0().flex().flex_col().child(body)
    }

    pub(super) fn lyric_view(&self, width: f32, height: f32, cx: &mut Context<Self>) -> Div {
        let words = &self.music.words;
        if !self.library.settings.online_lyrics
            || !self.music.ready
            || self.music.current.is_none()
            || words.local()
        {
            return self.lyric_content(width, height, cx);
        }
        let active = self.library.settings.lyric_mode();
        let mut sources = row().gap(px(3.)).rounded(px(11.)).bg(rgb(BG)).p(px(3.));
        for (i, mode) in Source::MODES.into_iter().enumerate() {
            let selected = active == mode;
            sources = sources.child(
                button(("lyric-source", i))
                    .h(px(28.))
                    .px(px(if width < 440. { 8. } else { 11. }))
                    .when(selected, |b| b.bg(rgb(SOFT)))
                    .child(strong(
                        mode.label(),
                        12.,
                        if selected { ACCENT } else { MUTED },
                    ))
                    .tooltip(move |w, cx| {
                        Tooltip::new(if mode == Source::Auto {
                            "依次尝试网易云、酷狗和 LRCLIB，优先匹配同步歌词".to_owned()
                        } else {
                            format!("仅从{}查找歌词", mode.label())
                        })
                        .build(w, cx)
                    })
                    .on_click(cx.listener(move |s, _, w, cx| {
                        w.focus(&s.focus, cx);
                        s.lyric_source(mode, cx);
                    }))
                    .test_support(),
            );
        }
        let header = row()
            .h(px(48.))
            .px(px(16.))
            .flex_shrink_0()
            .child(sources)
            .child(space())
            .child(
                button("lyric-search")
                    .px(px(9.))
                    .gap(px(5.))
                    .child(icon(
                        if words.searching { I::X } else { I::Search },
                        15.,
                        INK,
                    ))
                    .child(strong(
                        if words.searching {
                            "返回"
                        } else {
                            "找歌词"
                        },
                        12.,
                        INK,
                    ))
                    .on_click(cx.listener(|s, _, w, cx| s.toggle_lyric_search(w, cx)))
                    .test_support(),
            );
        let content = if words.searching || !words.candidates.is_empty() {
            self.lyric_choices(cx)
        } else {
            self.lyric_content(width, height - 48., cx)
        };
        col().flex_1().min_h_0().child(header).child(content)
    }

    fn lyric_choices(&self, cx: &mut Context<Self>) -> Div {
        let words = &self.music.words;
        let mut body = col().flex_1().min_h_0().pb(px(10.));
        if words.searching {
            body = body.child(
                row()
                    .px(px(16.))
                    .gap(px(8.))
                    .h(px(48.))
                    .flex_shrink_0()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&self.music.lyric_query).cleanable(true)),
                    )
                    .child(
                        action("submit-lyric-search", I::Search, "搜索", true)
                            .on_click(cx.listener(|s, _, w, cx| {
                                let query = s.music.lyric_query.read(cx).value().to_string();
                                w.focus(&s.focus, cx);
                                s.search_lyrics(query, cx);
                            }))
                            .test_support(),
                    ),
            );
        }
        if words.loading {
            return body.child(loading("正在查找歌词…").flex_1());
        }
        if words.candidates.is_empty() {
            let (title, hint) = match &words.error {
                Some(e) => ("请换个关键词或来源", e.as_str()),
                None => (
                    "搜索其他版本",
                    "尝试输入歌曲原名，或去掉谱面标题中的剪辑说明。",
                ),
            };
            return body.child(empty(I::Search, title, hint).flex_1());
        }
        let hint = if words.searching {
            "选择与当前录音一致的版本"
        } else {
            "未能自动匹配，请选择版本或点击「找歌词」"
        };
        body = body.child(
            text(
                words.error.as_deref().unwrap_or(hint).to_owned(),
                12.,
                if words.error.is_some() { GOLD } else { MUTED },
            )
            .px(px(21.))
            .py(px(8.))
            .flex_shrink_0(),
        );
        let results = uniform_list(
            "lyric-results",
            words.candidates.len(),
            cx.processor(|s, range: Range<usize>, _, cx| {
                let duration = s
                    .music
                    .duration
                    .map_or(0, |d| d.as_secs_f64().round() as u64);
                range
                    .filter_map(|i| {
                        let c = s.music.words.candidates.get(i)?;
                        let can_sync = c.can_sync(duration);
                        let time = if c.seconds == 0 {
                            "–:––".to_owned()
                        } else {
                            timer(c.seconds as u32)
                        };
                        Some(
                            div().h(px(60.)).px(px(11.)).child(
                                button(("lyric-choice", i))
                                    .w_full()
                                    .h(px(58.))
                                    .px(px(11.))
                                    .gap(px(10.))
                                    .child(
                                        col()
                                            .flex_1()
                                            .min_w_0()
                                            .gap(px(2.))
                                            .child(strong(c.title.clone(), 14., INK).truncate())
                                            .child(text(c.artist.clone(), 12., MUTED).truncate()),
                                    )
                                    .child(
                                        col()
                                            .items_end()
                                            .gap(px(2.))
                                            .child(strong(c.source.label(), 12., MINT))
                                            .child(text(
                                                if can_sync {
                                                    time
                                                } else {
                                                    format!("{time} · 纯文本")
                                                },
                                                12.,
                                                if can_sync { MUTED } else { GOLD },
                                            )),
                                    )
                                    .on_click(cx.listener(move |s, _, w, cx| {
                                        w.focus(&s.focus, cx);
                                        s.choose_lyric(i, cx);
                                    }))
                                    .test_support(),
                            ),
                        )
                    })
                    .collect()
            }),
        )
        .track_scroll(&words.results)
        .size_full();
        body.child(self.scroll_frame("lyric-result-scroll", &words.results, results))
    }

    pub(super) fn lyric_content(&self, width: f32, height: f32, cx: &mut Context<Self>) -> Div {
        let words = &self.music.words;
        let online = self.library.settings.online_lyrics;
        let enabled = self.music.current.is_some() && self.music.ready;
        let source = words.source.map_or("本地歌词", Source::label);
        let show_translation = self.library.settings.lyric_translation;
        let toolbar = row()
            .px(px(17.))
            .h(px(48.))
            .gap(px(5.))
            .flex_shrink_0()
            .child(text(source, 12., MUTED))
            .when(
                self.lyric_prefs().is_some_and(|p| p.binding.is_some()) || words.local(),
                |r| {
                    r.child(
                        tool("clear-local-lyrics", I::X, "取消这首歌的歌词关联并重置校时")
                            .on_click(cx.listener(|s, _, _, cx| s.rematch_lyrics(cx)))
                            .test_support(),
                    )
                },
            )
            .when(words.has_translation, |r| {
                r.child(
                    button("toggle-lyric-translation")
                        .size(px(28.))
                        .when(show_translation, |b| b.bg(rgb(SOFT)))
                        .child(strong(
                            "译",
                            13.,
                            if show_translation { ACCENT } else { MUTED },
                        ))
                        .tooltip(move |w, cx| {
                            Tooltip::new(if show_translation {
                                "隐藏译文"
                            } else {
                                "显示译文"
                            })
                            .build(w, cx)
                        })
                        .on_click(cx.listener(|s, _, _, cx| s.toggle_lyric_translation(cx)))
                        .test_support(),
                )
            })
            .when(
                words.local()
                    && !words.has_translation
                    && matches!(words.sheet.as_deref(), Some(Sheet::Synced(_))),
                |r| {
                    r.child(
                        button("lyric-translation-file")
                            .w(px(34.))
                            .h(px(28.))
                            .child(strong("+译", 12., MINT))
                            .tooltip(|w, cx| {
                                Tooltip::new("载入同一版本的本地 LRC 译文").build(w, cx)
                            })
                            .on_click(cx.listener(|s, _, _, cx| s.import_translation(cx)))
                            .test_support(),
                    )
                },
            )
            .child(space());
        if !enabled {
            return col().flex_1().child(
                empty(
                    I::MicVocal,
                    "选择歌曲后查看歌词",
                    "点击左侧封面开始播放，或在曲库中选歌。",
                )
                .flex_1(),
            );
        }
        if words.loading {
            return col().flex_1().child(loading("正在匹配歌词…"));
        }
        match words.sheet.as_deref() {
            Some(Sheet::Synced(lines)) if !lines.is_empty() => {
                let adjust = |id, icon, tip, delta: i64, cx: &mut Context<Studio>| {
                    tool(id, icon, tip)
                        .size(px(28.))
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.adjust_lyrics(Some(delta), cx);
                        }))
                        .test_support()
                };
                return col()
                    .flex_1()
                    .min_h_0()
                    .child(self.synchronized(lines, width, height - 48., cx))
                    .child(
                        toolbar
                            .when(words.cursor.is_some(), |r| {
                                r.child(
                                    button("follow-lyrics")
                                        .px(px(8.))
                                        .child(strong("跟随", 12., ACCENT))
                                        .on_click(cx.listener(|s, _, _, cx| {
                                            s.music.words.cursor = None;
                                            cx.notify()
                                        }))
                                        .test_support(),
                                )
                            })
                            .child(adjust("lyric-later", I::Minus, "歌词延后 0.5 秒", -500, cx))
                            .child(
                                button("lyric-reset")
                                    .px(px(6.))
                                    .child(text(
                                        format!("{:+.1} s", words.offset as f32 / 1000.),
                                        12.,
                                        INK,
                                    ))
                                    .tooltip(|w, cx| Tooltip::new("重置时间偏移").build(w, cx))
                                    .on_click(cx.listener(|s, _, _, cx| s.adjust_lyrics(None, cx)))
                                    .test_support(),
                            )
                            .child(adjust("lyric-earlier", I::Plus, "歌词提前 0.5 秒", 500, cx)),
                    );
            }
            Some(Sheet::Plain(_)) => {
                let state = words.scroll.as_ref().expect("plain lyrics scroll state");
                let sheet = words.sheet.clone();
                let content = list(state.clone(), move |i, _, _| {
                    let Some(Sheet::Plain(lines)) = sheet.as_deref() else {
                        return div().into_any_element();
                    };
                    let line = &lines[i];
                    col()
                        .px(px(26.))
                        .py(px(8.))
                        .gap(px(3.))
                        .child(strong(line.original.clone(), 18., INK))
                        .when_some(
                            line.translation.as_ref().filter(|_| show_translation),
                            |d, t| {
                                d.child(
                                    text(t.clone(), 15., MUTED)
                                        .id(("lyric-translation", i))
                                        .test_support(),
                                )
                            },
                        )
                        .into_any_element()
                })
                .size_full();
                return col()
                    .flex_1()
                    .min_h_0()
                    .child(self.scroll_frame("plain-lyrics", state, content))
                    .child(toolbar.child(text(
                        if words.different_length {
                            "时长不符 · 仅显示文本"
                        } else {
                            "纯文本"
                        },
                        12.,
                        MUTED,
                    )));
            }
            _ => {}
        }
        let mode = self.library.settings.lyric_mode();
        let notice = if mode == Source::Auto {
            "开启后，显示歌词时会向网易云、酷狗和 LRCLIB 发送曲名、歌手、时长或搜索词。".to_owned()
        } else {
            format!(
                "显示歌词时向{}发送当前曲名、歌手、时长或搜索词。",
                mode.label()
            )
        };
        let (title, hint) = if let Some(error) = &words.error {
            ("暂时无法获取歌词", error.as_str())
        } else if !online {
            ("在线歌词已关闭", notice.as_str())
        } else if matches!(words.sheet.as_deref(), Some(Sheet::Instrumental)) {
            (
                "纯音乐",
                "该版本被标记为纯音乐。可以通过「找歌词」选择其他版本。",
            )
        } else {
            (
                "未找到对应版本的歌词",
                if mode == Source::Auto {
                    "点击「找歌词」试试原文曲名，也可以载入本地歌词。"
                } else {
                    "切换到「自动」尝试其他来源，或点击「找歌词」手动选版。"
                },
            )
        };
        let mut controls = row().gap(px(10.)).mt(px(12.));
        if self.lyric_prefs().is_some_and(|p| p.binding.is_some()) && words.error.is_some() {
            controls = controls.child(
                action("forget-missing-lyrics", I::X, "取消关联", false)
                    .on_click(cx.listener(|s, _, _, cx| s.rematch_lyrics(cx)))
                    .test_support(),
            );
        } else if !online {
            controls = controls.child(
                action("allow-lyrics", I::Globe, "开启在线歌词", true)
                    .on_click(cx.listener(|s, _, _, cx| s.enable_lyrics(cx)))
                    .test_support(),
            );
        } else if words.sheet.is_none() {
            controls = controls.child(
                action("retry-lyrics", I::RefreshCw, "重新匹配", false)
                    .on_click(cx.listener(|s, _, _, cx| s.rematch_lyrics(cx))),
            );
        }
        col().flex_1().child(
            empty(I::AudioLines, title, hint)
                .flex_1()
                .when(words.source.is_some(), |d| {
                    d.child(text(source, 12., MUTED))
                })
                .child(
                    controls.child(
                        action("local-lyrics", I::FileMusic, "载入歌词", false)
                            .on_click(cx.listener(|s, _, _, cx| s.import_lyrics(cx))),
                    ),
                ),
        )
    }
}
