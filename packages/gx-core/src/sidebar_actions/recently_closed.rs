//! In-memory stack of recently closed sessions, for the Reopen Closed Session hotkey (Q5426).
//!
//! Each entry is the `SessionKey` of a session whose close was confirmed by gxserver. Popping the
//! stack yields the `historyId` that `/api/restorePreviousSession` (Quick Access > Reopen a
//! Session) expects, so the hotkey reuses the exact same restore path.

use crate::core::Core;
use crate::keys::{MachineId, SessionKey};
use crate::selectors::QUICK_AUTOMATIONS_PROJECT_ID;

/// Maximum number of recently closed sessions kept in memory.
const MAX_RECENTLY_CLOSED_SESSIONS: usize = 20;

/// Bounded LIFO stack of sessions closed during this client run.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RecentlyClosedSessions {
    stack: Vec<SessionKey>,
}

impl RecentlyClosedSessions {
    /// Records a newly closed session at the top of the stack, deduplicating any earlier entry
    /// for the same session and dropping the oldest entry once the cap is exceeded.
    pub fn push(&mut self, session: SessionKey) {
        self.stack.retain(|existing| existing != &session);
        self.stack.push(session);
        if self.stack.len() > MAX_RECENTLY_CLOSED_SESSIONS {
            let overflow = self.stack.len() - MAX_RECENTLY_CLOSED_SESSIONS;
            self.stack.drain(..overflow);
        }
    }

    /// Removes and returns the most recently closed session.
    pub fn pop(&mut self) -> Option<SessionKey> {
        self.stack.pop()
    }

    /// Removes any entry matching `history_id` (e.g. when restored from Quick Access).
    pub fn remove_history_id(&mut self, history_id: &str) {
        self.stack
            .retain(|session| session_history_id(session) != history_id);
    }

    pub fn is_empty(&self) -> bool {
        self.stack.is_empty()
    }
}

/// Formats `session` into the `historyId` expected by `/api/restorePreviousSession` callers
/// (`gxserver:<projectId>:<sessionId>` locally, `remote-gxserver:<machineId>:<projectId>:<sessionId>`
/// for a remote computer).
pub fn session_history_id(session: &SessionKey) -> String {
    match &session.machine {
        MachineId::Local => format!("gxserver:{}:{}", session.project_id, session.session_id),
        MachineId::Remote(machine_id) => format!(
            "remote-gxserver:{machine_id}:{}:{}",
            session.project_id, session.session_id
        ),
    }
}

/// The session a [`session_history_id`] names.
pub fn session_key_from_history_id(history_id: &str) -> Option<SessionKey> {
    crate::quick_access::parse_history_id(history_id)
}

/// Whether closing `session` leaves a restorable Previous Sessions row on gxserver.
///
/// Drafts and Quick Automations rows do not enter Previous Sessions when closed, so they are kept
/// off the reopen stack.
pub fn session_is_restorable_on_close(core: &Core, session: &SessionKey) -> bool {
    if session.project_id == QUICK_AUTOMATIONS_PROJECT_ID {
        return false;
    }
    match core.presentation().session(session) {
        Some(record) => !record.is_draft,
        None => true,
    }
}
