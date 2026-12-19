//! The on-disk JPEG store and the decoded, per-window cover cache have
//! separate lifetimes. Pass RenderImage directly to GPUI: img(path) would
//! also retain the full-size decode in the application's global asset map.
use super::*;
use image::{DynamicImage, Frame, ImageDecoder, ImageFormat, ImageReader, Limits};
use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    io::{Cursor, Read},
    path::Path,
    time::Instant,
};

const WORKERS: usize = 4;
const MAX_ENTRIES: usize = 2048;
const THUMB: (u32, u32) = (576, 160);

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) enum SizeClass {
    Thumb,
    Detail,
}
type Key = (u32, SizeClass);

struct Entry {
    image: Arc<RenderImage>,
    bytes: usize,
    used: Cell<u64>,
}

#[derive(Clone, Copy)]
struct Request {
    key: Key,
    online: bool,
    epoch: u64,
}

pub(super) struct Loaded {
    request: Request,
    image: Option<Arc<RenderImage>>,
}

fn decode(path: &Path, class: SizeClass) -> anyhow::Result<Arc<RenderImage>> {
    const MAX_FILE: u64 = 4 * 1024 * 1024;
    let mut data = Vec::new();
    std::fs::File::open(path)?
        .take(MAX_FILE)
        .read_to_end(&mut data)?;
    anyhow::ensure!(data.len() < MAX_FILE as usize, "封面文件过大");
    let mut reader = ImageReader::with_format(Cursor::new(data), ImageFormat::Jpeg);
    let mut limits = Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(32 * 1024 * 1024);
    reader.limits(limits);
    let mut decoder = reader.into_decoder()?;
    let orientation = decoder.orientation()?;
    let mut image = DynamicImage::from_decoder(decoder)?;
    image.apply_orientation(orientation);
    let (w, h) = match class {
        SizeClass::Thumb => THUMB,
        SizeClass::Detail => (1920, 1080),
    };
    if image.width() > w || image.height() > h {
        image = image.thumbnail(w, h)
    }
    let mut pixels = image.into_rgba8();
    // GPUI's RenderImage uses BGRA.
    for pixel in pixels.pixels_mut() {
        pixel.0.swap(0, 2)
    }
    Ok(Arc::new(RenderImage::new(vec![Frame::new(pixels)])))
}

pub(crate) struct Covers {
    images: HashMap<Key, Entry>,
    bytes: usize,
    tick: Cell<u64>,
    visible: RefCell<HashSet<Key>>,
    pending: RefCell<HashSet<u32>>,
    failed: HashMap<u32, (Instant, bool)>,
    epoch: Arc<std::sync::atomic::AtomicU64>,
    tx: Sender<Request>,
    queue: async_channel::Receiver<Request>,
    pub(super) hidden: bool,
}

impl Covers {
    pub(super) fn new(api: &Sayo, events: &Sender<Event>) -> Self {
        let (tx, queue) = async_channel::bounded::<Request>(WORKERS);
        let epoch = Arc::new(std::sync::atomic::AtomicU64::new(0));
        for _ in 0..WORKERS {
            let (api, rx, events, current) =
                (api.clone(), queue.clone(), events.clone(), epoch.clone());
            thread::spawn(move || {
                let root = cache_dir();
                while let Ok(request) = rx.recv_blocking() {
                    let valid =
                        || request.epoch == current.load(Ordering::Relaxed) && !events.is_closed();
                    if !valid() {
                        continue;
                    }
                    let (sid, class) = request.key;
                    let path = if request.online {
                        api.cover(sid, &root).ok()
                    } else {
                        Some(api::cover_path(&root, sid))
                    };
                    if !valid() {
                        continue;
                    }
                    let image = path.and_then(|p| decode(&p, class).ok());
                    if valid()
                        && events
                            .try_send(Event::Cover(Loaded { request, image }))
                            .is_err()
                    {
                        break;
                    }
                }
            });
        }
        Self {
            images: HashMap::new(),
            bytes: 0,
            tick: Cell::new(0),
            visible: Default::default(),
            pending: Default::default(),
            failed: Default::default(),
            epoch,
            tx,
            queue,
            hidden: false,
        }
    }

