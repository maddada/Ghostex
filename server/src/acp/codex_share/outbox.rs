//! What waits for one chat host to read it.

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};

/// A host that is stopped or hangs reads nothing while Codex goes on talking. It may fall this far
/// behind; then its connection ends, and it joins again once it runs.
const OUTBOX_LIMIT: usize = 64 << 20;

#[derive(Default)]
struct Waiting {
    lines: VecDeque<String>,
    bytes: usize,
    closed: bool,
}

#[derive(Default)]
struct Shared {
    waiting: Mutex<Waiting>,
    changed: Condvar,
}

impl Shared {
    fn waiting(&self) -> MutexGuard<'_, Waiting> {
        self.waiting.lock().unwrap_or_else(|p| p.into_inner())
    }
}

/// Dropping it ends the connection once what waits is written.
pub(in crate::acp) struct OutboxIn(Arc<Shared>);

pub(in crate::acp) struct OutboxOut(Arc<Shared>);

pub(in crate::acp) fn outbox() -> (OutboxIn, OutboxOut) {
    let shared = Arc::new(Shared::default());
    (OutboxIn(shared.clone()), OutboxOut(shared))
}

impl OutboxIn {
    pub(in crate::acp) fn send(&self, line: String) {
        let mut waiting = self.0.waiting();
        if waiting.closed {
            return;
        }
        waiting.bytes += line.len();
        waiting.lines.push_back(line);
        if waiting.bytes > OUTBOX_LIMIT {
            *waiting = Waiting {
                closed: true,
                ..Waiting::default()
            };
            super::serve::log("a chat that read nothing was cut off");
        }
        drop(waiting);
        self.0.changed.notify_all();
    }
}

impl Drop for OutboxIn {
    fn drop(&mut self) {
        self.0.waiting().closed = true;
        self.0.changed.notify_all();
    }
}

impl OutboxOut {
    /// Waits for the next line; `None` once the connection is to end.
    pub(in crate::acp) fn take(&self) -> Option<String> {
        let mut waiting = self.0.waiting();
        loop {
            if let Some(line) = waiting.lines.pop_front() {
                waiting.bytes -= line.len();
                return Some(line);
            }
            if waiting.closed {
                return None;
            }
            waiting = self
                .0
                .changed
                .wait(waiting)
                .unwrap_or_else(|p| p.into_inner());
        }
    }

    pub(in crate::acp) fn is_closed(&self) -> bool {
        self.0.waiting().closed
    }

    #[cfg(test)]
    pub(in crate::acp) fn all(&self) -> Vec<String> {
        let mut waiting = self.0.waiting();
        waiting.bytes = 0;
        waiting.lines.drain(..).collect()
    }
}
