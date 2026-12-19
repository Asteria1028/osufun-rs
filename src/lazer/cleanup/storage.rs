use super::*;
use anyhow::bail;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{BufRead, BufReader, Read, Seek, Write},
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};
use tempfile::TempDir;
use windows_sys::Win32::{
    Foundation::{CloseHandle, ERROR_NO_MORE_FILES, GetLastError, INVALID_HANDLE_VALUE},
    Storage::FileSystem::{FILE_ATTRIBUTE_REPARSE_POINT, FILE_SHARE_DELETE, FILE_SHARE_READ},
    System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    },
};

pub(super) struct Backup {
    folder: TempDir,
    root: PathBuf,
    before: [u8; 32],
    after: [u8; 32],
}

fn digest(path: &Path) -> Result<[u8; 32]> {
    let mut sha = Sha256::new();
    let mut input = File::open(path)?;
    let mut buf = vec![0u8; 512 * 1024];
    loop {
        let count = input.read(&mut buf)?;
        if count == 0 {
            break;
        }
        sha.update(&buf[..count]);
    }
    Ok(sha.finalize().into())
}

fn database(root: &Path) -> Result<PathBuf> {
    let path = root.join("client.realm");
    let meta = fs::symlink_metadata(&path)?;
    ensure!(
        meta.is_file() && meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0,
        "不能替换链接或非普通文件"
    );
    crate::lazer::header(&mut File::open(&path)?)?;
    Ok(path)
}

fn require_closed() -> Result<()> {
    // A fresh process snapshot is checked both before preparing and just
    // before committing. Also lock the database against writers during commit.
    unsafe {
        let processes = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        ensure!(processes != INVALID_HANDLE_VALUE, "无法确认游戏已退出");
        let mut row: PROCESSENTRY32W = std::mem::zeroed();
        row.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut next = Process32FirstW(processes, &mut row);
        let mut running = false;
        while next != 0 {
            let len = row
                .szExeFile
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(row.szExeFile.len());
            if String::from_utf16_lossy(&row.szExeFile[..len]).eq_ignore_ascii_case("osu!.exe") {
                running = true;
                break;
            }
            next = Process32NextW(processes, &mut row);
        }
        let error = GetLastError();
        CloseHandle(processes);
        ensure!(
            !running,
            "请完全退出 osu! 后重试，扫描和筛选时可以保持游戏运行"
        );
        ensure!(error == ERROR_NO_MORE_FILES, "未能确认游戏进程状态");
    }
    Ok(())
}

fn worker(
    location: &Location,
    staging: &Path,
    request: serde_json::Value,
    cancel: Option<&AtomicBool>,
) -> Result<BufReader<File>> {
    let game = location
        .exe
        .as_deref()
        .and_then(crate::preferences::environment::rules_root)
        .context("请在设置中选择安装好的 osu!lazer 客户端")?;
    ensure!(
        game.join("Realm.dll").is_file() && game.join("realm-wrappers.dll").is_file(),
        "客户端缺少 Realm 组件"
    );
    let host = PathBuf::from(std::env::var_os("ProgramFiles").context("找不到 .NET 运行时")?)
        .join("dotnet/dotnet.exe");
    let tools = tempfile::tempdir()?;
    let dll = tools.path().join("LazerLibrary.dll");
    fs::write(
        &dll,
        include_bytes!(concat!(env!("OUT_DIR"), "/LazerLibrary.dll")),
    )?;
    fs::write(
        tools.path().join("LazerLibrary.runtimeconfig.json"),
        include_bytes!(concat!(env!("OUT_DIR"), "/LazerLibrary.runtimeconfig.json")),
    )?;
    let input = tools.path().join("input.json");
    let mut output = tempfile::tempfile()?;
    fs::write(&input, serde_json::to_vec(&request)?)?;
    let mut process = Command::new(host)
        .arg(dll)
        .arg(game)
        .current_dir(staging)
        .env("DOTNET_CLI_TELEMETRY_OPTOUT", "1")
        .creation_flags(0x08000000)
        .stdin(File::open(input)?)
        .stdout(output.try_clone()?)
        .stderr(Stdio::null())
        .spawn()
        .context("曲库管理需要 .NET 10 x64 运行时")?;
    let start = Instant::now();
    loop {
        if let Some(exit) = process.try_wait()? {
            ensure!(
                exit.success(),
                "无法处理曲库副本，请检查客户端版本、.NET 10 运行时和磁盘空间。原库未更改"
            );
            break;
        }
        if cancel.is_some_and(|v| v.load(Ordering::Relaxed)) {
            let _ = process.kill();
            let _ = process.wait();
            bail!("已取消曲库扫描");
        }
        if start.elapsed() > Duration::from_secs(180) {
            let _ = process.kill();
            let _ = process.wait();
            bail!("曲库处理超时，原库未更改");
        }
        thread::sleep(Duration::from_millis(40));
    }
    output.rewind()?;
    Ok(BufReader::new(output))
}

