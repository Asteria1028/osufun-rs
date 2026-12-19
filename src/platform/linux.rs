//! Linux desktop services and the two supported lazer installation layouts.
#[cfg(target_os = "linux")]
mod tray;
#[cfg(target_os = "linux")]
pub use tray::to_tray;

use anyhow::{Context, Result, ensure};
use std::{
    env, fs,
    io::Write,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
};

pub const CLIENT_PICKER: &str = "选择 osu.AppImage、解包的 osu! 或 Flatpak 启动器";
pub const CLIENT_HINT: &str = "请选择可执行的 osu.AppImage 或 osu!，也可自动查找 Flatpak";
pub const DOTNET: &str = "dotnet";
pub const CORECLR: &str = "libcoreclr.so";
pub const CLIENT_NAME: &str = "osu!";
const FLATPAK: &str = "sh.ppy.osu";

fn executable(path: &Path) -> bool {
    path.is_absolute()
        && fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}
fn flatpak(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|n| n == FLATPAK || n == "sh.ppy.osu.desktop")
}
fn appimage(path: &Path) -> bool {
    path.file_name().and_then(|s| s.to_str()).is_some_and(|s| {
        let s = s.to_ascii_lowercase();
        ["osu.", "osu!", "osu-", "osu_", "osulazer", "osu "]
            .iter()
            .any(|prefix| s.starts_with(prefix))
            && s.ends_with(".appimage")
    })
}
pub fn valid_client(path: &Path) -> bool {
    if flatpak(path) {
        return path.is_absolute() && path.is_file() && find_program("flatpak").is_some();
    }
    let name = path.file_name().and_then(|s| s.to_str());
    (matches!(
        name,
        Some(CLIENT_NAME | "osu" | "osu-lazer" | "osu.Desktop" | "osulazer")
    ) || appimage(path))
        && executable(path)
}

fn find_program(name: &str) -> Option<PathBuf> {
    env::split_paths(&env::var_os("PATH")?)
        .map(|d| d.join(name))
        .find(|p| executable(p))
}

pub fn default_client() -> Option<PathBuf> {
    let home = dirs::home_dir()?;
    let data = dirs::data_local_dir()?;
    let mut candidates = vec![
        data.join("osulazer/current/osu!"),
        data.join("osulazer/osu.AppImage"),
    ];
    for folder in [
        home.join("Applications"),
        home.join(".local/bin"),
        home.clone(),
        PathBuf::from("/opt/osu"),
    ] {
        candidates.extend([folder.join("osu.AppImage"), folder.join(CLIENT_NAME)]);
        // Velopack may leave a versioned AppImage beside the launcher.
        if let Ok(entries) = fs::read_dir(&folder) {
            let mut archives: Vec<_> = entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| appimage(p))
                .collect();
            archives.sort();
            candidates.extend(archives.into_iter().rev());
        }
    }
    for name in [CLIENT_NAME, "osu.AppImage", "osu-lazer", "osulazer"] {
        candidates.extend(find_program(name));
    }
    candidates
        .into_iter()
        .find(|p| valid_client(p))
        .or_else(flatpak_client)
}

pub fn flatpak_client() -> Option<PathBuf> {
    let data = dirs::data_local_dir()?;
    let mut candidates = Vec::new();
    for base in [data.join("flatpak"), PathBuf::from("/var/lib/flatpak")] {
        candidates.extend([
            base.join("exports/bin/sh.ppy.osu"),
            base.join("exports/share/applications/sh.ppy.osu.desktop"),
        ]);
    }
    candidates.into_iter().find(|p| valid_client(p))
}

pub(super) fn storage_paths(exe: Option<&Path>) -> Vec<PathBuf> {
    let mut paths: Vec<_> = dirs::data_local_dir()
        .map(|d| d.join("osu"))
        .into_iter()
        .collect();
    if let Some(home) = dirs::home_dir() {
        let sandbox = home.join(".var/app/sh.ppy.osu/data/osu");
        // A configured client must never silently use the other installation's database.
        if exe.is_some_and(flatpak) {
            return vec![sandbox];
        }
        if exe.is_none() {
            paths.push(sandbox);
        }
    }
    paths
}

pub(super) fn import_command(exe: &Path, paths: &[PathBuf]) -> Command {
    if flatpak(exe) {
        let mut cmd = Command::new("flatpak");
        cmd.args(["run", "--file-forwarding", FLATPAK, "@@"])
            .args(paths)
            .arg("@@");
        cmd
    } else {
        let mut cmd = Command::new(exe);
        cmd.args(paths);
        cmd
    }
}

pub fn dotnet_root() -> Option<PathBuf> {
    let mut roots = Vec::new();
    roots.extend(env::var_os("DOTNET_ROOT").map(PathBuf::from));
    roots.extend(
        find_program(DOTNET).and_then(|p| p.canonicalize().ok()?.parent().map(Path::to_owned)),
    );
    roots.extend(dirs::home_dir().map(|d| d.join(".dotnet")));
    roots.extend([
        PathBuf::from("/usr/lib/dotnet"),
        PathBuf::from("/usr/share/dotnet"),
    ]);
    roots.into_iter().find(|p| executable(&p.join(DOTNET)))
}

const SIGNATURE: &str = "X-osuFun-Managed=true";
fn autostart() -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("autostart/osufun.desktop"))
}
fn desktop_entry(exe: &Path) -> Result<String> {
    let exe = exe.to_str().context("启动路径不是 UTF-8")?;
    ensure!(!exe.contains(['\n', '\r']), "无效的启动路径");
    let mut quoted = String::new();
    for ch in exe.chars() {
        if matches!(ch, '\\' | '"' | '$' | '`') {
            quoted.push('\\')
        }
        if ch == '%' {
            quoted.push('%')
        }
        quoted.push(ch);
    }
    let quoted = quoted.replace('\\', r"\\");
    Ok(format!(
        "[Desktop Entry]\nType=Application\nName=osu!fun\nExec=\"{quoted}\"\nTerminal=false\n{SIGNATURE}\n"
    ))
}
pub fn login_enabled() -> bool {
    autostart()
        .and_then(|p| fs::read_to_string(p).ok())
        .is_some_and(|s| s.lines().any(|l| l == SIGNATURE))
}
pub fn set_login(on: bool) -> Result<()> {
    let file = autostart().context("无法确定登录启动目录")?;
    ensure!(
        !file.try_exists()? || login_enabled(),
        "已有同名启动项，请先检查系统设置"
    );
    if on {
        let dir = file.parent().unwrap();
        fs::create_dir_all(dir)?;
        let exe = env::var_os("APPIMAGE")
            .map(PathBuf::from)
            .filter(|p| executable(p))
            .unwrap_or(env::current_exe()?);
        let mut temp = tempfile::NamedTempFile::new_in(dir)?;
        temp.write_all(desktop_entry(&exe)?.as_bytes())?;
        temp.persist(file)?;
    } else if file.try_exists()? {
        fs::remove_file(file)?;
    }
    Ok(())
}

mod appimage;
mod rules;
#[cfg(test)]
mod tests;
pub use rules::{release_rules, rules_root};
