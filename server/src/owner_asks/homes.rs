//! Whose Inbox shows a request: the coordinator that owns the thread that asked (or the Lead chat it
//! is linked under), else the chat that asked.

use ghostex_gx_protocol::approval::{ApprovalRequest, ApprovalRequester, SensitiveAction};
use rusqlite::Connection;
use serde_json::Value;

use crate::coordinators::{self, SessionKey};
use crate::domain::DomainRepository;
use crate::server::AppState;

/// A chat whose Inbox shows a request.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Home {
    pub(crate) chat: SessionKey,
    /// The names of the threads that wait, without the chat itself.
    pub(crate) threads: Vec<String>,
}

/// The chat whose Inbox shows what `asker` asks the user for.
pub(crate) fn home_chat(state: &AppState, db: &Connection, asker: &SessionKey) -> SessionKey {
    Chats {
        db,
        repository: DomainRepository::new(db, state.metadata.server_id.as_str()),
    }
    .home_of(asker)
}

pub(super) struct Chats<'a> {
    pub(super) db: &'a Connection,
    pub(super) repository: DomainRepository<'a>,
}

impl Chats<'_> {
    /// The session's row, unless it was closed. `Err` when it can't be read.
    fn open(&self, chat: &SessionKey) -> Result<Option<Value>, ()> {
        let session = self
            .repository
            .get_session(&chat.0, &chat.1)
            .map_err(|_| ())?;
        Ok(session.filter(|session| session["lifecycleState"] != "stopped"))
    }

    fn home_of(&self, asker: &SessionKey) -> SessionKey {
        let thread = coordinators::read_thread(self.db, &asker.0, &asker.1)
            .ok()
            .flatten()
            .filter(|thread| !thread.is_resolved());
        let owner = match thread {
            Some(thread) => Some(thread.coordinator_key()),
            None => crate::agents::lead_links::read_lead_link(self.db, &asker.0, &asker.1)
                .ok()
                .flatten()
                .map(|link| link.lead_key()),
        };
        owner
            .filter(|owner| matches!(self.open(owner), Ok(Some(_))))
            .filter(|owner| !coordinators::is_v1_silenced(self.db, owner))
            .unwrap_or_else(|| asker.clone())
    }

    /// Whether `asker` no longer waits: its chat was closed, or its thread was marked done after it
    /// asked.
    pub(super) fn is_gone(&self, request: &ApprovalRequest, asker: &ApprovalRequester) -> bool {
        let Some((project_id, session_id)) = asker.chat() else {
            return false;
        };
        match self.open(&(project_id.to_string(), session_id.to_string())) {
            Err(()) => return false,
            Ok(None) => return true,
            Ok(Some(_)) => {}
        }
        // The thread went on without this step long ago; it is the user who has yet to see it.
        if matches!(
            request.action,
            SensitiveAction::AutopilotHeldStep | SensitiveAction::OutsideAppMessage
        ) {
            return false;
        }
        let asked_at = asker.asked_at_ms.unwrap_or(request.created_at_ms);
        coordinators::read_thread(self.db, project_id, session_id)
            .ok()
            .flatten()
            .filter(|thread| thread.is_resolved())
            .and_then(|thread| {
                chrono::DateTime::parse_from_rfc3339(thread.close_stamp()?)
                    .ok()
                    .map(|at| at.timestamp_millis())
            })
            .is_some_and(|closed| closed >= asked_at as i64)
    }

    /// In the order they asked.
    pub(super) fn homes(&self, request: &ApprovalRequest) -> Vec<Home> {
        let mut homes: Vec<Home> = Vec::new();
        for asker in request.askers() {
            let Some((project_id, session_id)) = asker.chat() else {
                continue;
            };
            let asker_chat = (project_id.to_string(), session_id.to_string());
            let chat = self.home_of(&asker_chat);
            let name = (chat != asker_chat).then(|| self.name_of(&asker_chat, &asker.label));
            let at = homes.iter().position(|home| home.chat == chat);
            let home = match at {
                Some(at) => &mut homes[at],
                None => {
                    homes.push(Home {
                        chat,
                        threads: Vec::new(),
                    });
                    homes.last_mut().expect("just pushed")
                }
            };
            home.threads.extend(name);
        }
        homes
    }

    /// The name the user knows the chat by now; the one it asked under when it can't be read.
    fn name_of(&self, chat: &SessionKey, asked_as: &str) -> String {
        self.open(chat)
            .ok()
            .flatten()
            .map(|session| coordinators::session_title_of(&session).trim().to_string())
            .filter(|title| !title.is_empty())
            .unwrap_or_else(|| asked_as.to_string())
    }
}