// Only one set's resource list is live at a time, even for large libraries.
#[derive(Deserialize)]
struct ScanRow {
    #[serde(flatten)]
    entry: Entry,
    files: Option<Vec<String>>,
}

fn read_scan(
    mut input: impl BufRead,
    mut consume: impl FnMut(ScanRow) -> Result<()>,
) -> Result<usize> {
    let mut line = Vec::new();
    loop {
        line.clear();
        ensure!(input.read_until(b'\n', &mut line)? > 0, "曲库扫描未完成");
        if line.first() == Some(&b'{') {
            consume(serde_json::from_slice(&line).context("无法解析谱面集")?)?;
        } else {
            let total = serde_json::from_slice(&line).context("无法验证曲库数量")?;
            ensure!(input.fill_buf()?.is_empty(), "曲库扫描数据异常");
            return Ok(total);
        }
    }
}

type Lengths = std::collections::HashMap<[u8; 32], u64>;
fn file_id(name: &str) -> Option<[u8; 32]> {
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

// Only read metadata for hashes from the snapshot. Never trust a map's
// resource filename as a path. A missing asset makes the set's size unknown.
fn resource_lengths(root: &Path, cancel: &AtomicBool) -> Lengths {
    // Win32 directory enumeration already supplies file sizes. Read each of
    // the 256 hash buckets once instead of opening every individual asset.
    let mut sizes = std::collections::HashMap::new();
    for bucket in 0..=255 {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let prefix = format!("{bucket:02x}");
        let path = root.join("files").join(&prefix[..1]).join(&prefix);
        let Ok(entries) = fs::read_dir(path) else {
            continue;
        };
        for item in entries.flatten() {
            let Ok(name) = item.file_name().into_string() else {
                continue;
            };
            if name.len() != 64 || !name.starts_with(&prefix) {
                continue;
            }
            if let Some(id) = file_id(&name)
                && let Ok(meta) = item.metadata()
                && meta.is_file()
                && meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0
            {
                sizes.insert(id, meta.len());
            }
        }
    }
    sizes
}

fn set_bytes(root: &Path, files: &[String], cache: Option<&Lengths>) -> Option<u64> {
    if files.is_empty() {
        return None;
    }
    let mut total = 0u64;
    for hash in files {
        let id = file_id(hash)?;
        if let Some(cache) = cache {
            total = total.checked_add(*cache.get(&id)?)?;
            continue;
        }
        let file = root
            .join("files")
            .join(&hash[..1])
            .join(&hash[..2])
            .join(hash);
        let meta = fs::symlink_metadata(file).ok()?;
        if !meta.is_file() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return None;
        }
        total = total.checked_add(meta.len())?;
    }
    Some(total)
}