    pub fn usage(&self) -> (usize, usize) {
        (self.images.len(), self.bytes)
    }

    pub fn begin_frame(&mut self) {
        self.visible.get_mut().clear()
    }

    fn touch(&self) -> u64 {
        let t = self.tick.get() + 1;
        self.tick.set(t);
        t
    }

    /// Only schedule work directly into free worker slots. The next repaint
    /// services the current viewport, never an unbounded backlog of old rows.
    fn request(&self, key: Key, online: bool) {
        let sid = key.0;
        if sid == 0 || self.hidden || self.images.contains_key(&key) {
            return;
        }
        if let Some((when, tried_online)) = self.failed.get(&sid)
            && (!online || *tried_online)
            && when.elapsed() < Duration::from_secs(30)
        {
            return;
        }
        let mut pending = self.pending.borrow_mut();
        if pending.len() >= WORKERS || pending.contains(&sid) {
            return;
        }
        if self
            .tx
            .try_send(Request {
                key,
                online,
                epoch: self.epoch.load(Ordering::Relaxed),
            })
            .is_ok()
        {
            pending.insert(sid);
        }
    }

    pub fn prefetch(&self, sid: u32) {
        self.request((sid, SizeClass::Thumb), true)
    }

    pub fn image(&self, sid: u32, class: SizeClass, online: bool) -> Option<Arc<RenderImage>> {
        if self.hidden || sid == 0 {
            return None;
        }
        let key = (sid, class);
        self.visible.borrow_mut().insert(key);
        self.request(key, online);
        let entry = self
            .images
            .get(&key)
            .or_else(|| self.images.get(&(sid, SizeClass::Thumb)))?;
        entry.used.set(self.touch());
        Some(entry.image.clone())
    }

    pub(super) fn accept(&mut self, loaded: Loaded, mib: u32, cx: &mut App) -> bool {
        let Request { key, online, epoch } = loaded.request;
        if epoch != self.epoch.load(Ordering::Relaxed) {
            return false;
        }
        self.pending.get_mut().remove(&key.0);
        let Some(image) = loaded.image else {
            if self.failed.len() >= 256 {
                self.failed.clear()
            }
            self.failed.insert(key.0, (Instant::now(), online));
            return true;
        };
        self.failed.remove(&key.0);
        let bytes = image.as_bytes(0).map_or(0, <[u8]>::len);
        let entry = Entry {
            image,
            bytes,
            used: Cell::new(self.touch()),
        };
        if let Some(old) = self.images.insert(key, entry) {
            self.bytes -= old.bytes;
            cx.drop_image(old.image, None);
        }
        self.bytes += bytes;
        self.trim(mib, cx);
        true
    }

    pub fn trim(&mut self, mib: u32, cx: &mut App) {
        let limit = mib as usize * 1024 * 1024;
        while self.bytes > limit || self.images.len() > MAX_ENTRIES {
            let visible = self.visible.get_mut();
            let Some((&key, _)) = self
                .images
                .iter()
                .min_by_key(|(k, e)| (visible.contains(k), e.used.get()))
            else {
                break;
            };
            let entry = self.images.remove(&key).unwrap();
            self.bytes -= entry.bytes;
            cx.drop_image(entry.image, None);
        }
    }

    pub(super) fn cancel_pending(&mut self) {
        self.epoch.fetch_add(1, Ordering::Relaxed);
        while self.queue.try_recv().is_ok() {}
        self.pending.get_mut().clear();
        self.visible.get_mut().clear();
        self.failed.clear();
    }

