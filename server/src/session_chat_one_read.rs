//! One read of a chat's transcript at a time: whoever asks while one runs gets that one's answer,
//! and a read nobody waits for ends.
//!
//! CDXC:SessionChat 2026-12-29 WHY:
//! On a computer that was too busy, no long chat was read within the 45 s a follower may go without
//! progress. The follower was ended and started again, but ending a task does not end the file read
//! it waits for: that one went on beside the new one, 32 times over in 26 minutes for every open
//! chat, each making all the others slower. `readSessionChat` did the same: an app gives up after
//! 60 s and asks again, and the read it had left went on for nobody. The person saw an empty chat
//! that never loaded ("why stuck FIX").
//! A read that is moving now counts as progress, so its follower is left alone; a follower that is
//! started again, and an app that asks again, take up the read that is already running; and one that
//! nobody took up for [`NOBODY_WAITS_FOR`] ends at its next piece of the file.

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::Hash;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use tokio::sync::watch;

use crate::server::{reading, ReadingLane};
use crate::session_chat::now_epoch_ms;

/// How long a read goes on with nobody waiting. It has to stay longer than the longest pause of an
/// app that asks again (30 s, the last step of `UNREACHABLE_RETRY_DELAYS_MS` in
/// packages/gx-chat-core/src/session/constants.rs): on a computer that needs minutes for a chat, the
/// next ask then gets what the last one started. Shorter, and every ask starts from the beginning
/// and the chat never loads.
const NOBODY_WAITS_FOR: Duration = Duration::from_secs(45);

/// A read that got nothing for this long is stuck (a file system that stopped answering), and the
/// next one to ask starts another beside it. Well past the 45 s after which a follower is started
/// again, because what an agent keeps outside its transcript is copied into it before the first
/// piece is read, and that does not show here.
const STUCK_AFTER: Duration = Duration::from_secs(5 * 60);

/// Who waits for a read.
#[derive(Debug, PartialEq)]
enum Waited {
    By(usize),
    /// Nobody, since then (epoch milliseconds).
    NobodySince(i64),
    /// The read has ended, or ends at its next piece: nobody may join it.
    GivenUp,
}

/// How a running read is doing, shared by the thread that reads and those who wait.
#[derive(Debug)]
pub(crate) struct ReadProgress {
    /// When it last got a piece of the file, in epoch milliseconds; 0 before it has begun.
    moved_at_ms: AtomicI64,
    waited: Mutex<Waited>,
}

/// A read that is about to start, for the one who asked for it.
impl Default for ReadProgress {
    fn default() -> Self {
        Self {
            moved_at_ms: AtomicI64::new(0),
            waited: Mutex::new(Waited::By(1)),
        }
    }
}

impl ReadProgress {
    /// Milliseconds since the read last moved, or `None` while it waits for its turn.
    pub(crate) fn still_for_ms(&self) -> Option<i64> {
        match self.moved_at_ms.load(Ordering::SeqCst) {
            0 => None,
            moved_at => Some(now_epoch_ms() - moved_at),
        }
    }

    fn moved(&self) {
        self.moved_at_ms.store(now_epoch_ms(), Ordering::SeqCst);
    }

    fn waited(&self) -> MutexGuard<'_, Waited> {
        self.waited
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Ends the read at its next piece.
    fn give_up(&self) {
        *self.waited() = Waited::GivenUp;
    }

    /// One more waits for the read; `false` once it has given up.
    fn join(&self) -> bool {
        let mut waited = self.waited();
        *waited = match *waited {
            Waited::By(others) => Waited::By(others + 1),
            Waited::NobodySince(_) => Waited::By(1),
            Waited::GivenUp => return false,
        };
        true
    }

    /// One of those who wait is gone.
    fn leave(&self) {
        let mut waited = self.waited();
        if let Waited::By(readers) = *waited {
            *waited = match readers {
                0 | 1 => Waited::NobodySince(now_epoch_ms()),
                _ => Waited::By(readers - 1),
            };
        }
    }

    /// Whether the read should go on. The one place that gives up a read nobody took up again,
    /// under the same lock as [`Self::join`], so nobody joins a read that is ending.
    fn go_on(&self) -> bool {
        self.moved();
        let mut waited = self.waited();
        match *waited {
            Waited::By(_) => true,
            Waited::NobodySince(since)
                if now_epoch_ms() - since <= NOBODY_WAITS_FOR.as_millis() as i64 =>
            {
                true
            }
            Waited::NobodySince(_) | Waited::GivenUp => {
                *waited = Waited::GivenUp;
                false
            }
        }
    }
}

thread_local! {
    static RUNNING: RefCell<Option<Arc<ReadProgress>>> = const { RefCell::new(None) };
}

/// Called by the transcript readers for every piece of the file. An error ends the read: nobody
/// waits for it any more. Always `Ok` for a read outside [`within`].
pub(crate) fn keep_reading() -> std::io::Result<()> {
    let go_on = RUNNING.with(|running| {
        running
            .borrow()
            .as_ref()
            .is_none_or(|progress| progress.go_on())
    });
    if go_on {
        Ok(())
    } else {
        Err(std::io::Error::other(
            "Nobody waits for this transcript read any more.",
        ))
    }
}

/// Runs `work` as the read `progress` tells about.
fn within<R>(progress: &Arc<ReadProgress>, work: impl FnOnce() -> R) -> R {
    struct Restore(Option<Arc<ReadProgress>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let before = self.0.take();
            RUNNING.with(|running| *running.borrow_mut() = before);
        }
    }
    progress.moved();
    let _restore =
        Restore(RUNNING.with(|running| running.borrow_mut().replace(Arc::clone(progress))));
    work()
}

