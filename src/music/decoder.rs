//! 本机播放、续播、试听和预览共用同一条解码路径。
use anyhow::Result;
use rodio::{Decoder, Source};
use std::{
    fs::File,
    io::{self, BufRead, BufReader, Cursor, Read, Seek, SeekFrom},
};

pub(crate) fn file(file: File) -> Result<impl Source<Item = f32>> {
    let len = file.metadata()?.len();
    decode(BufReader::new(file), len, None)
}

pub(crate) fn bytes(
    data: impl AsRef<[u8]> + Send + Sync + 'static,
    hint: Option<&'static str>,
) -> Result<impl Source<Item = f32>> {
    let len = data.as_ref().len() as u64;
    decode(Cursor::new(data), len, hint)
}

// Symphonia 0.5 读取空 ID3v2 标签时仍会尝试读取第一帧，导致 out of bounds。
// 只跳过无标志且长度为零的标签头。向解码器暴露相对偏移，保证跳转和回放
// 也从音频起点计算，不复制整首歌或修改原文件。
struct Payload<R> {
    reader: R,
    start: u64,
    len: u64,
}

impl<R: Read> Read for Payload<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.reader.read(buf)
    }
}

impl<R: Seek> Seek for Payload<R> {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        if self.start == 0 {
            return self.reader.seek(pos);
        }
        let relative = match pos {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::End(n) => self.len.checked_add_signed(n),
            SeekFrom::Current(n) => self
                .reader
                .stream_position()?
                .checked_sub(self.start)
                .and_then(|p| p.checked_add_signed(n)),
        };
        let absolute = relative
            .and_then(|p| p.checked_add(self.start))
            .ok_or(io::ErrorKind::InvalidInput)?;
        self.reader.seek(SeekFrom::Start(absolute))?;
        Ok(absolute - self.start)
    }
}

fn decode<R: BufRead + Seek + Send + Sync + 'static>(
    mut reader: R,
    len: u64,
    hint: Option<&'static str>,
) -> Result<Decoder<Payload<R>>> {
    let start = skip_empty_id3(&mut reader)?;
    let len = len
        .checked_sub(start)
        .ok_or_else(|| io::Error::from(io::ErrorKind::UnexpectedEof))?;
    let mut builder = Decoder::builder()
        .with_data(Payload { reader, start, len })
        .with_byte_len(len);
    if let Some(ext) = hint {
        builder = builder.with_hint(ext);
    }
    Ok(builder.build()?)
}

fn skip_empty_id3(reader: &mut impl BufRead) -> io::Result<u64> {
    let mut start = 0;
    while matches!(
        reader.fill_buf()?,
        [b'I', b'D', b'3', 2..=4, 0, 0, 0, 0, 0, 0, ..]
    ) {
        reader.consume(10);
        start += 10;
    }
    Ok(start)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    const EMPTY_TAG: &[u8] = b"ID3\x03\0\0\0\0\0\0";

    #[test]
    fn only_complete_empty_tags_are_skipped() {
        for data in [
            b"ID3\x03\0\0\0\0\0\x01".as_slice(),
            b"ID3\x04\0\x10\0\0\0\0",
            b"ID3\x03\0\0\0",
            b"ID3\x05\0\0\0\0\0\0",
            b"OggS",
        ] {
            let mut reader = Cursor::new(data);
            assert_eq!(skip_empty_id3(&mut reader).unwrap(), 0);
            assert_eq!(reader.position(), 0);
        }
        let mut tags = Cursor::new(EMPTY_TAG.repeat(2));
        assert_eq!(skip_empty_id3(&mut tags).unwrap(), 20);
        assert!(bytes(EMPTY_TAG, None).is_err());
    }

    #[test]
    fn tagged_audio_keeps_duration_and_relative_seeks_on_disk_and_in_memory() -> Result<()> {
        // 两秒 8 kHz 单声道静音。空标签后用 WAV，避免测试依赖外部歌曲。
        let mut data = EMPTY_TAG.to_vec();
        data.extend_from_slice(b"RIFF");
        data.extend_from_slice(&32036u32.to_le_bytes());
        data.extend_from_slice(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
        data.extend_from_slice(&8000u32.to_le_bytes());
        data.extend_from_slice(&16000u32.to_le_bytes());
        data.extend_from_slice(b"\x02\0\x10\0data");
        data.extend_from_slice(&32000u32.to_le_bytes());
        data.resize(data.len() + 32000, 0);
        fn check(mut audio: impl Source<Item = f32>) {
            assert_eq!(audio.total_duration(), Some(Duration::from_secs(2)));
            audio.try_seek(Duration::from_secs(1)).unwrap();
            assert_eq!(audio.next(), Some(0.));
            audio.try_seek(Duration::ZERO).unwrap();
            assert_eq!(audio.count(), 16000);
        }
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("audio");
        std::fs::write(&path, &data)?;
        check(file(File::open(&path)?)?);
        assert_eq!(std::fs::read(path)?, data);
        check(bytes(data, None)?);
        Ok(())
    }
}
