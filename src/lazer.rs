//! Resolve the actual storage root and read snapshots of lazer's Realm.
//! Indexing and score tracking stay read-only. Explicit library changes are isolated in cleanup.
pub mod cleanup;
pub mod scores;
use anyhow::{Context, Result, bail, ensure};
use std::{
    collections::HashSet,
    fs::{self, File},
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

pub(crate) fn file_id(name: &str) -> Option<[u8; 32]> {
    if name.len() != 64 {
        return None;
    }
    let mut id = [0; 32];
    for (byte, pair) in id.iter_mut().zip(name.as_bytes().as_chunks::<2>().0) {
        let high = (pair[0] as char).to_digit(16)?;
        let low = (pair[1] as char).to_digit(16)?;
        *byte = (high * 16 + low) as u8;
    }
    Some(id)
}

#[derive(Clone, Default)]
pub struct Location {
    pub manual: Option<PathBuf>,
    pub exe: Option<PathBuf>,
}

impl Location {
    pub fn resolve(&self) -> Result<PathBuf> {
        if let Some(root) = &self.manual {
            return resolve_root(root);
        }
        let standard = dirs::config_dir()
            .context("找不到系统配置目录")?
            .join("osu");
        // A missing external drive must not cause us to silently use an old library.
        if standard.join("storage.ini").is_file() || standard.join("client.realm").is_file() {
            return resolve_root(&standard);
        }
        if let Some(parent) = self.exe.as_deref().and_then(Path::parent) {
            for root in [
                parent.to_owned(),
                parent.join("data"),
                parent.join("current"),
            ] {
                if root.join("client.realm").is_file() || root.join("storage.ini").is_file() {
                    return resolve_root(&root);
                }
            }
        }
        bail!("未发现 lazer 曲库，请选择包含 client.realm 的数据目录")
    }
}

fn resolve_root(root: &Path) -> Result<PathBuf> {
    let mut path = root.to_owned();
    let ini = root.join("storage.ini");
    if ini.try_exists()? {
        let config = fs::read_to_string(&ini).context("读取 storage.ini 失败")?;
        if let Some(value) = config
            .trim_start_matches('\u{feff}')
            .lines()
            .filter_map(|line| line.split_once('='))
            .find(|(k, _)| k.trim().eq_ignore_ascii_case("FullPath"))
            .map(|(_, v)| v.trim().trim_matches('"'))
            .filter(|s| !s.is_empty())
        {
            path = root.join(value);
        }
    }
    ensure!(
        path.join("client.realm").is_file(),
        "{} 中找不到 client.realm",
        path.display()
    );
    ensure!(
        path.join("files").is_dir(),
        "{} 中找不到 files 目录",
        path.display()
    );
    Ok(path)
}

type Header = [u8; 24];
fn header(file: &mut File) -> Result<Header> {
    let mut bytes = [0; 24];
    file.rewind()?;
    file.read_exact(&mut bytes)?;
    ensure!(&bytes[16..20] == b"T-DB", "无效的 client.realm 文件");
    let version = bytes[20 + (bytes[23] & 1) as usize];
    ensure!(
        version == 24,
        "未支持的 Realm 格式版本 {version}，已停止读取"
    );
    Ok(bytes)
}

/// Realm v24 arrays use a 24-bit count, then packed integers, fixed elements or a blob.
struct Array {
    flags: u8,
    count: usize,
    width: usize,
    data: Vec<u8>,
}
impl Array {
    fn read(file: &mut File, offset: i64) -> Result<Self> {
        ensure!(offset >= 24 && offset % 8 == 0, "Realm 节点引用异常");
        file.seek(SeekFrom::Start(offset as u64))?;
        let mut h = [0; 8];
        file.read_exact(&mut h)?;
        ensure!(&h[..4] == b"AAAA", "Realm 节点标识异常");
        let flags = h[4];
        let width = (1usize << (flags & 7)) >> 1;
        let count = u32::from_be_bytes([0, h[5], h[6], h[7]]) as usize;
        ensure!(
            count <= 65536 || (flags & 0x18 == 16 && count <= 1024 * 1024),
            "Realm 节点大小异常"
        );
        let len = match (flags >> 3) & 3 {
            0 => (count * width).div_ceil(8),
            1 => count * width,
            2 => count,
            _ => bail!("不支持的 Realm 数组格式"),
        };
        let mut data = vec![0; len];
        file.read_exact(&mut data)?;
        Ok(Self {
            flags,
            count,
            width,
            data,
        })
    }
    fn int(&self, index: usize) -> Result<i64> {
        ensure!(
            index < self.count && self.flags & 0x18 == 0,
            "Realm 字段位置或类型异常"
        );
        let bits = self.width;
        let byte = bits * index / 8;
        Ok(match bits {
            0 => 0,
            1 | 2 | 4 => ((self.data[byte] >> (index * bits % 8)) & ((1 << bits) - 1)) as i64,
            _ => {
                let mut bytes = [0; 8];
                bytes[..bits / 8].copy_from_slice(&self.data[byte..byte + bits / 8]);
                let shift = 64 - bits;
                (i64::from_le_bytes(bytes) << shift) >> shift
            }
        })
    }
    fn child(&self, file: &mut File, i: usize) -> Result<Array> {
        ensure!(self.flags & 0x40 != 0, "Realm 引用数组异常");
        Self::read(file, self.int(i)?)
    }
    fn find(&self, name: &str) -> Result<usize> {
        ensure!(
            self.flags & 0x18 == 8 && self.width > 0,
            "Realm 字段名格式异常"
        );
        self.data
            .chunks_exact(self.width)
            .position(|s| s.split(|c| *c == 0).next() == Some(name.as_bytes()))
            .with_context(|| format!("Realm 缺少字段 {name}"))
    }
}

struct Columns {
    online: usize,
    deleted: usize,
    visited: HashSet<i64>,
    installed: HashSet<u32>,
}
impl Columns {
    fn walk(&mut self, file: &mut File, offset: i64, depth: u32) -> Result<usize> {
        ensure!(
            depth < 10 && self.visited.len() < 65536 && self.visited.insert(offset),
            "曲库索引层级异常"
        );
        let cluster = Array::read(file, offset)?;
        if cluster.flags & 0x80 != 0 {
            // Interior nodes store keys, depth and tagged subtree size before children.
            let expected = cluster.int(2)? >> 1;
            let mut count = 0;
            for i in 3..cluster.count {
                count += self.walk(file, cluster.int(i)?, depth + 1)?;
            }
            ensure!(count as i64 == expected, "曲库行数校验失败");
            return Ok(count);
        }
        // Slot 0 contains object keys. Physical column slots are not schema order.
        let ids = cluster.child(file, self.online)?;
        let deleted = cluster.child(file, self.deleted)?;
        ensure!(ids.count == deleted.count, "曲库字段长度不一致");
        for i in 0..ids.count {
            let id = ids.int(i)?;
            if id > 0 && deleted.int(i)? == 0 {
                self.installed.insert(u32::try_from(id)?);
            }
        }
        Ok(ids.count)
    }
}

fn read_sets(file: &mut File, h: &Header) -> Result<HashSet<u32>> {
    let index = (h[23] & 1) as usize * 8;
    let offset = i64::from_le_bytes(h[index..index + 8].try_into()?);
    let group = Array::read(file, offset)?;
    let names = group.child(file, 0)?;
    let table = group
        .child(file, 1)?
        .child(file, names.find("class_BeatmapSet")?)?;
    let spec = table.child(file, 0)?;
    let fields = spec.child(file, 1)?;
    let types = spec.child(file, 0)?;
    let keys = spec.child(file, 5)?;
    let slot = |name: &str, ty: i64| -> Result<usize> {
        let i = fields.find(name)?;
        ensure!(types.int(i)? == ty, "Realm 列 {name} 类型不兼容");
        Ok((keys.int(i)? as usize & 0xffff) + 1)
    };
    let mut cols = Columns {
        online: slot("OnlineID", 0)?,
        deleted: slot("DeletePending", 1)?,
        visited: HashSet::new(),
        installed: HashSet::new(),
    };
    let root = table.int(2)?;
    if root != 0 {
        cols.walk(file, root, 0)?;
    }
    Ok(cols.installed)
}

struct Snapshot {
    path: PathBuf,
    version: Header,
    ids: Arc<HashSet<u32>>,
}

#[derive(Clone, Default)]
pub struct Index(Arc<Mutex<Option<Snapshot>>>);

impl Index {
    pub fn load(&self, root: &Path) -> Result<Arc<HashSet<u32>>> {
        let path = root.join("client.realm");
        let mut state = self
            .0
            .lock()
            .map_err(|_| anyhow::anyhow!("曲库读取器异常"))?;
        let mut file = File::open(&path).with_context(|| format!("无法打开 {}", path.display()))?;
        for _ in 0..3 {
            let version = header(&mut file)?;
            if let Some(snapshot) = &*state
                && snapshot.path == path
                && snapshot.version == version
            {
                return Ok(snapshot.ids.clone());
            }
            let sets = read_sets(&mut file, &version);
            // Don't accept a partial snapshot if lazer committed during the read.
            if header(&mut file)? != version {
                continue;
            }
            let ids = Arc::new(sets.context("读取 lazer 谱面集失败")?);
            *state = Some(Snapshot {
                path,
                version,
                ids: ids.clone(),
            });
            return Ok(ids);
        }
        bail!("lazer 正在更新曲库，请稍后重试")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn cluster_excludes_pending_deletes_negative_ids_and_duplicates() {
        // A leaf with five rows, an int32 ID array and packed DeletePending flags.
        let mut file = tempfile::tempfile().unwrap();
        file.write_all(&[0; 24]).unwrap();
        file.write_all(b"AAAA\x46\x00\x00\x03").unwrap();
        for val in [11_i32, 48, 80] {
            file.write_all(&val.to_le_bytes()).unwrap();
        }
        file.seek(SeekFrom::Start(48)).unwrap();
        file.write_all(b"AAAA\x06\x00\x00\x05").unwrap();
        for id in [100_i32, 200, -1, 100, 0] {
            file.write_all(&id.to_le_bytes()).unwrap();
        }
        file.seek(SeekFrom::Start(80)).unwrap();
        file.write_all(b"AAAA\x01\x00\x00\x05\x02").unwrap();
        let mut columns = Columns {
            online: 1,
            deleted: 2,
            visited: HashSet::new(),
            installed: HashSet::new(),
        };
        assert_eq!(columns.walk(&mut file, 24, 0).unwrap(), 5);
        assert_eq!(columns.installed, HashSet::from([100]));
    }

    #[test]
    fn follows_relocated_storage_and_rejects_stale_path() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("my games");
        fs::create_dir_all(dir.join("files")).unwrap();
        fs::write(dir.join("client.realm"), b"invalid").unwrap();
        fs::write(
            temp.path().join("storage.ini"),
            "\u{feff}FullPath = \"my games\"\r\n",
        )
        .unwrap();
        assert_eq!(resolve_root(temp.path()).unwrap(), dir);
        let manual = Location {
            manual: Some(dir.clone()),
            exe: None,
        };
        assert_eq!(manual.resolve().unwrap(), dir);
        assert!(Index::default().load(&dir).is_err());
        fs::write(temp.path().join("storage.ini"), "FullPath = missing").unwrap();
        assert!(resolve_root(temp.path()).is_err());
    }
    #[test]
    #[ignore = "Reads the configured local lazer library, without changing it"]
    fn local_library() {
        let path = Location::default().resolve().unwrap();
        let cache = Index::default();
        let ids = cache.load(&path).unwrap();
        assert!(Arc::ptr_eq(&ids, &cache.load(&path).unwrap()));
        println!("{} unique installed sets", ids.len());
        assert!(!ids.contains(&0));
    }
}
