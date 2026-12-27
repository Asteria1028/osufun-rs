//! 收藏是清单的唯一来源，练习索引只提供谱面标签。没有成绩或录像也能找到片段。
use super::{Store, check_cancel};
use crate::preview::recording::clips::{Clip, Clips};
use anyhow::Result;
use rusqlite::OptionalExtension;
use std::sync::{Arc, atomic::AtomicBool};

pub(crate) struct Chart {
    pub title: String,
    pub artist: String,
    pub version: String,
    pub mode: u8,
    pub stars: f64,
}

pub(crate) struct Row {
    pub clip: Clip,
    pub chart: Option<Arc<Chart>>,
}

impl Store {
    /// 每个版本及玩法只查一次索引，同一难度的多个时间段共享文字。仅按文件指纹
    /// 关联，不能用同一 BID 的另一个版本填补缺图。
    pub(crate) fn clip_rows(&self, clips: &Clips, cancel: &AtomicBool) -> Result<Vec<Row>> {
        check_cancel(cancel)?;
        let mut stmt = self.db.prepare(
            "SELECT title,artist,version,mode,stars FROM maps WHERE hash=?1 ORDER BY key LIMIT 1",
        )?;
        let mut rows = Vec::with_capacity(clips.all().len());
        for group in clips.all().chunk_by(|a, b| a.chart == b.chart) {
            check_cancel(cancel)?;
            let key = group[0].chart;
            let chart = stmt
                .query_row([key.hash_hex()], |r| {
                    Ok(Chart {
                        title: r.get(0)?,
                        artist: r.get(1)?,
                        version: r.get(2)?,
                        mode: r.get(3)?,
                        stars: r.get(4)?,
                    })
                })
                .optional()?
                .filter(|chart| chart.mode == 0 || chart.mode == key.mode())
                .map(Arc::new);
            rows.extend(group.iter().map(|&clip| Row {
                clip,
                chart: chart.clone(),
            }));
        }
        // 未匹配置后。同一难度内保留原来按起止时间排列的顺序。
        check_cancel(cancel)?;
        rows.sort_by(|a, b| match (&a.chart, &b.chart) {
            (Some(a), Some(b)) => a
                .title
                .cmp(&b.title)
                .then_with(|| a.version.cmp(&b.version)),
            _ => a.chart.is_none().cmp(&b.chart.is_none()),
        });
        Ok(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::preview::recording::clips::ChartKey;

    #[test]
    fn clip_titles_use_the_exact_chart_even_without_scores_or_replay_files() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let db = super::super::fixture(dir.path())?;
        db.db.execute("DELETE FROM plays", [])?;
        let make = |hash, mode, start| {
            let key = ChartKey::new(&format!("{hash:064x}"), mode).unwrap();
            Clip::new(key, start, start + 300.).unwrap()
        };
        let first = make(2, 0, 1200.25);
        let second = make(2, 0, 1200.5);
        let converted = make(2, 3, 1200.25);
        let missing = make(502, 1, 1200.25);
        let clips = Clips::from(vec![missing, converted, second, first]);
        let rows = db.clip_rows(&clips, &AtomicBool::new(false))?;
        assert_eq!(
            rows.iter().map(|r| r.clip).collect::<Vec<_>>(),
            [first, second, converted, missing]
        );
        let chart = rows[0].chart.as_ref().unwrap();
        assert_eq!(chart.title, "Northern Lights 2");
        assert_eq!(chart.version, "Another difficulty 2");
        assert!(Arc::ptr_eq(chart, rows[1].chart.as_ref().unwrap()));
        assert_eq!(rows[2].chart.as_ref().unwrap().mode, 0);
        assert_eq!(rows[2].clip.chart.mode(), 3);
        assert!(rows[3].chart.is_none());
        assert!(db.clip_rows(&clips, &AtomicBool::new(true)).is_err());
        Ok(())
    }
}
