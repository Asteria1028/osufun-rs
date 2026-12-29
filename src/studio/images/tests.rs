#[cfg(feature = "ui-tests")]
use super::Source;
use super::{
    Key, SizeClass,
    decode::{THUMB, decode},
};
use image::{ExtendedColorType, codecs::jpeg::JpegEncoder};

#[cfg(feature = "ui-tests")]
impl super::Images {
    /// 内存窗口只用合成谱面，不能按它们的 ID 读取玩家的真实封面。
    /// 关闭该测试窗口的请求通道，不改变可见性或 GPUI 调度器的检查。
    pub(crate) fn isolate_cover_cache(&self) {
        self.covers.tx.close();
    }
}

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
    let art = decode(&bytes, &Key::Jacket(1)).unwrap();
    assert_eq!(art.as_bytes(0).unwrap().len(), 88 * 88 * 4);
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
                for (key, source) in [
                    (
                        Key::Cover(3, SizeClass::Thumb),
                        Source::Cover { online: true },
                    ),
                    (
                        Key::Background([1; 32]),
                        Source::Preview(Default::default()),
                    ),
                    (
                        Key::Background([2; 32]),
                        Source::LocalBackground("score".into()),
                    ),
                    (Key::Avatar("avatar".into()), Source::Avatar),
                ] {
                    let request = Request {
                        key,
                        source,
                        epoch: s.images.epoch.load(Ordering::Relaxed),
                    };
                    let img = gpui_kit::RenderImage::new(vec![image::Frame::new(
                        image::RgbaImage::new(20, 10),
                    )]);
                    s.images.accept(
                        Loaded {
                            request,
                            image: Some(Arc::new(img)),
                        },
                        128,
                        cx,
                    );
                }
                let u = s.images.usage();
                assert_eq!(
                    [u.covers, u.preview, u.local_backgrounds, u.avatars],
                    [800; 4]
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
        assert_eq!(entity.read(cx).images.counts(), (4, 3200));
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
    cx.update(|cx| assert_eq!(entity.read(cx).images.counts(), (4, 3200)));
    cx.update_window(main.into(), |_, w, _| w.remove_window())
        .unwrap();
    drop(entity);
    cx.run_until_parked();
}

#[cfg(feature = "ui-tests")]
#[gpui_kit::test]
fn hidden_library_does_not_evict_the_mini_cover_or_clone_throttled_requests(
    cx: &mut gpui_kit::TestAppContext,
) {
    use super::{Images, Loaded, Request};
    use std::sync::Arc;
    let (tx, _rx) = async_channel::unbounded();
    let mut cache = Images::new(&crate::api::Api::new().unwrap(), &tx);
    cache
        .pending
        .get_mut()
        .extend([Key::Jacket(0), Key::Jacket(1)]);
    cache.request(&Key::Jacket(2), false, || panic!("队列已满，不应复制曲目"));
    let response = |i| Loaded {
        request: Request {
            key: Key::Jacket(i),
            source: Source::Jacket("mock".into(), Default::default()),
            epoch: 0,
        },
        image: Some(Arc::new(gpui_kit::RenderImage::new(vec![
            image::Frame::new(image::RgbaImage::new(32, 32)),
        ]))),
    };
    cx.update(|cx| {
        cache.accept(response(0), 64, cx);
        cache.visible.get_mut().insert(Key::Jacket(0));
        cache.hidden = true;
        for i in 1..100 {
            cache.accept(response(i), 64, cx);
            assert!(cache.images.contains_key(&Key::Jacket(i)));
            assert_eq!(cache.counts(), (1, 32 * 32 * 4));
        }
    });
}

