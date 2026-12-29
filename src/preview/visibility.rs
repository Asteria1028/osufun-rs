//! 标准模式在谱面时间轴上绘制。DT、动态变速和观看倍速已经由播放器处理，
//! 不能再按倍率缩短这里的提前时间。窗口与导出都使用同一套可见度。
use super::{Mods, Note};

#[derive(Clone, Copy)]
pub(crate) struct Visibility {
    pub age: f32,
    pub after: f32,
    pub fade: f32,
    pub body: f32,
    pub head: f32,
    pub tail: f32,
    pub ring: f32,
    pub scale: f32,
}

impl Note {
    pub(crate) fn visibility(&self, mods: Mods, preempt: f32, ms: f32, hit: f32) -> Visibility {
        let end = if self.spinner || !self.path.is_empty() {
            self.end
        } else {
            hit
        };
        let exit = (1. - (ms - end) / 180.).clamp(0., 1.);
        let mut v = mods.visibility(
            preempt,
            self.start - ms,
            (ms - hit).max(0.),
            self.end - self.start,
        );
        v.fade *= exit;
        v.body *= exit;
        v.tail *= exit;
        if ms >= hit {
            v.ring = 0.;
        }
        v
    }
}

impl Mods {
    /// 对应 lazer 的 OsuHitObject、DrawableHitCircle 和 OsuModHidden。
    /// left 是到物件开始还有多久，after 是实际命中后经过的时间。
    fn visibility(self, preempt: f32, left: f32, after: f32, duration: f32) -> Visibility {
        let age = (preempt - left).max(0.);
        let fade_ms = 400. * (preempt / 450.).min(1.);
        let fade = (age / fade_ms).min(1.);
        let scale = 1. + 3. * (left / preempt).clamp(0., 1.);
        let ring = if self.hidden || left <= 0. {
            0.
        } else {
            0.9 * (age / (2. * fade_ms).min(preempt)).min(1.)
        };
        // HD 只调整圆圈与滑条头的淡入。滑条本体仍按普通 AR 淡入，再缓出到结束时刻。
        let circle = if self.hidden {
            (age / (0.4 * preempt)).min(1.)
        } else {
            fade
        };
        let (body, tail) = if self.hidden && !self.only_fade_approach {
            let remaining = ((duration + left) / (duration + preempt - fade_ms)).clamp(0., 1.);
            let opacity = ((left - 0.3 * preempt) / (0.3 * preempt)).clamp(0., 1.);
            (fade * remaining * remaining, circle * opacity)
        } else {
            (fade, circle)
        };
        let head = tail * (1. - after / 135.).clamp(0., 1.);
        Visibility {
            age,
            after,
            fade,
            body,
            head,
            tail,
            ring,
            scale,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Mods;

    #[test]
    fn ar9_has_distinct_circle_and_approach_timings() {
        let nm = Mods::default();
        let preempt = nm.approach(9.);
        let at = |age| nm.visibility(preempt, preempt - age, 0., 0.);
        assert_eq!(at(0.).head, 0.);
        assert_eq!(at(0.).scale, 4.);
        assert_eq!(at(200.).head, 0.5);
        assert!((at(200.).ring - 0.3).abs() < 1e-5);
        assert_eq!(at(400.).head, 1.);
        assert!((at(400.).ring - 0.6).abs() < 1e-5);
        assert_eq!(at(600.).scale, 1.);
        assert_eq!(at(600.).ring, 0.);
        assert_eq!(nm.visibility(1200., 400., 0., 0.).ring, 0.9);
        assert!(nm.visibility(300., 30., 0., 0.).head >= 1.);
        let dt = Mods { dt: true, ..nm };
        assert_eq!(
            dt.visibility(dt.approach(9.), 400., 0., 0.).head,
            at(200.).head
        );
    }

    #[test]
    fn hidden_head_fades_after_40_percent_while_track_remains() {
        let hd = Mods {
            hidden: true,
            ..Default::default()
        };
        let at = |age: f32| hd.visibility(600., 600. - age, 0., 600.);
        assert_eq!(at(120.).head, 0.5);
        assert_eq!(at(240.).head, 1.);
        assert_eq!(at(240.).ring, 0.);
        assert_eq!(at(330.).head, 0.5);
        assert_eq!(at(420.).head, 0.);
        assert_eq!(at(420.).tail, 0.);
        assert_eq!(at(800.).body, 0.25);
        assert_eq!(at(1200.).body, 0.);
        let rings_only = Mods {
            only_fade_approach: true,
            ..hd
        }
        .visibility(600., 50., 0., 600.);
        assert_eq!(rings_only.head, 1.);
        assert_eq!(rings_only.ring, 0.);
        assert_eq!(rings_only.body, 1.);
    }
}
