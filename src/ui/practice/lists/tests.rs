//! 测试在临时清单与 GPUI 内存窗口内运行，不访问实际曲库。
use crate::{
    api::Set,
    download::Library,
    lazer::practice::{Inventory, fixture, query::Page},
    studio::{Studio, Tab},
};
use gpui_kit::{
    AppContext, Entity, TestAppContext, WindowHandle, base::Root, px, size, test::TestWindowExt,
};
use std::sync::{Arc, Mutex};

fn open(
    cx: &mut TestAppContext,
    width: f32,
    height: f32,
) -> (tempfile::TempDir, WindowHandle<Root>, Entity<Studio>) {
    cx.update(gpui_kit::init);
    let dir = tempfile::tempdir().unwrap();
    let store = fixture(dir.path()).unwrap();
    let a = store.create_list("热身").unwrap();
    store.add_maps(a, &(1..=150).collect::<Vec<_>>()).unwrap();
    store.create_list("挑战").unwrap();
    let mut view = None;
    let handle = cx.open_window(size(px(width), px(height)), |w, cx| {
        let content = cx.new(|cx| {
            let mut lib = Library {
                data_dir: Some(dir.path().join("missing")),
                favorites: vec![Set::from_id(2), Set::from_id(999)],
                ..Default::default()
            };
            lib.settings.animations = false;
            lib.catalog.ignore_config = true;
            let mut s = Studio::from_library(w, cx, Ok(lib), false);
            s.library.settings.onboarded = true;
            s.tab = Tab::Practice;
            s.practice.db = Some(Arc::new(Mutex::new(store)));
            s.practice.inventory = Some(Inventory {
                maps: 400,
                scores: 320,
                ..Default::default()
            });
            s.practice.filter.page = Page::Lists;
            s.show_practice_lists(cx);
            s
        });
        view = Some(content.clone());
        Root::new(content, w, cx)
    });
    cx.run_until_parked();
    (dir, handle, view.unwrap())
}

