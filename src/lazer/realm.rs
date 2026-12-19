//! Read-only table access shared by the score and music indexes.
use super::{Array, File, Header};
use anyhow::{Context, Result, bail, ensure};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};
pub(super) fn path_for(root: &Path, hash: &str) -> Result<PathBuf> {
    ensure!(
        hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()),
        "曲库文件标识无效"
    );
    Ok(root
        .join("files")
        .join(&hash[..1])
        .join(&hash[..2])
        .join(hash))
}

impl Array {
    /// Read packed strings once per leaf, not once per difficulty.
    pub(super) fn strings(&self, file: &mut File, rows: usize) -> Result<Vec<String>> {
        if self.flags & 0x78 == 0x40 && matches!(self.count, 2 | 3) {
            let ends = self.child(file, 0)?;
            let blob = self.child(file, 1)?;
            let mut start = 0;
            return (0..rows)
                .map(|i| {
                    let end = ends.offset(i)?;
                    let bytes = blob.data.get(start..end).context("字符串范围异常")?;
                    start = end;
                    Ok(
                        std::str::from_utf8(bytes.split(|&b| b == 0).next().unwrap_or_default())?
                            .to_owned(),
                    )
                })
                .collect();
        }
        (0..rows).map(|i| self.text(file, i)).collect()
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
        mut visit: impl FnMut(&mut File, &Array, &[i64]) -> Result<()>,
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
            visit(file, &node, &links)?;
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
