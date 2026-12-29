//! 只索引皮肤里的逻辑文件名，不把 .osk 展开到磁盘。
//! skin.ini 中的字体前缀也只做索引查询，不能借此读取皮肤以外的路径。

use anyhow::{Context, Result, ensure};
use std::{
    collections::HashMap,
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};
use zip::ZipArchive;

const MAX_FILES: usize = 16_384;
const MAX_ARCHIVE: u64 = 512 * 1024 * 1024;

enum Entry {
    Local(PathBuf),
    Packed(usize),
}

pub(super) struct Files<'a> {
    cancel: &'a AtomicBool,
    archive: Option<ZipArchive<File>>,
    items: HashMap<String, Entry>,
    prefix: String,
    left: usize,
    read_budget: usize,
}

impl<'a> Files<'a> {
    fn new(cancel: &'a AtomicBool) -> Self {
        Self {
            cancel,
            archive: None,
            items: HashMap::new(),
            prefix: String::new(),
            left: MAX_FILES,
            read_budget: 256 * 1024 * 1024,
        }
    }

    pub fn open(path: &Path, cancel: &'a AtomicBool) -> Result<Self> {
        let mut files = Self::new(cancel);
        files.check()?;
        if path.is_dir() {
            files.scan(path, path, 0)?;
        } else {
            let file = File::open(path).context("无法打开皮肤文件")?;
            let metadata = file.metadata()?;
            ensure!(
                metadata.is_file() && metadata.len() <= MAX_ARCHIVE,
                "皮肤包过大"
            );
            let mut archive = ZipArchive::new(file).context("皮肤包不是有效的 .osk")?;
            ensure!(archive.len() <= MAX_FILES, "皮肤文件过多");
            for index in 0..archive.len() {
                files.count()?;
                let item = archive.by_index_raw(index)?;
                if item.is_file() {
                    files.insert(&item.name()?, Entry::Packed(index));
                }
            }
            files.archive = Some(archive);
        }
        files.find_root();
        Ok(files)
    }

    pub fn library(entries: &HashMap<String, PathBuf>, cancel: &'a AtomicBool) -> Result<Self> {
        let mut files = Self::new(cancel);
        files.check()?;
        for (name, path) in entries {
            files.count()?;
            files.insert(name, Entry::Local(path.clone()));
        }
        files.find_root();
        Ok(files)
    }

    pub fn check(&self) -> Result<()> {
        ensure!(!self.cancel.load(Ordering::Relaxed), "已取消");
        Ok(())
    }

    fn count(&mut self) -> Result<()> {
        self.check()?;
        ensure!(self.left > 0, "皮肤文件过多");
        self.left -= 1;
        Ok(())
    }

    fn scan(&mut self, root: &Path, dir: &Path, depth: u32) -> Result<()> {
        for entry in fs::read_dir(dir)? {
            self.count()?;
            let entry = entry?;
            let ty = entry.file_type()?;
            let path = entry.path();
            if ty.is_file() {
                self.insert(
                    &path.strip_prefix(root)?.to_string_lossy(),
                    Entry::Local(path.clone()),
                );
            } else if ty.is_dir() && depth < 8 {
                self.scan(root, &path, depth + 1)?;
            }
        }
        Ok(())
    }

    fn insert(&mut self, name: &str, entry: Entry) {
        if let Some(name) = normalized(name) {
            self.items.entry(name).or_insert(entry);
        }
    }

    fn find_root(&mut self) {
        // 给 .osk 外层包装目录留余地。皮肤常在 Extras 下附带另一份 skin.ini，
        // 它不能覆盖上层已经存在的 HUD 或贴图。
        let folder = self
            .items
            .keys()
            .filter_map(|item| {
                let (folder, leaf) = item.rsplit_once('/').unwrap_or(("", item));
                let priority = match leaf {
                    "skin.ini" => 0,
                    "mainhudcomponents.json" | "skininfo.json" => 1,
                    "hitcircle.png" | "hitcircle@2x.png" | "cursor.png" | "cursor@2x.png" => 2,
                    _ => return None,
                };
                Some((item.matches('/').count(), priority, folder))
            })
            .min();
        if let Some((_, _, folder)) = folder
            && !folder.is_empty()
        {
            self.prefix = format!("{folder}/");
        }
    }

    pub fn has_sprite(&self, stem: &str) -> bool {
        ["@2x.png", ".png"].iter().any(|suffix| {
            self.items
                .contains_key(&format!("{}{stem}{suffix}", self.prefix))
        })
    }

    pub fn read(&mut self, name: &str, limit: usize) -> Option<Vec<u8>> {
        // 失败的解码也计入总读取量。这样损坏的动画帧无法反复消耗解压预算。
        let limit = limit.min(self.read_budget);
        if self.cancel.load(Ordering::Relaxed) || limit == 0 {
            return None;
        }
        let key = format!("{}{name}", self.prefix);
        match self.items.get(&key)? {
            Entry::Local(path) => {
                let meta = fs::symlink_metadata(path).ok()?;
                if !meta.is_file() || meta.len() > limit as u64 {
                    return None;
                }
                limited(File::open(path).ok()?, limit, &mut self.read_budget)
            }
            Entry::Packed(index) => {
                let file = self.archive.as_mut()?.by_index(*index).ok()?;
                if file.size() > limit as u64 {
                    return None;
                }
                limited(file, limit, &mut self.read_budget)
            }
        }
    }
}

pub(super) fn normalized(name: &str) -> Option<String> {
    if name.len() > 1024 || name.contains([':', '\0']) {
        return None;
    }
    let name = name.replace('\\', "/").to_lowercase();
    let name = name.trim_start_matches("./");
    name.split('/')
        .all(|part| !matches!(part, "" | "." | "..") && part != "__macosx")
        .then(|| name.to_owned())
}

fn limited(reader: impl Read, limit: usize, budget: &mut usize) -> Option<Vec<u8>> {
    let mut data = Vec::new();
    let result = reader.take(limit as u64 + 1).read_to_end(&mut data);
    *budget = budget.saturating_sub(data.len());
    result.ok()?;
    (!data.is_empty() && data.len() <= limit).then_some(data)
}
