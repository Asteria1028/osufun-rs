//! 详情和预览使用相同的下载状态。按当前目录和包类型查看队列，
//! 曲库里已有的谱面仍允许单独保存 .osz。
use super::*;
use crate::download::{Job, import::ImportState};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MapDownload {
    New,
    Copy,
    Queued,
    Done,
    Imported,
}

impl MapDownload {
    fn for_map(job: Option<&Job>, installed: bool) -> Self {
        match job {
            Some(job) if job.import == ImportState::InLibrary => Self::Imported,
            Some(job) if job.status == Status::Done => Self::Done,
            Some(job) if job.active() => Self::Queued,
            _ if installed => Self::Copy,
            _ => Self::New,
        }
    }

    fn available(self) -> bool {
        matches!(self, Self::Copy | Self::Done | Self::Imported)
    }

    fn opens_queue(self) -> bool {
        matches!(self, Self::Queued | Self::Done | Self::Imported)
    }

    fn label(self) -> &'static str {
        match self {
            Self::New => "下载",
            Self::Copy => "下载包",
            Self::Queued => "队列中",
            Self::Done => "已下载",
            Self::Imported => "记录",
        }
    }

    fn hint(self) -> &'static str {
        match self {
            Self::New => "下载当前规格的谱面包",
            Self::Copy => "曲库已有此图，另存一份谱面包到下载目录",
            _ => "查看下载记录",
        }
    }

    fn icon(self) -> I {
        match self {
            Self::Done | Self::Imported => I::Check,
            Self::Queued => I::ListChecks,
            _ => I::Download,
        }
    }
}

impl Studio {
    fn map_download(&self, sid: u32) -> MapDownload {
        MapDownload::for_map(self.library.current_job(sid), self.bulk.is_installed(sid))
    }

    fn run_map_download(&mut self, sid: u32, w: &mut Window, cx: &mut Context<Self>) {
        w.focus(&self.focus, cx);
        let Some(map) = self.inspector().selected.as_ref().filter(|m| m.sid == sid) else {
            return;
        };
        if self.map_download(sid).opens_queue() {
            self.navigate(Tab::Downloads, cx);
        } else {
            self.enqueue(vec![map.clone()], cx);
        }
    }

    pub(in crate::ui) fn preview_download(
        &self,
        sid: u32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let download = self.map_download(sid);
        let label = match download {
            MapDownload::New => format!("下载谱面 · {}", self.library.kind.title()),
            MapDownload::Copy => format!("另存谱面包 · {}", self.library.kind.title()),
            MapDownload::Queued => "查看下载队列".into(),
            MapDownload::Done | MapDownload::Imported => "查看下载记录".into(),
        };
        action(
            "preview-download",
            download.icon(),
            label,
            download == MapDownload::New,
        )
        .h(px(40.))
        .tooltip(move |w, cx| Tooltip::new(download.hint()).build(w, cx))
        .on_click(cx.listener(move |s, _, w, cx| s.run_map_download(sid, w, cx)))
        .test_support()
    }

    pub(super) fn main_actions(&self, map: &Set, cx: &mut Context<Self>) -> Div {
        let sid = map.sid;
        let favorite = map.clone();
        let fav = self.is_favorite(map.sid);
        let link = map.link();
        let download = self.map_download(sid);
        let can_preview = self.diff().is_some();
        let primary_preview = can_preview && download.available();
        let foreground = if primary_preview { INK } else { 0x280f1e };
        let hover = if primary_preview { HOVER } else { ACCENT };
        let dl = button_base("download")
            .flex_1()
            .h(px(42.))
            .rounded_r_none()
            .bg(rgb(if primary_preview { RAISED } else { PINK }))
            .text_color(rgb(foreground))
            .hover(move |s| s.bg(rgb(hover)))
            .child(Icon::new(download.icon()).size(px(16.)))
            .tooltip(move |w, cx| Tooltip::new(download.hint()).build(w, cx))
            .child(download.label())
            .on_click(cx.listener(move |s, _, w, cx| s.run_map_download(sid, w, cx)))
            .test_support();
        let kind = button_base("kind")
            .h(px(42.))
            .w(px(31.))
            .rounded_l_none()
            .bg(if primary_preview {
                rgb(CARD)
            } else {
                rgb(PINK).opacity(0.91)
            })
            .child(icon(I::ChevronDown, 15., foreground))
            .hover(move |s| s.bg(rgb(hover)))
            .tooltip(|w, cx| Tooltip::new("选择下载版本").build(w, cx))
            .on_click(cx.listener(|s, _, _, cx| {
                s.show_options = !s.show_options;
                cx.notify();
            }));
        col()
            .gap(px(9.))
            .flex_shrink_0()
            .child(
                row()
                    .gap(px(8.))
                    .child(
                        action("preview", I::Play, "预览", primary_preview)
                            .h(px(42.))
                            .flex_1()
                            .px(px(6.))
                            .when(!primary_preview, |b| {
                                b.bg(rgb(SOFT)).text_color(rgb(ACCENT))
                            })
                            .when(!can_preview, |b| b.opacity(0.48).cursor_default())
                            .on_click(cx.listener(|s, _, w, cx| {
                                w.focus(&s.focus, cx);
                                s.open_preview(cx)
                            })),
                    )
                    .child(row().flex_1().min_w(px(104.)).child(dl).child(kind))
                    .child(
                        tool("heart", I::Heart, if fav { "移出收藏" } else { "加入收藏" })
                            .size(px(40.))
                            .bg(rgb(if fav { SOFT } else { RAISED }))
                            .when(fav, |b| b.text_color(rgb(PINK)))
                            .on_click(
                                cx.listener(move |s, _, _, cx| s.favorite(favorite.clone(), cx)),
                            ),
                    )
                    .child(
                        tool("share", I::Share2, "复制谱面集链接")
                            .size(px(40.))
                            .bg(rgb(RAISED))
                            .on_click(cx.listener(move |s, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(link.clone()));
                                s.message("已复制 osu! 谱面集链接", cx);
                            })),
                    ),
            )
            .when(self.music.clip == Some(map.sid), |el| {
                el.child(motion::enter(
                    "sample-controls",
                    self.sample_controls(cx),
                    -4.,
                    0,
                ))
            })
            .when(self.show_options, |el| {
                el.child(motion::enter("package-picker", self.packages(cx), -6., 0))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::{ImportState, MapDownload, Package, Set, Status};

    #[test]
    fn map_actions_follow_the_current_package_without_blocking_a_separate_copy() {
        let mut lib = crate::download::Library::default();
        let choice = |lib: &crate::download::Library, installed| {
            MapDownload::for_map(lib.current_job(42), installed)
        };
        assert_eq!(choice(&lib, false), MapDownload::New);
        assert_eq!(choice(&lib, true), MapDownload::Copy);
        assert!(!choice(&lib, true).opens_queue());
        lib.enqueue([Set::from_id(42)], false);
        assert_eq!(choice(&lib, true), MapDownload::Queued);
        lib.jobs[0].status = Status::Done;
        assert_eq!(choice(&lib, false), MapDownload::Done);
        lib.jobs[0].import = ImportState::InLibrary;
        assert_eq!(choice(&lib, true), MapDownload::Imported);
        lib.kind = Package::Mini;
        assert_eq!(choice(&lib, true), MapDownload::Copy);
    }
}