    pub fn clear(&mut self, cx: &mut App) {
        self.cancel_pending();
        for (_, entry) in self.images.drain() {
            cx.drop_image(entry.image, None);
        }
        self.bytes = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::{SizeClass, THUMB, decode};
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
        let thumb = decode(&path, SizeClass::Thumb).unwrap();
        let data = thumb.as_bytes(0).unwrap();
        assert_eq!(data.len(), (THUMB.0 * THUMB.1 * 4) as usize);
        assert!(data[0] < data[2] && data[3] == 255);
        assert_eq!(
            decode(&path, SizeClass::Detail)
                .unwrap()
                .as_bytes(0)
                .unwrap()
                .len(),
            900 * 250 * 4
        );
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        std::fs::write(&path, b"invalid jpeg").unwrap();
        assert!(decode(&path, SizeClass::Thumb).is_err());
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
                        key: (3, SizeClass::Thumb),
                        online: true,
                        epoch: s.covers.epoch.load(Ordering::Relaxed),
                    };
                    let img = gpui_kit::RenderImage::new(vec![image::Frame::new(
                        image::RgbaImage::new(20, 10),
                    )]);
                    s.covers.accept(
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
            w.click(("cover-mib", 0usize), cx);
            assert_eq!(entity.read(cx).library.settings.cover_mib, 64);
            assert_eq!(entity.read(cx).covers.usage(), (1, 800));
            w.click("release-covers", cx);
            assert_eq!(entity.read(cx).covers.usage(), (0, 0));
            assert!(disk.is_file());
        })
        .unwrap();
        seed(cx);
        cx.simulate_window_visibility_change(main.into(), WindowVisibility::Hidden);
        cx.run_until_parked();
        cx.update(|cx| assert_eq!(entity.read(cx).covers.usage(), (0, 0)));
        cx.simulate_window_visibility_change(main.into(), WindowVisibility::Visible);
        cx.run_until_parked();
        cx.update(|cx| {
            entity.update(cx, |s, _| {
                assert!(!s.covers.hidden);
                s.library.settings.trim_hidden = false;
            })
        });
        seed(cx);
        cx.simulate_window_visibility_change(main.into(), WindowVisibility::Hidden);
        cx.run_until_parked();
        cx.update(|cx| assert_eq!(entity.read(cx).covers.usage(), (1, 800)));
        cx.update_window(main.into(), |_, w, _| w.remove_window())
            .unwrap();
        drop(entity);
        cx.run_until_parked();
    }

    #[cfg(feature = "ui-tests")]
    #[gpui_kit::test]
    fn eviction_protects_visible_and_rejects_late_results(cx: &mut gpui_kit::TestAppContext) {
        use super::{Covers, Loaded, Request};
        use std::sync::Arc;
        let (tx, _rx) = async_channel::unbounded();
        let mut cache = Covers::new(&crate::api::Sayo::new().unwrap(), &tx);
        let response = |sid| Loaded {
            request: Request {
                key: (sid, SizeClass::Thumb),
                online: true,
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
            let hit = cache.image(1, SizeClass::Thumb, true).unwrap();
            let weak = Arc::downgrade(&hit);
            drop(hit);
            cache.begin_frame();
            // Touching #1 made #2 the least recently used.
            cache.accept(response(4), 3, cx);
            assert!(!cache.images.contains_key(&(2, SizeClass::Thumb)));
            assert_eq!(cache.usage(), (3, 3 * 1024 * 1024));
            cache.image(3, SizeClass::Thumb, true).unwrap();
            cache.accept(response(5), 3, cx);
            cache.trim(1, cx);
            assert_eq!(cache.usage(), (1, 1024 * 1024));
            assert!(cache.images.contains_key(&(3, SizeClass::Thumb)));
            assert!(weak.upgrade().is_none());
            cache.clear(cx);
            cache.pending.get_mut().insert(3);
            assert!(!cache.accept(response(3), 3, cx));
            assert!(cache.pending.borrow().contains(&3));
            assert_eq!(cache.usage(), (0, 0));
        })
    }
}
