use crate::{
    api::Set,
    download::Library,
    studio::{Studio, Tab},
};
use gpui_kit::{
    AppContext, ScrollStrategy, TestAppContext, base::Root, px, size, test::TestWindowExt,
};

#[gpui_kit::test]
fn card_actions_recheck_the_list_and_identity_before_copying(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let mut studio = None;
    let handle = cx.open_window(size(px(930.), px(600.)), |w, cx| {
        let view = cx.new(|cx| {
            let mut s = crate::ui_tests::offline_page(Tab::Discover, false, w, cx);
            s.feed = Default::default();
            s.feed.items = vec![Set::from_id(8), Set::from_id(9)];
            s.inspector_mut(Tab::Discover).selected = Some(Set::from_id(7));
            let card = s.map_target(9, Some(1));
            let detail = s.map_target(7, None);
            // 点击前列表可能追加新页或更新标题，同一套谱面应读取最新数据。
            s.feed.items.push(Set::from_id(10));
            s.feed.items[1].title = "更新后的曲名".into();
            assert_eq!(card.resolve(&s).unwrap().title, "更新后的曲名");
            assert_eq!(detail.resolve(&s).unwrap().sid, 7);
            // 筛选改变顺序、列表缩短或切换到另一个含相同 ID 的标签，旧回调均应失效。
            s.feed.items.swap(0, 1);
            assert!(card.resolve(&s).is_none());
            s.feed.items.clear();
            assert!(card.resolve(&s).is_none());
            s.inspector_mut(Tab::Discover).selected = Some(Set::from_id(11));
            assert!(detail.resolve(&s).is_none());
            s.library.favorites = vec![Set::from_id(8), Set::from_id(9)];
            s.tab = Tab::Favorites;
            assert!(card.resolve(&s).is_none());
            s
        });
        studio = Some(view.clone());
        Root::new(view, w, cx)
    });
    let studio = studio.unwrap();
    cx.update_window(handle.into(), |_, w, cx| {
        w.render_frame(cx);
        w.click("multi", cx);
        w.render_frame(cx);
        w.click(("map", 9usize), cx);
        w.render_frame(cx);
        let selected = &studio.read(cx).selection;
        assert!(selected.contains_key(&9) && !selected.contains_key(&8));
        w.remove_window();
    })
    .unwrap();
}

