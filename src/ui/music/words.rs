use super::*;
use crate::lyrics::Sheet;

impl Studio {
    pub(super) fn lyric_tools(&self, cx: &mut Context<Self>) -> Div {
        let on = self.library.settings.online_lyrics;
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
                    .child(strong("LRCLIB", 12., if on { MINT } else { MUTED }))
                    .tooltip(move |w, cx| {
                        Tooltip::new(if on {
                            "关闭在线歌词并清除在线歌词缓存"
                        } else {
                            "开启后将当前歌名、歌手和时长发给 LRCLIB"
                        })
                        .build(w, cx)
                    })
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
        lines: &[(u64, String)],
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
        let step = if height < 410. { 64. } else { 78. };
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
                if width < 480. { 21. } else { 25. }
            } else if width < 480. {
                16.
            } else {
                19.
            };
            // Reserve space for a translated line and shrink long bilingual
            // phrases before they would run into the next timestamp.
            let ems = line
                .chars()
                .map(|c| if c.is_ascii() { 0.56 } else { 1. })
                .sum::<f32>();
            let size = desired
                .min(((width - 68.) * 1.85 / ems.max(1.)).max(14.))
                .min((step - 3.) / 2.56);
            let y = height / 2. - step / 2. + (i as f32 - middle as f32) * step;
            let tip = line.clone();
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
                .child(motion::spring(
                    ("lyric-size", i),
                    strong(line.clone(), size, light)
                        .flex_1()
                        .min_w_0()
                        .when(focused, |s| s.font_weight(FontWeight::BOLD)),
                    size,
                    None,
                    |s, v| s.text_size(px(v)).line_height(px(v * 1.28)),
                ))
                .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                .on_click(cx.listener(move |s, _, w, cx| {
                    w.focus(&s.focus, cx);
                    s.music.jump_line(time);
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
        let online = self.library.settings.online_lyrics;
        let enabled = self.music.current.is_some() && self.music.ready;
        let source = if words.local {
            "本地歌词"
        } else {
            "LRCLIB"
        };
        let toolbar = row()
            .px(px(17.))
            .h(px(48.))
            .gap(px(5.))
            .flex_shrink_0()
            .child(text(source, 12., MUTED))
            .when(words.local, |r| {
                r.child(
                    tool("clear-local-lyrics", I::X, "移除本次载入的歌词")
                        .on_click(cx.listener(|s, _, _, cx| s.rematch_lyrics(cx))),
                )
            })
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
                            s.music.words.offset =
                                (s.music.words.offset + delta).clamp(-30000, 30000);
                            s.music.words.cursor = None;
                            cx.notify();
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
                                    .on_click(cx.listener(|s, _, _, cx| {
                                        s.music.words.offset = 0;
                                        cx.notify()
                                    }))
                                    .test_support(),
                            )
                            .child(adjust("lyric-earlier", I::Plus, "歌词提前 0.5 秒", 500, cx)),
                    );
            }
            Some(Sheet::Plain(_)) => {
                let state = words.scroll.as_ref().expect("plain lyrics scroll state");
                let sheet = words.sheet.clone();
                let content = list(state.clone(), move |i, _, _| {
                    let line = match sheet.as_deref() {
                        Some(Sheet::Plain(lines)) => lines.get(i).cloned().unwrap_or_default(),
                        _ => String::new(),
                    };
                    strong(line, 18., INK)
                        .px(px(26.))
                        .py(px(8.))
                        .into_any_element()
                })
                .size_full();
                return col()
                    .flex_1()
                    .min_h_0()
                    .child(self.scroll_frame("plain-lyrics", state, content))
                    .child(toolbar.child(text("纯文本", 12., MUTED)));
            }
            _ => {}
        }
        let (title, hint) = if let Some(error) = &words.error {
            ("暂时无法获取歌词", error.as_str())
        } else if !online {
            (
                "在线歌词已关闭",
                "开启后，仅在歌词页将当前曲名、歌手和时长发给 LRCLIB。",
            )
        } else if matches!(words.sheet.as_deref(), Some(Sheet::Instrumental)) {
            ("纯音乐", "LRCLIB 将这首歌标记为纯音乐。")
        } else {
            (
                "未找到对应版本的歌词",
                "剪辑版或混音可能与原曲时长不同。可以载入本地歌词。",
            )
        };
        let mut controls = row().gap(px(10.)).mt(px(12.));
        if !online {
            controls = controls.child(
                action("allow-lyrics", I::Globe, "开启在线歌词", true)
                    .on_click(cx.listener(|s, _, _, cx| s.enable_lyrics(cx)))
                    .test_support(),
            );
        } else if words.error.is_some() || matches!(words.sheet.as_deref(), Some(Sheet::Missing)) {
            controls = controls.child(
                action("retry-lyrics", I::RefreshCw, "重新匹配", false)
                    .on_click(cx.listener(|s, _, _, cx| s.rematch_lyrics(cx))),
            );
        }
        col().flex_1().child(
            empty(I::AudioLines, title, hint).flex_1().child(
                controls.child(
                    action("local-lyrics", I::FileMusic, "载入歌词", false)
                        .on_click(cx.listener(|s, _, _, cx| s.import_lyrics(cx))),
                ),
            ),
        )
    }
}