pub fn scan(location: Location, measure: bool, cancel: &AtomicBool) -> Result<Snapshot> {
    ensure!(!cancel.load(Ordering::Relaxed), "已取消曲库扫描");
    let root = location.resolve()?.canonicalize()?;
    let db = database(&root)?;
    let scratch = tempfile::tempdir()?;
    let copy = scratch.path().join("snapshot.realm");
    fs::copy(&db, &copy).context("复制数据库失败，请检查临时目录可用空间")?;
    ensure!(!cancel.load(Ordering::Relaxed), "已取消曲库扫描");
    let stamp = digest(&copy)?;
    ensure!(stamp == digest(&db)?, "扫描时曲库发生变化，请重新扫描");
    let rows = worker(
        &location,
        scratch.path(),
        serde_json::json!({"ids":[],"measure":measure}),
        Some(cancel),
    )?;
    let sizes = measure.then(|| resource_lengths(&root, cancel));
    let mut entries = Vec::new();
    let total = read_scan(rows, |ScanRow { mut entry, files }| {
        ensure!(!cancel.load(Ordering::Relaxed), "已取消曲库扫描");
        if let Some(hashes) = files {
            entry.bytes = set_bytes(&root, &hashes, sizes.as_ref());
        }
        entry.search = format!(
            "{} {} {} {}",
            entry.sid, entry.title, entry.artist, entry.mapper
        )
        .to_lowercase();
        entries.push(entry);
        Ok(())
    })?;
    drop(sizes);
    let mut ids = HashSet::new();
    ensure!(
        total >= entries.len() && entries.iter().all(|e| ids.insert(&e.id)),
        "曲库数据不一致"
    );
    let mut snapshot = Snapshot {
        total,
        entries,
        measured: measure,
        root,
        digest: stamp,
    };
    snapshot
        .entries
        .sort_by(|a, b| a.stars.total_cmp(&b.stars).then(a.sid.cmp(&b.sid)));
    Ok(snapshot)
}

// Only swap a finished, verified sibling file. A crash, full disk, incompatible
// schema or changed selection before this point leaves client.realm untouched.
fn commit(
    location: &Location,
    root: &Path,
    expected: [u8; 32],
    replacement: &Path,
    hash: [u8; 32],
) -> Result<()> {
    ensure!(
        location.resolve()?.canonicalize()? == root,
        "曲库路径已变更，请重新扫描"
    );
    let db = database(root)?;
    let lock = root.join("client.realm.lock");
    let _lock = if lock.try_exists()? {
        Some(
            OpenOptions::new()
                .read(true)
                .share_mode(0)
                .open(lock)
                .context("曲库正在使用，请完全退出游戏")?,
        )
    } else {
        None
    };
    let _guard = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE)
        .open(&db)
        .context("曲库正在使用，请完全退出游戏")?;
    let mut input = OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE)
        .open(replacement)?;
    crate::lazer::header(&mut input)?;
    input.flush()?;
    input.sync_all()?;
    ensure!(
        digest(replacement)? == hash && digest(&db)? == expected,
        "曲库已改变，操作已取消，请重新扫描"
    );
    require_closed()?;
    fs::rename(replacement, db).context("无法安全替换曲库，请检查占用和文件权限")
}

pub fn apply(location: Location, plan: Plan) -> Result<Undo> {
    plan.validate()?;
    require_closed()?;
    let root = location.resolve()?.canonicalize()?;
    ensure!(plan.scan.root == root, "曲库位置已变更，请重新扫描");
    let db = database(&root)?;
    let folder = tempfile::Builder::new()
        .prefix(".osufun-undo-")
        .tempdir_in(&root)?;
    let before = folder.path().join("before.realm");
    let work = folder.path().join("snapshot.realm");
    fs::copy(&db, &before).context("备份失败，请检查曲库磁盘空间")?;
    ensure!(
        digest(&before)? == plan.scan.digest,
        "曲库已更新，请重新扫描并核对选择"
    );
    fs::copy(&before, &work).context("创建工作副本失败，原库未更改")?;
    let ids: Vec<_> = plan
        .selected
        .iter()
        .map(|&i| &plan.scan.entries[i].id)
        .collect();
    if plan.filter.size != 0 {
        let rows = worker(
            &location,
            folder.path(),
            serde_json::json!({"ids":ids,"measure":true}),
            None,
        )?;
        let mut expected = plan.selected.iter().map(|&i| &plan.scan.entries[i]);
        let total = read_scan(rows, |row| {
            let entry = expected.next().context("选中的谱面集已改变")?;
            ensure!(
                row.entry.id == entry.id
                    && entry.bytes.is_some()
                    && row
                        .files
                        .as_deref()
                        .and_then(|files| set_bytes(&root, files, None))
                        == entry.bytes,
                "谱面文件已改变，请重新扫描后再确认"
            );
            Ok(())
        })?;
        ensure!(
            expected.next().is_none() && total == ids.len(),
            "选中的谱面集已改变，请重新扫描"
        );
    }
    let count: usize = serde_json::from_reader(worker(
        &location,
        folder.path(),
        serde_json::json!({
            "ids":ids,"keep_scores":plan.filter.keep_scores,"keep_collections":plan.filter.keep_collections
        }),
        None,
    )?)?;
    ensure!(count == ids.len(), "实际变更数和确认数量不符，原库未更改");
    let after = digest(&work)?;
    ensure!(after != plan.scan.digest, "未检测到预期的曲库变更");
    commit(&location, &root, plan.scan.digest, &work, after)?;
    Ok(Undo {
        count,
        backup: Backup {
            folder,
            root,
            before: plan.scan.digest,
            after,
        },
    })
}

