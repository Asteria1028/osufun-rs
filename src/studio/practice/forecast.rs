//! 单张只计算当前选择。按收益排序时，整个筛选集共享一份 BP 100。
use super::*;
use crate::api::player::Player as Lookup;
use crate::profile::Source;
use anyhow::bail;

pub(super) enum Leaderboard {
    Unknown,
    Ready(Arc<Best>),
    Online(Box<Lookup>, u8),
}

impl Leaderboard {
    pub(super) fn resolve(self) -> Result<(Option<Arc<Best>>, Option<String>)> {
        match self {
            Self::Unknown => bail!("请选有官网 ID 的玩家并在设置中配置账号"),
            Self::Ready(best) => Ok((Some(best), None)),
            Self::Online(client, mode) => {
                let result = client.best(mode)?;
                ensure!(
                    result
                        .data
                        .first()
                        .is_some_and(|p| Some(p.user_id) == client.id && p.ruleset_id == mode),
                    "BP 100 与当前账号或模式不符"
                );
                let best = Best::new(&result.data).context("当前账号没有完整可用的 BP 记录")?;
                Ok((Some(Arc::new(best)), result.notice))
            }
        }
    }
}

impl Practice {
    pub(super) fn stop_projection(&mut self) {
        self.projection_cancel.store(true, Ordering::Release);
        self.projecting = false;
        self.comparisons = Choices::default();
        self.projection_error = None;
    }

    fn matching_best(&self) -> Option<Arc<Best>> {
        let (id, mode, best) = self.best.as_ref()?;
        (*id == self.account()?.id && *mode == self.filter.mode).then(|| best.clone())
    }
}

impl Studio {
    pub(super) fn practice_best(&self) -> Leaderboard {
        let p = &self.practice;
        if p.filter.page != Section::Near || p.filter.sort != 4 {
            return Leaderboard::Unknown;
        }
        let Some(a) = p.account().filter(|a| a.id > 1) else {
            return Leaderboard::Unknown;
        };
        if let Some(best) = p.matching_best() {
            return Leaderboard::Ready(best);
        }
        if let Some(plays) = &self.dashboard.best
            && plays
                .first()
                .is_some_and(|v| v.user_id == a.id && v.ruleset_id == p.filter.mode)
            && let Some(best) = Best::new(plays)
        {
            return Leaderboard::Ready(Arc::new(best));
        }
        if self.library.profile.source == Source::Local {
            return Leaderboard::Unknown;
        }
        Leaderboard::Online(
            Box::new(Lookup {
                api: self.dl.api.clone(),
                location: self.location(),
                cache: crate::profile::cache(""),
                name: a.id.to_string(),
                id: Some(a.id),
                local_only: false,
            }),
            p.filter.mode,
        )
    }

    pub(super) fn practice_progress(&self, epoch: u64, cx: &mut Context<Self>) {
        cx.spawn(async move |view, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(200))
                    .await;
                if !view
                    .update(cx, |s, cx| {
                        let active = s.practice.epoch == epoch && s.practice.ranking.is_some();
                        if active {
                            cx.notify();
                        }
                        active
                    })
                    .unwrap_or(false)
                {
                    break;
                }
            }
        })
        .detach();
    }

    pub fn project_practice(&mut self, cx: &mut Context<Self>) {
        let p = &mut self.practice;
        p.stop_projection();
        let Some(row) = p
            .selected
            .as_ref()
            .filter(|e| e.score_key > 0 && e.map.key > 0)
        else {
            return;
        };
        let Some(db) = p.db.as_ref().map(Arc::downgrade) else {
            return;
        };
        let (key, bid, status) = (row.score_key, row.map.bid, row.map.status);
        let compare = Choices::available(row);
        let best = p.matching_best();
        let cancel = Arc::new(AtomicBool::new(false));
        p.projection_cancel = cancel.clone();
        p.projecting = true;
        cx.spawn(async move |view, cx| {
            let flag = cancel.clone();
            let result: Result<_> = cx
                .background_executor()
                .spawn(async move {
                    ensure!(!flag.load(Ordering::Acquire), "已取消");
                    let db = db.upgrade().context("练习室已关闭")?;
                    let store = db.lock().map_err(|_| anyhow::anyhow!("请重新打开练习室"))?;
                    let choices = if compare {
                        store.comparisons(key, &flag).unwrap_or_default()
                    } else {
                        Choices::default()
                    };
                    // 对照只依赖成绩索引。原谱缺失或 PP 估算失败时也能显示可选的录像。
                    let estimate = store.estimate_one(key, bid, status, best.as_deref(), &flag);
                    Ok((choices, estimate))
                })
                .await;
            let _ = view.update(cx, |s, cx| {
                if cancel.load(Ordering::Acquire) {
                    return;
                }
                let p = &mut s.practice;
                p.projecting = false;
                let result = result.and_then(|(choices, estimate)| {
                    p.comparisons = choices;
                    estimate
                });
                match result {
                    Ok(v) => {
                        let apply = |row: &mut Entry| {
                            row.pp = Some(v.values.pp);
                            row.fc = Some(v.values.fc);
                            row.possible = Some(v.values.max_combo);
                            (row.place, row.gain) = v.gain.unzip();
                        };
                        if let Some(row) = &mut p.selected
                            && row.score_key == key
                        {
                            apply(row);
                        }
                        if let Some(row) = p.rows.rows.iter_mut().find(|row| row.score_key == key) {
                            apply(row);
                        }
                    }
                    Err(e) => p.projection_error = Some(format!("{e:#}")),
                }
                cx.notify();
            });
        })
        .detach();
    }
}
