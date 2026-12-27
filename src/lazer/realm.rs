//! 曲库、成绩与回放共用的只读 Realm 表和文件关联。
use super::{Array, File, Header, header};
use anyhow::{Context, Result, bail, ensure};
use sha2::{Digest, Sha256};
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    io::Read,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};
pub(super) fn valid_hash(hash: &str) -> bool {
    hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit())
}

pub(super) fn path_for(root: &Path, hash: &str) -> Result<PathBuf> {
    ensure!(valid_hash(hash), "曲库文件标识无效");
    Ok(root
        .join("files")
        .join(&hash[..1])
        .join(&hash[..2])
        .join(hash))
}

pub(super) fn check_cancel(cancel: &AtomicBool) -> Result<()> {
    ensure!(!cancel.load(Ordering::Relaxed), "已取消读取");
    Ok(())
}

/// 按 lazer 的文件标识读入并校验内容。大文件分块处理，取消时及时停止读取和校验。
pub(super) fn read_stored(
    root: &Path,
    hash: &str,
    label: &str,
    limit: usize,
    cancel: &AtomicBool,
) -> Result<Vec<u8>> {
    check_cancel(cancel)?;
    let id = super::file_id(hash).context("曲库文件标识无效")?;
    let mut file = File::open(path_for(root, hash)?)
        .with_context(|| format!("本机已找不到对应的{label}文件"))?;
    let meta = file.metadata()?;
    ensure!(
        meta.is_file() && (1..=limit as u64).contains(&meta.len()),
        "{label}文件大小异常"
    );
    let mut data = vec![0; meta.len() as usize];
    let mut digest = Sha256::new();
    for chunk in data.chunks_mut(64 * 1024) {
        check_cancel(cancel)?;
        file.read_exact(chunk)?;
        digest.update(chunk);
    }
    check_cancel(cancel)?;
    ensure!(
        file.read(&mut [0])? == 0 && <[u8; 32]>::from(digest.finalize()) == id,
        "本机{label}文件与曲库记录的版本不符"
    );
    Ok(data)
}

// 不创建 Realm 会话。读到一半若游戏刚好提交新数据，就丢弃本轮结果并重读。
pub(super) fn snapshot<T>(
    root: &Path,
    read: impl Fn(&mut File, &Header) -> Result<T>,
) -> Result<T> {
    let mut f = File::open(root.join("client.realm")).context("无法打开本机曲库")?;
    for _ in 0..3 {
        let version = header(&mut f)?;
        let result = read(&mut f, &version);
        if version == header(&mut f)? {
            return result;
        }
    }
    bail!("osu!lazer 正在更新曲库，请稍后重试")
}

impl Array {
    /// Read packed strings once per leaf, not once per difficulty.
    pub(super) fn strings(&self, file: &mut File, rows: usize) -> Result<Vec<String>> {
        let mut texts = Vec::with_capacity(rows);
        self.visit_strings(file, rows, |_, value| texts.push(value.into_owned()))?;
        Ok(texts)
    }

