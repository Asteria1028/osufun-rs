use super::{Component, V};
use gpui_kit::{Bounds, Pixels, Point, point, px, size};

/// 将 1024×768 的基准布局按短边等比缩放。额外宽度归入实际的锚点间距，
/// 不能把 HUD 固定在中间的 4:3 游戏区，否则宽屏右侧计数器会贴到物件上。
#[derive(Clone, Copy)]
pub(super) struct Viewport {
    pub mask: Bounds<Pixels>,
    extent: V,
    scale: f32,
}

impl Viewport {
    pub fn new(bounds: Bounds<Pixels>) -> Option<Self> {
        // 上下预留给当前状态、警告、回放帧数和失误定位按钮。
        let extent = V(
            f32::from(bounds.size.width) - 12.,
            f32::from(bounds.size.height) - 107.,
        );
        if extent.0 <= 0. || extent.1 <= 0. {
            return None;
        }
        let mask = Bounds::new(
            bounds.origin + point(px(6.), px(42.)),
            size(px(extent.0), px(extent.1)),
        );
        let scale = (extent.0 / 1024.).min(extent.1 / 768.);
        Some(Self {
            mask,
            extent,
            scale,
        })
    }

    pub fn place(self, c: &Component, natural: V) -> Placement {
        let sx = c.scale.0 * self.scale * c.width.unwrap_or(natural.0) / natural.0;
        let sy = c.scale.1 * self.scale * c.height.unwrap_or(natural.1) / natural.1;
        let (sin, cos) = c.angle.sin_cos();
        // 直角旋转是误差条的默认布局。去除三角函数舍入误差，以免遮罩多取一行像素。
        let snap = |value: f32| if value.abs() < 1e-6 { 0. } else { value };
        Placement {
            anchor: self.mask.origin
                + point(
                    px(self.extent.0 * c.anchor.0 + c.offset.0 * self.scale),
                    px(self.extent.1 * c.anchor.1 + c.offset.1 * self.scale),
                ),
            origin: V(natural.0 * c.origin.0, natural.1 * c.origin.1),
            scale: V(sx, sy),
            sin: snap(sin),
            cos: snap(cos),
            angle: c.angle,
        }
    }
}

/// Anchor 落在父容器上，Origin 落在元素自身上。先缩放坐标，再绕 Origin 旋转。
#[derive(Clone, Copy)]
pub(super) struct Placement {
    anchor: Point<Pixels>,
    origin: V,
    pub scale: V,
    sin: f32,
    cos: f32,
    pub angle: f32,
}

impl Placement {
    pub fn point(&self, x: f32, y: f32) -> Point<Pixels> {
        let x = (x - self.origin.0) * self.scale.0;
        let y = (y - self.origin.1) * self.scale.1;
        self.anchor
            + point(
                px(x * self.cos - y * self.sin),
                px(x * self.sin + y * self.cos),
            )
    }

    pub fn bounds(&self, center: V, dim: V) -> Bounds<Pixels> {
        let w = dim.0 * self.scale.0;
        let h = dim.1 * self.scale.1;
        let extent = size(
            px(w * self.cos.abs() + h * self.sin.abs()),
            px(w * self.sin.abs() + h * self.cos.abs()),
        );
        Bounds::new(
            self.point(center.0, center.1) - point(extent.width * 0.5, extent.height * 0.5),
            extent,
        )
    }
}
