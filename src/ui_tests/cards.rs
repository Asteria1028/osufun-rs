use super::*;
use crate::{
    performance::Analysis,
    profile::{self, Play, Source},
    scorecard::{Layout, Palette, Template},
    studio::cards::{Backdrop, CardView},
};
use gpui_kit::Entity;
use std::time::{Duration, Instant};

fn wait_render(cx: &mut TestAppContext, view: &Entity<Studio>, zoom: bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        cx.run_until_parked();
        if cx.update(|cx| {
            let editor = view.read(cx).cards.as_ref().expect("编辑器");
            assert!(editor.error.is_none(), "{:?}", editor.error);
            editor.output.as_ref().is_some_and(|out| {
                !zoom || !std::sync::Arc::ptr_eq(&out.image, editor.preview().unwrap())
            })
        }) {
            break;
        }
        assert!(Instant::now() < deadline, "渲染超时");
        std::thread::sleep(Duration::from_millis(8));
    }
}

/// Linux 客户端装饰会占用内容宽度。检查面板实际留白，覆盖平铺、还原和切换装饰。
fn check_editor_frame(cx: &mut TestAppContext, handle: gpui_kit::AnyWindowHandle) {
    use gpui_kit::{Decorations, Tiling};
    for decorations in [
        Decorations::Client {
            tiling: Tiling::default(),
        },
        Decorations::Client {
            tiling: Tiling {
                left: true,
                top: true,
                bottom: true,
                right: false,
            },
        },
        Decorations::Client {
            tiling: Tiling {
                left: true,
                top: true,
                bottom: true,
                right: true,
            },
        },
        Decorations::Server,
    ] {
        cx.simulate_window_decorations_change(handle, decorations);
        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            let frame = w.find("card-preview").bounds();
            let left = w.find("leave-cards").bounds().left();
            assert!(
                frame.left() >= left + px(13.),
                "{decorations:?} {frame:?} {left:?}"
            );
            let bottom = w.viewport_size().height - gpui_kit::component::window_paddings(w).bottom;
            assert!(
                w.find("library-status").bounds().bottom() <= bottom - px(8.),
                "{decorations:?}"
            );
        })
        .unwrap();
    }
}

