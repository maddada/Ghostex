//! Coordinator threads are left out of the lists the user browses for their own sessions.

use std::collections::HashSet;

use rusqlite::Connection;
use serde_json::Value;

use super::records::SessionKey;
use super::REMOTE_COORDINATOR_THREAD_KEY;

/// The sessions on this computer that a coordinator started or took as a thread, read once per
/// list, so a list can leave them out.
///
/// CDXC:Coordinators 2026-12-05 DECISION: User (Q575): "we need to make sure that workers aren't shown in "closed sessions" list or when searching for a session they need to be fully ignored since they aren't launched by the user themselves". A thread is a session with a thread record here (its coordinator is on this computer), or one a coordinator on another computer started here (`remoteCoordinatorThreadOf`), or one started as a thread (`coordinatorThread`). A coordinator is never one: the user starts it, so it stays in every list. Coordinators still reach their closed threads by ref: `ghostex agents`/`coordinator` verbs list with `includeStopped` (ghostex_cli/selector.rs, CDXC:Coordinators 2026-10-01), and a Previous Sessions query that is a thread's own session id still finds it, which is how the restore of a thread, `coordinator reopen` and session links look a closed session up (previous_session_restore.rs, open_conversation.rs, the desktop's session_deep_link.rs), older clients included.
/// SEE-ALSO: server/src/presentation/snapshot.rs (`list_previous_sessions_with_chat_matches`, Previous Sessions and session search for every client).
pub struct ThreadSessions {
    threads: HashSet<SessionKey>,
    coordinators: HashSet<SessionKey>,
}

impl ThreadSessions {
    pub fn read(db: &Connection) -> Self {
        let keys = |sql: &str| -> HashSet<SessionKey> {
            db.prepare(sql)
                .and_then(|mut statement| {
                    statement
                        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
                        .collect::<Result<HashSet<SessionKey>, _>>()
                })
                .unwrap_or_default()
        };
        Self {
            // Subworkers too (CDXC:SubworkerSessions 2026-12-24 in agents/subworker_links/mod.rs).
            threads: keys(
                "SELECT projectId, sessionId FROM coordinator_threads UNION SELECT projectId, sessionId FROM subworker_links WHERE serverId = ''",
            ),
            coordinators: keys("SELECT projectId, sessionId FROM coordinators"),
        }
    }

    pub fn is_coordinator(&self, key: &SessionKey) -> bool {
        self.coordinators.contains(key)
    }

    /// True when `session` (a session row or a search row) is a coordinator's thread.
    pub fn contains(&self, session: &Value) -> bool {
        let text = |key: &str| {
            session
                .get(key)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        let key = (text("projectId"), text("sessionId"));
        if self.coordinators.contains(&key) {
            return false;
        }
        if self.threads.contains(&key) {
            return true;
        }
        started_as_thread(session)
            || crate::agents::subworker_links::remote_opener_of(session).is_some()
    }
}

/// True when the session's own settings say a coordinator started it as a thread: one on another
/// computer (`remoteCoordinatorThreadOf`) or `coordinator start-thread` (`coordinatorThread`).
pub fn started_as_thread(session: &Value) -> bool {
    let runtime = session.get("runtimeSettings");
    let setting = |name: &str| runtime.and_then(|runtime| runtime.get(name));
    setting(REMOTE_COORDINATOR_THREAD_KEY)
        .and_then(Value::as_str)
        .is_some_and(|coordinator| !coordinator.trim().is_empty())
        || setting(crate::agents::codex_lean::COORDINATOR_THREAD_KEY).and_then(Value::as_bool)
            == Some(true)
}
