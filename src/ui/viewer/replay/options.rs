//! 右侧面板复用原有统计栏宽度，切换时不改变画布和时间轴尺寸。
use super::*;
use crate::preferences::{ReplayOptions, ReplaySkin};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Copy)]
enum Switch {
    SkinHud,
    Sounds,
    Story,
    Video,
}

impl Playback {
    fn update_options(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut ReplayOptions)) {
        let Some(track) = self.player.replay.as_mut() else {
            return;
        };
        let had_video = track.options.video_visible();
        let was_active = track.options.storyboard;
        change(&mut track.options);
        track.sync_effects();
        if had_video
            && !track.options.video_visible()
            && let Some(video) = &track.video
        {
            video.release(cx);
        }
        let options = track.options.clone();
        if was_active != options.storyboard {
            self.refresh_storyboard(cx);
        }
        let _ = self.owner.update(cx, |owner, cx| {
            owner.library.settings.replay = options;
            owner.save(cx);
        });
        cx.notify();
    }

    // 视频和音效有自己的播放状态。只重新读取贴图，避免开关故事板时重启回放。
    fn refresh_storyboard(&mut self, cx: &mut Context<Self>) {
        if let Some(cancel) = self.story_loading.take() {
            cancel.store(true, Ordering::Release);
        }
        let Some(track) = self.player.replay.as_mut() else {
            return;
        };
        let Some(story) = track.storyboard.as_ref().filter(|s| s.has_sprites()) else {
            return;
        };
        let unloaded = story.without_images();
        if !track.options.storyboard {
            story.release(cx);
            track.storyboard = Some(Arc::new(unloaded));
            return;
        }
        track.story_warning = None;
        let source = self.player.media.archive.clone();
        let skin = track.skin.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        self.story_loading = Some(cancel.clone());
        cx.spawn(async move |view, cx| {
            let flag = cancel.clone();
            let loaded = cx
                .background_executor()
                .spawn(async move {
                    if flag.load(Ordering::Acquire) {
                        anyhow::bail!("已取消");
                    }
                    unloaded.load_images(&mut source.open()?, skin.as_deref(), &flag)
                })
                .await;
            let _ = view.update(cx, |s, cx| {
                // 即使旧任务恰好已解码完毕，也不能覆盖随后的开关操作。
                if cancel.load(Ordering::Acquire) {
                    return;
                }
                s.story_loading = None;
                let Some(track) = s.player.replay.as_mut() else {
                    return;
                };
                match loaded {
                    Ok(story) => {
                        track.story_warning = story.warning();
                        track.storyboard = Some(Arc::new(story));
                    }
                    Err(_) => {
                        track.story_warning = Some("无法读取故事板贴图，请检查谱面文件".into())
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn options_panel(
        &self,
        track: &ReplayTrack,
        pane: f32,
        short: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let skin_name = track
            .skin
            .as_ref()
            .map_or_else(|| "默认皮肤".to_owned(), |skin| skin.name.clone());
        // 皮肤占用统计需要锁定贴图缓存，只在真正展示提示时查询。
        let skin = track.skin.as_ref().map(Arc::downgrade);
        let presets = [
            ("replay-native", "默认皮肤", I::Palette, ReplaySkin::Native),
            (
                "replay-lazer",
                "跟随 osu!lazer",
                I::Settings,
                ReplaySkin::Lazer,
            ),
        ]
        .into_iter()
        .map(|(id, label, i, source)| {
            let owner = self.owner.clone();
            let selected = track.options.skin == source;
            button(id)
                .w_full()
                .px(px(12.))
                .h(px(if short { 31. } else { 35. }))
                .bg(rgb(if selected { SOFT } else { RAISED }))
                .child(icon(i, 16., if selected { ACCENT } else { MUTED }))
                .child(label)
                .child(space())
                .when(selected, |b| b.child(icon(I::Check, 16., ACCENT)))
                .on_click(move |_, _, cx| {
                    let _ = owner.update(cx, |s, cx| s.apply_skin(source.clone(), cx));
                })
                .test_support()
        });
        let pickers = [
            ("replay-osk", "打开 .osk", false),
            ("replay-folder", "皮肤目录", true),
        ]
        .into_iter()
        .map(|(id, label, folder)| {
            let owner = self.owner.clone();
            action(id, I::FolderOpen, label, false)
                .px(px(6.))
                .flex_1()
                .min_w_0()
                .h(px(if short { 31. } else { 35. }))
                .tooltip(move |w, cx| {
                    Tooltip::new(if folder {
                        "从本机文件夹加载皮肤"
                    } else {
                        "选择皮肤文件，也可以直接拖入 .osk"
                    })
                    .build(w, cx)
                })
                .on_click(move |_, _, cx| {
                    let _ = owner.update(cx, |s, cx| s.pick_skin(folder, cx));
                })
                .test_support()
        });

        let has_hud = track.skin.as_ref().is_some_and(|s| s.has_hud());
        let hud_caption = if !has_hud {
            "默认布局"
        } else if track.options.skin_hud {
            ""
        } else {
            "紧凑布局"
        };
        let has_sounds = track.sound_count() > 0;
        let has_story = track
            .storyboard
            .as_ref()
            .is_some_and(|s| s.has_sprites() || !s.samples().is_empty());
        let story_caption = if self.story_loading.is_some() {
            "正在读取贴图…"
        } else if track.story_warning.is_some() {
            "部分资源不可用"
        } else if has_story {
            ""
        } else {
            "此图无故事板"
        };
        let video_error = track.video.as_ref().and_then(|v| v.error());
        let toggles = [
            (
                "replay-hud",
                "皮肤 HUD",
                track.options.skin_hud,
                Switch::SkinHud,
                hud_caption,
            ),
            (
                "replay-sounds",
                "打击音效",
                track.options.hits,
                Switch::Sounds,
                if has_sounds { "" } else { "本局无音效" },
            ),
            (
                "replay-story",
                "故事板",
                track.options.storyboard,
                Switch::Story,
                story_caption,
            ),
            (
                "replay-video",
                "背景视频",
                track.options.video,
                Switch::Video,
                match &track.video {
                    None => "此图无视频",
                    Some(_) if video_error.is_some() => "使用静态背景",
                    Some(_) => "",
                },
            ),
        ]
        .into_iter()
        .map(|(id, label, on, setting, caption)| {
            // 开关保存的是回放偏好。资源缺失时保留操作，降低亮度并说明何时生效。
            let missing = match setting {
                Switch::Video => track.video.is_none() || video_error.is_some(),
                Switch::Story => !has_story,
                Switch::SkinHud => !has_hud,
                Switch::Sounds => !has_sounds,
            };
            let reason: Option<SharedString> = match setting {
                Switch::Video if track.video.is_none() => {
                    Some("更改会保存，在有背景视频的谱面上生效。".into())
                }
                Switch::Video => video_error.clone().map(Into::into),
                Switch::Story if track.story_warning.is_some() => {
                    track.story_warning.clone().map(Into::into)
                }
                Switch::Story if !has_story => Some("更改会保存，在有故事板的谱面上生效。".into()),
                Switch::SkinHud if !has_hud => {
                    Some("当前皮肤未提供 HUD，切换到有布局的皮肤后生效。".into())
                }
                Switch::Sounds if !has_sounds => {
                    Some("更改会保存，在有打击音效的回放中生效。".into())
                }
                _ => None,
            };
            button(id)
                .when_some(reason, |row, hint| {
                    row.tooltip(move |w, cx| Tooltip::new(hint.clone()).build(w, cx))
                })
                .px(px(10.))
                .w_full()
                .h(px(if short { 32. } else { 39. }))
                .bg(rgb(RAISED))
                .child(label)
                .child(space())
                .when(!caption.is_empty(), |b| b.child(text(caption, 11., MUTED)))
                .child(
                    row()
                        .when(missing, |b| b.opacity(0.58))
                        .child(motion::toggle(on)),
                )
                .on_click(cx.listener(move |s, _, w, cx| {
                    w.focus(&s.focus, cx);
                    s.update_options(cx, |opt| match setting {
                        Switch::SkinHud => opt.skin_hud = !on,
                        Switch::Sounds => opt.hits = !on,
                        Switch::Story => opt.storyboard = !on,
                        Switch::Video => opt.video = !on,
                    });
                }))
                .test_support()
        });
        let dim = [
            ("自动", None),
            ("0%", Some(0)),
            ("40%", Some(40)),
            ("70%", Some(70)),
            ("100%", Some(100)),
        ]
        .into_iter()
        .enumerate()
        .map(|(i, (name, value))| {
            let selected = track.options.dim == value;
            button(("replay-dim", i))
                .flex_1()
                .min_w_0()
                .h(px(28.))
                .child(motion::selection(selected, SOFT))
                .child(strong(name, 12., if selected { ACCENT } else { MUTED }))
                .on_click(cx.listener(move |s, _, w, cx| {
                    w.focus(&s.focus, cx);
                    s.update_options(cx, |o| o.dim = value)
                }))
                .test_support()
        });
        col()
            .w(px(pane))
            .flex_shrink_0()
            .min_h_0()
            .p(px(if short { 11. } else { 17. }))
            .gap(px(if short { 5. } else { 11. }))
            .bg(rgb(PANEL))
            .border_l_1()
            .border_color(rgb(LINE))
            .child(
                row()
                    .child(caption(I::SlidersHorizontal, "回放设置"))
                    .child(space())
                    .child(
                        button("replay-stats-back")
                            .px(px(8.))
                            .child(icon(I::ChartLine, 15., ACCENT))
                            .child(strong(
                                if self.comparison.is_some() {
                                    "返回对比"
                                } else if self.review.open {
                                    "返回复盘"
                                } else {
                                    "查看统计"
                                },
                                12.,
                                ACCENT,
                            ))
                            .on_click(cx.listener(|s, _, w, cx| {
                                w.focus(&s.focus, cx);
                                s.options_open = false;
                                cx.notify()
                            }))
                            .test_support(),
                    ),
            )
            .child(rule())
            .child(
                row()
                    .gap(px(10.))
                    .child(text("当前皮肤", 12., MUTED).flex_shrink_0())
                    .child(strong(skin_name, 14., INK).truncate().min_w_0().flex_1())
                    .id("skin-active")
                    .tooltip(move |w, cx| {
                        let detail = skin
                            .as_ref()
                            .and_then(std::sync::Weak::upgrade)
                            .map_or_else(
                                || "使用内置图形与合成打击声".into(),
                                |skin| {
                                    format!(
                                        "{}  ·  {:.1} MiB",
                                        skin.name,
                                        skin.bytes() as f32 / 1048576.
                                    )
                                },
                            );
                        Tooltip::new(detail).build(w, cx)
                    })
                    .test_support(),
            )
            .children(presets)
            .child(row().gap(px(7.)).children(pickers))
            .child(rule())
            .children(toggles)
            .child(
                col()
                    .gap(px(5.))
                    .id("replay-dimming")
                    .child(text("背景暗化", 12., MUTED))
                    .child(row().rounded(px(9.)).bg(rgb(BG)).p(px(2.)).children(dim))
                    .test_support(),
            )
    }

    pub(super) fn mistake_controls(
        &self,
        track: &ReplayTrack,
        ms: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let judges = &track.judgements;
        let jump = |forward: bool| {
            let enabled = judges.next_mistake(ms, forward).is_some();
            let btn = if forward {
                tool("replay-mistake-next", I::ChevronRight, "下一处失误")
            } else {
                tool("replay-mistake-prev", I::ChevronLeft, "上一处失误")
            };
            btn.size(px(26.))
                .when(!enabled, |b| b.opacity(0.4))
                .on_click(cx.listener(move |s, _, w, cx| {
                    cx.stop_propagation();
                    w.focus(&s.focus, cx);
                    if enabled {
                        s.scrub = None;
                        s.player.jump_mistake(forward);
                        cx.notify();
                    }
                }))
                .test_support()
        };
        let count = judges
            .mistakes()
            .partition_point(|&i| judges.events[i].ms <= ms);
        let mut hint = "包含 Miss 和滑条漏点。点击箭头定位，点击金色标记循环回看".to_owned();
        if self.replay_key_available("j", cx) && self.replay_key_available("k", cx) {
            hint.push_str("  ·  J / K");
        }
        let mistake = count
            .checked_sub(1)
            .map(|index| (index, &judges.events[judges.mistakes()[index]]));
        let idx = judges.events.partition_point(|e| e.ms <= ms);
        let timing = idx
            .checked_sub(1)
            .and_then(|i| judges.events.get(i))
            .and_then(|e| {
                let offset = e.offset_ms?;
                let diff = track.data.real_ms(e.ms) - track.data.real_ms(e.ms - offset);
                Some(format!("{diff:+.0} ms"))
            });
        row()
            .absolute()
            .bottom(px(13.))
            .left(px(13.))
            .px(px(4.))
            .gap(px(4.))
            .rounded(px(8.))
            .bg(rgba(0x090b18cd))
            .id("replay-mistakes")
            .child(jump(false))
            .child(strong(
                format!("失误  {count} / {}", judges.mistakes().len()),
                12.,
                GOLD,
            ))
            .child(jump(true))
            .when_some(mistake, |r, (index, event)| {
                use crate::preview::recording::judgement::Part;
                let part = match event.part {
                    Part::Circle => "圆圈",
                    Part::Head => "滑条头",
                    Part::Tick => "滑条刻度",
                    Part::Repeat(_) => "折返",
                    Part::Tail => "滑条尾",
                    Part::Slider => "滑条",
                    Part::Spinner => "转盘",
                };
                let label = format!(
                    "{}  ·  第 {} 个物件  ·  {part}\n从失误前 3 秒开始循环，可在右栏清除",
                    timestamp(event.ms),
                    event.object + 1
                );
                let focused = ms == event.ms;
                r.child(divider()).child(
                    button("replay-review")
                        .h(px(26.))
                        .gap(px(5.))
                        .px(px(6.))
                        .child(icon(I::Repeat, 14., MINT))
                        .child(strong(
                            if focused {
                                format!("回看 · {part}")
                            } else {
                                "回看".into()
                            },
                            12.,
                            MINT,
                        ))
                        .tooltip(move |w, cx| Tooltip::new(label.clone()).build(w, cx))
                        .on_click(cx.listener(move |s, _, w, cx| {
                            cx.stop_propagation();
                            w.focus(&s.focus, cx);
                            s.scrub = None;
                            s.player.review_mistake(index);
                            cx.notify();
                        }))
                        .test_support(),
                )
            })
            .when_some(timing, |r, delta| {
                r.child(divider()).child(text(delta, 12., INK).pr(px(5.)))
            })
            .tooltip(move |w, cx| Tooltip::new(hint.clone()).build(w, cx))
            .test_support()
    }
}
