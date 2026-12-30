//! 实况的光晕、粒子在物件下层，判定贴图在物件上层。两层都从事件时间直接求值，
//! 不依赖上一帧画了什么，避免随机定位、运动模糊和不同帧率改变物件的表现。
use super::*;

const DURATION: f32 = 1100.;

fn particle(grade: Grade) -> Option<&'static str> {
    match grade {
        Grade::Great => Some("particle300"),
        Grade::Ok => Some("particle100"),
        Grade::Meh => Some("particle50"),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy)]
struct Pose {
    alpha: f32,
    scale: f32,
    y: f32,
    turn: f32,
}

/// 0..1 的平滑阶跃，端点速度为零。
fn smooth(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}

/// 判定出现时的冲量叠加一次阻尼回弹。所有分量用相对时间求值，
/// 每次跳播只需一次计算，不为每个判定注册动画或保存上一帧。
fn pose(ms: f32, single: bool, particles: bool, miss: bool, object: usize) -> Pose {
    let t = (ms / DURATION).clamp(0., 1.);
    let rise = if particles { 80. } else { 120. };
    let attack = (ms / rise).clamp(0., 1.);
    let mut state = Pose {
        scale: 1.,
        alpha: attack * ((DURATION - ms) / 600.).clamp(0., 1.),
        y: 0.,
        turn: 0.,
    };
    if !single {
        // 皮肤的逐帧判定已经包含位移与缩放。
        return state;
    }
    state.scale = if particles {
        0.9 + 0.15 * smooth(t)
    } else {
        let launch = (ms / 96.).clamp(0., 1.);
        let phase = (ms - rise) / 24.;
        0.6 + 0.5 * launch - 0.2 * smooth(phase) + 0.1 * smooth(phase - 1.)
    };
    if miss {
        let wobble = random(&mut seed(object)) - 0.5;
        let fall = ((ms - rise) / (DURATION - rise)).max(0.);
        state.turn = wobble * 0.3 * (smooth(attack) + fall);
        state.y = 45. * t - 5.;
    }
    state
}

/// 各次击打共享单位圆上的粒子方向。按寿命从长到短排列，已过期的尾部可直接跳过。
/// 只在首次用到皮肤粒子时生成表，每次绘制只需计算一次整组的旋转。
struct Spark {
    offset: P,
    lifetime: f32,
}

const SPARK_COUNT: usize = 150;
const SPARK_END: f32 = 1200.;
static SPARKS: std::sync::LazyLock<[Spark; SPARK_COUNT]> = std::sync::LazyLock::new(|| {
    let mut rng = seed(SPARK_COUNT);
    let angle_step = std::f32::consts::PI * (3. - 5_f32.sqrt());
    std::array::from_fn(|i| {
        let (y, x) = (angle_step * i as f32).sin_cos();
        let distance = 35. * random(&mut rng);
        Spark {
            offset: P(x * distance, y * distance),
            lifetime: SPARK_END - 700. * i as f32 / (SPARK_COUNT - 1) as f32,
        }
    })
});

fn sparks(object: usize, age: f32) -> impl Iterator<Item = (P, f32)> {
    let angle = std::f32::consts::TAU * random(&mut seed(object));
    let (s, c) = angle.sin_cos();
    SPARKS
        .iter()
        .take_while(move |spark| age < spark.lifetime)
        .map(move |spark| {
            let opacity = (1. - age / spark.lifetime).powi(2);
            let P(x, y) = spark.offset;
            let delta = P(x * c - y * s, x * s + y * c);
            (P(0., 0.).lerp(delta, 1. - opacity), opacity)
        })
}

fn seed(object: usize) -> u32 {
    (object as u32)
        .wrapping_mul(0x9e37_79b9)
        .wrapping_add(0x9bc4_14d3)
        .max(1)
}

fn random(state: &mut u32) -> f32 {
    *state ^= *state << 13;
    *state ^= *state >> 17;
    *state ^= *state << 5;
    (*state >> 8) as f32 / 16_777_216.
}

