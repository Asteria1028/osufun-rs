//! Shared, byte-limited decoded image store. Passing RenderImage to GPUI
//! avoids a second, unbounded copy in the application's asset cache.
mod decode;
#[cfg(test)]
mod tests;

use super::*;
use crate::preview::Background;
use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    path::Path,
    sync::atomic::AtomicU64,
    time::Instant,
};

const COVER_WORKERS: usize = 4;
const MAX_ENTRIES: usize = 2048;
const RECENT_BACKGROUNDS: usize = 3;
const RECENT_AVATARS: usize = 8;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) enum SizeClass {
    Thumb,
    Detail,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Key {
    Cover(u32, SizeClass),
    Background([u8; 32]),
    Avatar(PathBuf),
}

impl Key {
    // Thumbnails and large covers share one download per set.
    fn slot(&self) -> Self {
        match self {
            Self::Cover(sid, _) => Self::Cover(*sid, SizeClass::Thumb),
            _ => self.clone(),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Kind {
    Cover,
    Preview,
    Score,
    Avatar,
}

enum Source {
    Cover { online: bool },
    Preview(Arc<Vec<u8>>),
    Score(PathBuf),
    Avatar,
}

impl Source {
    fn kind(&self) -> Kind {
        match self {
            Self::Cover { .. } => Kind::Cover,
            Self::Preview(_) => Kind::Preview,
            Self::Score(_) => Kind::Score,
            Self::Avatar => Kind::Avatar,
        }
    }
}

struct Entry {
    image: Arc<RenderImage>,
    kind: Kind,
    bytes: usize,
    used: Cell<u64>,
}

struct Request {
    key: Key,
    source: Source,
    epoch: u64,
}

pub(super) struct Loaded {
    request: Request,
    image: Option<Arc<RenderImage>>,
}

struct Workers {
    tx: Sender<Request>,
    queue: async_channel::Receiver<Request>,
}

impl Workers {
    fn new(n: usize, api: &Sayo, events: &Sender<Event>, epoch: &Arc<AtomicU64>) -> Self {
        let (tx, queue) = async_channel::bounded::<Request>(n);
        for _ in 0..n {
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
                    let path = match (&request.key, &request.source) {
                        (Key::Cover(sid, _), Source::Cover { online: true }) => {
                            api.cover(*sid, &root).ok()
                        }
                        (Key::Cover(sid, _), Source::Cover { online: false }) => {
                            Some(api::cover_path(&root, *sid))
                        }
                        (Key::Background(_), Source::Score(p))
                        | (Key::Avatar(p), Source::Avatar) => Some(p.clone()),
                        _ => None,
                    };
                    if !valid() {
                        continue;
                    }
                    let image = decode::load(&request.key, &request.source, path.as_deref()).ok();
                    if valid()
                        && events
                            .try_send(Event::ImageReady(Loaded { request, image }))
                            .is_err()
                    {
                        break;
                    }
                }
            });
        }
        Self { tx, queue }
    }
}

#[derive(Default)]
pub(crate) struct Usage {
    pub count: usize,
    pub bytes: usize,
    pub covers: usize,
    pub preview: usize,
    pub scores: usize,
    pub avatars: usize,
}

pub(crate) struct Images {
    images: HashMap<Key, Entry>,
    bytes: usize,
    tick: Cell<u64>,
    visible: RefCell<HashSet<Key>>,
    pending: RefCell<HashSet<Key>>,
    failed: HashMap<Key, (Instant, bool)>,
    epoch: Arc<AtomicU64>,
    covers: Workers,
    local: Workers,
    pub(super) hidden: bool,
}

impl Images {
    pub(super) fn new(api: &Sayo, events: &Sender<Event>) -> Self {
        let epoch = Arc::new(AtomicU64::new(0));
        Self {
            images: HashMap::new(),
            bytes: 0,
            tick: Cell::new(0),
            visible: Default::default(),
            pending: Default::default(),
            failed: Default::default(),
            covers: Workers::new(COVER_WORKERS, api, events, &epoch),
            // An archive or a local score must not wait behind slow network requests.
            local: Workers::new(1, api, events, &epoch),
            epoch,
            hidden: false,
        }
    }

    pub fn usage(&self) -> Usage {
        let mut result = Usage {
            count: self.images.len(),
            bytes: self.bytes,
            ..Default::default()
        };
        for entry in self.images.values() {
            match entry.kind {
                Kind::Cover => result.covers += entry.bytes,
                Kind::Preview => result.preview += entry.bytes,
                Kind::Score => result.scores += entry.bytes,
                Kind::Avatar => result.avatars += entry.bytes,
            }
        }
        result
    }

    pub fn begin_frame(&mut self) {
        self.visible.get_mut().clear()
    }

    fn touch(&self) -> u64 {
        let t = self.tick.get() + 1;
        self.tick.set(t);
        t
    }

    fn request(&self, key: &Key, source: Source) {
        if self.hidden || self.images.contains_key(key) {
            return;
        }
        let slot = key.slot();
        if let Some((when, online)) = self.failed.get(&slot)
            && (*online || !matches!(source, Source::Cover { online: true }))
            && when.elapsed() < Duration::from_secs(30)
        {
            return;
        }
        let mut pending = self.pending.borrow_mut();
        if pending.contains(&slot) {
            return;
        }
        let workers = if matches!(key, Key::Cover(..)) {
            if pending
                .iter()
                .filter(|k| matches!(k, Key::Cover(..)))
                .count()
                >= COVER_WORKERS
            {
                return;
            }
            &self.covers
        } else {
            &self.local
        };
        if workers
            .tx
            .try_send(Request {
                key: key.clone(),
                source,
                epoch: self.epoch.load(Ordering::Relaxed),
            })
            .is_ok()
        {
            pending.insert(slot);
        }
    }

    pub fn prefetch(&self, sid: u32) {
        if sid != 0 {
            self.request(
                &Key::Cover(sid, SizeClass::Thumb),
                Source::Cover { online: true },
            )
        }
    }

    fn visible_image(&self, key: Key, source: Source) -> Option<Arc<RenderImage>> {
        if self.hidden {
            return None;
        }
        self.request(&key, source);
        let mut visible = self.visible.borrow_mut();
        visible.insert(key.clone());
        let entry = self.images.get(&key).or_else(|| {
            let fallback = key.slot();
            visible.insert(fallback.clone());
            self.images.get(&fallback)
        })?;
        entry.used.set(self.touch());
        Some(entry.image.clone())
    }

    pub fn cover(&self, sid: u32, class: SizeClass, online: bool) -> Option<Arc<RenderImage>> {
        if sid == 0 {
            return None;
        }
        self.visible_image(Key::Cover(sid, class), Source::Cover { online })
    }

    pub fn preview(&self, background: &Background) -> Option<Arc<RenderImage>> {
        self.visible_image(
            Key::Background(background.id),
            Source::Preview(background.data.clone()),
        )
    }

    pub fn score(&self, path: &Path) -> Option<Arc<RenderImage>> {
        // Local::background resolves files/<prefix>/<prefix>/<sha256> in the lazer store.
        let id = crate::lazer::file_id(path.file_name()?.to_str()?)?;
        self.visible_image(Key::Background(id), Source::Score(path.to_owned()))
    }

    pub fn avatar(&self, path: &Path) -> Option<Arc<RenderImage>> {
        self.visible_image(Key::Avatar(path.to_owned()), Source::Avatar)
    }

    pub(super) fn accept(&mut self, loaded: Loaded, mib: u32, cx: &mut App) -> bool {
        let Request { key, source, epoch } = loaded.request;
        if epoch != self.epoch.load(Ordering::Relaxed) {
            return false;
        }
        let slot = key.slot();
        self.pending.get_mut().remove(&slot);
        let Some(image) = loaded.image else {
            if self.failed.len() >= 256 {
                self.failed.clear()
            }
            self.failed.insert(
                slot,
                (
                    Instant::now(),
                    matches!(source, Source::Cover { online: true }),
                ),
            );
            return true;
        };
        self.failed.remove(&slot);
        let bytes = (0..image.frame_count())
            .map(|i| image.as_bytes(i).map_or(0, <[u8]>::len))
            .sum();
        let kind = source.kind();
        let entry = Entry {
            image,
            bytes,
            kind,
            used: Cell::new(self.touch()),
        };
        self.remove(&key, cx);
        self.images.insert(key, entry);
        self.bytes += bytes;
        let max = match kind {
            Kind::Cover => MAX_ENTRIES,
            Kind::Preview => 1,
            Kind::Score => RECENT_BACKGROUNDS,
            Kind::Avatar => RECENT_AVATARS,
        };
        if kind != Kind::Cover && self.images.values().filter(|e| e.kind == kind).count() > max {
            self.evict(Some(kind), cx);
        }
        self.trim(mib, cx);
        true
    }

    fn remove(&mut self, key: &Key, cx: &mut App) {
        if let Some(entry) = self.images.remove(key) {
            self.bytes -= entry.bytes;
            cx.drop_image(entry.image, None);
        }
    }

    fn evict(&mut self, kind: Option<Kind>, cx: &mut App) {
        let visible = self.visible.get_mut();
        let key = self
            .images
            .iter()
            .filter(|(_, e)| kind.is_none_or(|k| k == e.kind))
            .min_by_key(|(key, e)| (visible.contains(key), e.used.get()))
            .expect("eviction requires at least one matching image")
            .0
            .clone();
        self.remove(&key, cx);
    }

    pub fn trim(&mut self, mib: u32, cx: &mut App) {
        let limit = mib as usize * 1024 * 1024;
        while self.bytes > limit || self.images.len() > MAX_ENTRIES {
            self.evict(None, cx);
        }
    }

    pub(super) fn cancel_pending(&mut self) {
        self.epoch.fetch_add(1, Ordering::Relaxed);
        for pool in [&self.covers, &self.local] {
            while pool.queue.try_recv().is_ok() {}
        }
        self.pending.get_mut().clear();
        self.visible.get_mut().clear();
        self.failed.clear();
    }

    fn clear_matching(&mut self, cx: &mut App, discard: impl Fn(Kind) -> bool) {
        self.cancel_pending();
        self.images.retain(|_, e| {
            if !discard(e.kind) {
                return true;
            }
            self.bytes -= e.bytes;
            cx.drop_image(e.image.clone(), None);
            false
        });
    }
    pub(super) fn clear_covers(&mut self, cx: &mut App) {
        self.clear_matching(cx, |k| k == Kind::Cover);
    }
    pub(super) fn end_preview(&mut self, cx: &mut App) {
        // A hit on a recent score reuses the existing entry and its LRU slot.
        self.clear_matching(cx, |k| k == Kind::Preview);
    }
    pub(super) fn invalidate_avatar(&mut self, path: &Path, cx: &mut App) {
        let key = Key::Avatar(path.to_owned());
        if self.pending.get_mut().contains(&key) {
            self.cancel_pending();
        }
        self.failed.remove(&key);
        self.remove(&key, cx);
    }
    pub fn clear(&mut self, cx: &mut App) {
        self.clear_matching(cx, |_| true)
    }
}
