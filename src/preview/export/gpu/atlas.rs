//! 只缓存一次任务中不可变的素材。小图共用图集，整屏故事板图单独分配。
//! 队列提交前不能复用这次绘制引用的区域，否则后一次 write_texture 会覆盖前一次。
use super::{super::field, Context};
use etagere::{AllocId, AtlasAllocator, size2};
use resvg::tiny_skia::Pixmap;
use std::collections::HashMap;
use wgpu::{BindGroup, TextureFormat, TextureUsages};

const EDGE: u32 = 2048;
const ITEMS: usize = 768;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(in crate::preview::export) enum Key {
    Game(field::Key),
    Story(usize),
    Hud(usize),
}

#[derive(Clone)]
pub(super) struct Region {
    pub group: BindGroup,
    pub texels: [f32; 4],
}

pub(super) struct Sheet {
    pub texture: wgpu::Texture,
    pub region: Region,
}

struct Page {
    sheet: Sheet,
    layout: AtlasAllocator,
}

struct Slot {
    region: Region,
    used: u64,
    allocation: Option<(usize, AllocId)>,
    bytes: usize,
}

pub(super) struct Atlas {
    ctx: Context,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    pages: Vec<Page>,
    images: HashMap<Key, Slot>,
    large: usize,
    generation: u64,
    victims: [Vec<(u64, Key)>; 2],
    sorted: bool,
}

impl Atlas {
    pub fn new(ctx: &Context, layout: wgpu::BindGroupLayout) -> Self {
        let sampler = ctx.device.create_sampler(&wgpu::SamplerDescriptor {
            min_filter: wgpu::FilterMode::Linear,
            mag_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        Self {
            ctx: ctx.clone(),
            layout,
            sampler,
            pages: vec![],
            images: HashMap::new(),
            large: 0,
            generation: 0,
            victims: Default::default(),
            sorted: false,
        }
    }

    pub fn sheet(&self, size: [u32; 2], format: TextureFormat) -> Sheet {
        let usage = if format == TextureFormat::Rg8Unorm {
            TextureUsages::RENDER_ATTACHMENT
        } else {
            TextureUsages::COPY_DST
        };
        let texture = self.ctx.texture(size, format, usage);
        let view = texture.create_view(&Default::default());
        let group = self
            .ctx
            .device
            .create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("movie sprite"),
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                ],
            });
        let region = Region {
            group,
            texels: [0., 0., size[0] as f32, size[1] as f32],
        };
        Sheet { texture, region }
    }

    pub fn submitted(&mut self) {
        self.generation += 1;
        self.sorted = false;
    }

    fn evict(&mut self, large: Option<bool>) -> bool {
        // 大图或碎片化空位可能一次就要回收几十张贴图。每批按需排序一次，
        // 之后只检查候选项，跳过本批重新使用的素材，避免每回收一张都扫描整张表。
        if !self.sorted {
            for list in &mut self.victims {
                list.clear();
            }
            for (&key, item) in &self.images {
                if item.used != self.generation {
                    self.victims[usize::from(item.allocation.is_none())].push((item.used, key));
                }
            }
            for list in &mut self.victims {
                list.sort_unstable_by_key(|(age, _)| std::cmp::Reverse(*age));
            }
            self.sorted = true;
        }
        let old = loop {
            let class = large.unwrap_or_else(|| {
                let age = |which: usize| self.victims[which].last().map_or(u64::MAX, |v| v.0);
                age(1) < age(0)
            });
            let Some((_, key)) = self.victims[usize::from(class)].pop() else {
                return false;
            };
            if let std::collections::hash_map::Entry::Occupied(e) = self.images.entry(key)
                && e.get().used != self.generation
            {
                break e.remove();
            }
        };
        if let Some((page, id)) = old.allocation {
            self.pages[page].layout.deallocate(id);
        }
        self.large -= old.bytes;
        true
    }

    fn small(&mut self, [w, h]: [u32; 2], data: &[u8]) -> Option<Slot> {
        let need = size2(w as i32, h as i32);
        loop {
            for (i, page) in self.pages.iter_mut().enumerate() {
                if let Some(slot) = page.layout.allocate(need) {
                    let x = slot.rectangle.min.x as u32;
                    let y = slot.rectangle.min.y as u32;
                    self.ctx.upload(&page.sheet.texture, [x, y], [w, h], data);
                    return Some(Slot {
                        region: Region {
                            group: page.sheet.region.group.clone(),
                            texels: [x as f32, y as f32, w as f32, h as f32],
                        },
                        used: self.generation,
                        allocation: Some((i, slot.id)),
                        bytes: 0,
                    });
                }
            }
            if self.pages.len() < self.ctx.budget.pages {
                let sheet = self.sheet([EDGE; 2], TextureFormat::Rgba8Unorm);
                self.pages.push(Page {
                    sheet,
                    layout: AtlasAllocator::new(size2(EDGE as i32, EDGE as i32)),
                });
            } else if !self.evict(Some(false)) {
                return None;
            }
        }
    }

    pub fn find(&mut self, key: Key, bitmap: &Pixmap) -> Option<Region> {
        if let Some(slot) = self.images.get_mut(&key) {
            slot.used = self.generation;
            return Some(slot.region.clone());
        }
        if self.images.len() == ITEMS && !self.evict(None) {
            return None;
        }
        let size = [bitmap.width(), bitmap.height()];
        if size
            .iter()
            .any(|&x| x > self.ctx.device.limits().max_texture_dimension_2d)
        {
            return None;
        }
        if size.iter().all(|&x| x <= EDGE / 2)
            && let Some(slot) = self.small(size, bitmap.data())
        {
            let region = slot.region.clone();
            self.images.insert(key, slot);
            return Some(region);
        }
        let bytes = bitmap.data().len();
        while self.large + bytes > self.ctx.budget.large {
            if !self.evict(Some(true)) {
                return None;
            }
        }
        let sheet = self.sheet(size, TextureFormat::Rgba8Unorm);
        self.ctx.upload(&sheet.texture, [0, 0], size, bitmap.data());
        self.large += bytes;
        self.images.insert(
            key,
            Slot {
                region: sheet.region.clone(),
                used: self.generation,
                allocation: None,
                bytes,
            },
        );
        Some(sheet.region)
    }
}
