//! 其他三种玩法的选图预览。录像的实际输入时间图由回放面板单独绘制。
use super::*;

impl Painter<'_> {
    fn fade(&self, distance: f32) -> f32 {
        if self.mods.hidden {
            ((distance - 0.17) * 4.).clamp(0., 1.)
        } else {
            1.
        }
    }

    pub(super) fn mania(&mut self, chart: &Chart) {
        let keys = chart.cs.round().clamp(1., 18.) as usize;
        let width = (440. / keys as f32).min(66.);
        let left = 256. - width * keys as f32 / 2.;
        let view = self.mods.approach(7.);
        for i in 0..keys {
            self.rect(
                P(left + width * i as f32, -48.),
                width - 1.,
                480.,
                0.,
                color(0x080916, 0.78),
            );
        }
        self.rect(
            P(left, 357.),
            width * keys as f32,
            3.,
            0.,
            color(WHITE, 0.88),
        );
        for (_, n) in chart.visible(self.ms, view).take(MAX_VISIBLE) {
            let col = ((n.pos.0 / 512. * keys as f32) as usize).min(keys - 1);
            let col = if self.mods.mirror {
                keys - 1 - col
            } else {
                col
            };
            let x = left + width * col as f32 + 2.;
            let d = (n.start - self.ms) / view;
            let a = self.fade(d);
            let hex = if keys % 2 == 1 && col == keys / 2 {
                COLORS[4]
            } else {
                COLORS[col.min(keys - col - 1) % 2]
            };
            let top = (357. - (n.end - self.ms) / view * 405.).max(-48.);
            let bottom = (357. - d * 405.).min(357.);
            if n.end >= self.ms {
                self.rect(
                    P(x, top),
                    width - 4.,
                    bottom - top,
                    3.,
                    color(hex, a * 0.58),
                );
                self.rect(P(x, bottom - 12.), width - 4., 12., 3., color(hex, a));
            }
            if d < 0. && self.ms - n.end < 120. {
                self.rect(
                    P(x, 361.),
                    width - 4.,
                    38.,
                    4.,
                    color(hex, 0.85 * (1. - (self.ms - n.end).max(0.) / 120.)),
                );
            }
        }
    }

    pub(super) fn taiko(&mut self, chart: &Chart) {
        let view = self.mods.approach(5.);
        let mirror = self.mods.mirror;
        let x = move |v: f32| if mirror { 512. - v } else { v };
        self.rect(P(-64., 123.), 640., 115., 8., color(0x090913, 0.82));
        self.ring(P(x(20.), 180.), 38., 3., WHITE, 0.62);
        self.ring(P(x(20.), 180.), 29., 1., WHITE, 0.52);
        for (_, n) in chart.visible(self.ms, view).rev().take(MAX_VISIBLE) {
            let progress = (n.start - self.ms) / view;
            let p = x(20. + progress.max(0.) * 556.);
            let a = self.fade(progress) * (1. - (self.ms - n.end) / 135.).clamp(0., 1.);
            let r = if n.big { 33. } else { 22. };
            if n.end > n.start {
                let end = x(20. + ((n.end - self.ms) / view).clamp(0., 1.) * 556.);
                self.rect(
                    P(p.min(end), 166.),
                    (end - p).abs(),
                    28.,
                    12.,
                    color(0xffbc55, a),
                );
            }
            self.circle(
                P(p, 180.),
                r,
                color(if n.rim { 0x63cdff } else { 0xff6967 }, a),
                3.,
                color(WHITE, a),
            );
            self.ring(P(p, 180.), r * 0.6, 1.5, WHITE, a * 0.65);
        }
    }

    pub(super) fn catch(&mut self, chart: &Chart) {
        let view = self.mods.approach(chart.ar);
        let radius = self.mods.radius(chart.cs) * 0.58;
        for (_, n) in chart.visible(self.ms, view).take(MAX_VISIBLE) {
            let count = if n.spinner {
                0
            } else {
                ((n.end - n.start) / 95.).clamp(0., 100.) as usize
            };
            for i in 0..=count {
                let time = n.start + (n.end - n.start) * i as f32 / count.max(1) as f32;
                let d = (time - self.ms) / view;
                if !(0.0..=1.).contains(&d) {
                    continue;
                }
                let x = n.at(time).flip(self.mods).0;
                let r = if i == 0 || i == count {
                    radius
                } else {
                    radius * 0.46
                };
                let y = 360. - d * 408.;
                self.circle(
                    P(x, y),
                    r,
                    color(COLORS[n.combo % COLORS.len()], self.fade(d)),
                    1.8,
                    color(WHITE, self.fade(d)),
                );
                self.dot(
                    P(x - r * 0.29, y - r * 0.36),
                    r * 0.23,
                    WHITE,
                    self.fade(d) * 0.8,
                );
            }
        }
        let x = chart.cursor(self.ms).flip(self.mods).0;
        self.rect(
            P(x - radius * 2.6, 368.),
            radius * 5.2,
            11.,
            5.,
            color(WHITE, 1.),
        );
        self.rect(
            P(x - radius * 1.8, 380.),
            radius * 3.6,
            6.,
            3.,
            color(COLORS[0], 1.),
        );
    }
}
