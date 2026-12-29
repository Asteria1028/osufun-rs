//! 实时回放与离线导出复用立体声解码和定位路径。音乐缺失或短于回放时，
//! 调用方仍可按谱面时钟播放打击音；取消则立即终止这次准备。
use super::{AudioData, stretch::Pcm};
use crate::preview::sounds::{HZ, stereo};
use anyhow::{Result, ensure};
use rodio::Source;
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

pub(in crate::preview) fn music(
    data: &AudioData,
    ms: f64,
    cancel: &AtomicBool,
) -> Result<Option<Pcm>> {
    from_source(
        || crate::music::decoder::bytes(data.clone(), None),
        ms,
        cancel,
    )
}

fn from_source<S>(open: impl Fn() -> Result<S>, ms: f64, cancel: &AtomicBool) -> Result<Option<Pcm>>
where
    S: Source<Item = f32> + Send + 'static,
{
    let check = || {
        ensure!(!cancel.load(Ordering::Relaxed), "已取消音轨定位");
        Ok::<_, anyhow::Error>(())
    };
    check()?;
    let start = Duration::try_from_secs_f64(ms / 1000.)?;
    let Ok(mut source) = open() else {
        return Ok(None);
    };
    if !(8_000..=192_000).contains(&source.sample_rate().get())
        || !(1..=8).contains(&source.channels().get())
        || source.total_duration().is_some_and(|end| end <= start)
    {
        return Ok(None);
    }
    let fallback = !start.is_zero() && source.try_seek(start).is_err();
    if fallback {
        // 失败的 seek 可能已改变内部游标。从新解码器开始，保持跨包重采样相位。
        check()?;
        source = open()?;
    }
    let mut samples = stereo(source).peekable();
    if fallback {
        let mut remaining = ((ms * f64::from(HZ) / 1000.).round() as usize).saturating_mul(2);
        while remaining > 0 {
            check()?;
            let n = remaining.min(4096 * 2);
            if samples.nth(n - 1).is_none() {
                return Ok(None);
            }
            remaining -= n;
        }
    }
    check()?;
    Ok(samples.peek().is_some().then(|| Box::new(samples) as Pcm))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        cell::Cell,
        sync::{Arc, atomic::AtomicUsize},
    };

    // 模拟只允许向前读的 48 kHz 双声道解码器，右声道保留一个短脉冲。
    struct Sequential {
        index: usize,
        cancel: Arc<AtomicBool>,
        stop_at: usize,
        consumed: Arc<AtomicUsize>,
    }
    impl Sequential {
        fn new(cancel: &Arc<AtomicBool>) -> Self {
            Self {
                index: 0,
                cancel: cancel.clone(),
                stop_at: usize::MAX,
                consumed: Arc::default(),
            }
        }
    }
    impl Iterator for Sequential {
        type Item = f32;
        fn next(&mut self) -> Option<f32> {
            if self.index >= 48000 * 2 * 3 {
                return None;
            }
            if self.index == self.stop_at {
                self.cancel.store(true, Ordering::Relaxed);
            }
            let i = self.index;
            self.index += 1;
            self.consumed.store(self.index, Ordering::Relaxed);
            Some(if (60000..60300).contains(&(i / 2)) && i % 2 == 1 {
                0.5
            } else {
                0.
            })
        }
    }
    impl Source for Sequential {
        fn current_span_len(&self) -> Option<usize> {
            Some(2304)
        }
        fn channels(&self) -> rodio::ChannelCount {
            crate::preview::sounds::CHANNELS
        }
        fn sample_rate(&self) -> rodio::SampleRate {
            rodio::SampleRate::new(48_000).unwrap()
        }
        fn total_duration(&self) -> Option<Duration> {
            None
        }
    }

    #[test]
    fn unsupported_seek_starts_on_the_same_pcm_frame_as_playing_through() -> Result<()> {
        let cancel = Arc::new(AtomicBool::new(false));
        let starts = Cell::new(0);
        let ms = 1234.75;
        let open = || {
            starts.set(starts.get() + 1);
            Ok(Sequential::new(&cancel))
        };
        let pcm = from_source(open, ms, &cancel)?.unwrap();
        assert_eq!(starts.get(), 2);
        let start = (ms * f64::from(HZ) / 1000.).round() as usize;
        let expected = stereo(Sequential::new(&cancel)).skip(start * 2);
        let result = pcm.take(2600).collect::<Vec<_>>();
        assert_eq!(result, expected.take(2600).collect::<Vec<_>>());
        assert!(result.as_chunks::<2>().0.iter().all(|s| s[0] == 0.));
        let pulse = result
            .as_chunks::<2>()
            .0
            .iter()
            .position(|s| s[1] > 0.1)
            .unwrap();
        assert!((start + pulse).abs_diff(HZ as usize * 5 / 4) <= 1);
        assert!(from_source(open, 3500., &cancel)?.is_none());
        Ok(())
    }

    #[test]
    fn newer_seek_interrupts_the_stream_without_finishing_the_old_request() {
        let cancel = Arc::new(AtomicBool::new(false));
        let count = Arc::new(AtomicUsize::new(0));
        let opens = Cell::new(0);
        let open = || {
            opens.set(opens.get() + 1);
            Ok(Sequential {
                stop_at: 12000,
                consumed: count.clone(),
                ..Sequential::new(&cancel)
            })
        };
        assert!(from_source(open, 2800., &cancel).is_err());
        assert!(count.load(Ordering::Relaxed) < 22000);
        assert_eq!(opens.get(), 2);
        assert!(from_source(open, 100., &cancel).is_err());
        assert_eq!(opens.get(), 2);
    }
}
