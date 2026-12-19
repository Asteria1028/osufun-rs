//! Realm on Linux coordinates clients with an advisory lock on the sidecar.
//! Hold it across the final hash checks and the same-filesystem rename.
use super::*;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};

pub(super) fn require_closed() -> Result<()> {
    for process in fs::read_dir("/proc").context("无法确认游戏已退出")? {
        let process = process?;
        if !process
            .file_name()
            .as_encoded_bytes()
            .iter()
            .all(u8::is_ascii_digit)
        {
            continue;
        }
        let Ok(name) = fs::read_to_string(process.path().join("comm")) else {
            continue;
        };
        ensure!(
            !matches!(
                name.trim(),
                "osu!" | "osu.Desktop" | "osu.AppImage" | "osu-lazer" | "osulazer"
            ),
            "请完全退出 osu! 后重试，扫描和筛选时可以保持游戏运行"
        );
    }
    Ok(())
}

pub(super) fn lock_database(path: &Path) -> Result<Option<File>> {
    // WSL's Windows drives don't coordinate these locks with native Windows clients.
    if let Ok(kernel) = fs::read_to_string("/proc/sys/kernel/osrelease")
        && kernel.to_ascii_lowercase().contains("microsoft")
        && path.starts_with("/mnt")
    {
        anyhow::bail!("WSL 无法验证 Windows 曲库的文件锁，请使用 Windows 版清理该曲库");
    }
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    ensure!(
        file.metadata()?.is_file() && file.metadata()?.nlink() == 1,
        "无效的曲库锁文件"
    );
    file.try_lock()
        .context("曲库正在使用或文件系统不支持锁定，请完全退出游戏")?;
    Ok(Some(file))
}

pub(super) fn guard_file(path: &Path, write: bool) -> Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .write(write)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let meta = file.metadata()?;
    ensure!(
        meta.is_file() && meta.nlink() == 1,
        "不能替换链接或非普通文件"
    );
    file.try_lock().context("无法独占曲库文件，操作已取消")?;
    Ok(file)
}
