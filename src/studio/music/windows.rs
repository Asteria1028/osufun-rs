//! 两个小窗只持有主播放器的弱引用。音频、喜欢、播放位置和歌词仍由 Studio 管理。
use super::*;
use crate::lyrics::Sheet;
use crate::music::library::WindowPosition;
use gpui_kit::component::TitleBar;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum MusicWindow {
    Mini,
    Lyrics,
}

impl MusicWindow {
    pub fn title(self) -> &'static str {
        match self {
            Self::Mini => "迷你播放器",
            Self::Lyrics => "桌面歌词",
        }
    }

    fn minimum(self) -> Size<Pixels> {
        match self {
            Self::Mini => size(px(338.), px(172.)),
            Self::Lyrics => size(px(364.), px(102.)),
        }
    }

    fn bounds(self, screen: Bounds<Pixels>, saved: Option<&WindowPosition>) -> Bounds<Pixels> {
        let w = f32::from(screen.size.width);
        let h = f32::from(screen.size.height);
        let (width, height) = match self {
            Self::Mini => (410., 188.),
            Self::Lyrics => ((w * 0.58).clamp(550., 1050.), 122.),
        };
        let min = self.minimum();
        let width = saved
            .map_or(width, |p| p.width)
            .max(min.width.into())
            .min(w);
        let height = saved
            .map_or(height, |p| p.height)
            .max(min.height.into())
            .min(h);
        let (x, y) = match self {
            Self::Mini => (w - width - 28., 42.),
            Self::Lyrics => ((w - width) / 2., h - height - 44.),
        };
        let x = saved.map_or(x, |p| p.x).clamp(0., w - width);
        let y = saved.map_or(y, |p| p.y).clamp(0., h - height);
        Bounds::new(
            screen.origin + point(px(x), px(y)),
            size(px(width), px(height)),
        )
    }

    fn options(self, main: &Window, saved: Option<&WindowPosition>, cx: &App) -> WindowOptions {
        let prior = saved.and_then(|p| {
            cx.displays()
                .into_iter()
                .find(|d| d.uuid().is_ok_and(|id| id.to_string() == p.display))
        });
        let restore = saved.filter(|_| prior.is_some());
        let display = prior
            .or_else(|| main.display(cx))
            .or_else(|| cx.primary_display());
        WindowOptions {
            display_id: display.as_ref().map(|d| d.id()),
            window_bounds: display
                .map(|d| WindowBounds::Windowed(self.bounds(d.visible_bounds(), restore))),
            window_min_size: Some(self.minimum()),
            kind: if !cfg!(windows) && self == Self::Lyrics {
                WindowKind::Floating
            } else {
                WindowKind::Normal
            },
            is_minimizable: self == Self::Mini,
            focus: self == Self::Mini,
            window_background: match self {
                Self::Lyrics => WindowBackgroundAppearance::Transparent,
                Self::Mini => WindowBackgroundAppearance::Opaque,
            },
            #[cfg(target_os = "linux")]
            app_id: Some("osufun".into()),
            ..TitleBar::window_options()
        }
    }
}

#[derive(Default)]
struct Slot {
    opening: bool,
    handle: Option<AnyWindowHandle>,
    view: Option<WeakEntity<Companion>>,
}

#[derive(Default)]
pub(crate) struct MusicWindows {
    slots: [Slot; 2],
}

impl MusicWindows {
    pub fn open(&self, kind: MusicWindow) -> bool {
        let slot = &self.slots[kind as usize];
        slot.opening || slot.handle.is_some()
    }

    // 游戏页或主窗口最小化时，进度不应重绘整个主界面。仅通知可见的小窗。
    pub(super) fn progress(&self, studio: &Studio, cx: &mut App) {
        for slot in &self.slots {
            let Some(view) = slot.view.as_ref().and_then(WeakEntity::upgrade) else {
                continue;
            };
            let window = view.read(cx);
            if !window.visible {
                continue;
            }
            if window.kind == MusicWindow::Mini {
                cx.notify(view.entity_id());
            } else if window.caption.line != studio.music.current_line(cx) {
                view.update(cx, |v, cx| v.update_caption(studio, cx));
            }
        }
    }