pub fn undo(location: Location, operation: &Undo) -> Result<()> {
    require_closed()?;
    let b = &operation.backup;
    commit(
        &location,
        &b.root,
        b.after,
        &b.folder.path().join("before.realm"),
        b.before,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_rejects_truncated_or_trailing_responses() {
        assert_eq!(read_scan(&b"0\n"[..], |_| Ok(())).unwrap(), 0);
        for bytes in [&b""[..], b"0\n1\n", b"{\"id\":42", b"{}\n"] {
            assert!(read_scan(bytes, |_| Ok(())).is_err());
        }
    }
    #[test]
    fn size_uses_only_verified_resource_paths() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let hash = "a".repeat(64);
        let dir = temp.path().join("files/a/aa");
        fs::create_dir_all(&dir)?;
        fs::write(dir.join(&hash), b"test")?;
        let bytes = |files: &[String]| set_bytes(temp.path(), files, None);
        assert_eq!(bytes(std::slice::from_ref(&hash)), Some(4));
        assert_eq!(
            set_bytes(
                temp.path(),
                &[hash],
                Some(&resource_lengths(temp.path(), &AtomicBool::new(false)))
            ),
            Some(4)
        );
        assert_eq!(bytes(&["../client.realm".into()]), None);
        assert_eq!(bytes(&["b".repeat(64)]), None);
        assert_eq!(bytes(&["!".repeat(64)]), None);
        assert_eq!(bytes(&[]), None);
        Ok(())
    }

    #[test]
    #[ignore = "Read the configured library and check media and resource size metadata; never apply changes"]
    fn library_filter_metadata() -> Result<()> {
        let lib = crate::download::Library::load()?;
        let location = Location {
            manual: lib.data_dir,
            exe: lib.lazer,
        };
        let db = location.resolve()?.join("client.realm");
        let start = Instant::now();
        let state = scan(location, true, &AtomicBool::new(false))?;
        let known = state
            .entries
            .iter()
            .filter(|e| e.bytes.is_some_and(|n| n > 0))
            .count();
        println!(
            "eligible {} size known {} video {} storyboard {} mania keys {} in {:.2}s",
            state.entries.len(),
            known,
            state.entries.iter().filter(|e| e.video).count(),
            state.entries.iter().filter(|e| e.storyboard).count(),
            state.entries.iter().filter(|e| e.keys > 0).count(),
            start.elapsed().as_secs_f32()
        );
        assert!(known > 0 && state.entries.iter().all(|e| e.lowest <= e.stars));
        assert_eq!(state.digest, digest(&db)?);
        Ok(())
    }

    #[test]
    #[ignore = "Run the full cleanup and undo against an isolated copy of the local library"]
    fn isolated_lazer_cleanup() -> Result<()> {
        let lib = crate::download::Library::load()?;
        let source = Location {
            manual: lib.data_dir,
            exe: lib.lazer.clone(),
        }
        .resolve()?
        .canonicalize()?;
        let temp = tempfile::tempdir()?;
        let location = Location {
            manual: Some(temp.path().to_owned()),
            exe: lib.lazer,
        };
        let db = temp.path().join("client.realm");
        fs::create_dir(temp.path().join("files"))?;
        fs::copy(source.join("client.realm"), &db)?;
        assert_ne!(source, location.resolve()?.canonicalize()?);
        let lock = temp.path().join("client.realm.lock");
        File::create(&lock)?;
        let old = digest(&db)?;
        let scan1 = Arc::new(scan(location.clone(), false, &AtomicBool::new(false))?);
        let favorites = lib.favorites.iter().map(|m| m.sid).collect();
        let filter = Filter {
            history: 1,
            ..Default::default()
        };
        let (rows, skipped) =
            filter.candidates(&scan1, &favorites, chrono::Utc::now().timestamp())?;
        println!(
            "copy: {} sets, {} eligible for filtering, {} matched, {} protected",
            scan1.total,
            scan1.entries.len(),
            rows.len(),
            skipped
        );
        assert!(rows.len() >= 3);
        let selected: HashSet<_> = rows.iter().copied().take(3).collect();
        let ids: HashSet<_> = selected
            .iter()
            .map(|&i| scan1.entries[i].id.clone())
            .collect();
        let selection = || Plan {
            scan: scan1.clone(),
            filter: filter.clone(),
            selected: selected.clone(),
            favorites: favorites.clone(),
        };
        let undo1 = apply(location.clone(), selection())?;
        let scan2 = scan(location.clone(), false, &AtomicBool::new(false))?;
        assert_eq!(scan2.total + ids.len(), scan1.total);
        assert!(scan2.entries.iter().all(|e| !ids.contains(&e.id)));
        assert_eq!(scan2.entries.len() + ids.len(), scan1.entries.len());
        assert!(apply(location.clone(), selection()).is_err());
        let busy = OpenOptions::new().read(true).share_mode(0).open(&lock)?;
        assert!(undo(location.clone(), &undo1).is_err());
        drop(busy);
        assert_eq!(digest(&db)?, scan2.digest);
        undo(location.clone(), &undo1)?;
        assert_eq!(old, digest(&db)?);
        println!("isolated removal, stale-scan refusal, locked-db refusal, byte-exact undo passed");

        // Build file-size fixtures under the isolated root, never the real store.
        let copy = tempfile::tempdir()?;
        fs::copy(&db, copy.path().join("snapshot.realm"))?;
        let output = worker(
            &location,
            copy.path(),
            serde_json::json!({"ids":ids,"measure":true}),
            None,
        )?;
        let mut changed = None;
        let count = read_scan(output, |row| {
            let files = row.files.context("missing resource list")?;
            for (i, name) in files.iter().enumerate() {
                ensure!(file_id(name).is_some(), "invalid resource id");
                let dir = temp.path().join("files").join(&name[..1]).join(&name[..2]);
                fs::create_dir_all(&dir)?;
                let path = dir.join(name);
                if !path.exists() {
                    File::create(&path)?;
                }
                if i == 0 {
                    File::options()
                        .write(true)
                        .open(&path)?
                        .set_len(6 * 1024 * 1024)?;
                    changed = Some(path);
                }
            }
            Ok(())
        })?;
        assert_eq!(count, ids.len());
        let measured = Arc::new(scan(location.clone(), true, &AtomicBool::new(false))?);
        let checked = || Plan {
            scan: measured.clone(),
            filter: Filter {
                size: 1,
                ..filter.clone()
            },
            selected: measured
                .entries
                .iter()
                .enumerate()
                .filter_map(|(i, e)| ids.contains(&e.id).then_some(i))
                .collect(),
            favorites: favorites.clone(),
        };
        assert_eq!(checked().selected.len(), ids.len());
        checked().validate()?;
        let path = changed.unwrap();
        let resize = |n| File::options().write(true).open(&path)?.set_len(n);
        resize(6 * 1024 * 1024 + 1)?;
        assert!(apply(location.clone(), checked()).is_err());
        assert_eq!(old, digest(&db)?);
        resize(6 * 1024 * 1024)?;
        let undo2 = apply(location.clone(), checked())?;
        undo(location, &undo2)?;
        assert_eq!(old, digest(&db)?);
        println!("measured selection, changed resource refusal and undo passed");
        Ok(())
    }
}
