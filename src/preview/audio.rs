//! 预览音频的设备和解码器始终留在同一条工作线程。
//! UI 只提交目标状态、读取音源位置，不等待驱动、解码器或音频回调。

pub(super) mod original;
mod pcm;
use crate::music::stretch;
pub(super) use pcm::music;

use super::{
    AudioData,
    sounds::{Mix, Sounds},
};
use anyhow::Result;
use async_channel::{Receiver, Sender};
use rodio::{DeviceSinkBuilder, MixerDeviceSink, Player as AudioPlayer, Source};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};

// 谱面长度在解析时已限制在一天之内，这两个值不会与实际毫秒数重叠。
const STARTING: u64 = u64::MAX;
const FINISHED: u64 = u64::MAX - 1;

pub(super) enum Position {
    Preparing,
    Playing(f32),
    Silent,
}

struct Seek {
    ms: f32,
    position: AtomicU64,
    cancelled: AtomicBool,
}

impl Seek {
    fn new(ms: f32) -> Arc<Self> {
        Arc::new(Self {
            ms,
            position: AtomicU64::new(STARTING),
            cancelled: AtomicBool::new(false),
        })
    }
}

#[derive(Clone)]
struct Target {
    seek: Arc<Seek>,
    playing: bool,
    muted: bool,
    speed: f32,
}

pub(super) struct Tracks {
    pub music: Option<AudioData>,
    pub replay: Option<(Arc<Sounds>, Arc<crate::replay::Replay>)>,
}

pub(super) struct Audio {
    tx: Sender<Target>,
    target: Target,
    pending_seek: Option<f32>,
}

impl Audio {
    #[cfg(test)]
    pub fn open(data: AudioData, ms: f32, speed: f32, muted: bool, playing: bool) -> Result<Self> {
        Self::start(
            Tracks {
                music: Some(data),
                replay: None,
            },
            ms,
            speed,
            muted,
            playing,
        )
    }

    pub fn start(data: Tracks, ms: f32, speed: f32, muted: bool, playing: bool) -> Result<Self> {
        #[cfg(test)]
        anyhow::ensure!(
            crate::test_audio::request_preview_device(),
            "测试使用静音时钟"
        );
        let (tx, rx) = async_channel::bounded(1);
        let audio = Self {
            tx,
            pending_seek: None,
            target: Target {
                seek: Seek::new(ms),
                playing,
                muted,
                speed,
            },
        };
        audio.send();
        std::thread::Builder::new()
            .name("preview-audio".into())
            .spawn(move || {
                // 打开设备失败时接收端随线程一起释放，画面自动退回静音时钟。
                let _ = play(data, rx);
            })?;
        Ok(audio)
    }

    pub fn available(&self) -> bool {
        !self.tx.is_closed()
    }

    pub fn position(&self) -> Position {
        if !self.available() {
            return Position::Silent;
        }
        match self.target.seek.position.load(Ordering::Relaxed) {
            STARTING => Position::Preparing,
            FINISHED => Position::Silent,
            ms => Position::Playing(ms as f32),
        }
    }

    /// 暂停拖动、逐帧和标注 A/B 时只更新一个时间值，既不唤醒工作线程，
    /// 也不逐帧重建解码器。第一次暂停仍要立刻通知音轨停止。
    pub fn sync(&mut self, seek: Option<f32>, playing: bool, muted: bool, speed: f32) {
        if !playing {
            self.pending_seek = seek.or(self.pending_seek);
            if self.target.playing {
                self.update(None, false, muted, speed);
            }
            return;
        }
        let deferred = self.pending_seek.take();
        self.update(seek.or(deferred), true, muted, speed);
    }

    fn update(&mut self, seek: Option<f32>, playing: bool, muted: bool, speed: f32) {
        if let Some(ms) = seek {
            // 每次跳转都有独立的时钟。旧解码器即使还在回调，也写不到新的时间轴上。
            self.target.seek.cancelled.store(true, Ordering::Relaxed);
            self.target.seek = Seek::new(ms);
        }
        self.target.playing = playing;
        self.target.muted = muted;
        self.target.speed = speed;
        self.send();
    }

    fn send(&self) {
        // 暂停、变速、静音也携带最新跳转目标，合并命令不会漏掉尚未执行的 seek。
        let _ = self.tx.force_send(self.target.clone());
    }
}

impl Drop for Audio {
    fn drop(&mut self) {
        // 唤醒阻塞中的工作线程。设备释放由工作线程完成，关闭预览时 UI 无需 join。
        self.target.seek.cancelled.store(true, Ordering::Relaxed);
        self.tx.close();
    }
}