    // 导入回放时只需要查找一个 MD5，无须为数万张谱面单独分配字符串。
    pub(super) fn visit_strings(
        &self,
        file: &mut File,
        rows: usize,
        mut visit: impl FnMut(usize, Cow<'_, str>),
    ) -> Result<()> {
        if self.flags & 0x78 == 0x40 && matches!(self.count, 2 | 3) {
            let ends = self.child(file, 0)?;
            let blob = self.child(file, 1)?;
            let mut start = 0;
            for i in 0..rows {
                let end = ends.offset(i)?;
                let bytes = blob.data.get(start..end).context("字符串范围异常")?;
                start = end;
                let value =
                    std::str::from_utf8(bytes.split(|&b| b == 0).next().unwrap_or_default())?;
                visit(i, Cow::Borrowed(value));
            }
        } else {
            for i in 0..rows {
                visit(i, Cow::Owned(self.text(file, i)?));
            }
        }
        Ok(())
    }

    pub(super) fn number(&self, row: usize) -> Result<f64> {
        ensure!(
            self.flags & 24 == 8 && self.width == 8 && row < self.count,
            "浮点字段格式异常"
        );
        Ok(f64::from_le_bytes(
            self.data[row * 8..row * 8 + 8].try_into()?,
        ))
    }

    // Key offsets and string endpoints are unsigned, unlike Realm integers.
    fn offset(&self, i: usize) -> Result<usize> {
        let n = self.int(i)?;
        Ok(if n < 0 && self.width < 64 {
            (n + (1i64 << self.width)) as usize
        } else {
            usize::try_from(n)?
        })
    }
    pub(super) fn text(&self, file: &mut File, row: usize) -> Result<String> {
        fn decode(data: &[u8]) -> Result<String> {
            let end = data.iter().position(|b| *b == 0).unwrap_or(data.len());
            Ok(std::str::from_utf8(&data[..end])?.to_owned())
        }
        match (self.flags & 24, self.flags & 0x60) {
            (8, _) if row < self.count => {
                decode(&self.data[row * self.width..(row + 1) * self.width])
            }
            (0, 0x60) if row < self.count => {
                if self.int(row)? == 0 {
                    return Ok(String::new());
                }
                let blob = self.child(file, row)?;
                ensure!(blob.flags & 24 == 16, "字符串引用类型异常");
                decode(&blob.data)
            }
            (0, 0x40) if self.count == 2 || self.count == 3 => {
                let ends = self.child(file, 0)?;
                let blob = self.child(file, 1)?;
                let start = if row > 0 { ends.offset(row - 1)? } else { 0 };
                let end = ends.offset(row)?;
                decode(blob.data.get(start..end).context("字符串范围异常")?)
            }
            (0, 0) if self.width == 0 => Ok(String::new()),
            _ => bail!("无法读取 Realm 文本字段"),
        }
    }
}

pub(super) struct Table {
    slots: HashMap<String, (usize, i64)>,
    root: i64,
}
impl Table {
    /// Enumerate the link values (ObjKey + 1) of each leaf in one pass.
    /// Parent offsets and sparse leaf keys are relative to their respective nodes.
    pub(super) fn visit(
        &self,
        file: &mut File,
        mut visit: impl FnMut(&mut File, Array, &[i64]) -> Result<()>,
    ) -> Result<()> {
        let mut pending = vec![(self.root, 0usize)];
        let mut visited = HashSet::new();
        while let Some((offset, base)) = pending.pop() {
            if offset == 0 {
                continue;
            }
            ensure!(
                visited.len() < 65536 && visited.insert(offset),
                "曲库索引异常"
            );
            let node = Array::read(file, offset)?;
            let first = node.int(0)?;
            let add = |n| base.checked_add(n).context("曲库索引溢出");
            if node.flags & 0x80 != 0 {
                let offsets = (first != 0).then(|| node.child(file, 0)).transpose()?;
                for slot in 0..node.count.saturating_sub(3) {
                    let relative = match &offsets {
                        Some(keys) => keys.offset(slot)?,
                        None => slot.checked_mul(node.stride()?).context("曲库索引溢出")?,
                    };
                    pending.push((node.int(slot + 3)?, add(relative)?));
                }
                continue;
            }
            let keys = (first & 1 == 0).then(|| node.child(file, 0)).transpose()?;
            let count = keys.as_ref().map_or(first as usize >> 1, |keys| keys.count);
            ensure!(count <= 65536, "曲库节点过大");
            let mut links = Vec::with_capacity(count);
            for row in 0..count {
                let relative = if let Some(keys) = &keys {
                    keys.offset(row)?
                } else {
                    row
                };
                links.push(
                    i64::try_from(add(relative)?)?
                        .checked_add(1)
                        .context("曲库关联溢出")?,
                );
            }
            visit(file, node, &links)?;
        }
        Ok(())
    }

    pub(super) fn new(file: &mut File, names: &Array, tables: &Array, name: &str) -> Result<Self> {
        let table = tables.child(file, names.find(name)?)?;
        let spec = table.child(file, 0)?;
        let keys = spec.child(file, 5)?;
        let fields = spec.child(file, 1)?;
        let types = spec.child(file, 0)?;
        let mut slots = HashMap::new();
        for i in 0..fields.count {
            slots.insert(
                fields.text(file, i)?,
                ((keys.int(i)? as usize & 0xffff) + 1, types.int(i)?),
            );
        }
        Ok(Self {
            slots,
            root: table.int(2)?,
        })
    }
    /// 索引只关心本页指定列是否已被替换，无需打开与查询无关的数据列。
    pub(super) fn column_ref(&self, node: &Array, name: &str) -> Result<i64> {
        let &(slot, _) = self
            .slots
            .get(name)
            .with_context(|| format!("缺少曲库字段 {name}"))?;
        node.int(slot)
    }

    pub(super) fn column(
        &self,
        file: &mut File,
        node: &Array,
        name: &str,
        ty: i64,
    ) -> Result<Array> {
        let &(slot, kind) = self
            .slots
            .get(name)
            .with_context(|| format!("缺少曲库字段 {name}"))?;
        ensure!(kind == ty, "数据列 {name} 类型不兼容");
        node.child(file, slot)
    }

    pub(super) fn file_links(
        &self,
        f: &mut File,
        node: &Array,
        row: usize,
        cancel: &AtomicBool,
    ) -> Result<Vec<i64>> {
        check_cancel(cancel)?;
        let list = self.column(f, node, "Files", 12)?.child(f, row)?;
        let mut links = Vec::new();
        collect_links(f, list, 0, &mut links, cancel)?;
        Ok(links)
    }

    pub(super) fn leaves(&self, file: &mut File) -> Result<Vec<Array>> {
        let mut leaves = Vec::new();
        let mut visited = HashSet::new();
        let mut pending = vec![self.root];
        while let Some(offset) = pending.pop() {
            if offset == 0 {
                continue;
            }
            ensure!(
                visited.len() < 65536 && visited.insert(offset),
                "曲库索引异常"
            );
            let node = Array::read(file, offset)?;
            if node.flags & 0x80 == 0 {
                leaves.push(node)
            } else {
                for i in 3..node.count {
                    pending.push(node.int(i)?)
                }
            }
        }
        Ok(leaves)
    }

