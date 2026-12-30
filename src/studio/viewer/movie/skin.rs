//! 录像制作可以临时换肤。选择失败时保留上一张可用的预览和所有剪辑设置。
use super::Studio;
use crate::preferences::ReplaySkin;
use gpui_kit::Context;
use std::sync::Arc;

impl Studio {
    pub(crate) fn movie_hud_skin(&mut self, path: std::path::PathBuf, cx: &mut Context<Self>) {
        let Some(e) = self.preview.editor.as_mut().filter(|e| !e.loading) else {
            return;
        };
        e.pause();
        e.loading = true;
        let token = e.cancel.clone();
        cx.notify();
        cx.spawn(async move |view, cx| {
            let cancel = token.clone();
            let result = cx
                .background_executor()
                .spawn(async move { crate::skin::HudBackup::load(&path, &cancel).map(|_| path) })
                .await;
            let _ = view.update(cx, |s, cx| {
                let Some(e) = s
                    .preview
                    .editor
                    .as_mut()
                    .filter(|e| Arc::ptr_eq(&e.cancel, &token))
                else {
                    return;
                };
                e.loading = false;
                match result {
                    Ok(path) => {
                        e.config.style.hud_skin = Some(path);
                        s.refresh_movie(cx);
                    }
                    Err(err) => s.message(format!("无法设置备用皮肤 · {err}"), cx),
                }
            });
        })
        .detach();
    }

    pub(in crate::studio::viewer) fn movie_skin(
        &mut self,
        skin: ReplaySkin,
        cx: &mut Context<Self>,
    ) {
        let location = self.location();
        let Some(e) = self.preview.editor.as_mut().filter(|e| !e.loading) else {
            return;
        };
        e.pause();
        e.loading = true;
        let source = e.input.clone();
        let cancel = e.cancel.clone();
        cx.notify();
        cx.spawn(async move |view, cx| {
            let flag = cancel.clone();
            let result = cx
                .background_executor()
                .spawn(async move { source.with_skin(skin, &location, &flag) })
                .await;
            let _ = view.update(cx, |s, cx| {
                let Some(e) = s
                    .preview
                    .editor
                    .as_mut()
                    .filter(|e| Arc::ptr_eq(&e.cancel, &cancel))
                else {
                    return;
                };
                e.loading = false;
                match result {
                    Ok(input) => {
                        s.movies.skin = Some(input.track.options.skin.clone());
                        e.has_skin = input.track.skin.is_some();
                        e.config.style.skin = e.has_skin;
                        e.has_story = input
                            .track
                            .storyboard
                            .as_ref()
                            .is_some_and(|s| s.has_visuals());
                        e.config.style.story &= e.has_story;
                        e.input = Arc::new(input);
                        let framed = e.framed();
                        e.config.style.overlay.fit_frame(framed);
                        s.refresh_movie(cx);
                    }
                    Err(err) => s.message(format!("无法切换皮肤 · {err}"), cx),
                }
            });
        })
        .detach();
    }
}
