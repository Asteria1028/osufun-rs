//! 只检查当前时刻附近的判定事件，直接导出片段时无需从头播放。
use super::{DARK, Draw, Ink, P, WHITE};
use crate::preview::recording::judgement::{Grade, Part};

impl Draw<'_> {
    pub(super) fn effects(&mut self) {
        let events = &self.scene.track.judgements.events;
        let end = events.partition_point(|e| e.ms <= self.ms);
        let start = events[..end]
            .partition_point(|e| e.ms < self.ms - 480.)
            .max(end.saturating_sub(96));
        for e in &events[start..end] {
            let age = self.ms - e.ms;
            let small = matches!(e.result, Grade::Hit | Grade::Drop);
            let miss = matches!(e.result, Grade::Miss | Grade::Drop);
            let progress = age / if small { 190. } else { 480. };
            if progress >= 1. {
                continue;
            }
            let a = (2. - 2. * progress).min(1.);
            let pos = P(
                e.pos.0,
                e.pos.1
                    + if miss {
                        26. * progress * progress
                    } else {
                        -9. * progress
                    },
            );
            let (name, code, hex): (&str, &[u8], u32) = match e.result {
                Grade::Great => ("hit300", b"300", 0x68d8ff),
                Grade::Ok => ("hit100", b"100", 0x66f2ab),
                Grade::Meh => ("hit50", b"50", 0xf6c665),
                Grade::Miss | Grade::Drop => ("hit0", b"x", 0xff5f80),
                Grade::Hit if e.part == Part::Tick => ("sliderpoint10", b"", WHITE),
                Grade::Hit => ("sliderpoint30", b"", WHITE),
            };
            let r = self.radius;
            let scale = r / 64.
                * if small {
                    0.68
                } else {
                    1. + 0.22 * (1. - (progress * 4.).min(1.))
                };
            let ink = Ink::new(WHITE, a).rotate(if miss { progress * 0.4 } else { 0. });
            if self.sprite(name, pos, age, scale, ink) {
                continue;
            }
            if code.is_empty() || e.result == Grade::Great {
                self.circle(
                    e.pos,
                    r * ((if small { 0.27 } else { 0.74 }) + progress),
                    1.8,
                    hex,
                    a * 0.7,
                );
            }
            if !code.is_empty() {
                let h = r * if small { 0.62 } else { 0.82 };
                self.label(
                    code,
                    P(pos.0 + 0.8, pos.1 + 1.),
                    h,
                    Ink::new(DARK, a * 0.86).rotate(ink.radians),
                );
                self.label(code, pos, h, Ink::new(hex, a).rotate(ink.radians));
            }
        }
    }
}
