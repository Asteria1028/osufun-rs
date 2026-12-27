//! 用原始成绩的账号和版本关系核验当时是否刷新本机最高通过分。
//! 未提供原始记录的外部录像、游客、同分和首次通过均不产生“新纪录”。
use super::*;

impl Local {
    pub(crate) fn improvement(&self, cancel: &AtomicBool) -> Result<Option<(u64, u64)>> {
        let Some(key) = self.replay_score else {
            return Ok(None);
        };
        if self.legacy {
            return Ok(None);
        }
        check_cancel(cancel)?;
        snapshot(&self.root, |f, header| {
            let (names, tables) = catalog(f, header)?;
            let scores = Table::new(f, &names, &tables, "class_Score")?;
            let (score, row) = scores.lookup(f, key)?;
            let date = scores.column(f, &score, "Date", 8)?;
            let owner = scores.column(f, &score, "User", 12)?.int(row)?;
            let mode = scores.column(f, &score, "Ruleset", 12)?.int(row)?;
            let current = scores.column(f, &score, "TotalScore", 0)?.int(row)?;
            let time = (
                self.time.timestamp(),
                i64::from(self.time.timestamp_subsec_nanos()),
            );
            if owner <= 0
                || current <= 0
                || scores.column(f, &score, "DeletePending", 1)?.int(row)? != 0
                || scores.column(f, &score, "Rank", 0)?.int(row)? < 0
                || date.child(f, 0)?.int(row + 1)? != time.0
                || date.child(f, 1)?.int(row)? != time.1
                || !scores
                    .column(f, &score, "BeatmapHash", 2)?
                    .text(f, row)?
                    .eq_ignore_ascii_case(&self.hash)
            {
                return Ok(None);
            }
            let mut prior = 0;
            let mut ambiguous = false;
            scores.visit(f, |f, node, keys| {
                check_cancel(cancel)?;
                if prior >= current || ambiguous {
                    return Ok(());
                }
                let mut matched = vec![];
                scores.column(f, &node, "BeatmapHash", 2)?.visit_strings(
                    f,
                    keys.len(),
                    |i, s| {
                        if keys[i] != key && s.eq_ignore_ascii_case(&self.hash) {
                            matched.push(i)
                        }
                    },
                )?;
                if matched.is_empty() {
                    return Ok(());
                }
                let users = scores.column(f, &node, "User", 12)?;
                let rules = scores.column(f, &node, "Ruleset", 12)?;
                let deleted = scores.column(f, &node, "DeletePending", 1)?;
                let grade = scores.column(f, &node, "Rank", 0)?;
                let dates = scores.column(f, &node, "Date", 8)?;
                let seconds = dates.child(f, 0)?;
                let nanos = dates.child(f, 1)?;
                let points = scores.column(f, &node, "TotalScore", 0)?;
                for i in matched {
                    if deleted.int(i)? != 0
                        || grade.int(i)? < 0
                        || users.int(i)? != owner
                        || rules.int(i)? != mode
                    {
                        continue;
                    }
                    let at = (seconds.int(i + 1)?, nanos.int(i)?);
                    if at == time || at.0 == seconds.int(0)? || !(0..1_000_000_000).contains(&at.1)
                    {
                        ambiguous = true;
                        break;
                    }
                    if at < time {
                        prior = prior.max(points.int(i)?)
                    }
                }
                Ok(())
            })?;
            Ok((!ambiguous && prior > 0 && prior < current)
                .then_some((prior as u64, current as u64)))
        })
    }
}
