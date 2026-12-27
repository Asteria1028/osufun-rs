//! 个人数据和导出卡片共用的判定口径。分组、顺序和计数属于成绩，颜色由各绘制端决定。
use super::Play;

#[derive(Clone, Copy)]
pub(crate) enum Hit {
    Perfect,
    Great,
    Good,
    Ok,
    Meh,
    Miss,
    Fruit,
    Drop,
    SmallDrop,
    MissedDrop,
    DrumGreat,
    DrumOk,
}

impl Play {
    pub(crate) fn misses(&self) -> u64 {
        let j = &self.statistics;
        // 接水果漏掉大水滴会断连，小水滴单独计入漏滴。
        u64::from(j.miss)
            + if self.ruleset_id == 2 {
                u64::from(j.large_tick_miss)
            } else {
                0
            }
    }

    pub(crate) fn hit_counts(
        &self,
    ) -> impl ExactSizeIterator<Item = (Hit, &'static str, u64)> + Clone + '_ {
        use Hit::*;
        let lineup: &[Hit] = match self.ruleset_id {
            1 => &[DrumGreat, DrumOk, Miss],
            2 => &[Fruit, Drop, SmallDrop, MissedDrop, Miss],
            3 => &[Perfect, Great, Good, Ok, Meh, Miss],
            _ => &[Great, Ok, Meh, Miss],
        };
        let j = &self.statistics;
        lineup.iter().map(move |&kind| {
            let (name, n) = match kind {
                Perfect => ("MAX", j.perfect),
                Great => ("300", j.great),
                Good => ("200", j.good),
                Ok => ("100", j.ok),
                Meh => ("50", j.meh),
                Fruit => ("水果", j.great),
                Drop => ("水滴", j.large_tick_hit),
                SmallDrop => ("小滴", j.small_tick_hit),
                MissedDrop => ("漏滴", j.small_tick_miss),
                DrumGreat => ("良", j.great),
                DrumOk => ("可", j.ok),
                Miss => return (kind, "MISS", self.misses()),
            };
            (kind, name, u64::from(n))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn modes_include_only_their_own_results_without_overflow() {
        let mut play = Play::default();
        play.statistics.great = 21;
        play.statistics.perfect = 4;
        play.statistics.large_tick_miss = u32::MAX;
        play.statistics.small_tick_miss = 7;
        play.statistics.miss = 2;
        for (mode, len, total) in [
            (0, 4, 23),
            (1, 3, 23),
            (2, 5, 30 + u64::from(u32::MAX)),
            (3, 6, 27),
        ] {
            play.ruleset_id = mode;
            assert_eq!(play.hit_counts().len(), len);
            assert_eq!(play.hit_counts().map(|(_, _, n)| n).sum::<u64>(), total);
        }
    }
}