#[gpui_kit::test]
fn scorecard_editor_isolated_export_and_release(cx: &mut TestAppContext) {
    // 编辑器和生产环境共用真实的单线程渲染队列，需要允许外部线程唤醒测试窗口。
    cx.background_executor.allow_parking();
    cx.update(gpui_kit::init);
    let temp = tempfile::tempdir().unwrap();
    let mut view = None;
    let handle = cx.open_window(size(px(930.), px(600.)), |w, cx| {
        let content = cx.new(|cx| {
            let mut lib = Library::default();
            lib.settings.animations = false;
            lib.settings.live = false;
            lib.catalog.ignore_config = true;
            let mut s = Studio::from_library(w, cx, Ok(lib), false);
            s.tab = Tab::Profile;
            s.library.settings.onboarded = true;
            let mut overview = profile::compose("demo", Source::Local, None, &[]);
            for (id, time, user_id) in [
                (1, "2026-03-19T13:03:00Z", 7),
                (2, "2026-03-19T13:05:00Z", 7),
                (3, "2026-03-19T13:05:00Z", 8),
                (4, "2026-03-23T13:05:00Z", 7),
            ] {
                let mut play = Play {
                    id,
                    user_id,
                    rank: "A".into(),
                    passed: true,
                    accuracy: 0.95,
                    pp: Some(161.),
                    total_score: 790000,
                    max_combo: 850,
                    ended_at: time.into(),
                    ..Default::default()
                };
                play.beatmap.id = 1;
                play.beatmapset.title = format!("Demo {id}");
                play.beatmap.version = "Extra".into();
                play.statistics.great = 380;
                play.statistics.miss = 1;
                overview.plays.push(play);
            }
            s.dashboard.overview = Some(overview);
            s.dashboard.selected = Some(0);
            s.dashboard.analysis = Some(Analysis {
                pp: 161.,
                fc: 225.,
                max_combo: 1000,
                stars: 5.,
                ..Default::default()
            });
            s
        });
        view = Some(content.clone());
        Root::new(content, w, cx)
    });
    let view = view.unwrap();
    // GPUI 默认测试屏为 2×。先在 1× 小窗验证缩略图，后面单独覆盖高 DPI。
    cx.simulate_window_scale_factor_change(handle.into(), 1.);
    cx.update_window(handle.into(), |_, w, cx| {
        w.render_frame(cx);
        w.click("open-card", cx);
        w.render_frame(cx);
        for id in ["save-card", "copy-card", "card-anon", "leave-cards"] {
            let e = w.find(id);
            assert!(
                e.visible() && e.bounds().right() <= px(930.) && e.bounds().bottom() <= px(600.),
                "{id}"
            );
        }
        let c = view.read(cx).cards.as_ref().unwrap();
        assert_eq!(c.day_count(), 2);
        assert_eq!(c.choices(), 2);
        assert!(c.unavailable(Template::Best).is_some());
        assert!(c.unavailable(Template::Fc).is_none());
        w.click(("card-template", 4usize), cx);
        w.render_frame(cx);
        w.click("choose-comparison", cx);
        w.render_frame(cx);
        assert!(view.read(cx).cards.as_ref().unwrap().view == CardView::Compare);
        w.click(("compare-card", 1usize), cx);
        w.render_frame(cx);
        let c = view.read(cx).cards.as_ref().unwrap();
        assert_eq!(c.other().unwrap().id, 4);
        assert!(c.view == CardView::Edit);
    })
    .unwrap();
    wait_render(cx, &view, false);
    check_editor_frame(cx, handle.into());
    let normal = cx
        .update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            let normal = w.find("card-preview").bounds().size.width;
            w.click("card-zoom", cx);
            w.render_frame(cx);
            normal
        })
        .unwrap();
    wait_render(cx, &view, true);
    let enlarged = cx
        .update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            let frame = w.find("card-preview").bounds();
            assert!(frame.size.width > normal && frame.bottom() <= px(600.));
            let c = view.read(cx).cards.as_ref().unwrap();
            std::sync::Arc::downgrade(c.preview().unwrap())
        })
        .unwrap();
    cx.simulate_keystrokes(handle.into(), "escape");
    cx.update_window(handle.into(), |_, w, cx| {
        w.render_frame(cx);
        w.render_frame(cx);
        assert!(enlarged.upgrade().is_none());
        assert!(view.read(cx).cards.as_ref().unwrap().view == CardView::Edit);
    })
    .unwrap();
    let original_png = cx.update(|cx| {
        let output = view
            .read(cx)
            .cards
            .as_ref()
            .unwrap()
            .output
            .as_ref()
            .unwrap();
        std::sync::Arc::downgrade(&output.png)
    });
    // 同一个编辑器跨大窗口和高 DPI 屏幕，图片应按需升级，缩回后不再持有原尺寸纹理。
    for (width, height, dpi) in [(1420., 908., 1.), (930., 600., 2.)] {
        cx.simulate_window_resize(handle.into(), size(px(width), px(height)));
        cx.simulate_window_scale_factor_change(handle.into(), dpi);
        cx.update_window(handle.into(), |_, w, cx| w.render_frame(cx))
            .unwrap();
        wait_render(cx, &view, true);
        let texture = cx
            .update_window(handle.into(), |_, w, cx| {
                w.render_frame(cx);
                let c = view.read(cx).cards.as_ref().unwrap();
                assert!(c.view == CardView::Edit);
                assert!(std::sync::Arc::ptr_eq(
                    &c.output.as_ref().unwrap().png,
                    &original_png.upgrade().unwrap()
                ));
                let img = c.preview().unwrap();
                assert_eq!(img.size(0).width.0, 1600);
                std::sync::Arc::downgrade(img)
            })
            .unwrap();
        cx.simulate_window_resize(handle.into(), size(px(930.), px(600.)));
        cx.simulate_window_scale_factor_change(handle.into(), 1.);
        cx.update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            w.render_frame(cx);
            assert!(texture.upgrade().is_none());
            assert_eq!(
                view.read(cx)
                    .cards
                    .as_ref()
                    .unwrap()
                    .preview()
                    .unwrap()
                    .size(0)
                    .width
                    .0,
                800
            );
        })
        .unwrap();
    }
    cx.update_window(handle.into(), |_, w, cx| {
        w.render_frame(cx);
        w.click(("card-color", 2usize), cx);
        let c = view.read(cx).cards.as_ref().unwrap();
        assert!(c.preview().is_some() && !c.ready() && c.output.is_none());
        w.render_frame(cx);
        w.click("card-anon", cx);
        let c = view.read(cx).cards.as_ref().unwrap();
        assert!(c.preview().is_none() && c.output.is_none());
        view.update(cx, |s, cx| {
            // 模拟自动刷新和快速切换模板，过时任务的返回值不应重置编辑器。
            s.dashboard.selected = Some(3);
            for template in [
                Template::Fc,
                Template::Compare,
                Template::Simple,
                Template::Daily,
            ] {
                s.edit_card(
                    |o| {
                        o.backdrop = Backdrop::Gradient;
                        o.palette = Palette::Aqua;
                        o.layout = Layout::Mirrored;
                        o.template = template;
                    },
                    cx,
                );
            }
            s.save_card(cx);
        });
    })
    .unwrap();
    wait_render(cx, &view, false);
    let (png, texture) = cx
        .update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            let bounds = w.find("card-preview").bounds();
            assert!(bounds.left() > px(0.) && bounds.right() <= px(930.));
            let editor = view.read(cx).cards.as_ref().unwrap();
            assert_eq!(editor.play().id, 1);
            assert!(editor.options.anonymous);
            assert_eq!(editor.options.template, Template::Daily);
            let result = editor.output.as_ref().unwrap();
            let pair = (
                std::sync::Arc::downgrade(&result.png),
                std::sync::Arc::downgrade(&result.image),
            );
            w.click("copy-card", cx);
            w.click("save-card", cx);
            pair
        })
        .unwrap();
    let file = temp.path().join("test");
    cx.simulate_new_path_selection(|_| Some(file.clone()));
    cx.run_until_parked();
    let data = std::fs::read(file.with_extension("png")).unwrap();
    assert_eq!(data, png.upgrade().unwrap().bytes);
    let img = image::load_from_memory(&data).unwrap();
    assert_eq!((img.width(), img.height()), (1600, 900));
    cx.update_window(handle.into(), |_, w, cx| {
        w.render_frame(cx);
        w.click("save-card", cx);
        view.update(cx, |s, cx| s.navigate(Tab::Speed, cx));
        w.render_frame(cx);
        w.render_frame(cx);
    })
    .unwrap();
    let stale = temp.path().join("late.png");
    cx.simulate_new_path_selection(|_| Some(stale.clone()));
    cx.run_until_parked();
    assert!(!stale.exists());
    assert!(png.upgrade().is_none() && texture.upgrade().is_none());
    cx.update_window(handle.into(), |_, w, _| w.remove_window())
        .unwrap();
}
