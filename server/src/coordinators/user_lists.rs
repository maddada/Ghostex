//! Coordinator threads are left out of the lists the user browses for their own sessions, and of
//! the search over everything.

use std::collections::HashSet;

use rusqlite::Connection;
use serde_json::Value;

use super::records::SessionKey;
use super::REMOTE_COORDINATOR_THREAD_KEY;
use crate::agents::subworker_links::OPENED_BY_AGENT_KEY;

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

impl ThreadSessions {
    /// True when the search over everything (Cmd+K), Previous Sessions and their message search
    /// leave `session` out.
    ///
    /// CDXC:QuickAccess 2026-12-26 DECISION:
    /// User: "We need to take out workers from command K search. Workers should never appear there and also from this Hey Ghostex feature. I shouldn't be seeing worker threads, also sub-workers. So both of those I should not be seeing in the list. Only top-level coordinators and sessions." So beside every worker and subworker (`contains`) it leaves out a coordinator that is another coordinator's thread, and a closed chat an agent opened that no record links to its opener (`OPENED_BY_AGENT_KEY`): one found again on disk after its session was deleted, or from before subworkers were recorded. One the user has open stands in the sidebar by itself, so it counts as theirs. `ghostex sessions search` still finds them all.
    /// SEE-ALSO: packages/gx-core/src/sidebar_view/view.rs (`SessionRow::is_users_own`, the open sessions of the desktop, the web build and Hey Ghostex), apps/mobile/app/src/contract/mobileSummary/session.ts (the phone's open sessions).
    pub fn left_out_of_search(&self, session: &Value) -> bool {
        let text = |key: &str| session.get(key).and_then(Value::as_str).unwrap_or_default();
        let key = (text("projectId").to_string(), text("sessionId").to_string());
        if self.coordinators.contains(&key) {
            return self.threads.contains(&key);
        }
        let opened_by_agent = session
            .get("runtimeSettings")
            .and_then(|runtime| runtime.get(OPENED_BY_AGENT_KEY))
            .and_then(Value::as_bool)
            == Some(true);
        opened_by_agent && !matches!(text("lifecycleState"), "running" | "sleeping")
            || self.contains(session)
    }

    /// Every session here that `left_out_of_search` leaves out.
    pub fn all_left_out_of_search(db: &Connection) -> rusqlite::Result<HashSet<SessionKey>> {
        let this = Self::read(db);
        let mut left_out: HashSet<SessionKey> = this.threads.clone();
        let settings = [
            REMOTE_COORDINATOR_THREAD_KEY,
            super::records::STARTED_BY_COORDINATOR_KEY,
            crate::agents::codex_lean::COORDINATOR_THREAD_KEY,
            crate::agents::subworker_links::REMOTE_SUBWORKER_KEY,
            OPENED_BY_AGENT_KEY,
        ]
        .map(|key| format!("'{key}', json(runtimeSettingsJson -> '$.{key}')"))
        .join(", ");
        // This runs at every key press. The recorded threads are most of a coordinator user's
        // sessions, and reading their settings only to leave them out took most of its time.
        let mut statement = db.prepare_cached(&format!(
            "SELECT projectId, sessionId, lifecycleState,
                    CASE WHEN json_valid(runtimeSettingsJson) THEN json_object({settings}) END
             FROM sessions
             WHERE NOT EXISTS (
                 SELECT 1 FROM coordinator_threads thread
                 WHERE thread.projectId = sessions.projectId
                   AND thread.sessionId = sessions.sessionId
             )"
        ))?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            let key: SessionKey = (row.get(0)?, row.get(1)?);
            if this.threads.contains(&key) {
                continue;
            }
            let runtime = row
                .get_ref(3)?
                .as_str()
                .ok()
                .and_then(|settings| serde_json::from_str::<Value>(settings).ok());
            let session = serde_json::json!({
                "projectId": key.0,
                "sessionId": key.1,
                "lifecycleState": row.get::<_, String>(2)?,
                "runtimeSettings": runtime,
            });
            if this.left_out_of_search(&session) {
                left_out.insert(key);
            }
        }
        Ok(left_out)
    }
}

/// True when the session's own settings say a coordinator started it as a thread: one on another
/// computer (`remoteCoordinatorThreadOf`), `startedByCoordinator`, or `coordinator start-thread`
/// (`coordinatorThread`) (CDXC:Coordinators 2026-12-27 SAF-6).
pub fn started_as_thread(session: &Value) -> bool {
    let runtime = session.get("runtimeSettings");
    let setting = |name: &str| runtime.and_then(|runtime| runtime.get(name));
    setting(REMOTE_COORDINATOR_THREAD_KEY)
        .and_then(Value::as_str)
        .is_some_and(|coordinator| !coordinator.trim().is_empty())
        || setting(super::records::STARTED_BY_COORDINATOR_KEY).is_some_and(|started| {
            started.as_bool() == Some(true)
                || started.as_str().is_some_and(|s| !s.trim().is_empty())
                || started
                    .get("coordinatorSessionId")
                    .and_then(Value::as_str)
                    .is_some_and(|s| !s.trim().is_empty())
        })
        || setting(crate::agents::codex_lean::COORDINATOR_THREAD_KEY).and_then(Value::as_bool)
            == Some(true)
}
