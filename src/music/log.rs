use super::Stage;
use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::Path,
};

const LIMIT: u64 = 1024 * 1024;

// 只记录本地播放错误，不写入曲名、歌词请求或网络试听地址。
pub(super) fn record(dir: &Path, sid: u32, stage: Stage, message: &str) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    let path = dir.join("playback.log");
    if fs::metadata(&path).is_ok_and(|meta| meta.len() >= LIMIT) {
        fs::rename(&path, dir.join("playback.previous.log"))?;
    }
    let message: String = message
        .chars()
        .take(512)
        .filter(|c| !c.is_control())
        .collect();
    let now = chrono::Local::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, false);
    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    writeln!(file, "{now} sid={sid} stage={stage:?} {message}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failures_append_one_line_and_rotate_to_a_single_backup() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = temp.path().join("logs");
        let path = dir.join("playback.log");
        record(&dir, 23, Stage::Decode, "out of bounds\r\n")?;
        record(&dir, 45, Stage::Output, "设备无响应")?;
        let log = fs::read_to_string(&path)?;
        assert_eq!(log.lines().count(), 2);
        assert!(log.contains("sid=23 stage=Decode out of bounds"));
        assert!(log.contains("sid=45 stage=Output 设备无响应"));
        for _ in 0..2 {
            OpenOptions::new().write(true).open(&path)?.set_len(LIMIT)?;
            record(&dir, 67, Stage::Lookup, "曲库不可用")?;
            assert_eq!(
                fs::metadata(dir.join("playback.previous.log"))?.len(),
                LIMIT
            );
            assert_eq!(fs::read_to_string(&path)?.lines().count(), 1);
        }
        Ok(())
    }
}
