//! 仅供标准模式选图预览。按谱面时间直接求点，不生成录像帧、按键或判定。

use super::{Chart, Note, Player, Point2 as P};
use std::f32::consts::TAU;

const CENTER: P = P(256., 192.);

impl Player {
    pub(crate) fn dance(&self) -> Option<bool> {
        (self.replay.is_none() && self.media.chart.mode == 0).then_some(self.dance)
    }

    pub(crate) fn toggle_dance(&mut self) {
        if let Some(on) = self.dance() {
            self.dance = !on;
        }
    }
}

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}

fn orbit(note: &Note, ms: f32) -> P {
    let elapsed = ms - note.start;
    let ramp = ((note.end - note.start) * 0.25).clamp(1., 150.);
    let radius = 65. * smooth(elapsed.min(note.end - ms) / ramp);
    let direction = if note.combo.is_multiple_of(2) {
        1.
    } else {
        -1.
    };
    let (sin, cos) = (direction * elapsed * TAU * 0.00425).sin_cos();
    P(note.pos.0 + radius * cos, note.pos.1 + radius * sin)
}

fn distance(a: P, b: P) -> f32 {
    (b.0 - a.0).hypot(b.1 - a.1)
}

fn travel(length: f32) -> f32 {
    (260. + 0.9 * length).min(700.)
}

fn offset(p: P, v: P, k: f32) -> P {
    P(
        (p.0 + v.0 * k).clamp(0., 512.),
        (p.1 + v.1 * k).clamp(0., 384.),
    )
}

impl Chart {
    // 相邻两段在圆圈处共用同一速度。直线连打匀速穿过，折返、停顿和转盘自然减速。
    fn tangent(&self, i: usize) -> P {
        let n = &self.notes[i];
        if i == 0 || i + 1 == self.notes.len() || n.spinner || !n.path.is_empty() {
            return P::default();
        }
        let prev = &self.notes[i - 1];
        let next = &self.notes[i + 1];
        let a = prev.at(prev.end);
        let b = n.pos;
        let c = next.pos;
        let (ab, bc) = (distance(a, b), distance(b, c));
        let dt_in = (n.start - prev.end).min(travel(ab));
        let dt_out = next.start - n.end;
        if ab < 1. || bc < 1. || dt_in < 1. || dt_out < 1. || dt_out > travel(bc) {
            return P::default();
        }
        let k = 0.5 * (ab / dt_in).min(bc / dt_out);
        P(
            ((b.0 - a.0) / ab + (c.0 - b.0) / bc) * k,
            ((b.1 - a.1) / ab + (c.1 - b.1) / bc) * k,
        )
    }

    pub(crate) fn dance_cursor(&self, ms: f32) -> P {
        let i = self.notes.partition_point(|n| n.start <= ms);
        if i == 0 {
            let Some(first) = self.notes.first() else {
                return CENTER;
            };
            return CENTER.lerp(first.pos, smooth(1. - (first.start - ms) / 550.));
        }
        let n = &self.notes[i - 1];
        if n.spinner && ms < n.end {
            return orbit(n, ms);
        }
        // 与画布共用滑球的路径和折返时钟，出发点取实际尾端。
        let a = n.at(ms);
        if ms <= n.end || i == self.notes.len() {
            return a;
        }
        let next = &self.notes[i];
        let b = next.pos;
        let length = distance(a, b);
        let dt = (next.start - n.end).min(travel(length));
        let remaining = next.start - ms;
        if remaining >= dt || length < f32::EPSILON {
            return a;
        }
        let t = 1. - remaining / dt;
        // 四次贝塞尔的两端控制点决定速度，中间控制点只负责弧度。
        // 大跳向场内弯曲，短间距与快速连打减小弧度，避免额外的摆动。
        let p = offset(a, self.tangent(i - 1), dt * 0.25);
        let q = offset(b, self.tangent(i), -dt * 0.25);
        let mid = a.lerp(b, 0.5);
        let normal = P((a.1 - b.1) / length, (b.0 - a.0) / length);
        let inward = normal.0 * (CENTER.0 - mid.0) + normal.1 * (CENTER.1 - mid.1);
        let bend = ((length - 42.) * 0.48).clamp(0., 115.) * smooth((dt - 65.) / 150.);
        let m = offset(mid, normal, bend.copysign(inward));
        let ap = a.lerp(p, t);
        let pm = p.lerp(m, t);
        let mq = m.lerp(q, t);
        let qb = q.lerp(b, t);
        let center = pm.lerp(mq, t);
        ap.lerp(pm, t)
            .lerp(center, t)
            .lerp(center.lerp(mq.lerp(qb, t), t), t)
    }
}

