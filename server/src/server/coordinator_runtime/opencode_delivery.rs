//! Whether an OpenCode thread's file on disk already holds the end of the turn being reported.

use std::sync::LazyLock;

use super::*;
use crate::session_chat_opencode::{self as opencode, Confirmation};

/// How long a finished turn waits for its read while OpenCode answers.
const READ_WAIT: Duration = Duration::from_secs(5 * 60);
/// The same from when OpenCode stopped answering (closed, updated, removed).
const UNREACHABLE_WAIT: Duration = Duration::from_secs(60);
/// How long a turn OpenCode goes on with while its terminal sleeps is waited for.
const WORKING_WAIT: Duration = Duration::from_secs(30 * 60);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::server) enum OpenCodeFile {
    /// The file holds the turn's end (or the thread is no OpenCode terminal).
    Current,
    /// Its read is still on the way: report on a later pass.
    Pending,
    /// It did not come in time: report the turn as finished without its words.
    GaveUp,
}

/// Up to where a report counts as delivered, where that is not the moment it went out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::server) enum OpenCodeSettlement {
    /// Nothing was read, so what the thread wrote is still news for its next report.
    Unread,
    /// The file, up to the end (ms) of the newest turn it is known to hold.
    TurnEnd(i64),
}

struct Wait {
    conversation: String,
    ticket: u64,
    since: Instant,
    /// Since when OpenCode was found to go on with the turn.
    working_since: Option<Instant>,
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
            working_since: None,
            settlement: None,
        }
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
///
/// `reported_ms`: up to when the thread's replies were reported. A file that holds no later turn's
/// end is not taken for an OpenCode that is gone.
pub(in crate::server) fn opencode_file(
    session: &Value,
    key: &SessionKey,
    reported_ms: Option<i64>,
    cut_off: bool,
) -> OpenCodeFile {
    let Some(conversation) = opencode_conversation(session) else {
        return OpenCodeFile::Current;
    };
    let mut waits = WAITS.lock().unwrap_or_else(|e| e.into_inner());
    let wait = waits
        .entry(key.clone())
        .or_insert_with(|| Wait::ask(&conversation));
    if wait.conversation != conversation {
        *wait = Wait::ask(&conversation);
    }
    let is_news = |ended: &i64| reported_ms.is_none_or(|reported| *ended > reported);
    wait.settlement = None;
    match opencode::confirmation(&conversation, wait.ticket) {
        Confirmation::Ended { at } => {
            // A turn that ran after this read stays news for the next report.
            wait.settlement = at.filter(is_news).map(OpenCodeSettlement::TurnEnd);
            OpenCodeFile::Current
        }
        // OpenCode goes on with a turn whose terminal sleeps: its real end is reported. The
        // refresher reads it again by itself when it ends.
        Confirmation::StillOpen { working: true } => {
            let working_since = *wait.working_since.get_or_insert_with(Instant::now);
            if working_since.elapsed() >= WORKING_WAIT {
                return OpenCodeFile::Current;
            }
            wait.since = Instant::now();
            OpenCodeFile::Pending
        }
        // Stopped in the middle of its turn (its terminal sleeps, or it waits for an answer there),
        // which is what the report says; or OpenCode never marked the turn's end.
        Confirmation::StillOpen { working: false } => {
            if cut_off || wait.since.elapsed() >= READ_WAIT {
                OpenCodeFile::Current
            } else {
                OpenCodeFile::Pending
            }
        }
        Confirmation::Waiting { unreachable_since } => {
            let given_up = match unreachable_since {
                Some(since) => since.max(wait.since).elapsed() >= UNREACHABLE_WAIT,
                None => wait.since.elapsed() >= READ_WAIT,
            };
            if !given_up {
                return OpenCodeFile::Pending;
            }
            // OpenCode went away after this turn's end was read, not only the one before.
            if let Some(ended) = unreachable_since
                .and_then(|_| opencode::covered_turn_end(&conversation))
                .filter(is_news)
            {
                wait.settlement = Some(OpenCodeSettlement::TurnEnd(ended));
                return OpenCodeFile::Current;
            }
            wait.settlement = Some(OpenCodeSettlement::Unread);
            OpenCodeFile::GaveUp
        }
        Confirmation::Forgotten => {
            wait.ticket = opencode::request_confirmation(&conversation);
            wake_opencode_mirror_refresh();
            OpenCodeFile::Pending
        }
    }
}

/// The conversation of a session whose OpenCode runs in a terminal.
pub(super) fn opencode_conversation(session: &Value) -> Option<String> {
    if crate::acp::session_is_acp(session)
        || !crate::server::read_session_text(session, "agentId")
            .is_some_and(|id| crate::opencode_turn_activity::runs_opencode(&id))
    {
        return None;
    }
    opencode::session_id(session).ok()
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
        let earlier = |at: Instant| at.checked_sub(by).expect("the clock reaches back");
        wait.since = earlier(wait.since);
        wait.working_since = wait.working_since.map(earlier);
    }
}
