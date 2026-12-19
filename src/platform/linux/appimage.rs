use std::{
    fs,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
use tempfile::TempDir;

pub fn rules_dir(temp: &TempDir) -> PathBuf {
    temp.path().join("image/usr/bin")
}

fn squash_offset(mut file: fs::File) -> Option<u64> {
    let mut elf = [0; 64];
    file.read_exact(&mut elf).ok()?;
    if &elf[..6] != b"\x7fELF\x02\x01" || &elf[8..11] != b"AI\x02" {
        return None;
    }
    let table = u64::from_le_bytes(elf[40..48].try_into().ok()?);
    let stride = u16::from_le_bytes([elf[58], elf[59]]);
    let count = u16::from_le_bytes([elf[60], elf[61]]);
    let offset = table.checked_add(u64::from(stride) * u64::from(count))?;
    file.seek(SeekFrom::Start(offset)).ok()?;
    let mut magic = [0; 4];
    file.read_exact(&mut magic).ok()?;
    (magic == *b"hsqs").then_some(offset)
}

pub fn unpack(path: &Path) -> Option<(PathBuf, TempDir)> {
    let offset = squash_offset(fs::File::open(path).ok()?)?;
    let temp = tempfile::Builder::new()
        .prefix("osufun-rules-")
        .tempdir()
        .ok()?;
    let status = Command::new("unsquashfs")
        .args([
            "-no-progress",
            "-quiet",
            "-no-xattrs",
            "-processors",
            "2",
            "-o",
        ])
        .arg(offset.to_string())
        .arg("-d")
        // Older unsquashfs versions require a destination that doesn't exist.
        .arg(temp.path().join("image"))
        .arg(path)
        .args(["usr/bin/*.dll", "usr/bin/librealm-wrappers.so"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .ok()?;
    let root = rules_dir(&temp);
    (status.success() && root.join("osu.Game.dll").is_file()).then_some((root, temp))
}
