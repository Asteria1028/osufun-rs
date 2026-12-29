use super::*;
use crate::lazer::practice::{Inventory, fixture, query::Page};
use crate::studio::practice::Menu;
use std::sync::{Arc, Mutex};

/// 使用真实的练习查询和视图，但与用户的磁盘封面及原生图片线程隔离。
/// GPUI 的确定性调度器不能接收来自 std::thread 的回调。
fn practice_studio(
    w: &mut gpui_kit::Window,
    cx: &mut gpui_kit::Context<Studio>,
    lib: Library,
) -> Studio {
    let mut s = Studio::from_library(w, cx, Ok(lib), false);
    s.images.isolate_cover_cache();
    s.library.settings.onboarded = true;
    s.tab = Tab::Practice;
    s
}

#[gpui_kit::test]
fn practice_history_filters_and_close_release_the_database(cx: &mut TestAppContext) {
    use crate::lazer::practice::query::WITH_CLIPS;
    use crate::preview::recording::clips::{ChartKey, Clip};
    cx.update(gpui_kit::init);
    for (width, height) in [(930., 600.), (930., 725.), (1280., 600.), (1420., 908.)] {
        let temp = tempfile::tempdir().unwrap();
        let db = Arc::new(Mutex::new(fixture(temp.path()).unwrap()));
        let weak = Arc::downgrade(&db);
        let mut view = None;
        let handle = cx.open_window(size(px(width), px(height)), |window, cx| {
            let content = cx.new(|cx| {
                let mut lib = Library {
                    data_dir: Some(temp.path().join("no-client")),
                    ..Default::default()
                };
                lib.settings.animations = false;
                let key = ChartKey::new(&format!("{:064x}", 2), 0).unwrap();
                lib.clips
                    .add(Clip::new(key, 1000., 2600.).unwrap())
                    .unwrap();
                lib.catalog.ignore_config = true;
                let mut s = practice_studio(window, cx, lib);
                s.practice.accounts = db.lock().unwrap().accounts().unwrap();
                s.practice.filter.actor = "id:42".into();
                s.practice.db = Some(db);
                s.practice.inventory = Some(Inventory {
                    maps: 400,
                    scores: 320,
                    ..Default::default()
                });
                s.query_practice(false, cx);
                s
            });
            view = Some(content.clone());
            Root::new(content, window, cx)
        });
        let view = view.unwrap();
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(view.read(cx).practice.rows.total, 300);
            assert!(w.try_find("practice-previous").is_none());
            assert!(w.try_find("practice-highest").is_none());
            for id in [
                "practice-replay",
                "practice-index",
                "practice-refresh",
                "practice-rebuild",
                "practice-reset",
                "practice-detail",
                "practice-attributes",
                "practice-add-list",
                "practice-similar",
                "practice-skills",
            ] {
                let b = w.find(id);
                let r = b.bounds();
                assert!(
                    b.visible()
                        && r.left() >= px(0.)
                        && r.right() <= px(width)
                        && r.bottom() <= px(height),
                    "{id} {width} {height} {r:?}"
                );
            }
            let skills = w.find("practice-skills").bounds();
            assert!(skills.top() >= w.find("practice-detail").bounds().bottom());
            assert!(skills.bottom() < w.find("practice-replay").bounds().top());
            w.click(("practice-item", 1usize), cx);
            assert_eq!(
                view.read(cx).practice.selected.as_ref().unwrap().score_key,
                2
            );
            assert!(w.find("practice-clips").visible());
            assert!(w.find("practice-clips").bounds().right() <= px(width));
            let stars = w.find("practice-base-stars").bounds();
            let mods = w.find("practice-mods").bounds();
            assert!(stars.right() < mods.left() && mods.size.width > px(24.));
            w.click(("practice-choice", Menu::Result as usize), cx);
            w.click(("practice-option", WITH_CLIPS), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(view.read(cx).practice.rows.total, 2);
            assert!(w.find("practice-clips").visible());
            assert!(w.find("practice-previous").visible());
            assert!(w.find("practice-previous").bounds().right() <= px(width));
            assert!(w.try_find("practice-highest").is_none());
            assert!(w.find("practice-reset").bounds().right() <= px(width));
            // 真实曲库中对照录像和满连收益可能同时返回，不能让新增的第二行把操作挤出首屏。
            view.update(cx, |s, cx| {
                let row = s.practice.selected.as_mut().unwrap();
                row.pp = Some(125.4);
                row.fc = Some(299.9);
                row.place = Some(100);
                row.gain = Some(1.25);
                cx.notify();
            });
            w.render_frame(cx);
            let detail = w.find("practice-detail").bounds();
            if height < 744. {
                assert!(w.find("practice-weighted-gain").visible());
            }
            for id in ["practice-add-list", "practice-similar", "practice-skills"] {
                let b = w.find(id).bounds();
                assert!(
                    b.left() >= detail.left()
                        && b.right() <= detail.right()
                        && b.top() >= detail.bottom()
                        && b.bottom() < w.find("practice-replay").bounds().top()
                        && b.size.width >= px(72.),
                    "{id} {width}×{height} {b:?} {detail:?}"
                );
            }
            w.click(("practice-item", 1usize), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            assert!(w.try_find("practice-previous").is_none());
            assert!(w.find("practice-highest").visible());
            assert!(w.find("practice-highest").bounds().right() <= px(width));
            w.click(("practice-choice", Menu::Result as usize), cx);
            w.click(("practice-option", 0usize), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(view.read(cx).practice.rows.total, 300);
            w.click(("practice-choice", Menu::User as usize), cx);
            w.click(("practice-account", 1usize), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(view.read(cx).practice.rows.total, 19);
            w.click(("practice-page", Page::Near as usize), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(view.read(cx).practice.filter.page, Page::Near);
            assert!(w.find("practice-fc").visible());
            let last = w.find(("practice-choice", Menu::Sort as usize)).bounds();
            assert!(last.right() <= px(width), "{last:?}");
            w.click(("practice-choice", Menu::Range as usize), cx);
            assert!(w.find("practice-apply").visible());
            w.render_frame(cx);
            let details = w.find("practice-detail").bounds();
            for id in ["practice-add-list", "practice-similar", "practice-skills"] {
                let action = w.find(id).bounds();
                assert!(
                    action.top() >= details.bottom()
                        && action.bottom() < px(height)
                        && action.size.height >= px(29.),
                    "{id} {action:?}, {details:?}"
                );
            }
            w.click("practice-apply", cx);
            w.click(("practice-page", Page::Growth as usize), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            assert!(w.find("practice-growth").visible());
            let p = &view.read(cx).practice;
            let g = p.growth.as_ref().unwrap();
            let day = g.selected(p.growth_day);
            if g.latest.is_some() {
                assert!(g.day(day).plays > 0);
                assert!(w.find("growth-history").visible());
                w.click("growth-history", cx);
                assert_eq!(view.read(cx).practice.filter.day, Some(day));
            }
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            if let Some(day) = view.read(cx).practice.filter.day {
                assert_eq!(view.read(cx).practice.filter.page, Page::History);
                assert!(
                    view.read(cx)
                        .practice
                        .rows
                        .rows
                        .iter()
                        .all(|r| r.date.starts_with(&day.to_string()))
                );
            }
            w.click(("practice-page", Page::Library as usize), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(view.read(cx).practice.rows.total, 400);
            view.update(cx, |s, cx| {
                s.practice_range(&(390..400), cx);
                if width == 930. {
                    s.query_practice(true, cx);
                    s.library.settings.network.preference = crate::network::Preference::Official;
                    s.hub.loading_vault = true;
                    s.clear_search(w, cx);
                    assert!(s.tab == Tab::Discover);
                } else {
                    s.navigate(Tab::Speed, cx);
                }
            });
            w.render_frame(cx);
            w.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update(|cx| assert!(view.read(cx).practice.rows.rows.is_empty()));
        assert!(weak.upgrade().is_none());
        cx.update_window(handle.into(), |_, w, _| w.remove_window())
            .unwrap();
    }
}

#[cfg(all(test, feature = "ui-tests"))]
#[gpui_kit::test]
fn practice_stats_fit_measure_and_link_to_library(cx: &mut gpui_kit::TestAppContext) {
    use crate::lazer::practice::stats::Disk;
    use gpui_kit::{base::Root, test::TestWindowExt};
    use std::{
        fs,
        sync::{Arc, Mutex},
    };
    cx.update(gpui_kit::init);
    for (width, height) in [(930., 600.), (1420., 908.)] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("files/a/aa");
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("a".repeat(64)), b"test").unwrap();
        let db = Arc::new(Mutex::new(fixture(dir.path()).unwrap()));
        let mut view = None;
        let handle = cx.open_window(size(px(width), px(height)), |window, cx| {
            let content = cx.new(|cx| {
                let mut lib = Library {
                    data_dir: Some(dir.path().join("no-client")),
                    ..Default::default()
                };
                lib.settings.animations = false;
                lib.catalog.ignore_config = true;
                let mut s = practice_studio(window, cx, lib);
                s.practice.accounts = db.lock().unwrap().accounts().unwrap();
                s.practice.filter.actor = "id:42".into();
                s.practice.filter.page = Page::Stats;
                s.practice.db = Some(db);
                s.query_practice(false, cx);
                s
            });
            view = Some(content.clone());
            Root::new(content, window, cx)
        });
        let view = view.unwrap();
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            let stats = view.read(cx).practice.stats.as_ref().unwrap();
            assert_eq!(stats.total, 400);
            assert!(matches!(stats.disk, Disk::Idle));
            for id in [
                ("stats-summary", 4usize),
                ("stats-stars", 8),
                ("stats-bpm", 8),
                ("stats-creator", 0),
            ] {
                let element = w.find(id);
                let bounds = element.bounds();
                assert!(
                    element.visible()
                        && bounds.right() <= px(width)
                        && bounds.left() >= px(0.)
                        && bounds.bottom() <= px(height),
                    "{id:?} {width}×{height} {bounds:?}"
                );
            }
            assert!(w.find("stats-disk").visible());
            w.click("stats-disk", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            let stats = view.read(cx).practice.stats.as_ref().unwrap();
            assert!(matches!(&stats.disk, Disk::Ready(u) if u.files==1 && u.bytes==4));
            w.click(("stats-stars", 5usize), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            let p = &view.read(cx).practice;
            assert_eq!(p.filter.page, Page::Library);
            assert_eq!(p.rows.total, 200);
            assert!(
                p.rows
                    .rows
                    .iter()
                    .all(|row| (5.0..6.0).contains(&row.map.stars))
            );
            w.remove_window();
        })
        .unwrap();
    }
}

#[gpui_kit::test]
fn skills_does_not_lose_selected_difficulty_to_search_clear(cx: &mut TestAppContext) {
    use crate::lazer::practice::skills::tests::install;
    cx.update(gpui_kit::init);
    for (width, height) in [(930., 600.), (1420., 908.)] {
        let root = tempfile::tempdir().unwrap();
        let db = fixture(root.path()).unwrap();
        for (key, stars, speed) in [(1, 8.5, 100), (2, 7.7, 125), (3, 8.5, 104), (4, 9.0, 92)] {
            install(&db, key, stars, speed).unwrap();
        }
        let mut view = None;
        let handle = cx.open_window(size(px(width), px(height)), |w, cx| {
            let content = cx.new(|cx| {
                let mut lib = Library {
                    data_dir: Some(root.path().join("no-client")),
                    ..Default::default()
                };
                lib.settings.animations = false;
                lib.catalog.ignore_config = true;
                let mut s = practice_studio(w, cx, lib);
                s.practice.accounts = db.accounts().unwrap();
                s.practice.db = Some(Arc::new(Mutex::new(db)));
                s.practice.filter.actor = "id:42".into();
                s.practice.filter.page = Page::Library;
                s.practice.filter.text = "northern lights".into();
                s.library.tapping.history.push(crate::tapping::Record {
                    seconds: 5,
                    total: 2,
                    peak: 1,
                    ..Default::default()
                });
                s.practice
                    .search
                    .update(cx, |f, cx| f.set_value("northern lights", w, cx));
                s.query_practice(false, cx);
                s
            });
            view = Some(content.clone());
            Root::new(content, w, cx)
        });
        let view = view.unwrap();
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(view.read(cx).practice.rows.total, 400);
            assert!(w.find("practice-skills").visible());
            w.click("practice-skills", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            let data = view.read(cx).practice.skills.as_ref().unwrap();
            assert_eq!(data.peak, Some(1.));
            assert!(data.picks.is_empty());
            let retry = w.find("skills-chart-speed");
            assert!(retry.visible() && retry.bounds().bottom() <= px(height));
            w.click("skills-chart-speed", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            let p = &view.read(cx).practice;
            let data = p.skills.as_ref().unwrap();
            assert_eq!(view.read(cx).library.tapping.history[0].peak, 1);
            assert_eq!(data.peak, None);
            assert!(w.try_find("skills-chart-speed").is_none());
            assert_eq!(data.picks.len(), 3);
            assert!(w.find("skills-back").visible());
            assert!(w.find("skills-summary").visible());
            let edge = w.find("practice-skills-view").bounds().right();
            for id in ["skills-summary", "skills-recommend"] {
                assert!(
                    w.find(id).bounds().right() + px(14.) <= edge,
                    "{id} {width}"
                );
            }
            let row = w.find(("skills-map", 0usize));
            assert!(row.visible() && row.bounds().right() <= px(width));
            w.click(("skills-map", 0usize), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            let p = &view.read(cx).practice;
            assert!(p.skills.is_none() && !p.analyzing && p.filter.text.is_empty());
            assert_eq!(p.rows.total, 1);
            assert_eq!(p.selected.as_ref().unwrap().map.key, 2);
            w.remove_window();
        })
        .unwrap();
    }
}

#[gpui_kit::test]
fn practice_account_grid_only_mounts_visible_rows_and_searches_name_or_id(cx: &mut TestAppContext) {
    use crate::lazer::practice::query::Account;
    use gpui_kit::component::input::InputEvent;
    cx.update(gpui_kit::init);
    for (width, height) in [(930., 600.), (1420., 908.)] {
        let dir = tempfile::tempdir().unwrap();
        let mut view = None;
        let handle = cx.open_window(size(px(width), px(height)), |w, cx| {
            let entity = cx.new(|cx| {
                let mut lib = Library {
                    data_dir: Some(dir.path().join("no-client")),
                    ..Default::default()
                };
                lib.settings.animations = false;
                lib.catalog.ignore_config = true;
                let mut s = practice_studio(w, cx, lib);
                let db = fixture(dir.path()).unwrap();
                s.practice.accounts = (0..10_000)
                    .map(|n| Account {
                        actor: format!("id:{}", n + 500),
                        id: n + 500,
                        name: format!("Guest {n}"),
                        plays: 11,
                    })
                    .collect();
                s.practice.accounts.push(Account {
                    actor: "id:42".into(),
                    id: 42,
                    name: "Local Challenger".into(),
                    plays: 300,
                });
                s.practice.select_account(0);
                s.practice.db = Some(Arc::new(Mutex::new(db)));
                s
            });
            view = Some(entity.clone());
            Root::new(entity, w, cx)
        });
        let view = view.unwrap();
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            w.click(("practice-choice", Menu::User as usize), cx);
            w.render_frame(cx);
            w.render_frame(cx);
            assert!(w.find("practice-find-actor").visible());
            assert!(w.find(("practice-account", 0usize)).visible());
            assert!(w.try_find(("practice-account", 32usize)).is_none());
            assert!(w.try_find(("practice-account", 10_000usize)).is_none());
            view.read(cx)
                .practice
                .account_scroll
                .scroll_to_item(100, gpui_kit::ScrollStrategy::Center);
            w.render_frame(cx);
            w.render_frame(cx);
            assert!(w.try_find(("practice-account", 0usize)).is_none());
        })
        .unwrap();
        for (query, expected) in [
            ("nobody here", 0),
            ("chaLLenGer", 1),
            ("", 10_001),
            ("#42", 1),
        ] {
            cx.update_window(handle.into(), |_, w, cx| {
                view.read(cx)
                    .practice
                    .account_search
                    .clone()
                    .update(cx, |input, cx| {
                        input.set_value(query, w, cx);
                        cx.emit(InputEvent::Change);
                    });
            })
            .unwrap();
            cx.run_until_parked();
            cx.update_window(handle.into(), |_, w, cx| {
                w.render_frame(cx);
                let p = &view.read(cx).practice;
                assert_eq!(
                    p.account_matches
                        .as_ref()
                        .map_or(p.accounts.len(), Vec::len),
                    expected
                );
                assert_eq!(p.filter.actor, "id:500");
                if expected == 1 {
                    let option = w.find(("practice-account", 10_000usize));
                    assert!(option.visible() && option.bounds().right() <= px(width));
                }
            })
            .unwrap();
        }
        cx.update_window(handle.into(), |_, w, cx| {
            w.click(("practice-account", 10_000usize), cx)
        })
        .unwrap();
        cx.run_until_parked();
        cx.update(|cx| {
            let p = &view.read(cx).practice;
            assert_eq!(p.account().unwrap().id, 42);
            assert_eq!(p.rows.total, 300);
            assert!(p.menu.is_none());
            assert!(p.account_matches.is_none());
        });
        cx.update_window(handle.into(), |_, w, _| w.remove_window())
            .unwrap();
    }
}

#[gpui_kit::test]
fn practice_clip_manager_virtualizes_and_refreshes_the_history_filter(cx: &mut TestAppContext) {
    use crate::lazer::practice::query::WITH_CLIPS;
    use crate::preview::recording::clips::{ChartKey, Clip};
    cx.update(gpui_kit::init);
    for (width, height) in [(930., 600.), (1420., 908.)] {
        let dir = tempfile::tempdir().unwrap();
        let db = Arc::new(Mutex::new(fixture(dir.path()).unwrap()));
        let weak = Arc::downgrade(&db);
        let make = |n: usize, mode, start| {
            let key = ChartKey::new(&format!("{n:064x}"), mode).unwrap();
            Clip::new(key, start, start + 400.).unwrap()
        };
        let first = make(2, 0, 1234.25);
        let missing = make(501, 2, 5120.);
        let mut view = None;
        let handle = cx.open_window(size(px(width), px(height)), |w, cx| {
            let entity = cx.new(|cx| {
                let mut lib = Library {
                    data_dir: Some(dir.path().join("no-client")),
                    ..Default::default()
                };
                lib.settings.animations = false;
                lib.catalog.ignore_config = true;
                lib.clips.add(first).unwrap();
                // 只有第一条属于标准模式。中间均为同一份标准谱的转谱，最后一项缺图。
                for i in 0..1022 {
                    let clip = make(210 + i / 32, 3, (i % 32) as f32 * 600.);
                    lib.clips.add(clip).unwrap();
                }
                lib.clips.add(missing).unwrap();
                let mut s = practice_studio(w, cx, lib);
                s.practice.accounts = db.lock().unwrap().accounts().unwrap();
                s.practice.filter.actor = "id:42".into();
                s.practice.filter.page = Page::History;
                s.practice.filter.result = WITH_CLIPS;
                s.practice.db = Some(db);
                s.practice.inventory = Some(Inventory {
                    maps: 400,
                    scores: 320,
                    ..Default::default()
                });
                s.query_practice(false, cx);
                s
            });
            view = Some(entity.clone());
            Root::new(entity, w, cx)
        });
        let view = view.unwrap();
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(view.read(cx).practice.rows.total, 2);
            for id in ["practice-manage-clips", "practice-rebuild"] {
                let b = w.find(id);
                assert!(b.visible() && b.bounds().right() <= px(width));
            }
            w.click("practice-manage-clips", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            w.render_frame(cx);
            let panel = view.read(cx).practice.clips.as_ref().unwrap();
            assert_eq!(panel.rows.len(), 1024);
            assert_eq!(panel.rows[0].clip, first);
            assert_eq!(panel.rows[1023].clip, missing);
            assert!(w.find(("practice-clip-remove", 0usize)).visible());
            assert!(w.try_find(("practice-clip-remove", 100usize)).is_none());
            w.click("practice-clips-unmatched", cx);
            w.render_frame(cx);
            w.render_frame(cx);
            let last = w.find(("practice-clip-remove", 1023usize));
            assert!(last.visible() && last.bounds().bottom() <= px(height));
            w.click(("practice-clip-remove", 1023usize), cx);
            w.click(("practice-clip-cancel", 1023usize), cx);
            assert!(view.read(cx).library.clips.contains(missing));
            let panel = view.read(cx).practice.clips.as_ref().unwrap();
            panel
                .scroll
                .scroll_to_item(0, gpui_kit::ScrollStrategy::Top);
            w.render_frame(cx);
            w.render_frame(cx);
            w.click(("practice-clip-remove", 0usize), cx);
            assert!(view.read(cx).library.clips.contains(first));
            let confirm = w.find(("practice-clip-confirm", 0usize));
            assert!(confirm.visible() && confirm.bounds().right() <= px(width));
            w.click(("practice-clip-confirm", 0usize), cx);
            assert!(!view.read(cx).library.clips.contains(first));
            assert_eq!(view.read(cx).library.clips.all().len(), 1023);
            w.click("practice-clips-back", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, w, cx| {
            let p = &view.read(cx).practice;
            assert!(p.clips.is_none());
            assert_eq!(p.filter.result, WITH_CLIPS);
            assert_eq!(p.rows.total, 0);
            // 匹配操作刚入队就离开，晚到的结果不能重新打开管理页。
            view.update(cx, |s, cx| {
                s.open_practice_clips(cx);
                s.navigate(Tab::Speed, cx);
            });
            w.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update(|cx| assert!(view.read(cx).practice.clips.is_none()));
        assert!(weak.upgrade().is_none());
        cx.update_window(handle.into(), |_, w, _| w.remove_window())
            .unwrap();
    }
}

#[gpui_kit::test]
fn practice_clip_manager_can_remove_the_last_clip_without_any_database(cx: &mut TestAppContext) {
    use crate::preview::recording::clips::{ChartKey, Clip};
    cx.update(gpui_kit::init);
    let dir = tempfile::tempdir().unwrap();
    let mut view = None;
    let handle = cx.open_window(size(px(930.), px(600.)), |w, cx| {
        let entity = cx.new(|cx| {
            let mut lib = Library {
                data_dir: Some(dir.path().join("no-client")),
                ..Default::default()
            };
            lib.settings.animations = false;
            lib.catalog.ignore_config = true;
            let key = ChartKey::new(&"a".repeat(64), 1).unwrap();
            lib.clips.add(Clip::new(key, 123., 450.).unwrap()).unwrap();
            practice_studio(w, cx, lib)
        });
        view = Some(entity.clone());
        Root::new(entity, w, cx)
    });
    let view = view.unwrap();
    cx.run_until_parked();
    cx.update_window(handle.into(), |_, w, cx| {
        w.render_frame(cx);
        assert!(w.find("practice-manage-clips").visible());
        w.click("practice-manage-clips", cx);
        w.render_frame(cx);
        assert!(view.read(cx).practice.clips.as_ref().unwrap().offline);
        w.click(("practice-clip-remove", 0usize), cx);
        w.click(("practice-clip-confirm", 0usize), cx);
        assert!(view.read(cx).library.clips.all().is_empty());
        w.click("practice-clips-back", cx);
        assert!(view.read(cx).practice.clips.is_none());
        w.render_frame(cx);
        assert!(w.try_find("practice-manage-clips").is_none());
        w.remove_window();
    })
    .unwrap();
}

#[gpui_kit::test]
fn practice_clips_lead_to_available_replays_or_only_the_selected_version(cx: &mut TestAppContext) {
    use crate::{
        lazer::practice::query::{WITH_CLIPS, WITH_REPLAY},
        preview::recording::clips::{ChartKey, Clip},
    };
    cx.update(gpui_kit::init);
    let dir = tempfile::tempdir().unwrap();
    let mut view = None;
    let handle = cx.open_window(size(px(930.), px(600.)), |w, cx| {
        let content = cx.new(|cx| {
            let mut lib = Library {
                data_dir: Some(dir.path().join("no-client")),
                ..Default::default()
            };
            lib.catalog.ignore_config = true;
            lib.settings.animations = false;
            let mut s = practice_studio(w, cx, lib);
            let db = fixture(dir.path()).unwrap();
            s.practice.accounts = db.accounts().unwrap();
            s.practice.filter.actor = "id:42".into();
            s.practice.db = Some(Arc::new(Mutex::new(db)));
            s.practice.filter.page = Page::Library;
            s.query_practice(false, cx);
            s
        });
        view = Some(content.clone());
        Root::new(content, w, cx)
    });
    let view = view.unwrap();
    cx.run_until_parked();
    cx.update_window(handle.into(), |_, w, cx| {
        w.render_frame(cx);
        w.click("practice-manage-clips", cx);
        w.render_frame(cx);
        w.click("practice-find-replays", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle.into(), |_, w, cx| {
        w.render_frame(cx);
        let p = &view.read(cx).practice;
        assert_eq!(p.filter.page, Page::History);
        assert_eq!(p.filter.result, WITH_REPLAY);
        assert!(p.rows.total > 0 && p.rows.rows.iter().all(|r| r.replay));
        view.update(cx, |s, cx| {
            for id in [2, 5] {
                let key = ChartKey::new(&format!("{id:064x}"), 0).unwrap();
                s.library
                    .clips
                    .add(Clip::new(key, 1000., 3000.).unwrap())
                    .unwrap();
            }
            cx.notify();
        });
        w.render_frame(cx);
        w.click("practice-manage-clips", cx);
    })
    .unwrap();
    cx.run_until_parked();
    let chosen = cx
        .update_window(handle.into(), |_, w, cx| {
            w.render_frame(cx);
            let key = view.read(cx).practice.clips.as_ref().unwrap().rows[0]
                .clip
                .chart;
            w.click(("practice-clip-find", 0usize), cx);
            key
        })
        .unwrap();
    cx.run_until_parked();
    cx.update_window(handle.into(), |_, w, cx| {
        w.render_frame(cx);
        let p = &view.read(cx).practice;
        assert!(p.clips.is_none());
        assert_eq!(p.filter.result, WITH_CLIPS);
        assert_eq!(p.filter.clip_chart, Some(chosen));
        let action = w.find("practice-clips");
        assert!(action.visible() && action.bounds().right() <= px(930.));
        assert!(
            p.rows.total > 0
                && p.rows
                    .rows
                    .iter()
                    .all(|r| r.clip_key == Some(chosen) && r.replay)
        );
        w.click("practice-reset", cx);
        assert!(view.read(cx).practice.filter.clip_chart.is_none());
        w.remove_window();
    })
    .unwrap();
}
