//! Work done on a thread of its own while the editor goes on drawing.

use std::sync::mpsc::{Receiver, TryRecvError, channel};

/// Run `work` on a thread; the receiver gets what it returns.
pub fn start<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Receiver<T> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let _ = tx.send(work());
    });
    rx
}

/// How a job that is over ended.
#[derive(Debug, PartialEq, Eq)]
pub enum Ended<T> {
    With(T),
    /// The thread went without an answer: it crashed, or had nothing to say.
    Without,
}

impl<T> Ended<T> {
    pub fn answer(self) -> Option<T> {
        match self {
            Ended::With(answer) => Some(answer),
            Ended::Without => None,
        }
    }
}

impl<T> Ended<Result<T, String>> {
    /// The job's result; one that crashed is an error like any other.
    pub fn result(self, what: &str) -> Result<T, String> {
        self.answer().unwrap_or_else(|| Err(format!("{what} stopped unexpectedly")))
    }
}

/// `job`'s end, if it has come; `job` is then empty, whichever way it ended,
/// so nothing waits for a thread that is gone.
pub fn poll<T>(job: &mut Option<Receiver<T>>) -> Option<Ended<T>> {
    let ended = match job.as_ref()?.try_recv() {
        Err(TryRecvError::Empty) => return None,
        Ok(answer) => Ended::With(answer),
        Err(TryRecvError::Disconnected) => Ended::Without,
    };
    *job = None;
    Some(ended)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wait<T>(job: &mut Option<Receiver<T>>) -> Ended<T> {
        loop {
            if let Some(ended) = poll(job) {
                return ended;
            }
            std::thread::yield_now();
        }
    }

    #[test]
    fn a_job_ends_with_its_answer_or_without_and_is_waited_for_no_more() {
        let mut job = Some(start(|| 7));
        assert_eq!(wait(&mut job), Ended::With(7));
        assert!(job.is_none() && poll(&mut job).is_none());
        let (tx, rx) = channel::<Result<u8, String>>();
        job = None;
        assert!(job.is_none());
        let mut crashed = Some(rx);
        assert!(poll(&mut crashed).is_none(), "still at it");
        drop(tx);
        assert_eq!(wait(&mut crashed).result("The build"), Err("The build stopped unexpectedly".into()));
        assert!(crashed.is_none());
    }
}
