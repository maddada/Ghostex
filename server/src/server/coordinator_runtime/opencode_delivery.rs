//! Whether an OpenCode thread's file on disk already holds the end of the turn being reported.

use std::sync::LazyLock;

use super::*;
use crate::session_chat_opencode::{self as opencode, Confirmation};

/// How long a finished turn waits for its read while OpenCode answers.
const READ_WAIT: Duration = Duration::from_secs(5 * 60);
/// The same while OpenCode can't be reached (closed, updated, removed).
const UNREACHABLE_WAIT: Duration = Duration::from_secs(60);
/// How long a finished read is good for: the report's own retries, not a later turn.
const READ_GOOD_FOR: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::server) enum OpenCodeFile {
    /// The file holds the turn's end (or the thread is no OpenCode terminal).
    Current,
    /// Its read is still on the way: report on a later pass.
    Pending,
    /// It did not come in time: report the turn as finished without its words.
    GaveUp,
}

/// Up to where a report that did not wait for a confirmed read counts as delivered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::server) enum OpenCodeSettlement {
    /// Nothing was read, so what the thread wrote is still news for its next report.
    Unread,
    /// The file as it was, up to the end (ms) of its newest turn.
    TurnEnd(i64),
}

struct Wait {
    conversation: String,
    ticket: u64,
    since: Instant,
    good_at: Option<Instant>,
    settlement: Option<OpenCodeSettlement>,
}

impl Wait {
    fn ask(conversation: &str) -> Self {
        let ticket = opencode::request_confirmation(conversation);
        wake_opencode_mirror_refresh();
        Self {
            conversation: conversation.to_string(),
            ticket,
            since: Instant::now(),
            good_at: None,
            settlement: None,
        }
    }

    fn ask_again(&mut self) {
        self.ticket = opencode::request_confirmation(&self.conversation);
        wake_opencode_mirror_refresh();
    }
}

static WAITS: LazyLock<Mutex<HashMap<SessionKey, Wait>>> = LazyLock::new(Default::default);

/// CDXC:Coordinators 2026-12-30 WHY:
/// GitHub #3387: a long OpenCode history is read in the background, so when its thread's turn
/// ends the file on disk can still stand in the middle of that turn, or at the turn before. Its
/// newest line then went out as the final report, and the real one, written before the report was
/// recorded, counted as delivered for good. So a report waits for a complete read that began after
/// the turn's end was noticed. It never waits for ever: OpenCode may be gone, and a coordinator
/// must hear that its thread finished even when the words can't be read. Reads memory and the
/// file only; the asking is the background refresher's (`opencode_mirrors.rs`).
pub(in crate::server) fn opencode_file(
    session: &Value,
    key: &SessionKey,
    cut_off: bool,
) -> OpenCodeFile {
    if crate::acp::session_is_acp(session)
        || !crate::server::read_session_text(session, "agentId")
            .is_some_and(|id| crate::opencode_turn_activity::runs_opencode(&id))
    {
        return OpenCodeFile::Current;
    }
    let Ok(conversation) = opencode::session_id(session) else {
        return OpenCodeFile::Current;
    };
    let mut waits = WAITS.lock().unwrap_or_else(|e| e.into_inner());
    let wait = waits
        .entry(key.clone())
        .or_insert_with(|| Wait::ask(&conversation));
    if wait.conversation != conversation
        || wait
            .good_at
            .is_some_and(|good_at| good_at.elapsed() >= READ_GOOD_FOR)
    {
        *wait = Wait::ask(&conversation);
    }
    if wait.good_at.is_some() {
        return OpenCodeFile::Current;
    }
    let state = opencode::confirmation(&conversation, wait.ticket);
    let current = match state {
        Confirmation::Ended => true,
        // OpenCode goes on with a turn whose terminal sleeps: its real end is reported. The
        // refresher reads it again by itself when it ends.
        Confirmation::StillOpen { working: true } => {
            wait.since = Instant::now();
            return OpenCodeFile::Pending;
        }
        // Asleep in the middle of its turn, which is what the report says.
        Confirmation::StillOpen { working: false } => cut_off,
        Confirmation::Waiting { .. } => false,
        Confirmation::Forgotten => {
            wait.ask_again();
            false
        }
    };
    if current {
        wait.good_at = Some(Instant::now());
        wait.settlement = None;
        return OpenCodeFile::Current;
    }
    let unreachable = state == (Confirmation::Waiting { unreachable: true });
    let limit = if unreachable {
        UNREACHABLE_WAIT
    } else {
        READ_WAIT
    };
    if wait.since.elapsed() < limit {
        return OpenCodeFile::Pending;
    }
    // A complete read is there, only OpenCode never marked the turn as ended.
    if matches!(state, Confirmation::StillOpen { .. }) {
        wait.good_at = Some(Instant::now());
        return OpenCodeFile::Current;
    }
    // OpenCode went away after the turn's end was read.
    if let Some(ended) = unreachable
        .then(|| opencode::covered_turn_end(&conversation))
        .flatten()
    {
        wait.good_at = Some(Instant::now());
        wait.settlement = Some(OpenCodeSettlement::TurnEnd(ended));
        return OpenCodeFile::Current;
    }
    wait.settlement = Some(OpenCodeSettlement::Unread);
    OpenCodeFile::GaveUp
}

/// The thread works again, or its turn was settled without a report.
pub(in crate::server) fn forget_opencode_wait(key: &SessionKey) {
    WAITS.lock().unwrap_or_else(|e| e.into_inner()).remove(key);
}

/// Ends the wait of a reported turn. `None`: the report covers everything up to now.
pub(in crate::server) fn take_opencode_settlement(key: &SessionKey) -> Option<OpenCodeSettlement> {
    WAITS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(key)?
        .settlement
}

/// Lets a waiting report be `by` older.
#[cfg(test)]
pub(in crate::server) fn age_opencode_wait_for_test(key: &SessionKey, by: Duration) {
    if let Some(wait) = WAITS.lock().unwrap_or_else(|e| e.into_inner()).get_mut(key) {
        wait.since = wait.since.checked_sub(by).expect("the clock reaches back");
    }
}