    pub(in crate::studio) fn close_all(
        &mut self,
        data: &mut crate::music::library::PlayerData,
        cx: &mut App,
    ) -> bool {
        let mut changed = false;
        for (i, slot) in self.slots.iter_mut().enumerate() {
            if let Some(view) = slot.view.take().and_then(|w| w.upgrade())
                && let Some(position) = view.read(cx).position.clone()
            {
                data.windows[i] = Some(position);
                changed = true;
            }
            if let Some(handle) = slot.handle.take() {
                let _ = handle.update(cx, |_, window, _| window.remove_window());
            }
        }
        changed
    }
}

/// 桌面歌词在渲染时不读取 Studio 实体。否则主窗口的每次进度更新
/// 都会使桌面窗口失效，即便当前行和下一行没有变化。
#[derive(Default)]
pub(crate) struct Caption {
    pub title: String,
    pub subtitle: Option<String>,
    pub playing: bool,
    pub line: Option<usize>,
    pub current: Option<usize>,
    pub style: (usize, usize, bool),
}

pub(crate) struct Companion {
    pub owner: WeakEntity<Studio>,
    pub main: AnyWindowHandle,
    pub kind: MusicWindow,
    pub focus: FocusHandle,
    pub seek: Entity<SliderState>,
    pub dragging: bool,
    pub caption: Caption,
    pub tone: std::cell::Cell<Option<(ImageId, Hsla)>>,
    pub pinned: bool,
    pub multiple_displays: bool,
    _screens: Subscription,
    visible: bool,
    position: Option<WindowPosition>,
}

impl Caption {
    fn refresh(&mut self, s: &Studio, cx: &App) -> bool {
        let m = &s.music;
        let words = &m.words;
        let line = m.current_line(cx);
        let (title, sub) = match words.sheet.as_deref() {
            Some(Sheet::Synced(lines)) if line.is_some() => {
                let i = line.unwrap_or_default();
                let active = &lines[i].1;
                let translation = active
                    .translation
                    .as_deref()
                    .filter(|_| s.library.settings.lyric_translation);
                (
                    active.original.as_str(),
                    translation
                        .or_else(|| lines.get(i + 1).map(|(_, next)| next.original.as_str())),
                )
            }
            _ => {
                let meta = m.track();
                let hint = if words.loading {
                    "正在载入歌词"
                } else if words.error.is_some() {
                    "请在播放器中重新选择歌词"
                } else if matches!(words.sheet.as_deref(), Some(Sheet::Plain(_))) {
                    "纯文本歌词可在播放器中查看"
                } else if matches!(words.sheet.as_deref(), Some(Sheet::Instrumental)) {
                    "纯音乐"
                } else if words.sheet.is_some() {
                    meta.map_or("", |t| t.artist.as_str())
                } else {
                    "打开播放器的歌词页选择歌词"
                };
                (meta.map_or("等待播放", |t| t.title.as_str()), Some(hint))
            }
        };

        let prefs = &s.library.settings;
        let style = (prefs.palette, prefs.accent, prefs.animations);
        let playing = m.current.is_some() && !m.paused;
        if self.current == m.current
            && self.line == line
            && self.playing == playing
            && self.style == style
            && self.title == title
            && self.subtitle.as_deref() == sub
        {
            return false;
        }
        self.current = m.current;
        self.line = line;
        self.playing = playing;
        self.style = style;
        self.title = title.to_owned();
        self.subtitle = sub.map(str::to_owned);
        true
    }
}

