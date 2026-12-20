//! 搜索、详情查询等交互任务共用的调度方式。每个 [`Latest`] 有独立的线程和等待队列。
//! 适合用户只关心最后一次选择的场景。下载队列需要保留每个任务，不能用这种策略。
use async_channel::{Receiver, Sender};

/// 每次播放或下载各持有一个进度槽。第一次写入时向界面发送接收端，
/// 后续进度在原处覆盖，直到界面取走最新值。完成和失败事件始终单独投递。
pub(super) struct Progress<T> {
    tx: Sender<T>,
    rx: Receiver<T>,
}

impl<T> Progress<T> {
    pub fn new() -> Self {
        let (tx, rx) = async_channel::bounded(1);
        Self { tx, rx }
    }

    pub fn update(&self, value: T) -> Option<Receiver<T>> {
        matches!(self.tx.force_send(value), Ok(None)).then(|| self.rx.clone())
    }
}

// 不同闭包有不同的类型。用 Box<dyn ...> 把它们放进同一条通道。
// FnOnce 允许任务消耗捕获的值，Send 允许把任务的所有权交给另一个线程。
type Job = Box<dyn FnOnce() + Send>;

/// N 是编译期常量，限制同时执行的任务数。首次提交时才创建线程，队列只留一个等待位。
#[derive(Default)]
pub(super) struct Latest<const N: usize = 2>(Option<Sender<Job>>);

impl<const N: usize> Latest<N> {
    pub fn submit(&mut self, work: impl FnOnce() + Send + 'static) {
        let tx = self.0.get_or_insert_with(|| {
            let (tx, rx) = async_channel::bounded::<Job>(1);
            for _ in 0..N {
                let rx = rx.clone();
                std::thread::spawn(move || {
                    while let Ok(job) = rx.recv_blocking() {
                        if rx.is_closed() {
                            break;
                        }
                        job();
                    }
                });
            }
            tx
        });
        // 队列已满时替换等待中的任务。已开始执行的任务仍会完成，调用方要校验结果是否过期。
        let _ = tx.force_send(Box::new(work));
    }

    pub fn start<T: Send + 'static>(
        &mut self,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> Receiver<T> {
        // 每次调用独享一条回复通道。排队的闭包被替换时，它持有的 tx 一起被释放，
        // 等待 rx.recv().await 的一方就会收到通道关闭的错误。
        let (tx, rx) = async_channel::bounded(1);
        self.submit(move || {
            if !tx.is_closed() {
                let _ = tx.try_send(work());
            }
        });
        rx
    }
}
#[cfg(test)]
mod tests {
    use super::{Latest, Progress};
    use std::{sync::mpsc, time::Duration};

    #[test]
    fn busy_ui_receives_one_notice_per_pending_progress_slot() {
        let progress = Progress::new();
        let first = progress.update(0).unwrap();
        for n in 1..=10000 {
            assert!(progress.update(n).is_none());
        }
        assert_eq!(first.try_recv().unwrap(), 10000);
        let next = progress.update(10001).unwrap();
        drop(progress);
        assert_eq!(next.try_recv().unwrap(), 10001);
    }

    #[test]
    fn rapid_changes_only_run_the_last_waiting_selection() {
        let mut workers = Latest::<2>::default();
        let (tx, rx) = mpsc::channel();
        let mut gates = vec![];
        for i in 0..2 {
            let (release, gate) = mpsc::channel();
            gates.push(release);
            let tx = tx.clone();
            workers.submit(move || {
                tx.send(i).unwrap();
                gate.recv().unwrap()
            });
            assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), i);
        }
        for i in 2..=1000 {
            let tx = tx.clone();
            workers.submit(move || tx.send(i).unwrap());
        }
        assert!(rx.try_recv().is_err());
        drop(tx);
        for gate in gates {
            gate.send(()).unwrap();
        }
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), 1000);
        assert!(rx.recv_timeout(Duration::from_secs(5)).is_err());
    }
}