    pub(super) fn lookup(&self, file: &mut File, link: i64) -> Result<(Array, usize)> {
        ensure!(link > 0, "空的 Realm 关联");
        let mut key = usize::try_from(link - 1)?;
        let mut node = Array::read(file, self.root)?;
        for _ in 0..10 {
            let offsets = node.int(0)?;
            if node.flags & 0x80 == 0 {
                if offsets & 1 == 1 {
                    ensure!(key < (offsets as usize >> 1), "记录行号超出范围");
                    return Ok((node, key));
                }
                let values = node.child(file, 0)?;
                let row = lookup_offset(&values, key)?;
                ensure!(values.offset(row)? == key, "关联记录不存在");
                return Ok((node, row));
            }
            let child = if offsets == 0 {
                // In compact trees each level covers 256 times as many keys.
                let stride = node.stride()?;
                let slot = key / stride;
                key %= stride;
                slot
            } else {
                let values = node.child(file, 0)?;
                let slot = lookup_offset(&values, key)?;
                key -= values.offset(slot)?;
                slot
            };
            node = node.child(file, child + 3)?;
        }
        bail!("Realm 关联层级异常")
    }
}

fn collect_links(
    f: &mut File,
    node: Array,
    depth: u8,
    out: &mut Vec<i64>,
    cancel: &AtomicBool,
) -> Result<()> {
    check_cancel(cancel)?;
    ensure!(
        depth < 8 && node.count <= 65536 && out.len() < 65536,
        "文件索引异常"
    );
    if node.flags & 0x80 != 0 {
        // Files 是 Realm 的列表树。首槽是偏移信息，末槽是编码后的元素总数，
        // 中间才是子节点。这里与表的 cluster 节点布局不同。
        ensure!(node.count >= 3, "文件列表缺少子节点");
        for i in 1..node.count - 1 {
            let child = node.child(f, i)?;
            collect_links(f, child, depth + 1, out, cancel)?;
        }
    } else {
        ensure!(out.len() + node.count <= 65536, "文件索引过大");
        for i in 0..node.count {
            if i.is_multiple_of(1024) {
                check_cancel(cancel)?;
            }
            // 列表里存的是原始 ObjKey，单值关联存的是 ObjKey + 1。
            out.push(node.int(i)?.checked_add(1).context("文件引用溢出")?);
        }
    }
    Ok(())
}

/// 链接表只提供逻辑文件名。实际磁盘路径必须用文件记录的哈希构造。
pub(super) struct NamedFiles {
    usages: Table,
    files: Table,
}

pub(super) struct NamedFile<'a> {
    pub name: String,
    tables: &'a NamedFiles,
    entry: Array,
    row: usize,
}

impl NamedFiles {
    pub(super) fn new(f: &mut File, names: &Array, tables: &Array) -> Result<Self> {
        Ok(Self {
            usages: Table::new(f, names, tables, "class_RealmNamedFileUsage")?,
            files: Table::new(f, names, tables, "class_File")?,
        })
    }

    pub(super) fn entry(&self, f: &mut File, key: i64) -> Result<NamedFile<'_>> {
        let (entry, row) = self.usages.lookup(f, key)?;
        let name = self.usages.column(f, &entry, "Filename", 2)?.text(f, row)?;
        Ok(NamedFile {
            name,
            tables: self,
            entry,
            row,
        })
    }
}

impl NamedFile<'_> {
    // 匹配到所需音轨、背景或回放后才读 File 列，跳过同一套谱面的其他资源。
    pub(super) fn hash(self, f: &mut File) -> Result<String> {
        let key = self
            .tables
            .usages
            .column(f, &self.entry, "File", 12)?
            .int(self.row)?;
        let (record, row) = self.tables.files.lookup(f, key)?;
        Ok(self
            .tables
            .files
            .column(f, &record, "Hash", 2)?
            .text(f, row)?
            .to_ascii_lowercase())
    }
}

impl Array {
    fn stride(&self) -> Result<usize> {
        let depth = usize::try_from(self.int(1)? >> 1)?;
        ensure!((1..=7).contains(&depth), "Realm 索引深度异常");
        1usize
            .checked_shl((depth * 8) as u32)
            .context("Realm 索引宽度异常")
    }
}

fn lookup_offset(values: &Array, key: usize) -> Result<usize> {
    let (mut l, mut r) = (0, values.count);
    while l < r {
        let mid = (l + r) / 2;
        if values.offset(mid)? <= key {
            l = mid + 1
        } else {
            r = mid
        }
    }
    l.checked_sub(1).context("Realm 关联键不存在")
}

pub(super) fn catalog(file: &mut File, header: &Header) -> Result<(Array, Array)> {
    let selector = (header[23] & 1) as usize * 8;
    let group = Array::read(
        file,
        i64::from_le_bytes(header[selector..selector + 8].try_into()?),
    )?;
    Ok((group.child(file, 0)?, group.child(file, 1)?))
}
