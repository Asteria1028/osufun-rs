//! 时间轴交互只涉及谱面时间。手柄微调的步长按原局真实时长换算，
//! 即使遇到动态倍速，也和最后导出的片段长度一致。
use super::{Clip, Editor};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Part {
    Start,
    End,
    Playhead,
}

#[derive(Clone, Copy)]
pub(super) struct Drag {
    part: Part,
    offset: f32,
}

impl Drag {
    fn new(clip: Clip, ms: f32, tolerance: f32) -> Self {
        let a = ms - clip.start;
        let b = ms - clip.end;
        // 两端很近时按距离选择，避免较长谱面上的短片段只能拖动一个端点。
        let (part, offset) = if a.abs().min(b.abs()) > tolerance {
            (Part::Playhead, 0.)
        } else if a.abs() <= b.abs() {
            (Part::Start, a)
        } else {
            (Part::End, b)
        };
        Self { part, offset }
    }

    fn update(self, clip: &mut Clip, ms: f32, duration: f32) -> f32 {
        let at = ms - self.offset;
        match self.part {
            Part::Playhead => at.clamp(clip.start, clip.end),
            Part::Start => {
                clip.start = at.clamp(0., (clip.end - 100.).max(0.));
                clip.start
            }
            Part::End => {
                clip.end = at.clamp((clip.start + 100.).min(duration), duration);
                clip.end
            }
        }
    }
}

impl Editor {
    pub fn trimming(&self) -> bool {
        self.trim.is_some()
    }

    pub fn begin_trim(&mut self, ms: f32, tolerance: f32) {
        if self.loading {
            return;
        }
        self.pause();
        self.trim = Some(Drag::new(self.clip, ms, tolerance));
        self.drag_trim(ms);
    }

    pub fn drag_trim(&mut self, ms: f32) {
        if let Some(drag) = self.trim {
            self.playhead = drag.update(&mut self.clip, ms, self.input.chart.duration);
        }
    }

    pub fn set_edge(&mut self, left: bool, ms: f32) {
        let drag = Drag {
            part: if left { Part::Start } else { Part::End },
            offset: 0.,
        };
        self.playhead = drag.update(&mut self.clip, ms, self.input.chart.duration);
    }

    pub fn change_edge(&mut self, left: bool, by: f32) {
        let edge = if left { self.clip.start } else { self.clip.end };
        self.set_edge(left, self.input.track.data.advance(edge, by));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_handles_remain_reachable_on_a_short_selection_and_never_cross() {
        let mut clip = Clip {
            start: 5000.,
            end: 5350.,
        };
        let a = Drag::new(clip, 5100., 3000.);
        let b = Drag::new(clip, 5200., 3000.);
        assert_eq!(a.part, Part::Start);
        assert_eq!(b.part, Part::End);
        assert_eq!(a.update(&mut clip, 5100., 120000.), 5000.);
        assert_eq!(a.update(&mut clip, 8000., 120000.), 5250.);
        assert_eq!(b.update(&mut clip, 0., 120000.), 5350.);
        assert_eq!(a.update(&mut clip, -8000., 120000.), 0.);
        assert_eq!(b.update(&mut clip, 130000., 120000.), 120000.);
    }

    #[test]
    fn scrubbing_stays_in_the_selected_range_without_recutting_it() {
        let mut clip = Clip {
            start: 1000.,
            end: 4000.,
        };
        let original = clip;
        let drag = Drag::new(clip, 2500., 75.);
        assert_eq!(drag.part, Part::Playhead);
        assert_eq!(drag.update(&mut clip, 0., 5000.), 1000.);
        assert_eq!(drag.update(&mut clip, 1763., 5000.), 1763.);
        assert_eq!(drag.update(&mut clip, 5500., 5000.), 4000.);
        assert_eq!(clip, original);
    }
}
