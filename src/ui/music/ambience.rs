//! 背景独立成视图。新帧只通知这个视图，唱片、曲库和歌词仍由原有的播放时钟更新。
use super::*;
use crate::{
    music::{
        ambience::{Rate, Scene, Settings, Strength},
        effects::Page,
    },
    studio::Backdrop,
};

impl Render for Backdrop {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.consumed();
        div()
            .size_full()
            .when_some(self.frame.clone(), |el, pixels| {
                el.child(img(pixels).size_full().object_fit(ObjectFit::Fill))
            })
    }
}

impl Studio {
    pub(super) fn music_has_backdrop(&self) -> bool {
        self.music.effects.data.as_ref().is_some_and(|d| {
            d.story.as_ref().is_some_and(|story| story.has_visuals())
                || d.video
                    .as_ref()
                    .is_some_and(|v| !v.missing_local() && v.error().is_none())
        })
    }

    pub(super) fn sync_ambience(&self, visible: bool, window: &Window, cx: &mut Context<Self>) {
        let m = &self.music;
        let v = self.library.player.visuals;
        let options = v.ambience;
        let preview = m.effects.panel && m.effects.page == Page::Atmosphere;
        let wanted = visible
            && self.tab == Tab::Music
            && !self.preview.is_open()
            && self.preview.editor.is_none()
            && !self.movies.show
            && !self.images.hidden
            && options.scene != Scene::Classic
            && !self.music_has_backdrop()
            && (m.track().is_some() && (m.ready || m.backdrop.read(cx).active()) || preview);
        if !wanted && !m.backdrop.read(cx).active() {
            return;
        }
        let input = wanted.then(|| {
            let size = content_size(window);
            let w = f32::from(size.width).max(1.);
            let h = (f32::from(size.height) - 58.).max(1.);
            let (a, b) = self.colors(self.music_art().as_deref());
            let colors = [a, b].map(|c| {
                let v = c.to_rgb();
                [v.r, v.g, v.b]
            });
            let anchor = [
                if m.immersive { 0.292 } else { 0.309 },
                ((h - 110.) * 0.5 - 52.) / h,
            ];
            m.light_input(
                options,
                colors,
                w / h,
                anchor,
                v.rhythm,
                window.is_window_active() && self.movies.active() == 0,
            )
        });
        m.backdrop
            .update(cx, |layer, cx| layer.sync(input, preview, cx));
    }

    pub(super) fn ambient_surface(
        &self,
        art: Option<&RenderImage>,
        w: f32,
        h: f32,
        cx: &App,
    ) -> Div {
        let view = &self.music.backdrop;
        let state = view.read(cx);
        if !state.active() {
            return self.ambient(art, w, h);
        }
        let mut base = div().absolute().inset_0().bg(rgb(0x100e1b));
        if state.frame.is_none() {
            base = base.child(self.ambient(art, w, h));
        }
        base.child(
            div()
                .absolute()
                .inset_0()
                .child(view.clone().cached(StyleRefinement::default().size_full())),
        )
    }

    pub(super) fn set_ambience(&mut self, settings: Settings, cx: &mut Context<Self>) {
        // 选择新背景也可在设备重新可用后重试。失败的自动刷新不会自行重试。
        self.music.backdrop.update(cx, |v, cx| {
            if v.failed {
                v.clear(cx);
                v.failed = false;
            }
        });
        let mut visuals = self.library.player.visuals;
        visuals.ambience = settings;
        self.change_visuals(visuals, cx);
    }

