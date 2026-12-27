//! 历史成绩跟随最近一局。检查只读取 Realm 的成绩表版本，既不启动播放器，
//! 也不打开第二个练习索引。浏览旧成绩时保留原列表，回到首项后再合并更新。
use super::*;
use crate::lazer::scores::Revision;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Wait,
    Check,
    Refresh,
}

impl Practice {
    fn follows_latest(&self) -> bool {
        self.filter.sort == 0
            && self.filter.day.is_none()
            && self.menu.is_none()
            && self.request.is_none()
            && self.opening.is_none()
            && !self.projecting
            && self.selected.as_ref().is_none_or(|row| row.index == 0)
            && self.list.0.borrow().base_handle.offset().y >= px(-0.5)
            && self.details.offset().y >= px(-0.5)
    }
}

impl Studio {
    fn practice_action(&self) -> Action {
        let p = &self.practice;
        if self.tab != Tab::Practice
            || !self.library.settings.live
            || self.images.hidden
            || self.preview.is_open()
            || self.movies.show
            || !matches!(p.filter.page, Section::History | Section::Near)
            || p.scanning
            || p.searching
            || p.canceled
            || p.error.is_some()
            || p.clips.is_some()
            || p.analyzing
            || p.skills.is_some()
            || p.completing
            || p.ranking.is_some()
        {
            Action::Wait
        } else if !p.has_updates {
            Action::Check
        } else if p.follows_latest() {
            Action::Refresh
        } else {
            Action::Wait
        }
    }

    pub(super) fn watch_practice(&mut self, cx: &mut Context<Self>) {
        let p = &mut self.practice;
        if !self.library.settings.live
            || self.tab != Tab::Practice
            || !matches!(p.filter.page, Section::History | Section::Near)
        {
            p.watch = None;
            return;
        }
        if p.watch.is_some() {
            return;
        }
        let (Some(root), Some(mut stamp), Some(db)) = (
            p.library_root.clone(),
            p.inventory.as_ref().and_then(|i| i.revision),
            p.db.as_ref(),
        ) else {
            return;
        };
        let root = Arc::new(root);
        let current = Arc::downgrade(db);
        let interval = Duration::from_millis(self.library.settings.refresh_ms);
        p.watch = Some(cx.spawn(async move |view, cx| {
            let mut delay = interval;
            loop {
                cx.background_executor().timer(delay).await;
                delay = interval;
                let Ok(action) = view.read_with(cx, |s, _| s.practice_action()) else {
                    break;
                };
                if action == Action::Wait {
                    continue;
                }
                if action == Action::Check {
                    let path = root.clone();
                    let seen = cx
                        .background_executor()
                        .spawn(async move { Revision::current(&path) })
                        .await;
                    // 游戏正写入或暂时无法访问时保留当前结果，下轮重试，不连续弹错误提示。
                    if !matches!(seen, Ok(revision) if revision != stamp) {
                        continue;
                    }
                }
                let Ok(pending) = view.update(cx, |s, cx| {
                    let p = &mut s.practice;
                    if !p.has_updates {
                        p.has_updates = true;
                        cx.notify();
                    }
                    (s.practice_action() == Action::Refresh)
                        .then(|| (s.practice.epoch, s.practice.cancel.clone()))
                }) else {
                    break;
                };
                let Some((epoch, cancel)) = pending else {
                    continue;
                };
                // 同一连接增量更新，只有快照复核通过才提交。写入冲突时留住原列表，
                // 失败后降低重试频率，避免对暂不可用的曲库反复扫描。
                let db = current.clone();
                let result: Result<_> = cx
                    .background_executor()
                    .spawn(async move {
                        let db = db.upgrade().context("练习室已关闭")?;
                        let mut store =
                            db.lock().map_err(|_| anyhow::anyhow!("请重新打开练习室"))?;
                        ensure!(!cancel.load(Ordering::Acquire), "已取消");
                        let info = store.refresh(false, &cancel)?;
                        ensure!(!cancel.load(Ordering::Acquire), "已取消");
                        let accounts = store.accounts()?;
                        let root = store.root().to_path_buf();
                        drop(store);
                        Ok((info, accounts, crate::profile::detect_at(&root).name))
                    })
                    .await;
                let Ok((info, accounts, detected)) = result else {
                    delay = interval.max(Duration::from_secs(5));
                    continue;
                };
                let Ok(()) = view.update(cx, |s, cx| {
                    // 同步期间可能切换了排序、账号或选中了旧局，等重新回到顶部再展示。
                    if s.practice.epoch != epoch || s.practice_action() != Action::Refresh {
                        return;
                    }
                    let (name, id) = s.practice_identity(detected);
                    let p = &mut s.practice;
                    stamp = info.revision.unwrap_or(stamp);
                    p.replace_accounts(accounts, &name, id);
                    p.inventory = Some(info);
                    p.has_updates = false;
                    p.best = None;
                    s.query_practice(false, cx);
                }) else {
                    break;
                };
            }
        }));
    }
}

#[cfg(all(test, feature = "ui-tests"))]
mod tests {
    use super::{Action, Arc, Duration, Inventory, Menu, Mutex, Revision, Section, Studio, Tab};
    use crate::{
        download::Library,
        lazer::{practice::fixture, scores::write_test_revision},
    };
    use gpui_kit::{AppContext, TestAppContext, base::Root, px, size, test::TestWindowExt};

