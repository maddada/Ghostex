//! A message just went to the agent, so its conversation file grows within moments.
//!
//! CDXC:SessionChat 2026-12-31 WHY:
//! The follower looks at the file once a second. A sent message stood in it after about 10 ms, but
//! the open chat heard of it 0.6 seconds later in the median, and almost a second later when the
//! message was sent right after the chat was opened (15.2 connection work, over loopback). So a
//! send has the follower look at the size of this one file a few times, soon at first and then
//! less and less often, and a file that grew is read at once. Without a send nothing is looked at
//! more often than before. Where the system tells of the change itself (`FollowerFileState::grew`)
//! that comes first; the looks are for everywhere else.
//! SEE-ALSO: run.rs (`only_rows`), session_chat_queue_runtime/send.rs.

use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

/// The wait before each look, three seconds in all; what an agent writes later is found by the
/// ordinary round.
const LOOKS_MS: [u64; 13] = [25, 25, 50, 50, 100, 100, 150, 200, 300, 500, 500, 500, 500];

struct Looks {
    /// The next one of `LOOKS_MS`; past its end nothing is expected.
    next: usize,
    /// The file's size at the last look since the send.
    len: Option<u64>,
}

/// The looks one chat's follower still owes its last sent message.
pub(crate) struct ExpectedRows {
    looks: Mutex<Looks>,
    begun: tokio::sync::Notify,
}

impl ExpectedRows {
    pub(crate) fn new() -> Self {
        Self {
            looks: Mutex::new(Looks {
                next: LOOKS_MS.len(),
                len: None,
            }),
            begun: tokio::sync::Notify::new(),
        }
    }

    fn looks(&self) -> std::sync::MutexGuard<'_, Looks> {
        self.looks
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// A message is on its way to the agent, or was just taken by it.
    pub(crate) fn begin(&self) {
        *self.looks() = Looks { next: 0, len: None };
        self.begun.notify_one();
    }

    /// Resolves when `path` grew since the last look. The first look after a send always counts:
    /// what was written before it is not known here.
    pub(crate) async fn file_grew(&self, path: Option<&Path>) {
        let Some(path) = path else {
            return std::future::pending().await;
        };
        loop {
            let next = self.looks().next;
            let Some(wait) = LOOKS_MS.get(next) else {
                self.begun.notified().await;
                continue;
            };
            tokio::time::sleep(Duration::from_millis(*wait)).await;
            let len = tokio::fs::metadata(path).await.ok().map(|file| file.len());
            let mut looks = self.looks();
            // Another message went out meanwhile: its looks start over.
            if looks.next != next {
                continue;
            }
            looks.next += 1;
            if looks.len != len {
                looks.len = len;
                return;
            }
        }
    }
}
