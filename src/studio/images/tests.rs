#[cfg(feature = "ui-tests")]
use super::Source;
use super::{
    Key, SizeClass,
    decode::{THUMB, decode},
};
use image::{ExtendedColorType, codecs::jpeg::JpegEncoder};

#[test]
fn thumbnail_and_detail_keep_disk_original() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("7.jpg");
    let mut bytes = Vec::new();
    JpegEncoder::new(&mut bytes)
        .encode(
            &[220u8, 60, 20].repeat(900 * 250),
            900,
            250,
            ExtendedColorType::Rgb8,
        )
        .unwrap();
    std::fs::write(&path, &bytes).unwrap();
    let thumb = decode(
        &std::fs::read(&path).unwrap(),
        &Key::Cover(7, SizeClass::Thumb),
    )
    .unwrap();
    let data = thumb.as_bytes(0).unwrap();
    assert_eq!(data.len(), (THUMB.0 * THUMB.1 * 4) as usize);
    assert!(data[0] < data[2] && data[3] == 255);
    assert_eq!(
        decode(&bytes, &Key::Cover(7, SizeClass::Detail))
            .unwrap()
            .as_bytes(0)
            .unwrap()
            .len(),
        900 * 250 * 4
    );
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    std::fs::write(&path, b"invalid jpeg").unwrap();
    assert!(
        decode(
            &std::fs::read(&path).unwrap(),
            &Key::Cover(7, SizeClass::Thumb)
        )
        .is_err()
    );
}

#[cfg(feature = "ui-tests")]
#[gpui_kit::test]
fn storage_controls_and_minimize(cx: &mut gpui_kit::TestAppContext) {
    use super::{Loaded, Request};
    use crate::{
        download::Library,
        studio::{Section, Studio},
    };
    use gpui_kit::{AppContext, WindowVisibility, base::Root, px, size, test::TestWindowExt};
    use std::sync::{Arc, atomic::Ordering};

    cx.update(gpui_kit::init);
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("cache");
    std::fs::create_dir_all(root.join("covers")).unwrap();
    let disk = root.join("covers/3.jpg");
    std::fs::write(&disk, b"cached").unwrap();
    let mut entity = None;
    let main = cx.open_window(size(px(1250.), px(1200.)), |w, cx| {
        let view = cx.new(|cx| {
            let mut lib = Library {
                dir: temp.path().join("out"),
                data_dir: Some(temp.path().join("no-game")),
                lazer: None,
                ..Default::default()
            };
            lib.settings.start = 2;
            lib.settings.animations = false;
            lib.settings.onboarded = true;
            let mut s = Studio::from_library(w, cx, Ok(lib), false);
            s.hub.cache_root = root;
            s.settings_page(Section::Storage, cx);
            s
        });
        entity = Some(view.clone());
        Root::new(view, w, cx)
    });
    let entity = entity.unwrap();
    cx.run_until_parked();
    let seed = |cx: &mut gpui_kit::TestAppContext| {
        cx.update(|cx| {
            entity.update(cx, |s, cx| {
                let r = Request {
                    key: Key::Cover(3, SizeClass::Thumb),
                    source: Source::Cover { online: true },
                    epoch: s.images.epoch.load(Ordering::Relaxed),
                };
                let img = gpui_kit::RenderImage::new(vec![image::Frame::new(
                    image::RgbaImage::new(20, 10),
                )]);
                s.images.accept(
                    Loaded {
                        request: r,
                        image: Some(Arc::new(img)),
                    },
                    128,
                    cx,
                );
                cx.notify();
            })
        })
    };
    seed(cx);
    cx.update_window(main.into(), |_, w, cx| {
        w.render_frame(cx);
        w.click(("image-mib", 0usize), cx);
        assert_eq!(entity.read(cx).library.settings.image_mib, 64);
        assert_eq!(entity.read(cx).images.counts(), (1, 800));
        w.click("release-images", cx);
        assert_eq!(entity.read(cx).images.counts(), (0, 0));
        assert!(disk.is_file());
    })
    .unwrap();
    seed(cx);
    cx.simulate_window_visibility_change(main.into(), WindowVisibility::Hidden);
    cx.run_until_parked();
    cx.update(|cx| assert_eq!(entity.read(cx).images.counts(), (0, 0)));
    cx.simulate_window_visibility_change(main.into(), WindowVisibility::Visible);
    cx.run_until_parked();
    cx.update(|cx| {
        entity.update(cx, |s, _| {
            assert!(!s.images.hidden);
            s.library.settings.trim_hidden = false;
        })
    });
    seed(cx);
    cx.simulate_window_visibility_change(main.into(), WindowVisibility::Hidden);
    cx.run_until_parked();
    cx.update(|cx| assert_eq!(entity.read(cx).images.counts(), (1, 800)));
    cx.update_window(main.into(), |_, w, _| w.remove_window())
        .unwrap();
    drop(entity);
    cx.run_until_parked();
}

#[cfg(feature = "ui-tests")]
#[gpui_kit::test]
fn eviction_protects_visible_and_rejects_late_results(cx: &mut gpui_kit::TestAppContext) {
    use super::{Images, Loaded, Request};
    use std::sync::Arc;
    let (tx, _rx) = async_channel::unbounded();
    let mut cache = Images::new(&crate::api::Sayo::new().unwrap(), &tx);
    let response = |sid| Loaded {
        request: Request {
            key: Key::Cover(sid, SizeClass::Thumb),
            source: Source::Cover { online: true },
            epoch: 0,
        },
        image: Some(Arc::new(gpui_kit::RenderImage::new(vec![
            image::Frame::new(image::RgbaImage::new(512, 512)),
        ]))),
    };
    cx.update(|cx| {
        for sid in 1..=3 {
            assert!(cache.accept(response(sid), 3, cx));
        }
        let hit = cache.cover(1, SizeClass::Thumb, true).unwrap();
        let weak = Arc::downgrade(&hit);
        drop(hit);
        cache.begin_frame();
        // Touching #1 made #2 the least recently used.
        cache.accept(response(4), 3, cx);
        assert!(!cache.images.contains_key(&Key::Cover(2, SizeClass::Thumb)));
        assert_eq!(cache.counts(), (3, 3 * 1024 * 1024));
        cache.cover(3, SizeClass::Thumb, true).unwrap();
        cache.accept(response(5), 3, cx);
        cache.trim(1, cx);
        assert_eq!(cache.counts(), (1, 1024 * 1024));
        assert!(cache.images.contains_key(&Key::Cover(3, SizeClass::Thumb)));
        assert!(weak.upgrade().is_none());
        cache.clear(cx);
        cache
            .pending
            .get_mut()
            .insert(Key::Cover(3, SizeClass::Thumb));
        assert!(!cache.accept(response(3), 3, cx));
        assert!(
            cache
                .pending
                .borrow()
                .contains(&Key::Cover(3, SizeClass::Thumb))
        );
        assert_eq!(cache.counts(), (0, 0));
    })
}

#[cfg(feature = "ui-tests")]
impl super::Images {
    fn counts(&self) -> (usize, usize) {
        let x = self.usage();
        (x.count, x.bytes)
    }
}