#[gpui_kit::test]
fn favorites_search_and_multi_select_stay_in_the_local_list(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let mut view = None;
    let handle = cx.open_window(size(px(930.), px(600.)), |w, cx| {
        let mut lib = Library {
            favorites: (1..=200)
                .map(|sid| {
                    let mut m = Set::from_id(sid);
                    m.title = if sid % 2 == 0 { "Even" } else { "Odd" }.into();
                    m.creator = "Mapper".into();
                    m
                })
                .collect(),
            ..Default::default()
        };
        lib.settings.animations = false;
        lib.catalog.ignore_config = true;
        let app = cx.new(|cx| {
            let mut s = Studio::from_library(w, cx, Ok(lib), false);
            s.library.settings.onboarded = true;
            s.images.isolate_cover_cache();
            s.tab = Tab::Favorites;
            s.query.text = "preserve discovery".into();
            s
        });
        view = Some(app.clone());
        Root::new(app, w, cx)
    });
    let view = view.unwrap();
    cx.update_window(handle.into(), |_, w, cx| {
        w.render_frame(cx);
        w.click("multi", cx);
        w.click(("map", 1usize), cx);
        w.press("ctrl-k", cx);
        w.input("eVeN map", cx);
        assert_eq!(
            view.read(cx).search_field().read(cx).value().as_ref(),
            "eVeN map"
        );
        w.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle.into(), |_, w, cx| {
        w.render_frame(cx);
        let s = view.read(cx);
        assert!(s.tab == Tab::Favorites);
        assert_eq!(s.maps().len(), 100);
        assert_eq!(s.maps().get(0).unwrap().sid, 2);
        assert_eq!(s.selected_in_list(), 0);
        assert!(w.try_find(("map", 1usize)).is_none());
        w.click("select-range", cx);
        assert_eq!(view.read(cx).selected_in_list(), crate::api::PAGE_SIZE);
        w.click("select-all", cx);
        assert_eq!(view.read(cx).selection.len(), 101);
        w.click("clear-elsewhere", cx);
        assert_eq!(view.read(cx).selection.len(), 100);
        assert!(!view.read(cx).selection.contains_key(&1));
        w.click("clear-favorites", cx);
        w.render_frame(cx);
        assert_eq!(view.read(cx).maps().len(), 200);
        w.press("ctrl-k", cx);
        w.input("no such map", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle.into(), |_, w, cx| {
        w.render_frame(cx);
        assert!(w.find("reset-favorites").visible());
        w.click("reset-favorites", cx);
        w.render_frame(cx);
        assert_eq!(view.read(cx).maps().len(), 200);
        assert_eq!(view.read(cx).query.text, "preserve discovery");
        w.remove_window();
    })
    .unwrap();
}

#[gpui_kit::test]
fn favorite_grid_virtualizes_selects_from_visible_row_and_clears(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let mut view = None;
    let handle = cx.open_window(size(px(930.), px(600.)), |w, cx| {
        let mut library = Library {
            favorites: (1..=10001).map(Set::from_id).collect(),
            ..Default::default()
        };
        library.catalog.ignore_config = true;
        library.settings.animations = false;
        let content = cx.new(|cx| {
            let mut s = Studio::from_library(w, cx, Ok(library), false);
            s.library.settings.onboarded = true;
            s.images.isolate_cover_cache();
            s.tab = Tab::Favorites;
            s.inspector_mut(Tab::Favorites).selected = Some(Set::from_id(1));
            s
        });
        view = Some(content.clone());
        Root::new(content, w, cx)
    });
    let view = view.unwrap();
    cx.update_window(handle.into(), |_, w, cx| {
        w.render_frame(cx);
        assert!(w.find(("map", 1usize)).visible());
        assert!(w.try_find(("map", 10001usize)).is_none());
        let grid = &view.read(cx).favorites_grid;
        grid.handle.scroll_to_item(2500, ScrollStrategy::Top);
        w.render_frame(cx);
        w.render_frame(cx);
        assert!(w.try_find(("map", 1usize)).is_none());
        assert!(w.find(("map", 5001usize)).visible());
        let before = w.find("multi").bounds().right();
        w.click("multi", cx);
        w.render_frame(cx);
        assert!(w.find("multi").bounds().right() > before + px(240.));
        assert!(w.find(("map", 5001usize)).visible());
        let start = view.read(cx).favorites_grid.first_item() as u32 + 1;
        w.click("select-range", cx);
        assert_eq!(view.read(cx).selection.len(), crate::api::PAGE_SIZE);
        assert!(view.read(cx).selection.contains_key(&start));
        w.click("select-all", cx);
        assert_eq!(view.read(cx).selection.len(), 10001);
        assert_eq!(view.read(cx).selected_in_list(), 10001);
        view.update(cx, |s, cx| {
            s.toggle_selection(Set::from_id(20000));
            s.toggle_selection(Set::from_id(20001));
            cx.notify();
        });
        w.render_frame(cx);
        let clear = w.find("clear-elsewhere").bounds();
        assert!(clear.left() > w.find("select-range").bounds().right());
        assert!(clear.right() < w.find("download-chosen").bounds().left());
        assert_eq!(view.read(cx).selection.len(), 10003);
        w.click("clear-elsewhere", cx);
        w.render_frame(cx);
        assert_eq!(view.read(cx).selection.len(), 10001);
        assert!(view.read(cx).selection.contains_key(&start));
        assert!(w.try_find("clear-elsewhere").is_none());
        w.click("select-all", cx);
        assert!(view.read(cx).selection.is_empty());
        view.read(cx)
            .favorites_grid
            .handle
            .scroll_to_item(5000, ScrollStrategy::Bottom);
        w.render_frame(cx);
        w.render_frame(cx);
        assert!(w.find(("map", 10001usize)).visible());
        w.click("scroll-top", cx);
        w.render_frame(cx);
    })
    .unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(500));
    cx.update_window(handle.into(), |_, w, cx| {
        w.render_frame(cx);
        assert!(w.find(("map", 1usize)).visible());
        w.remove_window();
    })
    .unwrap();
}

#[gpui_kit::test]
fn removing_the_last_favorite_leaves_one_action(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let mut view = None;
    let handle = cx.open_window(size(px(930.), px(600.)), |w, cx| {
        let mut library = Library {
            favorites: vec![Set::from_id(5)],
            ..Default::default()
        };
        library.catalog.ignore_config = true;
        library.settings.animations = false;
        let content = cx.new(|cx| {
            let mut s = Studio::from_library(w, cx, Ok(library), false);
            s.images.isolate_cover_cache();
            s.library.settings.onboarded = true;
            s.hub.loading_vault = true;
            s.tab = Tab::Favorites;
            s.inspector_mut(Tab::Favorites).selected = Some(Set::from_id(5));
            s
        });
        view = Some(content.clone());
        Root::new(content, w, cx)
    });
    let view = view.unwrap();
    cx.update_window(handle.into(), |_, w, cx| {
        view.update(cx, |s, cx| {
            assert!(s.is_favorite(5));
            s.selecting = true;
            s.toggle_selection(Set::from_id(5));
            s.favorite(Set::from_id(5), cx);
            assert!(!s.is_favorite(5));
            assert!(!s.selecting && s.selection.is_empty());
            assert!(s.inspector().selected.is_none());
        });
        w.render_frame(cx);
        assert!(w.find("favorites-discover").visible());
        assert!(w.try_find("multi").is_none());
        w.click("favorites-discover", cx);
        assert!(view.read(cx).tab == Tab::Discover);
        w.remove_window();
    })
    .unwrap();
}
