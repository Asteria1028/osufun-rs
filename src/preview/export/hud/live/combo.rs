//! 实况连击分两层。新连击立即弹出，主数字在 160 ms 后或下一次击打时接住它。
//! 只读最近两次变化，快进、回看、帧内多次曝光不需要持有动画队列。
use super::*;

#[derive(Debug, Clone, Copy)]
struct Counter {
    main: u32,
    alpha: f32,
    scale: f32,
    pulse: f32,
}

fn values(combo: u32, before: u32, age: f32, interval: f32) -> Counter {
    if combo == 0 {
        let left = before as f32 - age * 0.06;
        return Counter {
            main: left.ceil().max(0.) as u32,
            alpha: (1. + left / 6.).clamp(0., 1.),
            scale: 1.,
            pulse: 0.,
        };
    }
    let transferred = age >= 160.;
    let since = if transferred {
        age - 160.
    } else if before == 0 {
        100.
    } else {
        age + (interval - 160.).max(0.)
    };
    let bump = (1. - (since - 50.).abs() / 50.).clamp(0., 1.);
    Counter {
        main: if transferred { combo } else { before },
        alpha: 1.,
        scale: 1. + 0.094 * bump * bump,
        pulse: (1. - age / 300.).clamp(0., 1.),
    }
}

impl Frame<'_, '_> {
    pub(super) fn live_combo(&mut self, a: Area) {
        let j = &self.scene.track.judgements;
        let mut steps = j.combo_changes(self.ms);
        let count = self.stats.combo;
        let pose = if self.scene.style.look.combo_pulse
            && let Some((last, previous)) = steps.next()
        {
            let interval = steps.next().map_or(f32::INFINITY, |(at, _)| last - at);
            values(count, previous, self.ms - last, interval)
        } else if count > 0 {
            Counter {
                main: count,
                alpha: 1.,
                scale: 1.,
                pulse: 0.,
            }
        } else {
            return;
        };
        let em = self
            .skin
            .and_then(|s| s.font(Typeface::Combo).glyph('5'))
            .map_or(40., |glyph| glyph.height.clamp(12., 64.));
        let bounds = |scale: f32, opacity: f32, pop: bool| {
            let k = a.scale * 1.28 * scale;
            // 以底边为基准放大，数字变长也不会顶出屏幕。
            let h = em * k;
            let bottom = a.y + a.h - 5.8 * a.scale + (em * 0.375 - 9.) * k;
            Area {
                x: a.x - if pop { 3. * k } else { 0. },
                y: bottom - h,
                w: a.w * scale,
                h,
                opacity: a.opacity * opacity,
                ..a
            }
        };
        if pose.pulse > 0. {
            let area = bounds(1. + 0.563 * pose.pulse, 0.6 * pose.pulse, true);
            self.digits(area, &format!("{count}x"), Some(Typeface::Combo), 0., true);
        }
        if pose.alpha > 0. {
            let area = bounds(pose.scale, pose.alpha, false);
            self.number(area, &format!("{}x", pose.main), Some(Typeface::Combo), 0.);
        }
    }
}

#[test]
fn pulse_hands_over_on_time_and_a_break_never_underflows() {
    let early = values(84, 83, 100., 200.);
    assert_eq!(early.main, 83);
    assert!(early.pulse > 0.);
    assert_eq!(values(84, 83, 160., 200.).main, 84);
    assert_eq!(values(84, 83, 210., 200.).scale, 1.094);
    assert_eq!(values(84, 83, 50., 90.).scale, 1.094);
    assert_eq!(values(84, 83, 300., 90.).pulse, 0.);
    assert_eq!(values(0, 83, 1000., 90.).main, 23);
    assert_eq!(values(0, 83, 2000., 90.).alpha, 0.);
}
