//! 任务状态与本地搜索取交集。筛选时只允许操作可见任务，避免清除或导入列表外的记录。
use super::*;
use crate::studio::QueueScope;

impl Studio {
    pub(super) fn queue_tabs(&self, width: f32, cx: &Context<Self>) -> Div {
        use QueueScope::*;
        let filter = &self.downloads.filter;
        let compact = width < 710.;
        let entries = [
            (All, "全部", INK),
            (Active, "进行中", BLUE),
            (Done, "已下载", MINT),
            (Skipped, "已跳过", MUTED),
            (Failed, "失败", CORAL),
            (Canceled, "已取消", MUTED),
        ];
        row()
            .gap(px(if compact { 3. } else { 6. }))
            .mx(px(if compact { 15. } else { 22. }))
            .mb(px(12.))
            .flex_shrink_0()
            .children(entries.map(|(scope, label, tone)| {
                let count = filter.count(scope);
                let on = scope == filter.scope();
                let show_count = !compact || scope == All || scope == Failed && count > 0;
                button(("queue-scope", scope as usize))
                    .px(px(if compact { 7. } else { 10. }))
                    .h(px(30.))
                    .gap(px(5.))
                    .child(motion::selection(on, RAISED))
                    .child(strong(label, 12.5, if on { INK } else { MUTED }))
                    .when(show_count, |b| {
                        b.child(text(
                            count.to_string(),
                            12.,
                            if count > 0 { tone } else { FAINT },
                        ))
                    })
                    .tooltip(move |w, cx| {
                        Tooltip::new(format!("{label} · {count} 项")).build(w, cx)
                    })
                    .on_click(cx.listener(move |s, _, w, cx| {
                        w.focus(&s.focus, cx);
                        s.queue_scope(scope, cx);
                    }))
                    .test_support()
            }))
    }

    pub(super) fn show_all_jobs(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        action("show-all-jobs", I::RotateCcw, "查看全部任务", false)
            .on_click(cx.listener(|s, _, w, cx| s.reset_queue_filter(w, cx)))
            .test_support()
    }

    pub(super) fn queue_filter_footer(&self, cx: &Context<Self>) -> Div {
        row()
            .px(px(22.))
            .h(px(56.))
            .flex_shrink_0()
            .bg(rgb(PANEL))
            .border_t_1()
            .border_color(rgb(LINE))
            .child(text(
                format!(
                    "显示 {} / {} 项",
                    self.downloads.filter.len(),
                    self.library.jobs.len()
                ),
                13.,
                MUTED,
            ))
            .child(space())
            .child(self.show_all_jobs(cx))
    }
}
