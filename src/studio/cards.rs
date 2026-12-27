//! 成绩卡编辑器。打开时固定成绩，后台刷新最近成绩不会让用户保存到另一局。
//! 每次调整只提交最后一项配置，PNG、缩略图和剪贴板均来自同一帧。
use super::*;
use crate::{
    performance::Analysis,
    profile::Play,
    scorecard::{self, Card, Layout, Palette, Template},
};
use anyhow::{Context as _, Result, ensure};
use chrono::{DateTime, Local, NaiveDate};
use std::{io::Write, path::Path};

fn date(play: &Play) -> Option<NaiveDate> {
    let seconds = play.timestamp();
    (seconds > 0)
        .then(|| DateTime::from_timestamp(seconds, 0))
        .flatten()
        .map(|t| t.with_timezone(&Local).date_naive())
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum Backdrop {
    #[default]
    Map,
    Gradient,
    Photo(PathBuf),
}

#[derive(Clone, Default, PartialEq, Eq)]
pub(crate) struct Options {
    pub template: Template,
    pub palette: Palette,
    pub layout: Layout,
    pub backdrop: Backdrop,
    pub anonymous: bool,
    pub no_avatar: bool,
    pub compare: usize,
}

struct Source {
    cache: scorecard::Cache,
    play: Play,
    name: String,
    avatar: Option<PathBuf>,
    best: Option<usize>,
    daily: Vec<Play>,
    others: Vec<Play>,
}

impl Source {
    fn new(d: &Dashboard) -> Option<Self> {
        let play = d.current()?;
        let overview = d.overview.as_ref()?;
        let best = d.best.as_ref().and(d.selected).map(|i| i + 1);
        let day = date(play);
        let compatible = |p: &Play| {
            p.ruleset_id == play.ruleset_id
                && (p.user_id == play.user_id || (p.user_id <= 1 && play.user_id <= 1))
                && (0.0..=1.0).contains(&p.accuracy)
        };
        let mut daily = Vec::new();
        if let Some(day) = day {
            daily.push(play.clone());
            daily.extend(
                overview
                    .plays
                    .iter()
                    .filter(|p| compatible(p) && !p.same_score(play) && date(p) == Some(day))
                    .take(99)
                    .cloned(),
            );
            daily.sort_by_key(|p| std::cmp::Reverse(p.timestamp()));
        }
        let mut others: Vec<_> = d
            .plays()
            .iter()
            .enumerate()
            .filter(|(i, p)| Some(*i) != d.selected && compatible(p) && !p.same_score(play))
            .take(100)
            .map(|(_, p)| p.clone())
            .collect();
        // 对比时优先列出同难度的记录，同一组之内保持用户当前的排序。
        others.sort_by_key(|p| !(play.beatmap.id > 0 && p.beatmap.id == play.beatmap.id));
        Some(Self {
            cache: Default::default(),
            play: play.clone(),
            name: overview.user.username.clone(),
            avatar: d.avatar.clone(),
            best,
            daily,
            others,
        })
    }
}

pub(crate) struct Output {
    pub image: Arc<RenderImage>,
    pub png: Arc<Image>,
    pub used_photo: bool,
}

pub(crate) struct Editor {
    source: Arc<Source>,
    analysis: Option<Arc<Analysis>>,
    background: Option<PathBuf>,
    pub options: Options,
    pub output: Option<Output>,
    pub error: Option<String>,
    pub saving: bool,
    pub scroll: ScrollHandle,
    revision: u64,
}

impl Editor {
    pub fn play(&self) -> &Play {
        &self.source.play
    }
    pub fn day_count(&self) -> usize {
        self.source.daily.len()
    }
    pub fn choices(&self) -> usize {
        self.source.others.len()
    }
    pub fn other(&self) -> Option<&Play> {
        self.source.others.get(self.options.compare)
    }
    pub fn unavailable(&self, t: Template) -> Option<&'static str> {
        match t {
            Template::Best if self.source.best.is_none() => Some("请从 BP 100 中选择一局成绩"),
            Template::Compare if self.source.others.is_empty() => {
                Some("当前列表还没有另一局同模式成绩")
            }
            Template::Daily if self.source.daily.is_empty() => Some("这局成绩缺少有效的游玩时间"),
            Template::Fc
                if !self.analysis.as_ref().is_some_and(|a| {
                    a.fc.is_finite() && a.fc > 0.0 && a.pp.is_finite() && a.pp >= 0.
                }) =>
            {
                Some("本局暂时没有满连预估数据")
            }
            _ => None,
        }
    }

    fn discard(&mut self, cx: &mut App) {
        if let Some(previous) = self.output.take() {
            cx.drop_image(previous.image, None);
        }
    }

    fn same(&self, source: &std::sync::Weak<Source>, revision: u64) -> bool {
        self.revision == revision && std::sync::Weak::ptr_eq(source, &Arc::downgrade(&self.source))
    }
}

