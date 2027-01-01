//! The threads that read a chat or a list for a person who is waiting for it, kept apart from
//! everything else that blocks.
//!
//! CDXC:SessionChat 2026-12-30 WHY:
//! On 29 Dec 2026 chats and lists stood still for 45 minutes (12 reads at once, the longest 722 s)
//! while the async runtime was fine. Every read of a transcript waited for one of Tokio's 48
//! blocking threads, first come first served, and connector tool lists that waited for a silent
//! service held them all. That lookup no longer holds a thread (#3330), but any other call that
//! waits for a service, another computer or a child process could do the same again. So these reads
//! have threads no other work can take. Only put work here that reads this computer's own database
//! and files: a call that waits for anything else belongs in `blocking_section` or
//! `spawn_blocking`, or it brings that night back.

use std::sync::{Arc, OnceLock};

use super::blocking_pool::{self, LifoBlockingPool};

/// Which threads a read takes. A transcript can need seconds on a busy computer, and after a start
/// every open chat reads one at once, so the short reads never queue behind them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReadingLane {
    /// The sessions list.
    Lists,
    /// A chat's rows of the database and its small files. Finding an OpenCode chat's transcript
    /// asks OpenCode's local service, for 5 s at most.
    Rows,
    /// A chat's transcript.
    Transcripts,
}

/// The most threads one lane may have. They exist only while there is work (`blocking_pool.rs`).
const MAX_LANE_THREADS: usize = 24;

impl ReadingLane {
    fn pool(self) -> &'static Arc<LifoBlockingPool> {
        static LISTS: OnceLock<Arc<LifoBlockingPool>> = OnceLock::new();
        static ROWS: OnceLock<Arc<LifoBlockingPool>> = OnceLock::new();
        static TRANSCRIPTS: OnceLock<Arc<LifoBlockingPool>> = OnceLock::new();
        let pool = match self {
            Self::Lists => &LISTS,
            Self::Rows => &ROWS,
            Self::Transcripts => &TRANSCRIPTS,
        };
        pool.get_or_init(|| blocking_pool::with_threads(MAX_LANE_THREADS))
    }
}

/// Runs `work` on its lane, with the request's caller and address as in `blocking_section`. `None`
/// when it panicked. On a current-thread runtime (tests) rows and lists are read inline, as
/// `blocking_section` does; a transcript always gets a thread, since one read may wait for another.
pub(crate) fn reading<R, F>(
    lane: ReadingLane,
    work: F,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Option<R>> + Send>>
where
    F: FnOnce() -> R + Send + 'static,
    R: Send + 'static,
{
    let work = super::http_dispatch::with_request_context(work);
    match lane {
        ReadingLane::Transcripts => Box::pin(blocking_pool::threads_on(lane.pool(), work)),
        ReadingLane::Rows | ReadingLane::Lists => {
            Box::pin(blocking_pool::background_on(lane.pool(), work))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn reads_answer_while_every_shared_thread_hangs() {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .max_blocking_threads(4)
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let (release, hang) = std::sync::mpsc::channel::<()>();
            let hang = Arc::new(std::sync::Mutex::new(hang));
            // More than Tokio's threads, so one queues, and every permit of `blocking_section`.
            let shared: Vec<_> = (0..5)
                .map(|_| {
                    let hang = hang.clone();
                    tokio::task::spawn_blocking(move || {
                        let _ = hang.lock().map(|hang| hang.recv());
                    })
                })
                .collect();
            tokio::time::sleep(Duration::from_millis(50)).await;
            for lane in [
                ReadingLane::Lists,
                ReadingLane::Rows,
                ReadingLane::Transcripts,
            ] {
                let read = tokio::time::timeout(Duration::from_secs(5), reading(lane, || 7)).await;
                assert_eq!(
                    read.ok().flatten(),
                    Some(7),
                    "{lane:?} waited for a hung call"
                );
            }
            drop(release);
            for hung in shared {
                let _ = hung.await;
            }
        });
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_read_that_panics_answers_none_and_the_next_one_runs() {
        let failed: Option<()> = reading(ReadingLane::Rows, || panic!("a broken row")).await;
        assert!(failed.is_none());
        assert_eq!(reading(ReadingLane::Rows, || 1).await, Some(1));
    }
}
