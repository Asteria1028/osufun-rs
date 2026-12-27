use crate::{
    api::Set,
    download::Library,
    studio::{Studio, Tab},
};
use gpui_kit::{
    AppContext, ScrollStrategy, TestAppContext, base::Root, px, size, test::TestWindowExt,
};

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
        w.click("multi", cx);
        w.render_frame(cx);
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