/// Runs a read only its caller can use, off the async threads: `progress` hears how it moves, and
/// it ends at its next piece once the caller is gone. `None` when it panicked.
pub(crate) async fn read_for_one<R: Send + 'static>(
    progress: Arc<ReadProgress>,
    work: impl FnOnce() -> R + Send + 'static,
) -> Option<R> {
    struct GiveUp(Arc<ReadProgress>);
    impl Drop for GiveUp {
        fn drop(&mut self) {
            self.0.give_up();
        }
    }
    let _give_up = GiveUp(Arc::clone(&progress));
    reading(ReadingLane::Transcripts, move || within(&progress, work)).await
}

/// One running read.
struct Running<V> {
    progress: Arc<ReadProgress>,
    answer: watch::Receiver<Option<Arc<V>>>,
}

/// The reads of one kind that run now, by what they read.
pub(crate) struct OneRead<K, V> {
    running: Mutex<HashMap<K, Running<V>>>,
}

impl<K, V> OneRead<K, V>
where
    K: Clone + Eq + Hash + Send + 'static,
    V: Send + Sync + 'static,
{
    pub(crate) fn new() -> Self {
        Self {
            running: Mutex::new(HashMap::new()),
        }
    }

    fn running(&self) -> MutexGuard<'_, HashMap<K, Running<V>>> {
        self.running
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Joins the read of `key` that is running and not stuck, or starts `work` as that read.
    pub(crate) fn join_or_start(
        &'static self,
        key: K,
        work: impl FnOnce() -> V + Send + 'static,
    ) -> Reader<V> {
        let mut running = self.running();
        if let Some(read) = running.get(&key) {
            let moving = read
                .progress
                .still_for_ms()
                .is_none_or(|still| still <= STUCK_AFTER.as_millis() as i64);
            if moving && read.progress.join() {
                return Reader {
                    progress: Arc::clone(&read.progress),
                    answer: read.answer.clone(),
                };
            }
        }
        let progress = Arc::new(ReadProgress::default());
        let (answered, answer) = watch::channel(None);
        // In the place of a read that is stuck or ending, which still answers whoever waits for it.
        running.insert(
            key.clone(),
            Running {
                progress: Arc::clone(&progress),
                answer: answer.clone(),
            },
        );
        drop(running);
        let reader = Reader {
            progress: Arc::clone(&progress),
            answer,
        };
        let read = reading(ReadingLane::Transcripts, move || {
            // Also after a panic: the next one to ask starts a new read.
            let finished = Finished {
                reads: self,
                key,
                progress: Arc::clone(&progress),
            };
            // Left while it waited for its turn.
            if !progress.go_on() {
                return;
            }
            let value = within(&progress, work);
            // Taken off the list before it answers: whoever asks from here on reads the file as it
            // is then, not as it was.
            drop(finished);
            let _ = answered.send(Some(Arc::new(value)));
        });
        // On its own: the read goes on when the one who asked for it is gone (`NOBODY_WAITS_FOR`).
        tokio::spawn(read);
        reader
    }
}

/// Takes a read that ended off the list, unless another has its place.
struct Finished<K: Eq + Hash + 'static, V: 'static> {
    reads: &'static OneRead<K, V>,
    key: K,
    progress: Arc<ReadProgress>,
}

impl<K: Eq + Hash + 'static, V: 'static> Drop for Finished<K, V> {
    fn drop(&mut self) {
        let mut running = self
            .reads
            .running
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if running
            .get(&self.key)
            .is_some_and(|read| Arc::ptr_eq(&read.progress, &self.progress))
        {
            running.remove(&self.key);
        }
    }
}

/// Somebody waiting for a running read. Dropping it stops waiting.
pub(crate) struct Reader<V> {
    progress: Arc<ReadProgress>,
    answer: watch::Receiver<Option<Arc<V>>>,
}

impl<V> Reader<V> {
    pub(crate) fn progress(&self) -> Arc<ReadProgress> {
        Arc::clone(&self.progress)
    }

    /// The read's answer; `None` when it panicked.
    pub(crate) async fn answer(mut self) -> Option<Arc<V>> {
        let answer = self.answer.wait_for(Option::is_some).await.ok()?.clone();
        answer
    }
}

impl<V> Drop for Reader<V> {
    fn drop(&mut self) {
        self.progress.leave();
    }
}

/// A chat's page as `readSessionChat` answers it: where its live stream stood before the read
/// began, and the page, or `None` when the transcript could not be read. The position travels with
/// the rows, because one who joined a running read must not report a newer position than the rows
/// it got (CDXC:SessionChat 2026-08-01 in session_chat_read.rs).
pub(crate) type PageRead = (
    (i64, i64),
    Option<crate::session_chat_fork_stitch::SessionChatStitchedPage>,
);

/// What `readSessionChat` reads: the chat, its transcript, the window, the cursor, and what becomes
/// of its pictures (a reader that may not save them must not get, or bring, another's answer).
pub(crate) type PageKey = (
    String,
    std::path::PathBuf,
    usize,
    Option<u64>,
    crate::session_chat::DecodePictures,
);

pub(crate) fn pages() -> &'static OneRead<PageKey, PageRead> {
    static PAGES: OnceLock<OneRead<PageKey, PageRead>> = OnceLock::new();
    PAGES.get_or_init(OneRead::new)
}

#[cfg(test)]
#[path = "session_chat_one_read_tests.rs"]
mod tests;
