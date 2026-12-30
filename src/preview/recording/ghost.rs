//! 以谱面时间采样对照光标，供交互回放和离线编码共用。
//! 持有整个双局任务时用 Arc，遍历淘汰赛名单时只借用单局输入。
use crate::{preview::Point2 as P, replay::Replay};
use std::{ops::Deref, sync::Arc};

/// 两局共用主局的谱面与时间轴。对照仅持有原始输入，不再创建播放器、画布或音频设备。
#[derive(Clone)]
pub(crate) struct Ghost<T = Arc<Replay>> {
    pub data: T,
    /// 两局玩家视角之间的差异，分别对应水平、垂直翻转。
    pub relative_flip: (bool, bool),
    pub color: u32,
    pub primary: u32,
    pub trail: bool,
    pub visible: bool,
}

impl<T: Deref<Target = Replay>> Ghost<T> {
    fn point(&self, x: f32, y: f32) -> Option<P> {
        // 离开游戏区或录制中断时可能写入屏幕外坐标。不要钳到边缘制造光标停留。
        if !(0. ..=512.).contains(&x) || !(0. ..=384.).contains(&y) {
            return None;
        }
        // 录像已包含各自的 HR/MR 效果。叠打只改变谱面物件，光标不再叠加物件偏移。
        Some(P(
            if self.relative_flip.0 { 512. - x } else { x },
            if self.relative_flip.1 { 384. - y } else { y },
        ))
    }

    pub(crate) fn at(&self, ms: f32) -> Option<(P, bool)> {
        if !self.visible || !(self.data.first_ms..=self.data.last_ms).contains(&ms) {
            return None;
        }
        let frames = self.data.frames();
        let end = frames.partition_point(|f| f.ms <= ms);
        let a = frames.get(end.checked_sub(1)?)?;
        let mut p = self.point(a.x, a.y)?;
        if ms > a.ms {
            let b = frames.get(end)?;
            // 两端都有效才插值，避免从场外占位帧划出穿过整张谱面的拖尾。
            p = p.lerp(self.point(b.x, b.y)?, (ms - a.ms) / (b.ms - a.ms));
        }
        Some((p, a.buttons != 0))
    }

    pub(crate) fn draw_trail(&self, ms: f32, mut last: P, mut draw: impl FnMut(P, f32)) {
        if !self.trail {
            return;
        }
        // 当前光标按谱面时间同步；尾迹按对照局实际经过的 72 ms 取样。
        // 固定采样上限，直接画点，跳转时无需缓存或重建历史轨迹。
        let now = self.data.real_time(f64::from(ms));
        for i in 1..=18 {
            let at = self.data.map_time(now - f64::from(i) * 4.) as f32;
            let Some((p, _)) = self.at(at) else { break };
            if (p.0 - last.0).abs() + (p.1 - last.1).abs() < 1. {
                continue;
            }
            draw(p, 1. - i as f32 / 19.);
            last = p;
        }
    }
}

pub(crate) enum Spectators {
    Duel(Ghost),
    Group(Arc<super::knockout::Match>),
}

#[cfg(test)]
mod tests {
    use super::{Ghost, P, Replay};
    use std::sync::Arc;

    fn ghost() -> Ghost {
        let bytes = crate::replay::test_osr("0123456789abcdef0123456789abcdef");
        Ghost {
            data: Arc::new(Replay::parse(&bytes).unwrap()),
            relative_flip: (false, false),
            color: 0x68cdff,
            primary: 0xff80ac,
            visible: true,
            trail: true,
        }
    }

    #[test]
    fn ghost_flips_only_the_difference_between_player_views() {
        let mut g = ghost();
        for (flip, expected) in [
            ((false, false), P(140., 85.)),
            ((true, false), P(372., 85.)),
            ((false, true), P(140., 299.)),
            ((true, true), P(372., 299.)),
        ] {
            g.relative_flip = flip;
            assert_eq!(g.at(600.), Some((expected, true)));
            assert_eq!(g.point(256., 192.), Some(P(256., 192.)));
        }
        assert_eq!(g.at(700.), Some((P(332., 264.), false)));
        assert_eq!(g.at(800.), Some((P(332., 264.), true)));
    }

    #[test]
    fn ghost_disappears_outside_the_recorded_interval_and_never_clamps_invalid_points() {
        let mut g = ghost();
        assert!(g.at(g.data.first_ms).is_some());
        assert!(g.at(g.data.last_ms).is_some());
        assert!(g.at(g.data.first_ms - 1.).is_none());
        assert!(g.at(g.data.last_ms + 1.).is_none());
        assert!(g.at(f32::NAN).is_none());
        for (x, y) in [
            (-256., -256.),
            (513., 100.),
            (10., 385.),
            (f32::NAN, 0.),
            (0., f32::INFINITY),
        ] {
            assert!(g.point(x, y).is_none());
        }
        assert_eq!(g.point(512., 384.), Some(P(512., 384.)));
        g.visible = false;
        assert!(g.at(600.).is_none());
    }

    #[test]
    fn ghost_ramp_changes_trail_age_but_not_the_aligned_cursor_or_rewind() {
        let mut g = ghost();
        let replay = Arc::get_mut(&mut g.data).unwrap();
        replay.mods = vec![serde_json::json!({"acronym":"WU"})];
        replay.configure_ramp(0., 1000.);
        let tip = g.at(600.).unwrap().0;
        assert_eq!(tip, P(140., 85.));
        let mut count = 0;
        g.draw_trail(600., tip, |p, fade| {
            count += 1;
            let t = g.data.advance(600., -4. * count as f32);
            let (x, y) = g.data.cursor(t);
            assert!((p.0 - x).abs() < 0.001 && (p.1 - y).abs() < 0.001);
            assert!((0. ..1.).contains(&fade));
        });
        assert_eq!(count, 18);
        assert!(g.at(4000.).is_some());
        assert_eq!(g.at(600.).unwrap().0, tip);
        g.trail = false;
        g.draw_trail(600., tip, |_, _| panic!("关闭拖尾时不能提交绘制"));
        assert_eq!(g.at(600.).unwrap().0, tip);
    }
}
