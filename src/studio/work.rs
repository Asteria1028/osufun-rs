//! Bound interactive work independently of downloads. Each lane keeps only
//! the latest waiting job, and reuses threads for allocation-heavy scans.
use async_channel::{Receiver, Sender};

type Job = Box<dyn FnOnce() + Send>;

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
        let _ = tx.force_send(Box::new(work));
    }

    pub fn start<T: Send + 'static>(
        &mut self,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> Receiver<T> {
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
    use super::Latest;
    use std::{sync::mpsc, time::Duration};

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
