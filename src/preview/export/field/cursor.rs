//! 光标在物件和判定之后绘制。对照回放按自身时间采样轨迹。
use super::{DARK, Draw};

impl Draw<'_> {
    pub(super) fn cursors(&mut self, path: &mut crate::preview::standard::TrailPath) {
        let scene = self.scene;
        let ghost = scene.ghost.and_then(|g| Some((g, g.at(self.ms)?)));
        if scene.style.trail
            && let Some((g, (p, _))) = ghost
        {
            g.draw_trail(self.ms, p, |at, fade| {
                self.circle(at, 1.6 + 4.6 * fade, 0., g.color, 0.36 * fade)
            });
        }
        let k = scene.style.cursor_scale.clamp(0.25, 3.);
        let data = &scene.track.data;
        // 实况的光标在整数谱面毫秒插值，曝光和拖尾寿命仍使用未取整的采样时刻。
        let mut sample = data.sample(self.ms);
        if scene.style.look.live && self.ms.fract() != 0. {
            (sample.x, sample.y) = data.cursor(self.ms.floor());
        }
        crate::preview::standard::Pointer {
            replay: data,
            sample,
            skin: self.skin,
            look: scene.style.look,
            size: k,
            color: scene.style.cursor_color,
            primary: scene.ghost.map(|g| g.primary),
            trail: scene.style.trail,
        }
        .paint(self, Some(path));
        if let Some((g, (p, down))) = ghost {
            let r = if down { 12.5 * k } else { 10. * k };
            self.circle(p, r + 1.2 * k, 4.3 * k, DARK, 0.52);
            self.circle(p, r, 0., g.color, if down { 0.35 } else { 0.18 });
            self.circle(p, r, 2. * k, g.color, 0.90);
            self.circle(p, 2.6 * k, 0., g.color, 0.85);
        }
    }
}
