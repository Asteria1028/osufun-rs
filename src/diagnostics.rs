//! 计算日志只记录任务种类、实际路径和错误类别。不写账号、曲名、文件路径或成绩。
//! 调用方均为加载线程，日志目录不可写不会中断计算。

use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
};

const LIMIT: u64 = 1024 * 1024;
static DIRECTORY: OnceLock<PathBuf> = OnceLock::new();
static LOCK: Mutex<()> = Mutex::new(());

pub fn init() {
    DIRECTORY.get_or_init(|| crate::download::cache_dir().with_file_name("logs"));
}

pub fn calculation(feature: &'static str, engine: &str, reason: Option<&'static str>) {
    if let Some(dir) = DIRECTORY.get() {
        let _ = record(dir, feature, engine, reason);
    }
}

/// 错误上下文可能携带本机路径。仅允许固定的错误描述进入日志。
#[cfg(lazer_calculator)]
pub fn category(error: &anyhow::Error) -> &'static str {
    error
        .downcast_ref::<&'static str>()
        .copied()
        .unwrap_or("计算组件不可用或返回数据无效")
}

fn record(dir: &Path, feature: &str, engine: &str, reason: Option<&str>) -> io::Result<()> {
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    fs::create_dir_all(dir)?;
    let path = dir.join("calculations.log");
    if fs::metadata(&path).is_ok_and(|m| m.len() >= LIMIT) {
        fs::rename(&path, dir.join("calculations.previous.log"))?;
    }
    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    let timestamp = chrono::Local::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, false);
    let line = format!(
        "task={feature} engine={engine} reason={}",
        reason.unwrap_or("-")
    );
    let line: String = line.chars().filter(|c| !c.is_control()).take(320).collect();
    writeln!(file, "{timestamp} {line}")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn calculation_entries_are_bounded_and_rotate() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let log = dir.path().join("calculations.log");
        record(dir.path(), "replay", "osu!lazer 2026.1", None)?;
        record(dir.path(), "replay", "Rust", Some("missing\r\nclient"))?;
        let saved = fs::read_to_string(&log)?;
        assert_eq!(saved.lines().count(), 2);
        assert!(saved.contains("engine=osu!lazer 2026.1"));
        assert!(saved.contains("engine=Rust reason=missingclient"));
        for _ in 0..2 {
            OpenOptions::new().write(true).open(&log)?.set_len(LIMIT)?;
            record(dir.path(), "stars", "Rust", None)?;
            assert_eq!(
                fs::metadata(dir.path().join("calculations.previous.log"))?.len(),
                LIMIT
            );
            assert_eq!(fs::read_to_string(&log)?.lines().count(), 1);
        }
        Ok(())
    }

    #[cfg(lazer_calculator)]
    #[test]
    fn dynamic_error_text_is_never_logged() {
        let private = anyhow::anyhow!("打开 {} 失败", "private.osu");
        assert!(!category(&private).contains("private.osu"));
    }
}
