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

use crate::session_chat::now_epoch_ms;

/// How long a read goes on with nobody waiting: longer than the longest pause of an app that asks
/// again (15 s, `UNREACHABLE_RETRY_DELAYS_MS` in packages/gx-chat-core/src/session/constants.rs),
/// so on a slow computer the next ask gets what the last one started instead of starting over.
const NOBODY_WAITS_FOR: Duration = Duration::from_secs(20);

/// A read that got nothing for this long is stuck (a file system that stopped answering), and the
/// next one to ask starts another beside it. Well past the 45 s after which a follower is started
/// again, because what an agent keeps outside its transcript is copied into it before the first
/// piece is read, and that does not show here.
const STUCK_AFTER: Duration = Duration::from_secs(5 * 60);

/// Somebody waits for the read.
const WAITED_FOR: i64 = 0;
/// The read has ended, or ends at its next piece: nobody may join it.
const GIVEN_UP: i64 = -1;

/// How a running read is doing, shared by the thread that reads and those who wait.
#[derive(Debug, Default)]
pub(crate) struct ReadProgress {
    /// When it last got a piece of the file, in epoch milliseconds; 0 before it has begun.
    moved_at_ms: AtomicI64,
    /// [`WAITED_FOR`], [`GIVEN_UP`], or since when nobody has waited.
    waited: AtomicI64,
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

    /// Ends the read at its next piece.
    fn give_up(&self) {
        self.waited.store(GIVEN_UP, Ordering::SeqCst);
    }

    fn nobody_waits(&self) {
        let _ = self.waited.compare_exchange(
            WAITED_FOR,
            now_epoch_ms(),
            Ordering::SeqCst,
            Ordering::SeqCst,
        );
    }

    /// Takes the read up again; `false` once it has given up.
    fn wait_again(&self) -> bool {
        self.waited
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |waited| {
                (waited != GIVEN_UP).then_some(WAITED_FOR)
            })
            .is_ok()
    }

    /// Whether the read should go on. The one place that gives up a read nobody took up again, in
    /// one step with [`Self::wait_again`], so nobody joins a read that is ending.
    fn go_on(&self) -> bool {
        self.moved();
        let waited = self.waited.load(Ordering::SeqCst);
        if waited == WAITED_FOR {
            return true;
        }
        waited != GIVEN_UP
            && (now_epoch_ms() - waited <= NOBODY_WAITS_FOR.as_millis() as i64
                || self
                    .waited
                    .compare_exchange(waited, GIVEN_UP, Ordering::SeqCst, Ordering::SeqCst)
                    .is_err())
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
    tokio::task::spawn_blocking(move || within(&progress, work))
        .await
        .ok()
}

/// One running read.
struct Running<V> {
    progress: Arc<ReadProgress>,
    /// How many wait for it; changed only under the lock of [`OneRead::running`].
    waiting: usize,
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
    ) -> Reader<K, V> {
        let mut running = self.running();
        if let Some(read) = running.get_mut(&key) {
            let moving = read
                .progress
                .still_for_ms()
                .is_none_or(|still| still <= STUCK_AFTER.as_millis() as i64);
            if moving && read.progress.wait_again() {
                read.waiting += 1;
                return Reader {
                    reads: self,
                    key,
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
                waiting: 1,
                answer: answer.clone(),
            },
        );
        drop(running);
        let reader = Reader {
            reads: self,
            key: key.clone(),
            progress: Arc::clone(&progress),
            answer,
        };
        tokio::task::spawn_blocking(move || {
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
pub(crate) struct Reader<K: Eq + Hash + 'static, V: 'static> {
    reads: &'static OneRead<K, V>,
    key: K,
    progress: Arc<ReadProgress>,
    answer: watch::Receiver<Option<Arc<V>>>,
}

impl<K: Eq + Hash + 'static, V: 'static> Reader<K, V> {
    pub(crate) fn progress(&self) -> Arc<ReadProgress> {
        Arc::clone(&self.progress)
    }

    /// The read's answer; `None` when it panicked.
    pub(crate) async fn answer(mut self) -> Option<Arc<V>> {
        let answer = self.answer.wait_for(Option::is_some).await.ok()?.clone();
        answer
    }
}

impl<K: Eq + Hash + 'static, V: 'static> Drop for Reader<K, V> {
    fn drop(&mut self) {
        let mut running = self
            .reads
            .running
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match running.get_mut(&self.key) {
            Some(read) if Arc::ptr_eq(&read.progress, &self.progress) => {
                read.waiting = read.waiting.saturating_sub(1);
                if read.waiting == 0 {
                    read.progress.nobody_waits();
                }
            }
            // It has ended, or another took its place: nobody can take this one up again.
            _ => self.progress.nobody_waits(),
        }
    }
}

/// A chat's page as `readSessionChat` answers it: where its live stream stood before the read
/// began, and the page, or `None` when the transcript could not be read. The position travels with the rows, because one who joined a running read
/// must not report a newer position than the rows it got (CDXC:SessionChat 2026-08-01 in
/// session_chat_read.rs).
pub(crate) type PageRead = (
    (i64, i64),
    Option<crate::session_chat_fork_stitch::SessionChatStitchedPage>,
);

/// What `readSessionChat` reads: the chat, its transcript, the window and the cursor.
pub(crate) type PageKey = (String, std::path::PathBuf, usize, Option<u64>);

pub(crate) fn pages() -> &'static OneRead<PageKey, PageRead> {
    static PAGES: OnceLock<OneRead<PageKey, PageRead>> = OnceLock::new();
    PAGES.get_or_init(OneRead::new)
}

#[cfg(test)]
#[path = "session_chat_one_read_tests.rs"]
mod tests;