impl Companion {
    fn position(w: &Window, cx: &App) -> Option<WindowPosition> {
        let display = w.display(cx)?;
        let WindowBounds::Windowed(placement) = w.window_bounds() else {
            return None;
        };
        // 混合 DPI 下 Windows 的还原矩形可能仍带有创建窗口时的旧边框。
        let bounds = if cfg!(windows) {
            let client = w.bounds();
            // 最小化时 WM_MOVE 可能先于可见性通知。忽略完全在屏幕外的临时
            // 坐标，保留最后一次有效位置。左侧或上方屏幕本身可以有负坐标。
            if !w.is_visible() || !client.intersects(&display.bounds()) {
                return None;
            }
            client
        } else {
            placement
        };
        let origin = bounds.origin - display.visible_bounds().origin;
        Some(WindowPosition {
            display: display.uuid().ok()?.to_string(),
            x: origin.x.into(),
            y: origin.y.into(),
            width: bounds.size.width.into(),
            height: bounds.size.height.into(),
        })
    }

    pub(crate) fn new(
        kind: MusicWindow,
        owner: WeakEntity<Studio>,
        main: AnyWindowHandle,
        pin: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        w.focus(&focus, cx);
        let seek = cx.new(|_| SliderState::new().min(0.).max(1.).step(0.0001));
        cx.subscribe_in(&seek, w, |view, _, event: &SliderEvent, win, cx| {
            view.dragging = matches!(event, SliderEvent::Change(_));
            if let SliderEvent::Release(value) = event {
                win.focus(&view.focus, cx);
                let _ = view.owner.update(cx, |s, cx| {
                    if s.music.current.is_some() {
                        s.music.seek(value.end());
                        s.remember_music(cx);
                        cx.notify();
                    }
                });
            }
            cx.notify();
        })
        .detach();
        crate::platform::init_window(w, kind.title());
        #[cfg(windows)]
        if kind == MusicWindow::Lyrics {
            crate::platform::hide_lyrics_frame(w);
        }
        cx.observe_window_bounds(w, |s, w, cx| {
            if let Some(pos) = Self::position(w, cx) {
                s.position = Some(pos);
            }
        })
        .detach();
        cx.observe_window_visibility(w, |s, visibility, _, cx| {
            s.visible = visibility.is_visible();
            if s.visible {
                if s.kind == MusicWindow::Lyrics
                    && let Some(studio) = s.owner.upgrade()
                {
                    s.caption.refresh(studio.read(cx), cx);
                }
                cx.notify();
            }
        })
        .detach();
        if kind == MusicWindow::Lyrics
            && let Some(studio) = owner.upgrade()
        {
            cx.observe(&studio, |s, owner, cx| {
                if s.visible && s.caption.refresh(owner.read(cx), cx) {
                    cx.notify();
                }
            })
            .detach();
        }
        let weak = cx.weak_entity();
        let screens = cx.observe_displays(move |_, cx| {
            let _ = weak.update(cx, |s, cx| {
                s.multiple_displays = cx.displays().len() > 1;
                cx.notify();
            });
        });
        Self {
            kind,
            owner,
            main,
            focus,
            seek,
            dragging: false,
            visible: w.is_visible(),
            position: Self::position(w, cx),
            caption: Default::default(),
            tone: Default::default(),
            multiple_displays: cx.displays().len() > 1,
            _screens: screens,
            #[cfg(windows)]
            pinned: pin && !cfg!(test) && crate::platform::pin_player(w, true),
            #[cfg(not(windows))]
            pinned: pin,
        }
    }