#[gpui_kit::test]
fn practice_lists_choose_a_target_before_writing_and_confirm_favorites(cx: &mut TestAppContext) {
    let (_dir, handle, view) = open(cx, 930., 600.);
    cx.update_window(handle.into(), |_, w, cx| {
        w.render_frame(cx);
        for id in [
            "practice-list-new",
            "practice-list-import",
            "practice-list-delete",
            "practice-list-export",
            "practice-list-favorites",
            "practice-list-all",
        ] {
            let b = w.find(id);
            let bounds = b.bounds();
            assert!(
                b.visible()
                    && bounds.left() >= px(0.)
                    && bounds.right() <= px(930.)
                    && bounds.bottom() <= px(600.),
                "{id} {bounds:?}"
            );
        }
        view.update(cx, |s, cx| s.add_to_practice_list(vec![1, 1, 0, 2], w, cx));
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle.into(), |_, w, cx| {
        w.render_frame(cx);
        let l = &view.read(cx).practice.lists;
        assert!(l.current.is_none());
        assert_eq!(l.pending, [1, 2]);
        assert_eq!(l.groups[0].total, 150);
        assert_eq!(l.groups[1].total, 0);
        w.click(("practice-group", 1usize), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle.into(), |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(view.read(cx).practice.lists.active().unwrap().total, 0);
        w.click("practice-list-confirm", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle.into(), |_, w, cx| {
        w.render_frame(cx);
        let l = &view.read(cx).practice.lists;
        assert!(l.pending.is_empty());
        assert_eq!(l.active().unwrap().total, 2);
        w.click("practice-list-favorites", cx);
        w.click("practice-list-cancel", cx);
        assert_eq!(view.read(cx).practice.lists.active().unwrap().total, 2);
        w.click("practice-list-favorites", cx);
        w.click("practice-list-confirm", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle.into(), |_, w, cx| {
        w.render_frame(cx);
        let l = &view.read(cx).practice.lists;
        assert_eq!(l.active().unwrap().missing, 1);
        assert!(l.entry(2).unwrap().set_only && l.entry(3).unwrap().set_only);
        assert!(w.find("practice-list-missing").visible());
        w.click("practice-list-missing", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle.into(), |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(view.read(cx).practice.missing, [999]);
        view.read(cx)
            .batch
            .clone()
            .update(cx, |input, cx| input.set_value("222", w, cx));
        w.click("practice-confirm-missing", cx);
        w.render_frame(cx);
        let s = view.read(cx);
        assert!(s.tab == Tab::Downloads && s.bulk.manual);
        assert!(w.find("batch-add").visible());
        assert_eq!(s.batch.read(cx).value().as_ref(), "222\n999");
        assert!(s.library.jobs.is_empty());
        w.remove_window();
    })
    .unwrap();
}

#[gpui_kit::test]
fn practice_lists_new_then_rename_requires_explicit_confirmation(cx: &mut TestAppContext) {
    let (_dir, handle, view) = open(cx, 930., 600.);
    cx.update_window(handle.into(), |_, w, cx| {
        w.render_frame(cx);
        w.click("practice-list-new", cx);
        let field = view.read(cx).practice.lists.name.clone();
        field.update(cx, |input, cx| input.set_value("小节专项", w, cx));
        w.click("practice-list-confirm", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle.into(), |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(
            view.read(cx).practice.lists.active().unwrap().name,
            "小节专项"
        );
        w.click("practice-list-rename", cx);
        let field = view.read(cx).practice.lists.name.clone();
        field.update(cx, |input, cx| input.set_value("取消的名称", w, cx));
        w.click("practice-list-cancel", cx);
        assert_eq!(
            view.read(cx).practice.lists.active().unwrap().name,
            "小节专项"
        );
        w.click("practice-list-rename", cx);
        assert_eq!(field.read(cx).value().trim(), "小节专项");
        field.update(cx, |input, cx| input.set_value("交替练习", w, cx));
        w.click("practice-list-confirm", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle.into(), |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(
            view.read(cx).practice.lists.active().unwrap().name,
            "交替练习"
        );
        w.remove_window();
    })
    .unwrap();
}

#[gpui_kit::test]
fn practice_lists_bulk_transfer_includes_rows_outside_the_visible_window(cx: &mut TestAppContext) {
    let (_dir, handle, view) = open(cx, 1280., 720.);
    cx.update_window(handle.into(), |_, w, cx| {
        w.render_frame(cx);
        assert!(view.read(cx).practice.lists.entry(149).is_none());
        w.click("practice-list-all", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle.into(), |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(view.read(cx).practice.lists.picked.len(), 150);
        w.click("practice-list-move", cx);
        w.click(("practice-group", 1usize), cx);
        assert_eq!(view.read(cx).practice.lists.active().unwrap().name, "热身");
        w.click("practice-list-confirm", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle.into(), |_, w, cx| {
        w.render_frame(cx);
        let l = &view.read(cx).practice.lists;
        assert_eq!(l.active().unwrap().name, "挑战");
        assert_eq!(l.active().unwrap().total, 150);
        assert_eq!(l.groups[0].total, 0);
        w.click(("practice-list-entry", 0usize), cx);
        w.click("practice-list-remove", cx);
        w.click("practice-list-confirm", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle.into(), |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(view.read(cx).practice.lists.active().unwrap().total, 149);
        w.click("practice-list-delete", cx);
        w.click("practice-list-cancel", cx);
        assert_eq!(view.read(cx).practice.lists.groups.len(), 2);
        w.click("practice-list-delete", cx);
        w.click("practice-list-confirm", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle.into(), |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(view.read(cx).practice.lists.groups.len(), 1);
        w.remove_window();
    })
    .unwrap();
}

#[gpui_kit::test]
fn practice_lists_export_import_and_ignore_a_stale_save_dialog(cx: &mut TestAppContext) {
    let (dir, handle, view) = open(cx, 1280., 720.);
    let file = dir.path().join("share.json");
    cx.update_window(handle.into(), |_, w, cx| {
        w.render_frame(cx);
        w.click("practice-list-export", cx);
    })
    .unwrap();
    cx.simulate_new_path_selection(|_| Some(file.clone()));
    cx.run_until_parked();
    assert!(file.is_file());
    cx.update_window(handle.into(), |_, w, cx| {
        w.render_frame(cx);
        w.click("practice-list-import", cx);
    })
    .unwrap();
    cx.simulate_path_prompt_response(|_| Some(vec![file]));
    cx.run_until_parked();
    cx.update_window(handle.into(), |_, w, cx| {
        w.render_frame(cx);
        let l = &view.read(cx).practice.lists;
        assert_eq!(l.groups.len(), 3);
        assert_eq!(l.active().unwrap().total, 150);
        w.click("practice-list-export", cx);
        view.update(cx, |s, cx| s.navigate(Tab::Speed, cx));
    })
    .unwrap();
    let stale = dir.path().join("late.json");
    cx.simulate_new_path_selection(|_| Some(stale.clone()));
    cx.run_until_parked();
    assert!(!stale.exists());
    cx.update_window(handle.into(), |_, w, cx| {
        w.render_frame(cx);
        assert!(view.read(cx).practice.lists.groups.is_empty());
        w.remove_window();
    })
    .unwrap();
}
