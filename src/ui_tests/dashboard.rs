//! 最近成绩、最佳 BP、长标题和窄窗口的个人页工具栏。
use super::*;

#[gpui_kit::test]
fn best_scores_and_recent_history_are_independent(cx: &mut TestAppContext) {
    use crate::profile::{self, Play, Source};
    cx.update(gpui_kit::init);
    for (w, h) in [(930., 600.), (1440., 900.)] {
        let mut view = None;
        let handle = cx.open_window(size(px(w), px(h)), |window, cx| {
            let content = cx.new(|cx| {
                let mut lib = Library::default();
                lib.catalog.ignore_config = true;
                let mut s = Studio::from_library(window, cx, Ok(lib), false);
                s.library.settings.onboarded = true;
                s.tab = Tab::Profile;
                let d = &mut s.dashboard;
                d.overview = Some(profile::compose("player", Source::Combined, None, &[]));
                d.best = Some(vec![Play {
                    id: 17,
                    pp: Some(456.),
                    passed: true,
                    rank: "A".into(),
                    ..Default::default()
                }]);
                d.selected = Some(0);
                d.chart_error = Some("test unavailable".into());
                s
            });
            view = Some(content.clone());
            Root::new(content, window, cx)
        });
        let view = view.unwrap();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(view.read(cx).dashboard.current().unwrap().id, 17);
            let best = window.find("profile-best");
            assert!(best.visible() && best.bounds().bottom() < px(h));
            window.click("profile-best", cx);
            assert!(view.read(cx).dashboard.best.is_some());
            window.click("profile-recent", cx);
            let d = &view.read(cx).dashboard;
            assert!(d.best.is_none() && d.current().is_none() && d.plays().is_empty());
            window.remove_window();
        })
        .unwrap();
    }
}

#[gpui_kit::test]
fn profile_fits_long_song_and_all_toolbar_actions(cx: &mut TestAppContext) {
    use crate::{
        performance::{Analysis, FailTimes},
        profile::{self, Play, Source},
    };
    cx.update(gpui_kit::init);
    // 侧栏在 1280 切换宽度，内容区在 1140 切换工具栏。覆盖两个断点的两侧。
    for width in [
        930., 1050., 1217., 1218., 1279., 1280., 1302., 1303., 1333., 1420., 1600.,
    ] {
        let mut view = None;
        let handle = cx.open_window(size(px(width), px(908.)), |window, cx| {
            let content = cx.new(|cx| {
                let mut lib = Library::default();
                lib.catalog.ignore_config = true;
                lib.settings.animations = width == 1333.;
                let mut s = Studio::from_library(window, cx, Ok(lib), false);
                s.library.settings.onboarded = true;
                s.tab = Tab::Profile;
                let mut overview = profile::compose("test", Source::Combined, None, &[]);
                overview.user.statistics = Some(profile::Stats::default());
                let mut p = Play {
                    id: 1,
                    mods: vec![serde_json::json!("HD")],
                    ended_at: "2026-01-10T12:00:00Z".into(),
                    ..Default::default()
                };
                p.beatmapset.title =
                    "A long song title with plenty of words to fill the score card".into();
                p.beatmapset.artist = "Artist".into();
                p.beatmapset.creator = "Mapper".into();
                p.beatmapset.favourite_count = 120;
                p.beatmapset.play_count = 100000;
                p.beatmap.id = 1234567;
                p.beatmap.version = "Extra Stage".into();
                p.beatmap.status = "loved".into();
                p.beatmap.playcount = 100000;
                p.beatmap.passcount = 5000;
                overview.plays.push(p);
                let d = &mut s.dashboard;
                d.overview = Some(overview);
                d.selected = Some(0);
                d.passed_only = false;
                d.analysis = Some(Analysis {
                    stars: 7.5,
                    density: vec![5; 100],
                    ..Default::default()
                });
                d.fail_times = Some(FailTimes {
                    fail: vec![1; 100],
                    exit: vec![3; 100],
                });
                s
            });
            view = Some(content.clone());
            Root::new(content, window, cx)
        });
        let view = view.unwrap();
        cx.update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            let profile = view.read(cx);
            assert_eq!(
                profile.search_field().entity_id(),
                profile.dashboard.input.entity_id()
            );
            let original_top = w.find("score-hero").bounds().top();
            if width == 930. {
                // 两层渐变应完整覆盖图片圆角的半透明像素，不能和图片再做一次相同的裁切。
                let hero = w.find("score-hero").bounds().scale(w.scale_factor());
                let shades = w
                    .painted_quads()
                    .into_iter()
                    .filter(|q| {
                        q.bounds == hero
                            && q.corner_radii == Default::default()
                            && q.content_mask.bounds.contains(&hero.origin)
                    })
                    .count();
                assert_eq!(shades, 2, "成绩封面的横向和纵向遮罩");
            }
            for extra_long in [false, true] {
                if extra_long {
                    view.update(cx, |s, cx| {
                        s.dashboard.local_issue = Some("本机成绩读取失败".repeat(20));
                        let p = &mut s.dashboard.overview.as_mut().unwrap().plays[0];
                        p.beatmapset.title = "長い曲名".repeat(60);
                        p.beatmap.version = "Extra difficulty".repeat(14);
                        p.beatmapset.creator = "mapper".repeat(40);
                        p.pp = Some(1843.53);
                        let analysis = s.dashboard.analysis.as_mut().unwrap();
                        analysis.pp = 1842.12;
                        analysis.fc = 2517.3;
                        analysis.perfect = 2902.;
                        cx.notify();
                    });
                    w.render_frame(cx);
                    assert!(
                        w.find("profile-status").bounds().right()
                            <= w.find("refresh-profile").bounds().left()
                    );
                }
                assert_eq!(w.find("score-hero").bounds().top(), original_top);
                let detail = &view.read(cx).dashboard.detail;
                assert!(
                    detail.bounds().right() <= px(width) && detail.bounds().size.width > px(0.),
                    "{width} {:?}",
                    detail.bounds()
                );
                assert_eq!(
                    detail.max_offset().x,
                    px(0.),
                    "horizontal overflow at {width}"
                );
                for id in [
                    "load-profile",
                    "local-profile",
                    "refresh-profile",
                    "import-replay",
                    "open-card",
                    "grade-badge",
                    "score-title",
                    "go-score",
                    "judgment-total",
                    "plots-pass-rate",
                ] {
                    let el = w.find(id);
                    assert!(
                        el.visible()
                            && el.bounds().right() <= px(width)
                            && el.bounds().size.width > px(0.),
                        "{width} {id} {el:?}"
                    );
                }
                let title = w.find("score-title").bounds();
                let unit = w.find("pp-unit").bounds();
                let fc = w.find("fc-explain").bounds();
                let ss = w.find("ss-estimate").bounds();
                assert!(
                    unit.right() < fc.left() && fc.right() < ss.left(),
                    "PP / FC / SS at {width}"
                );
                assert!(ss.right() < w.find("judgment-total").bounds().left());
                assert!(title.right() < w.find("grade-badge").bounds().left());
                assert!(title.right() < w.find("go-score").bounds().left());
                assert!(title.size.height <= px(60.5));
                if extra_long {
                    assert!(
                        title.size.height >= px(47.),
                        "expected two lines at {width} {title:?}"
                    );
                }
            }
            w.remove_window();
        })
        .unwrap();
    }
}