    fn next_options(&self, w: &Window, cx: &App) -> Option<WindowOptions> {
        let from = w.display(cx)?;
        let screens = cx.displays();
        if screens.len() < 2 {
            return None;
        }
        let i = screens.iter().position(|d| d.id() == from.id())?;
        let to = &screens[(i + 1) % screens.len()];
        let screen = to.visible_bounds();
        let mut options = self.kind.options(w, None, cx);
        let mut bounds = self.kind.bounds(screen, None);
        let current = w.bounds().size;
        let width = current.width.min(screen.size.width);
        let height = current.height.min(screen.size.height);
        bounds.origin.x = screen.origin.x + (screen.size.width - width) / 2.;
        bounds.origin.y = screen.origin.y
            + if self.kind == MusicWindow::Mini {
                (screen.size.height - height) / 2.
            } else {
                (screen.size.height - height - px(48.)).max(px(0.))
            };
        bounds.size = size(width, height);
        options.display_id = Some(to.id());
        options.window_bounds = Some(WindowBounds::Windowed(bounds));
        Some(options)
    }

    pub fn next_display(&self, w: &Window, cx: &mut Context<Self>) {
        let Some(options) = self.next_options(w, cx) else {
            return;
        };
        let _ = self.owner.update(cx, |s, cx| {
            s.open_music_window(self.kind, self.main, options, self.pinned, cx);
        });
    }

    fn update_caption(&mut self, studio: &Studio, cx: &mut Context<Self>) {
        if self.caption.refresh(studio, cx) {
            cx.notify();
        }
    }

    pub fn go_to_music(&self, cx: &mut App) {
        let owner = self.owner.clone();
        let _ = self.main.update(cx, move |_, window, cx| {
            crate::platform::bring_to_front(window);
            let _ = owner.update(cx, |s, cx| {
                if !s.preview.is_open() && !s.cleanup.writing {
                    s.switch_mode(true, cx);
                    window.focus(&s.focus, cx);
                }
            });
        });
    }
}

impl Studio {
    pub(crate) fn toggle_music_window(
        &mut self,
        kind: MusicWindow,
        main: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let idx = kind as usize;
        let slot = &mut self.music.windows.slots[idx];
        if slot.opening {
            return;
        }
        if let Some(handle) = slot.handle {
            // 窗口销毁的回调会写回位置。推迟到当前 Studio 的可变借用结束后执行。
            cx.spawn(async move |_, cx| {
                let _ = handle.update(cx, |_, w, _| w.remove_window());
            })
            .detach();
            return;
        }
        let options = kind.options(main, self.library.player.windows[idx].as_ref(), cx);
        self.open_music_window(
            kind,
            main.window_handle(),
            options,
            kind == MusicWindow::Lyrics,
            cx,
        );
    }