impl Frame<'_> {
    pub(super) fn live_result(
        &self,
        out: &mut impl Surface,
        event: &Event,
        name: &str,
        label: &str,
        hex: u32,
    ) {
        let age = self.ms - event.ms;
        let ms = age * DURATION / f32::from(self.look.result_ms);
        let r = self.mods.radius(self.chart.cs) * 1.00041;
        let texture = self.skin.and_then(|skin| {
            let special = combo_burst(self.chart, self.judgements?, event);
            let (image, single) = special
                .and_then(|key| skin.result_frame(key, age))
                .or_else(|| skin.result_frame(name, age))?;
            Some((skin, image, single))
        });
        let single = texture.is_none_or(|(_, _, single)| single);
        let particles = self.look.skin_particles
            && particle(event.result)
                .is_some_and(|key| self.skin.is_some_and(|s| s.frame(key, 0.).is_some()));
        let miss = event.result == Grade::Miss;
        let pose = pose(ms, single, particles, miss, event.object);
        let drift = if self.look.result_drift && !miss {
            -9. * ms / DURATION
        } else {
            0.
        };
        let pos = P(event.pos.0, event.pos.1 + pose.y + drift);
        if let Some((skin, image, _)) = texture {
            out.skin_sprite(
                skin,
                image,
                pos,
                pose.scale * r / 64.,
                SpriteStyle {
                    radians: pose.turn,
                    ..tint(WHITE, pose.alpha)
                },
            );
        } else if event.result == Grade::Great {
            let t = ms / DURATION;
            out.disc(pos, r * (0.74 + t), 1.8, hex, 0.8 * pose.alpha * (1. - t));
        } else {
            out.hit_label(
                pos,
                label,
                r * 0.74 * pose.scale,
                pose.alpha,
                hex,
                pose.turn,
            );
        }
    }

    pub(crate) fn underlay(&self, out: &mut impl Surface) {
        let (Some(judgements), Some(skin)) = (self.judgements, self.skin) else {
            return;
        };
        let light =
            self.look.hit_light && self.look.judgments && skin.frame("lighting", 0.).is_some();
        if !light
            && (!self.look.skin_particles
                || !["particle300", "particle100", "particle50"]
                    .iter()
                    .any(|key| skin.frame(key, 0.).is_some()))
        {
            return;
        }
        let r = self.mods.radius(self.chart.cs) * 1.00041;
        let events = &judgements.events;
        let end = events.partition_point(|e| e.ms <= self.ms);
        for event in events[..end].iter().rev().take(96) {
            let age = self.ms - event.ms;
            if age >= 1400. || out.exhausted() {
                break;
            }
            let Some(key) = particle(event.result) else {
                continue;
            };
            if light {
                let group = self.chart.notes[event.object].combo;
                let color = skin.color(group).unwrap_or(COLORS[group % COLORS.len()]);
                let a = (age / 200.).min((1400. - age) / 1000.).clamp(0., 1.);
                let size = 1.2 - 0.4 * (1. - age / 600.).max(0.).powi(2);
                out.sprite(
                    "lighting",
                    event.pos,
                    age,
                    size * r / 64.,
                    SpriteStyle {
                        additive: true,
                        ..tint(color, a)
                    },
                );
            }
            if self.look.skin_particles
                && age < SPARK_END
                && let Some(image) = skin.frame(key, 0.)
            {
                for (delta, alpha) in sparks(event.object, age) {
                    if out.exhausted() {
                        return;
                    }
                    let pos = P(event.pos.0 + delta.0, event.pos.1 + delta.1);
                    out.skin_sprite(
                        skin,
                        image,
                        pos,
                        r / 64.,
                        SpriteStyle {
                            additive: true,
                            ..tint(WHITE, alpha)
                        },
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_sparks_expire_and_are_independent_of_playback_direction() {
        assert_eq!(sparks(3, 0.).count(), SPARK_COUNT);
        assert!(sparks(3, 0.).all(|(p, a)| p == P(0., 0.) && a == 1.));
        let sample = |object, ms| sparks(object, ms).collect::<Vec<_>>();
        let midway = sample(3, 790.);
        assert!(!midway.is_empty() && midway.len() < SPARK_COUNT);
        assert!(midway.iter().all(|(p, a)| p.0.hypot(p.1) <= 35. && *a < 1.));
        assert_ne!(midway, sample(4, 790.));
        assert_eq!(sparks(3, SPARK_END).count(), 0);
        assert_eq!(midway, sample(3, 790.));
    }

    #[test]
    fn stills_rebound_but_sequences_keep_their_own_motion() {
        for (age, scale) in [(0., 0.6), (96., 1.1), (120., 1.1), (144., 0.9), (168., 1.)] {
            let p = pose(age, true, false, false, 9);
            assert!((p.scale - scale).abs() < 0.00001);
            let sequence = pose(age, false, false, true, 9);
            assert_eq!((sequence.scale, sequence.y, sequence.turn), (1., 0., 0.));
        }
        for (age, alpha) in [
            (0., 0.),
            (60., 0.5),
            (120., 1.),
            (500., 1.),
            (800., 0.5),
            (1100., 0.),
        ] {
            assert_eq!(pose(age, true, false, false, 42).alpha, alpha);
        }
        let first = pose(120., true, false, true, 21);
        let end = pose(1100., true, false, true, 21);
        assert_eq!(end.turn, first.turn * 2.);
        assert_eq!(first.turn, pose(120., true, false, true, 21).turn);
        assert_eq!(end.y, 40.);
        assert_eq!(pose(40., true, true, false, 0).alpha, 0.5);
    }
}
