//! 只有管理页持有片段标签。关闭或切换曲库时取消查询，已移除的片段按原始浮点时间精确匹配。
use super::*;
use crate::{
    lazer::practice::clips::Row,
    preview::recording::clips::{Clip, Clips},
};

#[derive(Default)]
pub(crate) struct Manager {
    pub rows: Vec<Row>,
    pub scroll: UniformListScrollHandle,
    pub confirm: Option<Clip>,
    pub loading: bool,
    pub offline: bool,
    changed: bool,
    cancel: Arc<AtomicBool>,
}

impl Manager {
    fn without_index(&mut self, clips: &Clips) {
        self.offline = true;
        self.rows = clips
            .all()
            .iter()
            .map(|&clip| Row { clip, chart: None })
            .collect();
    }
}

impl Drop for Manager {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

impl Studio {
    pub(crate) fn open_practice_clips(&mut self, cx: &mut Context<Self>) {
        let p = &mut self.practice;
        if self.tab != Tab::Practice
            || self.preview.is_open()
            || p.clips.is_some()
            || p.scanning
            || p.ranking.is_some()
        {
            return;
        }
        self.preview.cancel_lookup();
        p.set_menu(None);
        let panel = p.clips.insert(Box::default());
        // 无收藏时仍可进入说明页，不必等数据库或创建查询任务。
        if self.library.clips.all().is_empty() {
            cx.notify();
            return;
        }
        let Some(db) = p.db.as_ref().map(Arc::downgrade) else {
            panel.without_index(&self.library.clips);
            cx.notify();
            return;
        };
        panel.loading = true;
        let clips = self.library.clips.clone();
        let flag = panel.cancel.clone();
        cx.spawn(async move |view, cx| {
            let cancel = flag.clone();
            let result: Result<_> = cx
                .background_executor()
                .spawn(async move {
                    ensure!(!cancel.load(Ordering::Acquire), "已取消");
                    let db = db.upgrade().context("练习室已关闭")?;
                    let db = db.lock().ok().context("暂时无法读取曲库")?;
                    db.clip_rows(&clips, &cancel)
                })
                .await;
            let _ = view.update(cx, |s, cx| {
                let Some(panel) = &mut s.practice.clips else {
                    return;
                };
                if !Arc::ptr_eq(&panel.cancel, &flag) {
                    return;
                }
                panel.loading = false;
                match result {
                    Ok(rows) => panel.rows = rows,
                    Err(_) => panel.without_index(&s.library.clips),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn find_practice_replays(
        &mut self,
        clip: Option<Clip>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.practice.db.is_none() || self.practice.canceled {
            return;
        }
        if clip.is_some_and(|c| !self.library.clips.contains(c)) {
            return;
        }
        self.practice.clips = None;
        self.practice.filter.page = Section::History;
        self.clear_practice_fields(true, w, cx);
        let filter = &mut self.practice.filter;
        if let Some(clip) = clip {
            filter.mode = clip.chart.mode();
            filter.result = crate::lazer::practice::query::WITH_CLIPS;
            filter.clip_chart = Some(clip.chart);
        } else {
            filter.result = crate::lazer::practice::query::WITH_REPLAY;
        }
        w.focus(&self.focus, cx);
        self.query_practice(false, cx);
    }

    pub(crate) fn close_practice_clips(&mut self, cx: &mut Context<Self>) {
        let p = &mut self.practice;
        // 同一张图有多段时，只有最后一段移除后才需要刷新历史筛选。
        // 一次管理期间无论编辑多少次，返回时最多重查一次。
        let changed = p.clips.take().is_some_and(|panel| panel.changed);
        if changed && p.filter.with_clips() && p.db.is_some() && !p.canceled {
            self.query_practice(false, cx);
        }
        cx.notify();
    }

    pub(crate) fn remove_practice_clip(&mut self, i: usize, clip: Clip, cx: &mut Context<Self>) {
        let Some(panel) = &mut self.practice.clips else {
            return;
        };
        if panel.confirm != Some(clip) || !panel.rows.get(i).is_some_and(|r| r.clip == clip) {
            return;
        }
        panel.confirm = None;
        panel.rows.remove(i);
        if self.library.clips.remove(clip) {
            panel.changed |= self.library.clips.for_chart(clip.chart).is_empty();
            self.save(cx);
        }
        cx.notify();
    }
}
