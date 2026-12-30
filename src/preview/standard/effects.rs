//! 根据截至当前时刻的判定显示连击和击打效果，不保存跨帧状态。
mod live;
use super::*;
use crate::preview::recording::judgement::{Event, Grade, Part};

/// 只有已经结算的整组连击才能用特殊判定图标，不能预先暴露后续结果。
fn combo_burst(chart: &Chart, judgements: &Judgements, event: &Event) -> Option<&'static str> {
    let group = chart.notes[event.object].combo;
    if chart
        .notes
        .get(event.object + 1)
        .is_some_and(|n| n.combo == group)
    {
        return None;
    }
    let mut great = true;
    for (index, n) in chart.notes[..=event.object].iter().enumerate().rev() {
        if n.combo != group {
            break;
        }
        if event.object - index >= 1024 {
            return None;
        }
        let other = &judgements.events[judgements.objects[index]?];
        if other.ms > event.ms {
            return None;
        }
        match other.result {
            Grade::Great => {}
            Grade::Ok => great = false,
            _ => return None,
        }
    }
    Some(if great {
        "hit300g"
    } else if event.result == Grade::Great {
        "hit300k"
    } else {
        "hit100k"
    })
}

impl Frame<'_> {
    pub(super) fn combo_milestone(
        &self,
        out: &mut impl Surface,
        skin: &Skin,
        judgements: &Judgements,
    ) {
        let end = judgements.events.partition_point(|e| e.ms <= self.ms);
        for event in judgements.events[..end].iter().rev().take(96) {
            let elapsed = self.ms - event.ms;
            if elapsed >= 740. {
                break;
            }
            let combo = judgements.at(event.ms).combo;
            let index = match combo {
                30 => 0,
                60 => 1,
                n if n >= 100 && n.is_multiple_of(50) => n as usize / 50,
                _ => continue,
            };
            if judgements.at(event.ms.next_down()).combo >= combo {
                continue;
            }
            let Some(frame) = skin.burst(index, event.object) else {
                break;
            };
            let side = if index % 2 == 0 { -1. } else { 1. };
            let scale = (130. / frame.width).min(255. / frame.height).min(0.625);
            let t = (elapsed / 125.).min(1.);
            let progress = 1. - (1. - t).powi(3);
            let x = 256. + side * (320. + (0.5 - progress) * frame.width * scale);
            let y = 422. - frame.height * scale * 0.5;
            let style = SpriteStyle {
                flip_x: side > 0.,
                ..tint(WHITE, ((740. - elapsed) / 340.).min(0.88))
            };
            out.skin_sprite(skin, frame, P(x, y), scale, style);
            break;
        }
    }

    pub fn effects(&self, out: &mut impl Surface) {
        let Some(judgements) = self.judgements else {
            return;
        };
        let chart = self.chart;
        let r = self.mods.radius(chart.cs);
        let events = &judgements.events;
        let end = events.partition_point(|event| event.ms <= self.ms);
        let duration = f32::from(self.look.result_ms);
        let begin = events[..end]
            .partition_point(|event| event.ms < self.ms - duration.max(260.))
            .max(end.saturating_sub(96));
        for event in &events[begin..end] {
            if out.exhausted() {
                break;
            }
            let age = self.ms - event.ms;
            let miss = matches!(event.result, Grade::Miss | Grade::Drop);
            let small = matches!(event.result, Grade::Hit | Grade::Drop);
            if small && (!miss || self.look.live) && !self.look.tick_flash {
                continue;
            }
            let time = age / if small { 190. } else { duration };
            let (name, label, hex) = match event.result {
                Grade::Great => ("hit300", "300", 0x68d8ff),
                Grade::Ok => ("hit100", "100", 0x66f2ab),
                Grade::Meh => ("hit50", "50", 0xf6c665),
                Grade::Miss => ("hit0", "×", 0xff5f80),
                Grade::Hit if event.part == Part::Tick => ("sliderpoint10", "", WHITE),
                Grade::Hit => ("sliderpoint30", "", WHITE),
                Grade::Drop => ("hit0", "×", 0xff5f80),
            };
            if self.look.particles && !small && !miss && age < 260. {
                sparks(out, event, age, r, hex);
            }
            if self.look.live && !small {
                if self.look.judgments && time < 1. {
                    self.live_result(out, event, name, label, hex);
                }
                continue;
            }
            let a = (2. - 2. * time).clamp(0., 1.);
            if a == 0. {
                continue;
            }
            let pos = P(
                event.pos.0,
                event.pos.1
                    + if miss {
                        26. * time * time
                    } else if self.look.result_drift {
                        -9. * time
                    } else {
                        0.
                    },
            );
            let scale = r / 64.
                * if small {
                    0.68
                } else {
                    1. + 0.22 * (1. - (age / 120.).min(1.))
                };
            let style = SpriteStyle {
                radians: if miss { time * 0.4 } else { 0. },
                ..tint(WHITE, a)
            };
            if !self.look.judgments {
                continue;
            }
            if self.look.hit_light && !small && !miss && age < 160. {
                out.sprite(
                    "lighting",
                    event.pos,
                    age,
                    r / 64.,
                    SpriteStyle {
                        additive: true,
                        ..tint(hex, 1. - age / 160.)
                    },
                );
            }
            if self.skin.is_some()
                && !small
                && let Some(special) = combo_burst(chart, judgements, event)
                && out.sprite(special, pos, age, scale, style)
            {
                continue;
            }
            if out.sprite(name, pos, age, scale, style) {
                continue;
            }
            if label.is_empty() || event.result == Grade::Great {
                out.disc(
                    event.pos,
                    r * (if small { 0.27 } else { 0.74 } + time),
                    1.8,
                    hex,
                    0.8 * a * (1. - time),
                );
            } else {
                let size = r * if small { 0.54 } else { 0.74 };
                out.hit_label(pos, label, size, a, hex, style.radians);
            }
        }
    }
}

/// 粒子只由物件编号与击中后的时间决定。跨帧混合、倒放与随机定位都能复现。
fn sparks(out: &mut impl Surface, event: &Event, age: f32, r: f32, hex: u32) {
    let t = age / 260.;
    let fade = (1. - t).powi(2);
    for i in 0..7 {
        let phase = (event.object % 64) as f32 * 0.829 + i as f32 * std::f32::consts::TAU / 7.;
        let (s, c) = phase.sin_cos();
        let travel = r * (0.48 + (1. - (1. - t).powi(3)) * (0.8 + 0.28 * (i % 3) as f32));
        let p = P(
            event.pos.0 + travel * c,
            event.pos.1 + travel * s + 24. * t * t,
        );
        out.disc(
            p,
            (1.2 + 1.7 * fade) * r / 32.,
            0.,
            if i % 3 == 0 { WHITE } else { hex },
            fade * 0.88,
        );
    }
}
