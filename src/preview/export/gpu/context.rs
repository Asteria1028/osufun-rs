//! 一次录像导出使用独立的显存预算。它不依赖 GPUI 窗口或交换链，最小化也能继续渲染。
use crate::graphics::Gpu;
use anyhow::Result;
use std::{ops::Deref, sync::Arc};
use wgpu::{Texture, TextureFormat, TextureUsages};

#[derive(Clone)]
pub(super) struct Context {
    device_state: Arc<Gpu>,
    pub available: usize,
    pub budget: super::budget::Budget,
}

impl Deref for Context {
    type Target = Gpu;
    fn deref(&self) -> &Gpu {
        &self.device_state
    }
}

impl Context {
    pub fn new() -> Result<Self> {
        let device_state = Gpu::acquire()?;
        Ok(Self {
            available: super::budget::available(&device_state.info),
            budget: Default::default(),
            device_state,
        })
    }

    pub fn texture(&self, size: [u32; 2], format: TextureFormat, usage: TextureUsages) -> Texture {
        self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("movie texture"),
            size: extent(size),
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: usage | TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        })
    }

    pub fn buffer(&self, bytes: u64, usage: wgpu::BufferUsages) -> wgpu::Buffer {
        self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("movie data"),
            size: bytes,
            usage,
            mapped_at_creation: false,
        })
    }

    pub fn upload(&self, texture: &Texture, [x, y]: [u32; 2], size: [u32; 2], data: &[u8]) {
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d { x, y, z: 0 },
                aspect: wgpu::TextureAspect::All,
            },
            data,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(size[0] * 4),
                rows_per_image: None,
            },
            extent(size),
        );
    }
}

fn extent([width, height]: [u32; 2]) -> wgpu::Extent3d {
    wgpu::Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    }
}
