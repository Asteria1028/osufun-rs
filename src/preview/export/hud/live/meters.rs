use super::paint::Brush;
use super::*;

pub(super) fn cross(rgb: u32) -> Pixmap {
    use resvg::tiny_skia::{LineCap, Paint, PathBuilder, Stroke, Transform};
    let mut bitmap = Pixmap::new(24, 24).unwrap();
    let mut path = PathBuilder::new();
    path.move_to(6., 6.);
    path.line_to(18., 18.);
    path.move_to(18., 6.);
    path.line_to(6., 18.);
    let mut paint = Paint::default();
    let [_, r, g, b] = rgb.to_be_bytes();
    paint.set_color_rgba8(r, g, b, 255);
    bitmap.stroke_path(
        &path.finish().unwrap(),
        &paint,
        &Stroke {
            width: 5.5,
            line_cap: LineCap::Round,
            ..Default::default()
        },
        Transform::identity(),
        None,
    );
    bitmap
}

fn band(radius: f32) -> usize {
    if radius < 0.33 {
        0
    } else if radius < 0.66 {
        1
    } else if radius <= 1. {
        2
    } else {
        3
    }
}

impl Frame<'_, '_> {
    pub(super) fn aim(&mut self, a: Area, direction: &Pixmap, plus: &Pixmap) {
        let look = self.scene.style.look;
        let motion = self.strikes.state.aim;
        let opacity = a.opacity * motion.alpha(self.ms);
        if opacity <= 0.001 {
            return;
        }
        let cx = a.x + a.w * 0.5;
        let cy = a.y + a.h * 0.5;
        let r = a.w * 0.5;
        if look.aim_normalize {
            self.out
                .stamp(direction, a.x, a.y, a.w / direction.width() as f32, opacity);
        }
        // 皮肤可能在 128×128 的圆外保留了留白。圆心和坐标轴按实际判定半径定位。
        let source = self.skin.filter(|_| !look.aim_fallback);
        for (key, tint) in [("hitcircle", 0x333333), ("hitcircleoverlay", a.color)] {
            let picture = source.and_then(|s| s.frame(key, 0.)).or(match key {
                "hitcircle" => self.backup.circle.as_ref(),
                _ => self.backup.overlay.as_ref(),
            });
            if let Some(pic) = picture {
                let w = pic.width * r / 64.;
                let h = pic.height * r / 64.;
                self.graphic(
                    pic,
                    [cx - w * 0.5, cy - h * 0.5, w, h],
                    Brush {
                        tint,
                        ..Brush::new(opacity * 0.8)
                    },
                );
            } else if key == "hitcircle" {
                self.circle([cx, cy], r * 0.95, 0., 0x151518, opacity * 0.52);
            } else {
                self.circle([cx, cy], r * 0.945, r * 0.095, a.color, opacity * 0.8);
                self.circle([cx, cy], r * 0.815, r * 0.105, 0x333338, opacity * 0.48);
            }
        }
        let life = f32::from(look.aim_seconds) * 1000.;
        let size = r * f32::from(look.aim_size) / 100.;
        let cross = size * std::f32::consts::SQRT_2 / 8.;
        let start = self
            .strikes
            .recent
            .partition_point(|e| self.ms - e.ms >= life);
        for s in &self.strikes.recent[start..] {
            if s.omit_aim {
                continue;
            }
            let distance = s.xy.0.hypot(s.xy.1);
            let scale = if look.aim_cap && distance > 1.2 {
                r * 1.2 / distance
            } else {
                r
            };
            let x = cx + s.xy.0 * scale;
            let y = cy + s.xy.1 * scale;
            let age = (self.ms - s.ms) / life;
            self.out.layer(
                &self.marks[band(distance)],
                [x - cross * 0.5, y - cross * 0.5],
                cross / 24.,
                opacity * 0.7 * (1. - age * age),
                true,
            );
        }
        let avg = motion.position(self.ms);
        let width = size * 0.25;
        self.out.stamp(
            plus,
            cx + avg.0 * r - width * 0.5,
            cy + avg.1 * r - width * 0.5,
            width / 64.,
            opacity,
        );
        if look.aim_ur {
            let ur = motion.ur(self.ms, look.aim_ur_decimals, look.aim_ur_static)
                * self.scene.mods.radius(self.scene.chart.cs)
                * 1.00041;
            let height = self.unit * (1080. / 768.) * 15. * f32::from(look.aim_ur_scale) / 100.;
            self.label(
                self.hud_font,
                Area {
                    y: a.y + a.h + self.unit * 5.625,
                    h: height * 0.715,
                    opacity,
                    ..a
                },
                &format!("{:.*}UR", look.aim_ur_decimals as usize, ur),
                0.5,
                height,
            );
        }
    }