    pub(super) fn ambience_controls(&self, cx: &Context<Self>) -> Div {
        let v = self.library.player.visuals.ambience;
        let scenes = [
            (Scene::Classic, "原版", I::Layers, 0x453452, 0x30304c),
            (Scene::Aurora, "流光", I::Sparkles, 0x703b69, 0x343671),
            (Scene::Orbit, "星轨", I::Disc, 0x372752, 0x194e68),
            (Scene::Waves, "声波", I::AudioLines, 0x214762, 0x205248),
        ];
        let cards = scenes
            .into_iter()
            .enumerate()
            .map(|(i, (scene, title, symbol, a, b))| {
                let selected = v.scene == scene;
                button(("ambience-scene", i))
                    .flex_1()
                    .min_w_0()
                    .h(px(70.))
                    .relative()
                    .flex_col()
                    .gap(px(6.))
                    .border_1()
                    .border_color(if selected {
                        rgb(ACCENT).into()
                    } else {
                        transparent_black()
                    })
                    .bg(linear_gradient(
                        143.,
                        linear_color_stop(rgb(a), 0.),
                        linear_color_stop(rgb(b), 1.),
                    ))
                    .child(icon(symbol, 20., if selected { INK } else { 0xd2c9ec }))
                    .child(strong(title, 12., INK))
                    .when(selected, |el| {
                        el.child(div().absolute().top(px(3.)).right(px(3.)).child(icon(
                            I::Check,
                            12.,
                            MINT,
                        )))
                    })
                    .on_click(
                        cx.listener(move |s, _, _, cx| s.set_ambience(Settings { scene, ..v }, cx)),
                    )
                    .test_support()
            });
        let toggle = |id: &'static str, title: &'static str, active: bool, next: Settings| {
            button(id)
                .h(px(38.))
                .flex_1()
                .px(px(10.))
                .bg(rgb(CARD))
                .child(text(title, 12., INK))
                .child(space())
                .child(motion::toggle(active))
                .on_click(cx.listener(move |s, _, _, cx| s.set_ambience(next, cx)))
                .test_support()
        };
        let row_of = |id: &'static str, name: &'static str, data: [(&'static str, Settings); 3]| {
            row()
                .gap(px(4.))
                .child(text(name, 12., MUTED).w(px(62.)))
                .children(data.into_iter().enumerate().map(|(i, (name, next))| {
                    button((id, i))
                        .flex_1()
                        .min_w_0()
                        .relative()
                        .h(px(31.))
                        .bg(rgb(CARD))
                        .child(motion::selection(v == next, SOFT))
                        .child(strong(name, 12., if v == next { ACCENT } else { MUTED }))
                        .on_click(cx.listener(move |s, _, _, cx| s.set_ambience(next, cx)))
                        .test_support()
                }))
        };
        let note = if !motion::enabled() {
            "已关闭界面动效"
        } else if self.music_has_backdrop() {
            "背景视频或故事板播放时优先显示谱面画面"
        } else if v.scene == Scene::Classic {
            "原版跟随封面配色，保留唱片旋转"
        } else if self.music.backdrop.read(cx).failed {
            "暂用原版背景，选择其他样式可重试"
        } else if !self.library.player.visuals.rhythm {
            "可在「速度与画面」开启节拍动效"
        } else {
            match v.scene {
                Scene::Aurora => "光带随封面配色和节拍流动",
                Scene::Orbit => "星轨围绕唱片旋转，强拍时微微提亮",
                Scene::Waves => "波纹随最近的音量变化起伏",
                Scene::Classic => "",
            }
        };
        let header = col()
            .gap(px(11.))
            .pt(px(4.))
            .child(row().gap(px(6.)).children(cards))
            .child(text(note, 12., MUTED).truncate());
        if v.scene == Scene::Classic {
            let art = self.music_art();
            let (a, b) = self.colors(art.as_deref());
            let preview = row()
                .h(px(146.))
                .rounded(px(12.))
                .justify_center()
                .bg(linear_gradient(
                    145.,
                    linear_color_stop(a.opacity(0.4), 0.),
                    linear_color_stop(b.opacity(0.35), 1.),
                ))
                .map(|el| {
                    if let Some(art) = art {
                        el.child(
                            div()
                                .relative()
                                .w(px(138.))
                                .h(px(108.))
                                .child(
                                    div()
                                        .absolute()
                                        .right_0()
                                        .top(px(3.))
                                        .size(px(102.))
                                        .child(super::stage::record(102., &self.music, None)),
                                )
                                .child(
                                    div()
                                        .relative()
                                        .size(px(108.))
                                        .child(cover_image(art, 8., 8.)),
                                ),
                        )
                    } else {
                        el.child(icon(I::Disc, 48., INK))
                    }
                });
            return header.child(preview);
        }
        header
            .child(row_of(
                "ambience-strength",
                "背景强度",
                [
                    (
                        "柔和",
                        Settings {
                            strength: Strength::Subtle,
                            ..v
                        },
                    ),
                    (
                        "标准",
                        Settings {
                            strength: Strength::Normal,
                            ..v
                        },
                    ),
                    (
                        "鲜明",
                        Settings {
                            strength: Strength::Rich,
                            ..v
                        },
                    ),
                ],
            ))
            .child(row_of(
                "ambience-rate",
                "背景帧率",
                [
                    (
                        "15",
                        Settings {
                            rate: Rate::Low,
                            ..v
                        },
                    ),
                    (
                        "30",
                        Settings {
                            rate: Rate::Normal,
                            ..v
                        },
                    ),
                    (
                        "60",
                        Settings {
                            rate: Rate::High,
                            ..v
                        },
                    ),
                ],
            ))
            .child(
                row()
                    .gap(px(8.))
                    .child(toggle(
                        "ambience-rim",
                        "唱片频谱",
                        v.rim,
                        Settings { rim: !v.rim, ..v },
                    ))
                    .child(toggle(
                        "ambience-dust",
                        "星点",
                        v.dust,
                        Settings { dust: !v.dust, ..v },
                    )),
            )
    }
}