#[cfg(test)]
mod tests {
    use super::{CENTER, Chart, P, Player, distance};
    use crate::preview::{
        Media, Mods,
        ratings::sample_set,
        recording::{Recording, fixture},
    };
    use std::sync::atomic::AtomicBool;

    fn chart(objects: &str) -> Chart {
        let raw = format!(
            "osu file format v14\n[Difficulty]\nSliderMultiplier:1\n[TimingPoints]\n0,500,4,2,0,100,1,0\n[HitObjects]\n{objects}\n"
        );
        Chart::new(&mut raw.parse().unwrap(), None, &AtomicBool::new(false)).unwrap()
    }

    #[test]
    fn jumps_curve_inward_and_hold_through_breaks() {
        let c = chart("16,16,1000,1,0\n496,16,1500,1,0\n30,280,5000,1,0");
        assert_eq!(c.dance_cursor(0.), CENTER);
        let mid = c.dance_cursor(1250.);
        assert!(mid.1 > 40. && (mid.0 - 256.).abs() < 0.01);
        for n in &c.notes {
            assert_eq!(c.dance_cursor(n.start), n.pos);
        }
        assert_eq!(c.dance_cursor(3500.), c.notes[1].pos);
        assert_eq!(c.dance_cursor(5100.), c.notes[2].pos);
        assert_eq!(c.dance_cursor(1250.), mid);
    }

    #[test]
    fn stream_has_shared_velocity_and_stacks_are_stationary() {
        let c = chart(
            "10,20,1000,1,0\n40,20,1100,1,0\n70,20,1200,1,0\n100,20,1300,1,0\n100,20,1300,1,0\n100,20,1400,1,0",
        );
        for ms in [1099., 1100., 1146., 1199., 1201.] {
            let pos = c.dance_cursor(ms);
            assert!((pos.0 - (10. + (ms - 1000.) * 0.3)).abs() < 0.01);
            assert_eq!(pos.1, 20.);
        }
        assert_eq!(c.dance_cursor(1350.), P(100., 20.));
    }

    #[test]
    fn slider_reversals_and_spinner_ramp_match_the_chart_clock() {
        let c = chart("100,100,1000,2,0,L|300:100,2,200\n256,192,4000,8,0,5000\n100,140,5600,1,0");
        for ms in [1050., 2000., 2700., 3000.] {
            assert_eq!(c.dance_cursor(ms), c.notes[0].at(ms));
        }
        assert_eq!(c.dance_cursor(3200.), P(100., 100.));
        assert_eq!(c.dance_cursor(4000.), CENTER);
        assert!(distance(c.dance_cursor(4001.), CENTER) < 0.1);
        assert!((distance(c.dance_cursor(4200.), CENTER) - 65.).abs() < 0.01);
        assert!(distance(c.dance_cursor(4999.), CENTER) < 0.1);
        assert_eq!(c.dance_cursor(5000.), CENTER);
    }

    #[test]
    fn toggle_is_preview_only_and_does_not_advance_or_resume() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("sample.osz");
        for diff in sample_set(&path).bid_data {
            let media = Media::load(&path, &diff).unwrap();
            let mut player = Player::new(media, Mods::default(), true);
            player.toggle_play();
            let position = player.position();
            assert_eq!(player.dance(), (diff.mode == 0).then_some(false));
            player.toggle_dance();
            assert_eq!(player.dance(), (diff.mode == 0).then_some(true));
            assert_eq!(player.position(), position);
            assert!(!player.playing && player.replay.is_none());
        }
        let mut player = Recording::load(
            &fixture(&path),
            Default::default(),
            Some(&path),
            &AtomicBool::new(false),
        )
        .unwrap()
        .into_player(true, true);
        player.toggle_dance();
        assert!(player.dance().is_none() && !player.dance);
    }
}
