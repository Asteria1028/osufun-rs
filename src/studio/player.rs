use super::*;
use crate::api::player::{Player as Lookup, Setup};
use crate::profile::Source;

impl Studio {
    pub(crate) fn player_lookup_failed(&mut self, error: anyhow::Error, cx: &mut Context<Self>) {
        let Some(reason) = error.downcast_ref::<Setup>() else {
            return self.message(format!("{error:#}"), cx);
        };
        let link = match reason {
            Setup::Player | Setup::Source => NoticeLink::Account,
            Setup::Official => NoticeLink::Official,
        };
        self.show_notice(reason.to_string(), Some(link), cx);
    }

    fn player_lookup(&self) -> Lookup {
        let account = &self.library.profile;
        let profile = self.tab == Tab::Profile;
        Lookup {
            api: self.dl.api.clone(),
            location: self.location(),
            cache: crate::profile::cache(""),
            name: if profile {
                self.dashboard.account.clone()
            } else {
                account.name.clone()
            },
            id: self
                .dashboard
                .overview
                .as_ref()
                .filter(|_| profile)
                .map(|v| v.user.id)
                .filter(|&id| id > 0),
            local_only: account.name.is_empty() && account.source == Source::Local,
        }
    }

    pub(super) fn invalidate_player_lookups(&mut self) {
        self.planner = None;
        for pane in [&mut self.discover_panel, &mut self.favorites_panel] {
            pane.passes = None;
            pane.passes_pending = None;
        }
        self.music.popular_epoch += 1;
        self.music.popular = None;
        self.music.popular_pending = false;
        let d = &mut self.dashboard;
        d.best_epoch += 1;
        d.best_pending = false;
        if d.best.take().is_some() {
            d.cancel_play();
            d.list = UniformListScrollHandle::new();
        }
    }

    pub fn check_passes(&mut self, cx: &mut Context<Self>) {
        let Some(sid) = self.inspector().detail.as_ref().map(|v| v.set.sid) else {
            return;
        };
        if self.inspector().passes_pending.is_some() {
            return;
        }
        let lookup = self.player_lookup();
        self.detail_token += 1;
        let (tab, epoch) = (self.tab, self.detail_token);
        self.inspector_mut(tab).passes_pending = Some(epoch);
        // A new selection replaces a queued pass lookup for the previous set.
        let pending =
            self.detail_work[usize::from(tab == Tab::Favorites)].start(move || lookup.passed(sid));
        cx.notify();
        cx.spawn(async move |view, cx| {
            let Ok(result) = pending.recv().await else {
                return;
            };
            let _ = view.update(cx, |s, cx| {
                let pane = s.inspector_mut(tab);
                if pane.passes_pending != Some(epoch)
                    || pane.selected.as_ref().is_none_or(|v| v.sid != sid)
                {
                    return;
                }
                pane.passes_pending = None;
                match result {
                    Ok(r) => {
                        pane.passes = Some(r.data);
                        if let Some(note) = r.notice {
                            s.message(note, cx);
                        }
                    }
                    Err(e) => s.player_lookup_failed(e, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn next_unpassed(&mut self, cx: &mut Context<Self>) {
        let pane = self.inspector();
        let (Some(passed), Some(detail)) = (&pane.passes, &pane.detail) else {
            return;
        };
        let index = detail
            .bid_data
            .iter()
            .enumerate()
            .filter(|(_, d)| {
                !passed.contains(&d.bid)
                    && (self.tab == Tab::Favorites
                        || self.query.mode.is_none_or(|mode| mode == d.mode))
            })
            .min_by(|(_, a), (_, b)| a.star.total_cmp(&b.star))
            .map(|(i, _)| i);
        if let Some(index) = index {
            let pane = self.inspector_mut(self.tab);
            pane.difficulty = index;
            pane.scroll.scroll_to_item(index);
            self.open_preview(cx);
        } else {
            self.message("当前模式的难度已经全部通过", cx);
        }
    }

    pub fn toggle_best(&mut self, cx: &mut Context<Self>) {
        self.planner = None;
        let lookup = self.player_lookup();
        let d = &mut self.dashboard;
        d.best_epoch += 1;
        if d.best_pending {
            d.best_pending = false;
            cx.notify();
            return;
        }
        if d.best.take().is_some() {
            d.list = UniformListScrollHandle::new();
            d.cancel_play();
            if let Some(i) = d.plays().iter().position(|p| !d.passed_only || p.passed) {
                self.select_play(i, cx);
            }
            cx.notify();
            return;
        }
        if d.pending {
            self.message("正在加载玩家资料，完成后即可查看最佳成绩", cx);
            return;
        }
        let (mode, epoch) = (d.mode, d.best_epoch);
        d.best_pending = true;
        let pending = self.best_work.start(move || lookup.best(mode));
        cx.notify();
        cx.spawn(async move |view, cx| {
            let Ok(result) = pending.recv().await else {
                return;
            };
            let _ = view.update(cx, |s, cx| {
                let d = &mut s.dashboard;
                if epoch != d.best_epoch || mode != d.mode {
                    return;
                }
                d.best_pending = false;
                match result {
                    Ok(r) if r.data.is_empty() => s.message("当前模式还没有可用的最佳成绩", cx),
                    Ok(r) => {
                        d.best = Some(r.data);
                        d.list = UniformListScrollHandle::new();
                        s.select_play(0, cx);
                        if let Some(note) = r.notice {
                            s.message(note, cx);
                        }
                    }
                    Err(e) => s.player_lookup_failed(e, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn toggle_popular(&mut self, cx: &mut Context<Self>) {
        self.music.popular_epoch += 1;
        if self.music.popular_pending {
            self.music.popular_pending = false;
            cx.notify();
            return;
        }
        if self.music.popular.take().is_some() {
            self.filter_music(cx);
            return;
        }
        let lookup = self.player_lookup();
        let epoch = self.music.popular_epoch;
        self.music.popular_pending = true;
        let pending = self.popular_work.start(move || lookup.popular());
        cx.notify();
        cx.spawn(async move |view, cx| {
            let Ok(result) = pending.recv().await else {
                return;
            };
            let _ = view.update(cx, |s, cx| {
                if epoch != s.music.popular_epoch {
                    return;
                }
                s.music.popular_pending = false;
                match result {
                    Ok(r) if r.data.is_empty() => s.message("暂时没有公开的常玩记录", cx),
                    Ok(r) => {
                        s.music.popular = Some(r.data);
                        s.filter_music(cx);
                        if let Some(note) = r.notice {
                            s.message(note, cx);
                        }
                    }
                    Err(e) => s.player_lookup_failed(e, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }
}
