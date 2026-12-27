//! 图片层不负责排版标题。文字或评级已经占据中心时，只保留渐变底色。
use super::*;

#[derive(Clone, Copy)]
pub(super) enum CoverStyle {
    Feed,
    Detail,
    Queue,
    Grade,
}

/// 图片和覆盖它的渐变需要共用父容器的四条边。嵌套的百分比高度在
/// 150% 缩放下会独立取整，滚动到半像素时可能多画一行未遮暗的原图。
pub(super) fn cover_image(image: std::sync::Arc<RenderImage>, top: f32, bottom: f32) -> Img {
    img(image)
        .absolute()
        .inset_0()
        .size_full()
        .rounded_t(px(top))
        .rounded_b(px(bottom))
        .object_fit(ObjectFit::Cover)
}

impl Studio {
    pub(super) fn cover(&self, sid: u32, style: CoverStyle, online: bool) -> Div {
        let (class, top, bottom) = match style {
            CoverStyle::Feed => (SizeClass::Thumb, 12., 0.),
            CoverStyle::Detail => (SizeClass::Detail, 0., 0.),
            CoverStyle::Queue => (SizeClass::Thumb, 8., 8.),
            CoverStyle::Grade => (SizeClass::Thumb, 9., 9.),
        };
        let colors = [0x342042, 0x1b4457, 0x48334b, 0x25284e, 0x284050];
        let base = div()
            .absolute()
            .inset_0()
            .rounded_t(px(top))
            .rounded_b(px(bottom))
            .overflow_hidden()
            .bg(linear_gradient(
                135.,
                linear_color_stop(rgb(colors[sid as usize % colors.len()]), 0.),
                linear_color_stop(rgb(CARD), 1.),
            ));
        match self.images.cover(sid, class, online) {
            Some(image) => base.child(fade(("art", sid as usize), cover_image(image, top, bottom))),
            None if matches!(style, CoverStyle::Feed | CoverStyle::Queue) => base.child(
                row()
                    .size_full()
                    .justify_center()
                    .child(icon(I::Music2, 32., FAINT)),
            ),
            None => base,
        }
    }
}
