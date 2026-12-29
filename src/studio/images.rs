//! 解码后的图片由窗口统一管理。界面只登记需求，后台线程读取和解码，
//! 结果通过 `Event::ImageReady` 回到 UI 线程，再按像素字节数和条目数控制缓存。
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
    Jacket(usize),
    Background([u8; 32]),
    Avatar(PathBuf),
}

impl Key {
    // 同一谱面集的大图和缩略图共用一个下载位置，避免并发下载同一份原图。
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
    Jacket,
    Preview,
    LocalBackground,
    Avatar,
}

enum Source {
    Jacket(PathBuf, Box<crate::lazer::music::Track>),
    Cover { online: bool },
    Preview(Arc<Vec<u8>>),
    LocalBackground(PathBuf),
    Avatar,
}

impl Source {
    fn kind(&self) -> Kind {
        match self {
            Self::Cover { .. } => Kind::Cover,
            Self::Jacket(..) => Kind::Jacket,
            Self::Preview(_) => Kind::Preview,
            Self::LocalBackground(_) => Kind::LocalBackground,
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
    fn new(n: usize, api: &Api, events: &Sender<Event>, epoch: &Arc<AtomicU64>) -> Self {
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
                        (Key::Jacket(_), Source::Jacket(root, track)) => {
                            track.files(root).ok().and_then(|assets| assets.background)
                        }
                        (Key::Cover(sid, _), Source::Cover { online: true }) => {
                            api.cover(*sid, &root).ok()
                        }
                        (Key::Cover(sid, _), Source::Cover { online: false }) => {
                            Some(api::cover_path(&root, *sid))
                        }
                        (Key::Background(_), Source::LocalBackground(p))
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
    pub local_backgrounds: usize,
    pub avatars: usize,
}

pub(crate) struct Images {
    images: HashMap<Key, Entry>,
    bytes: usize,
    // 构造卡片时只有 &self，也需要记录访问顺序和可见图片。
    // Cell 适合可复制的计数器，RefCell 在运行时检查集合的借用，两者都只在 UI 线程使用。
    tick: Cell<u64>,
    visible: RefCell<HashSet<Key>>,
    pending: RefCell<HashSet<Key>>,
    failed: HashMap<Key, (Instant, bool)>,
    epoch: Arc<AtomicU64>,
    covers: Workers,
    local: Workers,
    pub(crate) hidden: bool,
}

impl Images {
    pub(super) fn new(api: &Api, events: &Sender<Event>) -> Self {
        let epoch = Arc::new(AtomicU64::new(0));
        Self {
            images: HashMap::new(),
            bytes: 0,
            tick: Cell::new(0),
            visible: Default::default(),
            pending: Default::default(),
            failed: Default::default(),
            covers: Workers::new(COVER_WORKERS, api, events, &epoch),
            // 给本地图片单独留一个工作线程，避免网络封面阻塞预览和成绩页。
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
                Kind::Cover | Kind::Jacket => result.covers += entry.bytes,
                Kind::Preview => result.preview += entry.bytes,
                Kind::LocalBackground => result.local_backgrounds += entry.bytes,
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

    fn request(&self, key: &Key, allow_online: bool, source: impl FnOnce() -> Source) {
        // 主窗口最小化时，独立播放器仍可请求当前曲目的单张缩略图。
        if (self.hidden && !matches!(key, Key::Jacket(_))) || self.images.contains_key(key) {
            return;
        }
        let slot = key.slot();
        if let Some((when, online)) = self.failed.get(&slot)
            && (*online || !allow_online)
            && when.elapsed() < Duration::from_secs(30)
        {
            return;
        }
        let mut pending = self.pending.borrow_mut();
        if pending.contains(&slot) {
            return;
        }
        let workers = if matches!(key, Key::Jacket(_)) {
            if pending
                .iter()
                .filter(|k| matches!(k, Key::Jacket(_)))
                .count()
                >= 2
            {
                return;
            }
            &self.covers
        } else if matches!(key, Key::Cover(..)) {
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
                source: source(),
                epoch: self.epoch.load(Ordering::Relaxed),
            })
            .is_ok()
        {
            pending.insert(slot);
        }
    }

    pub fn prefetch(&self, sid: u32) {
        if sid != 0 {
            self.request(&Key::Cover(sid, SizeClass::Thumb), true, || Source::Cover {
                online: true,
            })
        }
    }

    fn visible_image(
        &self,
        key: Key,
        online: bool,
        source: impl FnOnce() -> Source,
    ) -> Option<Arc<RenderImage>> {
        if self.hidden {
            return None;
        }
        self.request(&key, online, source);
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
        self.visible_image(Key::Cover(sid, class), online, || Source::Cover { online })
    }

    pub fn preview(&self, background: &Background) -> Option<Arc<RenderImage>> {
        self.visible_image(Key::Background(background.id), false, || {
            Source::Preview(background.data.clone())
        })
    }

    pub fn local_background(&self, path: &Path) -> Option<Arc<RenderImage>> {
        // Both recent scores and music resolve files/<prefix>/<prefix>/<sha256>.
        let id = crate::lazer::file_id(path.file_name()?.to_str()?)?;
        self.visible_image(Key::Background(id), false, || {
            Source::LocalBackground(path.to_owned())
        })
    }

    // A collection's indices are stable until scan_music clears this class.
    // Never resolve Realm links or decode full images on the rendering thread.
    pub fn jacket(
        &self,
        library: &crate::lazer::music::Collection,
        index: usize,
    ) -> Option<Arc<RenderImage>> {
        if self.hidden {
            return None;
        }
        let key = Key::Jacket(index);
        self.visible.borrow_mut().insert(key);
        self.mini_jacket(library, index)
    }

    pub(crate) fn mini_jacket(
        &self,
        library: &crate::lazer::music::Collection,
        index: usize,
    ) -> Option<Arc<RenderImage>> {
        let key = Key::Jacket(index);
        if let Some(entry) = self.images.get(&key) {
            entry.used.set(self.touch());
            return Some(entry.image.clone());
        }
        if let Some(track) = library.tracks.get(index)
            && track.has_background()
        {
            // 虚拟列表每帧都会询问可见行。确认还有空位且不在失败冷却期后再复制曲目信息。
            self.request(&key, false, || {
                Source::Jacket(library.root.clone(), Box::new(track.clone()))
            });
        }
        None
    }

    pub fn avatar(&self, path: &Path) -> Option<Arc<RenderImage>> {
        self.visible_image(Key::Avatar(path.to_owned()), false, || Source::Avatar)
    }

    pub(super) fn accept(&mut self, loaded: Loaded, mib: u32, cx: &mut App) -> bool {
        let Request { key, source, epoch } = loaded.request;
        // 切页后可能又请求了同一张图。先核对这一批请求的编号，
        // 否则旧结果会删掉新请求的 pending 标记，甚至把刚清掉的图重新放进缓存。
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
            Kind::Jacket if self.hidden => 1,
            Kind::Jacket => 96,
            Kind::Preview => 1,
            Kind::LocalBackground => RECENT_BACKGROUNDS,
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
            // 从 HashMap 移除只释放了这里持有的引用，还要通知 GPUI 清理相应的图集资源。
            cx.drop_image(entry.image, None);
        }
    }

    fn evict(&mut self, kind: Option<Kind>, cx: &mut App) {
        let visible = self.visible.get_mut();
        // 元组按字段顺序比较，false 排在 true 前面。优先淘汰屏幕外的图片，同组再选最久未用的。
        let key = self
            .images
            .iter()
            .filter(|(_, e)| kind.is_none_or(|k| k == e.kind))
            .min_by_key(|(key, e)| (!self.hidden && visible.contains(key), e.used.get()))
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
    pub(super) fn clear_jackets(&mut self, cx: &mut App) {
        self.clear_matching(cx, |k| k == Kind::Jacket);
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