#[cfg(feature = "ui-tests")]
#[gpui_kit::test]
fn eviction_protects_visible_and_rejects_late_results(cx: &mut gpui_kit::TestAppContext) {
    use super::{Images, Loaded, Request};
    use std::sync::Arc;
    let (tx, _rx) = async_channel::unbounded();
    let mut cache = Images::new(&crate::api::Api::new().unwrap(), &tx);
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

#[cfg(feature = "ui-tests")]
#[gpui_kit::test]
fn local_backgrounds_share_pixels_and_cannot_return_after_close(cx: &mut gpui_kit::TestAppContext) {
    use super::{Event, Images};
    use crate::preview::Background;
    use std::{fmt::Write, sync::Arc};

    let temp = tempfile::tempdir().unwrap();
    let mut bytes = Vec::new();
    JpegEncoder::new(&mut bytes)
        .encode(&[220, 60, 20], 1, 1, ExtendedColorType::Rgb8)
        .unwrap();
    let bg = Background::new(bytes).unwrap();
    let mut name = String::new();
    for b in bg.id {
        write!(name, "{b:02x}").unwrap();
    }
    let path = temp.path().join(name);
    std::fs::write(&path, bg.data.as_slice()).unwrap();
    let (tx, rx) = async_channel::unbounded();
    let mut cache = Images::new(&crate::api::Api::new().unwrap(), &tx);
    let next = || match rx.recv_blocking().unwrap() {
        Event::ImageReady(result) => result,
        _ => unreachable!(),
    };

    cx.update(|cx| {
        assert!(cache.local_background(&path).is_none());
        assert!(!cache.pending.borrow().is_empty());
        assert!(cache.accept(next(), 64, cx));
        let score = cache.local_background(&path).unwrap();
        assert!(Arc::ptr_eq(&score, &cache.preview(&bg).unwrap()));
        assert_eq!(cache.counts(), (1, 4));
        assert_eq!(cache.usage().local_backgrounds, 4);
        cache.end_preview(cx);
        assert!(Arc::ptr_eq(&score, &cache.local_background(&path).unwrap()));
        cache.clear(cx);
        drop(score);

        assert!(cache.preview(&bg).is_none());
        assert!(!cache.pending.borrow().is_empty());
        let stale = next();
        cache.end_preview(cx);
        assert!(cache.preview(&bg).is_none());
        assert!(!cache.pending.borrow().is_empty());
        assert!(!cache.accept(stale, 64, cx));
        assert_eq!(cache.counts(), (0, 0));
        assert!(cache.accept(next(), 64, cx));
        let weak = Arc::downgrade(&cache.preview(&bg).unwrap());
        assert_eq!(cache.usage().preview, 4);
        cache.end_preview(cx);
        assert!(weak.upgrade().is_none());
        assert_eq!(cache.counts(), (0, 0));
        assert!(path.is_file());
    })
}

fn gif(frames: usize) -> Vec<u8> {
    let mut bytes = Vec::new();
    image::codecs::gif::GifEncoder::new(&mut bytes)
        .encode_frames((0..frames).map(|_| image::Frame::new(image::RgbaImage::new(5, 4))))
        .unwrap();
    bytes
}

#[test]
fn long_avatar_animations_fall_back_to_a_single_frame() {
    let key = Key::Avatar("test".into());
    assert_eq!(decode(&gif(2), &key).unwrap().frame_count(), 2);
    assert_eq!(decode(&gif(181), &key).unwrap().frame_count(), 1);
}

#[cfg(feature = "ui-tests")]
#[gpui_kit::test]
fn recent_images_have_count_limits_and_charge_all_frames(cx: &mut gpui_kit::TestAppContext) {
    use super::{Images, Loaded, Request};
    let (tx, _rx) = async_channel::unbounded();
    let mut cache = Images::new(&crate::api::Api::new().unwrap(), &tx);
    let data = gif(2);
    cx.update(|cx| {
        for i in 1u8..=12 {
            let path = std::path::PathBuf::from(i.to_string());
            for (key, source, image) in [
                {
                    let key = Key::Avatar(path.clone());
                    let image = decode(&data, &key).unwrap();
                    (key, Source::Avatar, image)
                },
                (
                    Key::Background([i; 32]),
                    Source::LocalBackground(path),
                    std::sync::Arc::new(gpui_kit::RenderImage::new(vec![image::Frame::new(
                        image::RgbaImage::new(5, 4),
                    )])),
                ),
            ] {
                let request = Request {
                    key,
                    source,
                    epoch: 0,
                };
                assert!(cache.accept(
                    Loaded {
                        request,
                        image: Some(image),
                    },
                    64,
                    cx
                ));
            }
        }
        let bytes = 5 * 4 * 4;
        let usage = cache.usage();
        assert_eq!(usage.local_backgrounds, 3 * bytes);
        assert_eq!(usage.avatars, 8 * 2 * bytes);
        assert_eq!(usage.bytes, usage.avatars + usage.local_backgrounds);
        assert!(!cache.images.contains_key(&Key::Background([9; 32])));
        assert!(cache.images.contains_key(&Key::Background([10; 32])));
        cache.invalidate_avatar(std::path::Path::new("12"), cx);
        assert_eq!(cache.usage().avatars, 7 * 2 * bytes);
        for index in 0..110 {
            let request = Request {
                key: Key::Jacket(index),
                source: Source::Jacket("mock".into(), Default::default()),
                epoch: 0,
            };
            let image = std::sync::Arc::new(gpui_kit::RenderImage::new(vec![image::Frame::new(
                image::RgbaImage::new(5, 4),
            )]));
            assert!(cache.accept(
                Loaded {
                    request,
                    image: Some(image)
                },
                64,
                cx
            ));
        }
        assert_eq!(cache.usage().covers, 96 * bytes);
        cache.clear_jackets(cx);
        assert_eq!(cache.usage().covers, 0);
        assert_eq!(cache.usage().local_backgrounds, 3 * bytes);
        cache.trim(0, cx);
        assert_eq!(cache.counts(), (0, 0));
    })
}