    #[gpui_kit::test]
    fn practice_live_notices_new_records_without_replacing_selection(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write_test_revision(root, 1).unwrap();
        let revision = Revision::current(root).unwrap();
        let db = Arc::new(Mutex::new(fixture(root).unwrap()));
        let weak = Arc::downgrade(&db);
        let mut view = None;
        let window = cx.open_window(size(px(930.), px(600.)), |window, cx| {
            let content = cx.new(|cx| {
                let mut lib = Library {
                    data_dir: Some(root.to_owned()),
                    ..Default::default()
                };
                lib.settings.animations = false;
                lib.catalog.ignore_config = true;
                let mut s = Studio::from_library(window, cx, Ok(lib), false);
                s.library.settings.onboarded = true;
                s.library.settings.live = true;
                s.library.settings.refresh_ms = 1000;
                s.tab = Tab::Practice;
                s.images.isolate_cover_cache();
                s.images.hidden = false;
                let p = &mut s.practice;
                p.accounts = db.lock().unwrap().accounts().unwrap();
                p.filter.actor = "id:42".into();
                p.library_root = Some(root.to_owned());
                p.db = Some(db);
                p.inventory = Some(Inventory {
                    maps: 400,
                    scores: 320,
                    revision: Some(revision),
                    ..Default::default()
                });
                s.query_practice(false, cx);
                s
            });
            view = Some(content.clone());
            Root::new(content, window, cx)
        });
        let view = view.unwrap();
        let tick = |cx: &mut TestAppContext| {
            cx.executor().advance_clock(Duration::from_millis(1001));
            cx.run_until_parked();
        };
        cx.run_until_parked();
        tick(cx);
        cx.update_window(window.into(), |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(view.read(cx).practice_action(), Action::Check);
            assert!(w.try_find("practice-updated").is_none());
            w.click(("practice-item", 1usize), cx);
            view.update(cx, |s, _| s.images.hidden = true);
        })
        .unwrap();
        write_test_revision(root, 2).unwrap();
        tick(cx);
        cx.update(|cx| {
            view.update(cx, |s, _| {
                assert!(!s.practice.has_updates);
                s.images.hidden = false;
            })
        });
        tick(cx);
        cx.update_window(window.into(), |_, w, cx| {
            w.render_frame(cx);
            assert!(w.find("practice-updated").visible());
            assert_eq!(view.read(cx).practice_action(), Action::Wait);
            assert_eq!(
                view.read(cx).practice.selected.as_ref().unwrap().score_key,
                2
            );
            view.update(cx, |s, _| s.practice.opening = Some(8));
        })
        .unwrap();
        tick(cx);
        cx.update_window(window.into(), |_, w, cx| {
            w.click(("practice-item", 0usize), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window.into(), |_, _, cx| {
            view.update(cx, |s, _| {
                assert_eq!(s.practice_action(), Action::Refresh);
                assert!(s.practice.opening.is_none());
                s.practice.opening = Some(9);
                assert_eq!(s.practice_action(), Action::Wait);
                s.practice.opening = None;
                s.practice.set_menu(Some(Menu::Result));
                assert_eq!(s.practice_action(), Action::Wait);
                s.practice.set_menu(None);
                s.practice.filter.sort = 1;
                assert_eq!(s.practice_action(), Action::Wait);
                s.practice.filter.sort = 0;
                s.library.settings.live = false;
                assert_eq!(s.practice_action(), Action::Wait);
                s.library.settings.live = true;
            });
        })
        .unwrap();
        // 已发现变化，但下次同步前文件暂时不可读。不能清空原先的成绩或跳到错误页。
        std::fs::write(root.join("client.realm"), b"incomplete").unwrap();
        tick(cx);
        cx.update(|cx| {
            let s = view.read(cx);
            assert!(s.practice.has_updates);
            assert!(s.practice.error.is_none());
            assert_eq!(s.practice.selected.as_ref().unwrap().score_key, 1);
        });
        write_test_revision(root, 2).unwrap();
        cx.executor().advance_clock(Duration::from_millis(5001));
        cx.run_until_parked();
        cx.update(|cx| {
            let s = view.read(cx);
            assert!(!s.practice.has_updates);
            assert_eq!(s.practice.inventory.as_ref().unwrap().scores, 3);
            assert_eq!(s.practice.filter.actor, "id:88");
            assert_eq!(s.practice.rows.total, 2);
            assert_eq!(s.practice.selected.as_ref().unwrap().score_key, 2);
            assert_eq!(s.practice_action(), Action::Check);
            assert!(Arc::ptr_eq(
                s.practice.db.as_ref().unwrap(),
                &weak.upgrade().unwrap()
            ));
        });
        // 另一局自动补传也会改变版本。未移开首行时直接更新，不用再点刷新按钮。
        write_test_revision(root, 3).unwrap();
        tick(cx);
        cx.update(|cx| {
            let s = view.read(cx);
            assert_eq!(
                s.practice.inventory.as_ref().unwrap().revision,
                Some(Revision::current(root).unwrap())
            );
            assert!(!s.practice.has_updates);
        });
        cx.update_window(window.into(), |_, _, cx| {
            view.update(cx, |s, cx| {
                s.practice.filter.page = Section::Library;
                s.query_practice(false, cx);
                assert!(s.practice.watch.is_none());
                s.practice.filter.page = Section::Near;
                s.query_practice(false, cx);
                assert!(s.practice.watch.is_some());
                s.practice.leave();
                assert!(!s.practice.has_updates && s.practice.watch.is_none());
            });
        })
        .unwrap();
        tick(cx);
        assert!(weak.upgrade().is_none());
        cx.update_window(window.into(), |_, w, _| w.remove_window())
            .unwrap();
    }
}