    fn open_music_window(
        &mut self,
        kind: MusicWindow,
        main: AnyWindowHandle,
        options: WindowOptions,
        pin: bool,
        cx: &mut Context<Self>,
    ) {
        let idx = kind as usize;
        let slot = &mut self.music.windows.slots[idx];
        if slot.opening {
            return;
        }
        slot.opening = true;
        let owner = cx.weak_entity();
        #[cfg(windows)]
        let placement = options.display_id.zip(options.window_bounds);
        // Kit 默认会用主题背景填满 Root。首帧前只清空歌词窗口的底色，
        // 保留 Root 的标题栏、工具提示及窗口缩放支持，避免影响其他窗口。
        let opening = cx.open_window(options, move |w, cx| {
            #[cfg(windows)]
            if let Some((id, WindowBounds::Windowed(bounds))) = placement
                && w.display(cx).is_some_and(|display| display.id() == id)
            {
                crate::platform::place_companion(w, bounds, cx);
            }
            let view = cx.new(|cx| Companion::new(kind, owner, main, pin, w, cx));
            cx.new(|cx| {
                let root = gpui_kit::base::Root::new(view, w, cx);
                match kind {
                    MusicWindow::Lyrics => root.bg(transparent_black()),
                    MusicWindow::Mini => root,
                }
            })
        });
        cx.spawn(async move |owner, cx| {
            match opening.await.and_then(|window| {
                let content = window.read_with(cx, |root, _| root.view().clone())?;
                let view = content
                    .downcast::<Companion>()
                    .map_err(|_| anyhow::anyhow!("播放器窗口内容已变更"))?;
                Ok((AnyWindowHandle::from(window), view))
            }) {
                Ok((handle, view)) => {
                    if owner
                        .update(cx, |s, cx| {
                            let slot = &mut s.music.windows.slots[idx];
                            slot.opening = false;
                            // GPUI 在创建窗口时指定屏幕。先让新视图接手，成功后再关旧窗。
                            // 换屏不触碰音频或歌词请求，打开失败时仍可操作原窗口。
                            if let Some(old) = slot.handle.replace(handle) {
                                cx.spawn(async move |_, cx| {
                                    let _ = old.update(cx, |_, w, _| w.remove_window());
                                })
                                .detach();
                            }
                            slot.view = Some(view.downgrade());
                            cx.observe_release(&view, move |s, window, cx| {
                                if s.music.windows.slots[idx].handle != Some(handle) {
                                    return;
                                }
                                s.music.windows.slots[idx] = Slot::default();
                                if let Some(position) = window.position.take() {
                                    s.library.player.windows[idx] = Some(position);
                                    s.save(cx);
                                }
                                // 主窗口已离开音乐页，最后一张缩略图和未播放的曲库不再需要。
                                if kind == MusicWindow::Mini && s.tab != Tab::Music {
                                    s.images.clear_jackets(cx);
                                    if s.music.current.is_none() {
                                        s.music.clear_library();
                                    }
                                }
                                s.sync_lyrics(cx);
                                cx.notify();
                            })
                            .detach();
                            s.sync_lyrics(cx);
                            cx.notify();
                        })
                        .is_err()
                    {
                        let _ = handle.update(cx, |_, w, _| w.remove_window());
                    }
                }
                Err(error) => {
                    let _ = owner.update(cx, |s, cx| {
                        s.music.windows.slots[idx].opening = false;
                        s.message(format!("无法打开{}，{error}", kind.title()), cx);
                    });
                }
            }
        })
        .detach();
        cx.notify();
    }
}

#[cfg(all(test, feature = "ui-tests"))]
mod tests {
    use super::{Collection, Duration, MusicWindow, Tab, Track, WindowPosition, music};
    use gpui_kit::{
        AppContext, Bounds, DisplayId, TestAppContext, base::Root, point, px, size,
        test::TestWindowExt,
    };

    #[test]
    fn old_screen_coordinates_are_clamped_to_the_remaining_work_area() {
        let screen = Bounds::new(point(px(-1600.), px(24.)), size(px(1600.), px(876.)));
        let saved = WindowPosition {
            display: "old".into(),
            x: 3600.,
            y: 2300.,
            width: 750.,
            height: 186.,
        };
        for kind in [MusicWindow::Lyrics, MusicWindow::Mini] {
            let restored = kind.bounds(screen, Some(&saved));
            assert_eq!(restored.right(), screen.right());
            assert_eq!(restored.bottom(), screen.bottom());
            assert!(restored.left() >= screen.left() && restored.top() >= screen.top());
        }
    }