/// 音源结束后让画面继续走完谱面尾部，避免最后一个音频位置把画面锁死。
struct SourceClock(Arc<Seek>);

impl SourceClock {
    fn report(&self, position: Duration) {
        self.0
            .position
            .store(position.as_millis() as u64, Ordering::Relaxed);
    }
}

impl Drop for SourceClock {
    fn drop(&mut self) {
        self.0.position.store(FINISHED, Ordering::Relaxed);
    }
}

fn prepare(
    stream: &MixerDeviceSink,
    tracks: &Tracks,
    seek: &Arc<Seek>,
) -> Result<Option<AudioPlayer>> {
    if seek.cancelled.load(Ordering::Relaxed) {
        return Ok(None);
    }
    if let Some((bank, replay)) = &tracks.replay {
        // 音轨与打击音共用原局时钟。无音乐或音乐提前结束时仍可继续播放判定音。
        let offset = Duration::from_secs_f64(f64::from(seek.ms) / 1000.);
        let music = tracks.music.as_ref().and_then(|data| {
            music(data, f64::from(seek.ms), &seek.cancelled)
                .ok()
                .flatten()
        });
        if seek.cancelled.load(Ordering::Relaxed) {
            return Ok(None);
        }
        let mix = original::Original::new(replay.clone(), bank.clone(), seek.ms, music);
        let sink = AudioPlayer::connect_new(stream.mixer());
        sink.pause();
        let clock = SourceClock(seek.clone());
        clock.report(offset);
        sink.append(mix.periodic_access(Duration::from_millis(5), move |s| {
            clock.report(s.map_position())
        }));
        return Ok(Some(sink));
    }
    let data = tracks
        .music
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("无音频"))?;
    // 从共享的音频字节重建解码器，直接按音源时间定位。DT/HT 只在输出时变速。
    let mut source = crate::music::decoder::bytes(data.clone(), None)?.track_position();
    if seek.ms > 0. {
        source
            .try_seek(Duration::from_secs_f32(seek.ms / 1000.))
            .map_err(|e| anyhow::anyhow!("{e}"))?;
    }
    let sink = AudioPlayer::connect_new(stream.mixer());
    sink.pause();
    let clock = SourceClock(seek.clone());
    clock.report(source.get_pos());
    sink.append(
        source.periodic_access(Duration::from_millis(5), move |s| clock.report(s.get_pos())),
    );
    Ok(Some(sink))
}