    pub(super) fn timing(&mut self, a: Area, pointer: &Pixmap) {
        let look = self.scene.style.look;
        let motion = self.strikes.state.timing;
        let opacity = a.opacity * motion.alpha(self.ms);
        if opacity <= 0.001 {
            return;
        }
        let windows = self.scene.track.judgements.windows.map(f32::round);
        let cx = a.x + a.w * 0.5;
        let cy = a.y + a.h * 0.5;
        let rate = if look.timing_speed {
            self.scene.track.data.rate_at(self.ms).max(0.01)
        } else {
            1.
        };
        let step = a.scale * 0.8 / rate;
        let half = windows[2] * step;
        self.out
            .rect([cx - half, a.y, half * 2., a.h], 0, 0.6 * opacity);
        let mut edge = 0.;
        for (limit, color) in windows.into_iter().zip([CYAN, GREEN, GOLD]) {
            let x = limit * step;
            let width = x - edge;
            for left in [cx - x, cx + edge] {
                self.out
                    .rect([left, cy - a.h * 0.125, width, a.h * 0.25], color, opacity);
            }
            edge = x;
        }
        self.out
            .rect([cx - a.scale, a.y, 2. * a.scale, a.h], a.color, opacity);
        if look.timing_pointer {
            let x = cx + motion.position(self.ms).0 * step;
            let k = a.scale * 0.38;
            self.out
                .stamp(pointer, x - 12. * k, cy - a.h * 0.125 - 20. * k, k, opacity);
        }
        let life = f32::from(look.timing_seconds) * 1000.;
        let width = (3. * a.scale).max(1.);
        let start = self
            .strikes
            .recent
            .partition_point(|s| self.ms - s.ms >= life);
        for s in &self.strikes.recent[start..] {
            let x = cx + s.offset * step;
            let (h, color, strength) = if s.positional {
                if !look.timing_misses {
                    continue;
                }
                (a.h * f32::from(look.timing_miss_scale) / 100., RED, 0.8)
            } else {
                let idx = windows.partition_point(|&w| w <= s.offset.abs());
                (a.h, [CYAN, GREEN, GOLD, WHITE][idx], 0.4)
            };
            let alpha = opacity * strength * (1. - (self.ms - s.ms) / life);
            self.out.bar(
                [x - width * 0.5, cy - h * 0.5, width, h],
                color,
                alpha,
                !s.positional,
            );
        }
    }

    pub(super) fn progress(&mut self, a: Area) {
        let t = (self.ms / self.scene.chart.duration.max(1.)).clamp(0., 1.);
        let r = a.w * 0.5;
        let center = [a.x + r, a.y + r];
        self.circle(center, r, 0., 0x14141b, a.opacity * 0.85);
        self.circle(center, r, 0.22 * r, a.color, 0.43 * a.opacity);
        // 单位圆上相邻点相互覆盖，不为每个进度值缓存一张纹理。
        let n = (r * 2.).ceil().clamp(32., 96.) as u32;
        for i in 0..(t * n as f32).round() as u32 {
            let (sin, cos) = (std::f32::consts::TAU * i as f32 / n as f32).sin_cos();
            self.circle(
                [center[0] + sin * r * 0.88, center[1] - cos * r * 0.88],
                r * 0.12,
                0.,
                a.color,
                a.opacity,
            );
        }
    }
}

#[test]
fn aim_color_depends_on_distance_not_the_score() {
    assert_eq!(
        [0., 0.329, 0.33, 0.659, 0.66, 1., 1.0001].map(band),
        [0, 0, 1, 1, 2, 2, 3]
    );
}