fn generate(
    source: &Source,
    analysis: Option<&Analysis>,
    opts: &Options,
    background: Option<&Path>,
) -> Result<Output> {
    let cover;
    let background = match &opts.backdrop {
        Backdrop::Map => {
            cover = api::cover_path(&cache_dir(), source.play.beatmap.beatmapset_id);
            background.or(Some(cover.as_path()))
        }
        Backdrop::Gradient => None,
        Backdrop::Photo(path) => Some(path.as_path()),
    };
    let (png, mut small, used_photo) = scorecard::preview(&Card {
        cache: Some(&source.cache),
        template: opts.template,
        palette: opts.palette,
        layout: opts.layout,
        play: &source.play,
        analysis,
        username: &source.name,
        avatar: source.avatar.as_deref().filter(|_| !opts.no_avatar),
        background,
        anonymous: opts.anonymous,
        best_rank: source.best,
        compare: source.others.get(opts.compare),
        daily: &source.daily,
    })?;
    for pixel in small.pixels_mut() {
        pixel.0.swap(0, 2)
    }
    Ok(Output {
        image: Arc::new(RenderImage::new(vec![image::Frame::new(small)])),
        png: Arc::new(Image::from_bytes(ImageFormat::Png, png)),
        used_photo,
    })
}

fn save_png(mut path: PathBuf, data: &[u8]) -> Result<PathBuf> {
    if path.extension().is_none() {
        path.set_extension("png");
    }
    ensure!(
        path.extension()
            .is_some_and(|v| v.eq_ignore_ascii_case("png")),
        "文件名请使用 .png 后缀"
    );
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut file = tempfile::NamedTempFile::new_in(parent).context("无法写入所选目录")?;
    file.write_all(data)?;
    file.flush()?;
    file.persist_noclobber(&path)
        .map_err(|e| match e.error.kind() {
            std::io::ErrorKind::AlreadyExists => anyhow::anyhow!("已有同名文件，请换一个文件名"),
            _ => anyhow::anyhow!("无法保存图片，请检查目标目录"),
        })?;
    Ok(path)
}

impl Studio {
    pub fn open_cards(&mut self, cx: &mut Context<Self>) {
        if self.tab != Tab::Profile || self.cards.is_some() {
            return;
        }
        let d = &self.dashboard;
        let Some(source) = Source::new(d) else { return };
        self.cards = Some(Editor {
            source: Arc::new(source),
            analysis: d.analysis.clone().map(Arc::new),
            background: d.background.clone(),
            options: Default::default(),
            output: None,
            error: None,
            saving: false,
            scroll: Default::default(),
            revision: 0,
        });
        self.render_card(cx);
    }

    pub fn close_cards(&mut self, cx: &mut Context<Self>) {
        if let Some(mut c) = self.cards.take() {
            c.discard(cx);
            cx.notify();
        }
    }

    pub(super) fn refresh_card_analysis(&mut self, cx: &mut Context<Self>) {
        let Some(c) = self.cards.as_mut() else { return };
        if self
            .dashboard
            .current()
            .is_some_and(|p| p.same_score(&c.source.play))
            && !c.saving
        {
            c.analysis = self.dashboard.analysis.clone().map(Arc::new);
            c.background = self.dashboard.background.clone();
            self.render_card(cx);
        }
    }

    pub(crate) fn edit_card(&mut self, edit: impl FnOnce(&mut Options), cx: &mut Context<Self>) {
        let Some(c) = self.cards.as_mut().filter(|c| !c.saving) else {
            return;
        };
        let mut next = c.options.clone();
        edit(&mut next);
        if next == c.options {
            return;
        }
        if let Some(reason) = c.unavailable(next.template) {
            return self.message(reason, cx);
        }
        c.options = next;
        self.render_card(cx);
    }