    #[cfg(windows)]
    #[gpui_kit::test]
    async fn minimize_move_before_visibility_change_keeps_last_position(cx: &mut TestAppContext) {
        use gpui_kit::{EmptyView, WindowBounds, WindowOptions};
        let mut saved = None;
        // 正常停靠在屏幕左边缘，然后收到最小化的临时坐标，两次均未收到隐藏通知。
        for (x, y) in [(-16., 125.), (-25600., -25600.)] {
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    point(px(x), px(y)),
                    MusicWindow::Mini.minimum(),
                ))),
                ..Default::default()
            };
            let handle = cx
                .update(|cx| cx.open_window(options, |_, cx| cx.new(|_| EmptyView)))
                .await
                .unwrap();
            cx.update_window(handle.into(), |_, w, cx| {
                assert!(w.is_visible());
                if let Some(pos) = super::Companion::position(w, cx) {
                    saved = Some(pos);
                }
                w.remove_window();
            })
            .unwrap();
        }
        let saved = saved.unwrap();
        assert_eq!((saved.x, saved.y), (-16., 125.));
    }

    #[gpui_kit::test]
    fn monitor_hotplug_replaces_only_the_requested_window(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let mut view = None;
        let handle = cx.open_window(size(px(1200.), px(740.)), |w, cx| {
            let app = cx.new(|cx| {
                let mut s = crate::ui_tests::offline_page(Tab::Music, false, w, cx);
                s.music.collection =
                    Some(Collection::new(Default::default(), vec![Track::default()]));
                s.filter_music(cx);
                s.music.restore(music::Resume {
                    index: 0,
                    position: Duration::from_secs(42),
                    duration: Some(Duration::from_secs(120)),
                    art: None,
                });
                s
            });
            view = Some(app.clone());
            Root::new(app, w, cx)
        });
        let view = view.unwrap();
        cx.update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            w.click("mini-window", cx);
            w.click("desktop-lyrics", cx);
        })
        .unwrap();
        cx.run_until_parked();
        let secondary = DisplayId::new(93);
        cx.simulate_display_added(secondary, Some(Duration::from_secs(1) / 160));
        cx.run_until_parked();
        for kind in [MusicWindow::Mini, MusicWindow::Lyrics] {
            let idx = kind as usize;
            let before = cx.read(|cx| view.read(cx).music.windows.slots[idx].handle.unwrap());
            cx.update_window(before, |_, w, cx| {
                w.render_frame(cx);
                let slot = &view.read(cx).music.windows.slots[idx];
                let window = slot.view.as_ref().unwrap().upgrade().unwrap();
                let requested = window.read(cx).next_options(w, cx).unwrap();
                // 测试平台总在主屏创建窗口，单独校验交给平台的目标屏幕。
                assert_eq!(requested.display_id, Some(secondary));
                assert_eq!(
                    requested.window_background,
                    match kind {
                        MusicWindow::Lyrics => gpui_kit::WindowBackgroundAppearance::Transparent,
                        MusicWindow::Mini => gpui_kit::WindowBackgroundAppearance::Opaque,
                    }
                );
                w.click("next-display", cx);
            })
            .unwrap();
            cx.run_until_parked();
            let after = cx.read(|cx| view.read(cx).music.windows.slots[idx].handle.unwrap());
            assert_ne!(before, after);
            assert_eq!(cx.windows().len(), 3);
            assert!(!cx.windows().contains(&before));
            cx.read(|cx| {
                let m = &view.read(cx).music;
                assert!(m.paused && m.handle.is_none());
                assert_eq!(m.position, Duration::from_secs(42));
            });
        }
        cx.simulate_display_removed(secondary);
        cx.run_until_parked();
        for win in cx
            .windows()
            .into_iter()
            .filter(|h| h.window_id() != handle.window_id())
        {
            cx.update_window(win, |_, w, cx| {
                w.render_frame(cx);
                assert!(w.try_find("next-display").is_none());
            })
            .unwrap();
        }
        let mini = cx.read(|cx| {
            view.read(cx).music.windows.slots[MusicWindow::Mini as usize]
                .handle
                .unwrap()
        });
        cx.update_window(handle.into(), |_, _, cx| {
            view.update(cx, |s, cx| {
                s.stop_music(cx);
                s.navigate(Tab::Downloads, cx);
                assert!(s.music.collection.is_some());
            });
        })
        .unwrap();
        cx.update_window(mini, |_, w, _| w.remove_window()).unwrap();
        cx.run_until_parked();
        assert!(cx.read(|cx| view.read(cx).music.collection.is_none()));
        drop(view);
        cx.update_window(handle.into(), |_, w, _| w.remove_window())
            .unwrap();
        cx.run_until_parked();
        assert!(cx.windows().is_empty());
    }
}
