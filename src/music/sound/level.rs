//! 按曲目做一次限量响度估计，避免随鼓点不断改变音量。单位是采样均方根，
//! 不是响度标准测量。读取失败时保留原声，后台最多保留一个等待任务和 64 个数值。
use super::{Bus, Ordering};
use crate::music::local_audio;
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock, atomic::AtomicBool},
};

#[derive(Default)]
pub(in crate::music) struct Analyzer(OnceLock<async_channel::Sender<Job>>);
struct Job {
    path: PathBuf,
    bus: Arc<Bus>,
    cancel: Arc<AtomicBool>,
}

impl Analyzer {
    pub(in crate::music) fn request(&self, path: &Path, bus: &Arc<Bus>, cancel: &Arc<AtomicBool>) {
        if !bus.sound().normalize || bus.gain.load(Ordering::Acquire) != 0 {
            return;
        }
        let tx = self.0.get_or_init(|| {
            let (tx, rx) = async_channel::bounded::<Job>(1);
            let _ = std::thread::Builder::new()
                .name("music-level".into())
                .spawn(move || {
                    let mut cache = VecDeque::<(PathBuf, f32)>::new();
                    while let Ok(job) = rx.recv_blocking() {
                        if job.canceled() {
                            continue;
                        }
                        let gain = if let Some((_, gain)) = cache.iter().find(|p| p.0 == job.path) {
                            *gain
                        } else {
                            let Some(gain) = job.measure() else {
                                continue;
                            };
                            cache.push_front((job.path.clone(), gain));
                            cache.truncate(64);
                            gain
                        };
                        if !job.canceled() {
                            job.bus.gain.store(gain.to_bits(), Ordering::Release);
                        }
                    }
                });
            tx
        });
        let _ = tx.force_send(Job {
            path: path.to_owned(),
            bus: bus.clone(),
            cancel: cancel.clone(),
        });
    }
}

impl Job {
    fn canceled(&self) -> bool {
        self.cancel.load(Ordering::Acquire) || !self.bus.sound().normalize
    }
    fn measure(&self) -> Option<f32> {
        let mut audio = local_audio(&self.path).ok()?;
        let duration = audio.total_duration()?;
        let count = usize::from(audio.channels().get()) * audio.sample_rate().get() as usize;
        if !(1..=1_536_000).contains(&count) {
            return None;
        }
        let mut energy = Vec::with_capacity(24);
        let points: &[f32] = if duration.as_secs() < 12 {
            &[0.]
        } else {
            &[0.08, 0.25, 0.42, 0.60, 0.76, 0.9]
        };
        for &fraction in points {
            if self.canceled() {
                return None;
            }
            if fraction > 0. && audio.try_seek(duration.mul_f32(fraction)).is_err() {
                continue;
            }
            let windows = if fraction == 0. { 24 } else { 4 };
            for _ in 0..windows {
                if self.canceled() {
                    return None;
                }
                let (mut sum, mut n) = (0f64, 0);
                for sample in audio.by_ref().take(count / 2) {
                    if sample.is_finite() {
                        sum += f64::from(sample).powi(2);
                        n += 1;
                    }
                }
                if n == 0 {
                    break;
                }
                energy.push(sum / n as f64);
            }
        }
        Some(level(&energy))
    }
}

fn level(energy: &[f64]) -> f32 {
    // 忽略低于 -50 dBFS 的空段和比平均能量低 10 dB 的弱段，限制最大补偿为 ±9 dB。
    let mean = |gate: f64| {
        let mut n = 0;
        let mut sum = 0.;
        for &v in energy.iter().filter(|&&v| v.is_finite() && v > gate) {
            n += 1;
            sum += v;
        }
        sum / f64::from(n.max(1))
    };
    let energy = mean((mean(1e-5) * 0.1).max(1e-5));
    if energy == 0. {
        return 1.;
    }
    let db = (-16. - 10. * energy.log10()).clamp(-9., 9.);
    10f64.powf(db / 20.) as f32
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn volume_target_is_per_song_and_gates_silence() {
        assert_eq!(level(&[0., 1e-9, f64::NAN]), 1.);
        let quiet = level(&[0., 0.01, 0.00001, 0.01]);
        let loud = level(&[0.1, 0.1]);
        assert!(quiet > 1. && loud < 1.);
        assert!((0.1 * quiet - 0.1f32.sqrt() * loud).abs() < 1e-4);
        assert!(level(&[0.00005]) < 2.82 && level(&[1.]) > 0.35);
    }
}