fn play(data: Tracks, rx: Receiver<Target>) -> Result<()> {
    if rx.is_closed() {
        return Ok(());
    }
    let mut stream = DeviceSinkBuilder::open_default_sink()?;
    stream.log_on_drop(false);
    let mut current: Option<(Arc<Seek>, AudioPlayer)> = None;
    while let Ok(target) = rx.recv_blocking() {
        if rx.is_closed() {
            break;
        }
        if !current
            .as_ref()
            .is_some_and(|(seek, _)| Arc::ptr_eq(seek, &target.seek))
        {
            // 跳转只替换音源，复用输出设备。先停旧音轨，以免新解码器定位时仍有旧声音。
            drop(current.take());
            let Some(sink) = prepare(&stream, &data, &target.seek)? else {
                continue;
            };
            current = Some((target.seek.clone(), sink));
        }
        // 解码期间可能已经关闭、拖到了另一处，或在等待时按了暂停。
        if rx.is_closed() {
            break;
        }
        if !rx.is_empty() {
            continue;
        }
        let (_, sink) = current.as_ref().expect("prepared source");
        sink.set_volume(if cfg!(test) || target.muted { 0. } else { 0.38 });
        sink.set_speed(target.speed);
        if target.playing {
            sink.play();
        } else {
            sink.pause();
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paused_scrub_sends_one_pause_and_only_seeks_on_resume() {
        let (tx, rx) = async_channel::bounded(1);
        let first = Seek::new(50.);
        let mut audio = Audio {
            tx,
            target: Target {
                seek: first.clone(),
                playing: true,
                muted: false,
                speed: 1.,
            },
            pending_seek: None,
        };
        // 例如播放中直接点了「下一帧」。先暂停旧音源，当前帧不必开始解码。
        audio.sync(Some(80.), false, false, 1.);
        let pause = rx.try_recv().unwrap();
        assert!(!pause.playing && Arc::ptr_eq(&pause.seek, &first));
        for ms in 81..=10080 {
            audio.sync(Some(ms as f32), false, false, 1.);
        }
        audio.sync(None, false, true, 0.5);
        assert!(rx.is_empty());
        assert!(Arc::ptr_eq(&first, &audio.target.seek));
        audio.sync(None, true, true, 0.5);
        let resume = rx.try_recv().unwrap();
        assert!(resume.playing && resume.muted);
        assert_eq!((resume.seek.ms, resume.speed), (10080., 0.5));
        assert!(first.cancelled.load(Ordering::Relaxed));
        audio.sync(Some(190.), false, false, 1.);
        audio.sync(Some(500.), true, false, 1.);
        let replay = rx.try_recv().unwrap();
        assert_eq!(replay.seek.ms, 500.);
        assert!(audio.pending_seek.is_none());
        // 没拖动过的暂停/继续复用原解码器。
        audio.sync(None, false, false, 1.);
        audio.sync(None, true, false, 1.);
        assert!(Arc::ptr_eq(&replay.seek, &rx.try_recv().unwrap().seek));
    }

    #[test]
    fn latest_controls_keep_seek_and_ignore_old_decoder() {
        let (tx, rx) = async_channel::bounded(1);
        let first = Seek::new(0.);
        let mut audio = Audio {
            tx,
            pending_seek: None,
            target: Target {
                seek: first.clone(),
                playing: true,
                muted: false,
                speed: 1.,
            },
        };
        let old = SourceClock(first);
        old.report(Duration::from_millis(15));
        assert!(matches!(audio.position(), Position::Playing(15.)));
        for ms in 100..=300 {
            audio.update(Some(ms as f32), true, false, 1.);
        }
        audio.update(None, false, true, 1.5);
        assert!(old.0.cancelled.load(Ordering::Relaxed));
        assert_eq!(rx.len(), 1);
        let last = rx.try_recv().unwrap();
        assert!(!last.seek.cancelled.load(Ordering::Relaxed));
        let latest = last.seek.clone();
        assert_eq!(
            (last.seek.ms, last.speed, last.playing, last.muted),
            (300., 1.5, false, true)
        );
        assert!(matches!(audio.position(), Position::Preparing));
        let now = SourceClock(last.seek);
        now.report(Duration::from_millis(300));
        old.report(Duration::from_secs(5));
        drop(old);
        assert!(matches!(audio.position(), Position::Playing(300.)));
        drop(now);
        assert!(matches!(audio.position(), Position::Silent));
        drop(audio);
        assert!(latest.cancelled.load(Ordering::Relaxed));
        assert!(rx.is_closed());
    }

    #[test]
    #[ignore = "Uses the local default audio device at zero volume"]
    fn muted_preview_device_seek_pause_and_restart() -> Result<()> {
        let _device = crate::test_audio::muted_device();
        use std::time::Instant;
        // 在内存中生成 8 秒单声道静音 WAV，测试无需网络或真实游戏文件。
        let mut wav = b"RIFF".to_vec();
        let len = 8 * 44100u32 * 2;
        wav.extend((36 + len).to_le_bytes());
        wav.extend(b"WAVEfmt ");
        wav.extend(16u32.to_le_bytes());
        wav.extend(1u16.to_le_bytes());
        wav.extend(1u16.to_le_bytes());
        wav.extend(44100u32.to_le_bytes());
        wav.extend(88200u32.to_le_bytes());
        wav.extend(2u16.to_le_bytes());
        wav.extend(16u16.to_le_bytes());
        wav.extend(b"data");
        wav.extend(len.to_le_bytes());
        wav.resize(44 + len as usize, 0);
        let mut audio = Audio::open(AudioData(Arc::new(wav)), 0., 1., true, true)?;
        let wait = |audio: &Audio, low: f32, high: f32| -> Result<f32> {
            let deadline = Instant::now() + Duration::from_secs(4);
            while Instant::now() < deadline && audio.available() {
                if let Position::Playing(ms) = audio.position()
                    && (low..high).contains(&ms)
                {
                    return Ok(ms);
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            anyhow::bail!("preview clock did not enter {low}..{high}")
        };
        wait(&audio, 30., 1500.)?;
        for i in 0..50 {
            audio.update(Some(1200. + i as f32 * 20.), true, true, 1.);
        }
        audio.update(Some(4000.), false, true, 1.5);
        let paused = wait(&audio, 3900., 4100.)?;
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(wait(&audio, 3900., 4100.)?, paused);
        audio.update(None, true, true, 1.5);
        wait(&audio, 4050., 5500.)?;
        audio.update(Some(250.), true, true, 0.75);
        wait(&audio, 300., 1200.)?;
        Ok(())
    }
}