    fn render_card(&mut self, cx: &mut Context<Self>) {
        let Some(c) = self.cards.as_mut() else { return };
        // 立即撤下旧图，切换匿名时即使渲染失败也不能误复制上一张。
        c.discard(cx);
        c.revision += 1;
        c.error = None;
        let revision = c.revision;
        let weak = Arc::downgrade(&c.source);
        let source = weak.clone();
        let analysis = c.analysis.clone();
        let opts = c.options.clone();
        let background = c.background.clone();
        let pending = self.card_work.start(move || {
            source
                .upgrade()
                .map(|source| generate(&source, analysis.as_deref(), &opts, background.as_deref()))
        });
        cx.spawn(async move |view, cx| {
            let Ok(Some(result)) = pending.recv().await else {
                return;
            };
            let _ = view.update(cx, |s, cx| {
                let Some(c) = s.cards.as_mut().filter(|c| c.same(&weak, revision)) else {
                    return;
                };
                match result {
                    Ok(output) => c.output = Some(output),
                    Err(e) => c.error = Some(e.to_string()),
                }
                cx.notify()
            });
        })
        .detach();
        cx.notify();
    }

    pub fn card_photo(&mut self, cx: &mut Context<Self>) {
        let Some(c) = self.cards.as_ref().filter(|c| !c.saving) else {
            return;
        };
        let weak = Arc::downgrade(&c.source);
        let revision = c.revision;
        let dialog = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("选择成绩卡背景图".into()),
        });
        cx.spawn(async move |view, cx| {
            let result = dialog.await;
            let _ = view.update(cx, |s, cx| {
                if !s.cards.as_ref().is_some_and(|c| c.same(&weak, revision)) {
                    return;
                }
                match result {
                    Ok(Ok(Some(paths))) => {
                        if let Some(path) = paths.into_iter().next() {
                            s.edit_card(|o| o.backdrop = Backdrop::Photo(path), cx);
                        }
                    }
                    Ok(Ok(None)) => {}
                    _ => s.message("无法选择背景图", cx),
                }
            });
        })
        .detach();
    }

    pub fn copy_card(&mut self, cx: &mut Context<Self>) {
        if let Some(output) = self.cards.as_ref().and_then(|c| c.output.as_ref()) {
            cx.write_to_clipboard(ClipboardItem::new_image(&output.png));
            self.message("成绩卡已复制到剪贴板", cx)
        }
    }

    pub fn save_card(&mut self, cx: &mut Context<Self>) {
        let Some(c) = self
            .cards
            .as_mut()
            .filter(|c| c.output.is_some() && !c.saving)
        else {
            return;
        };
        let weak = Arc::downgrade(&c.source);
        let revision = c.revision;
        c.saving = true;
        let file = format!(
            "osufun-{}-{}.png",
            c.options.template.label(),
            chrono::Local::now().format("%Y%m%d-%H%M%S")
        );
        let dialog = cx.prompt_for_new_path(
            &dirs::picture_dir()
                .or_else(dirs::download_dir)
                .unwrap_or_default(),
            Some(&file),
        );
        cx.spawn(async move |view, cx| {
            let answer = dialog.await;
            // 对话框可能稍后才返回。编辑器已关闭时，不继续保存，也不在等待期间持有 PNG。
            let Ok(Some((path, png))) = view.update(cx, |s, cx| {
                let c = s.cards.as_mut().filter(|c| c.same(&weak, revision))?;
                match answer {
                    Ok(Ok(Some(path))) => Some((path, c.output.as_ref()?.png.clone())),
                    other => {
                        c.saving = false;
                        if !matches!(other, Ok(Ok(None))) {
                            s.message("无法打开保存对话框", cx)
                        }
                        cx.notify();
                        None
                    }
                }
            }) else {
                return;
            };
            let result = cx
                .background_executor()
                .spawn(async move { save_png(path, &png.bytes) })
                .await;
            let _ = view.update(cx, |s, cx| {
                if let Some(c) = s.cards.as_mut().filter(|c| c.same(&weak, revision)) {
                    c.saving = false;
                    match result {
                        Ok(_) => s.message("已保存 1600 × 900 成绩卡", cx),
                        Err(err) => s.message(err.to_string(), cx),
                    }
                }
            });
        })
        .detach();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn png_export_cannot_overwrite_an_existing_file() {
        let dir = tempfile::tempdir().unwrap();
        let first = dir.path().join("card.png");
        super::save_png(first.clone(), b"first").unwrap();
        assert!(super::save_png(first.clone(), b"second").is_err());
        assert!(super::save_png(first.with_extension("jpg"), b"second").is_err());
        assert_eq!(std::fs::read(first).unwrap(), b"first");
        assert_eq!(dir.path().read_dir().unwrap().count(), 1);
    }
}
