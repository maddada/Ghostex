//! The record of every model change in a chat, so the chat can say "Model changed from Opus 5.6 to
//! Haiku 5.5" where it happened, whoever changed it.
//!
//! CDXC:SessionChat 2026-12-25 WHY:
//! A coordinator ran on Haiku for 14 hours and nobody saw it (the user's decision is on `packages/gx-chat-core/src/transcript/model_change.rs`). No agent records which model a chat left: Claude writes "Set model to Haiku 5.5" for a `/model`, the others write nothing, and a limit's or an agent's own switch shows only in the status line. So gxserver keeps the last model each session was known to run and records a change when a pick applied, or when the agent's live reading names another model. The record is one row of the chat's command archive (session_chat_local_command.rs), so every read path already places it; Claude's own row is given the record instead of a second row beside it.
//! A reading counts only once it has held for [`SETTLES_AFTER`]: the status line still names the old model for a few seconds after a pick, and a screen caught mid-repaint would otherwise write a change that never happened. Only live readings count, never the transcript's last reply, which names the old model until the next answer.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use ghostex_gx_chat_core::transcript::model_change::{model_moved_to, same_model, MODEL_CHANGE};
use serde_json::{json, Value};

use crate::agent_model_pins::ModelPin;
use crate::server::AppState;
use crate::session_chat::{SessionChatCustomMessage, SessionChatMessage};
use crate::session_chat_local_command::SessionChatLocalCommand;

const SETTLES_AFTER: Duration = Duration::from_secs(8);
/// How far apart a pick and the agent's own row for it can be.
const PICK_WINDOW_MS: i64 = 60_000;
const MAX_SESSIONS: usize = 4_000;

/// The model a session is known to run, and another one its status line names since when.
struct Known {
    agent: String,
    pin: ModelPin,
    other: Option<(ModelPin, Instant)>,
}

#[derive(Clone, Debug, PartialEq)]
struct Change {
    from: ModelPin,
    to: ModelPin,
}

impl Known {
    /// Takes a live reading, and says when it settles as a change.
    fn read(&mut self, pin: ModelPin, now: Instant) -> Option<Change> {
        if same(&self.agent, &self.pin, &pin) {
            self.other = None;
            if pin.effort.is_some() {
                self.pin.effort = pin.effort;
            }
            return None;
        }
        match &self.other {
            Some((other, since)) if same(&self.agent, other, &pin) => {
                if now.duration_since(*since) < SETTLES_AFTER {
                    return None;
                }
                Some(self.move_to(pin))
            }
            _ => {
                self.other = Some((pin, now));
                None
            }
        }
    }

    fn move_to(&mut self, pin: ModelPin) -> Change {
        self.other = None;
        Change {
            from: std::mem::replace(&mut self.pin, pin.clone()),
            to: pin,
        }
    }
}

/// The model list calls the model a pick knows as "opus" the "Opus 5.6" a status line shows.
fn same(agent: &str, left: &ModelPin, right: &ModelPin) -> bool {
    let name = |pin: &ModelPin| crate::agent_model_follow::model_label(agent, &pin.model);
    same_model(&left.model, &right.model) || same_model(&name(left), &name(right))
}

fn known() -> &'static Mutex<HashMap<String, Known>> {
    static KNOWN: OnceLock<Mutex<HashMap<String, Known>>> = OnceLock::new();
    KNOWN.get_or_init(Default::default)
}

/// Runs `change` on what is known of the session. A first sight, or another agent in the chat,
/// starts from the model remembered across gxserver restarts, else from `pin` itself.
fn with_known(
    project_id: &str,
    session_id: &str,
    agent: &str,
    pin: &ModelPin,
    change: impl FnOnce(&mut Known) -> Option<Change>,
) -> Option<Change> {
    // One name per agent, whichever of its names the caller has.
    let agent = crate::agent_model_pins::pin_family(agent).unwrap_or(agent);
    let key = format!("{project_id}:{session_id}");
    let mut sessions = known().lock().ok()?;
    if sessions.len() > MAX_SESSIONS {
        sessions.clear();
    }
    let known = sessions.entry(key).or_insert_with(|| Known {
        agent: agent.to_string(),
        pin: crate::agent_model_pins::last_session_model(project_id, session_id, agent)
            .unwrap_or_else(|| pin.clone()),
        other: None,
    });
    if known.agent != agent {
        *known = Known {
            agent: agent.to_string(),
            pin: pin.clone(),
            other: None,
        };
        return None;
    }
    change(known)
}

/// A live reading of the session's model, from the status line or the screen.
pub(crate) fn observe(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    agent: Option<&str>,
    detected: &crate::session_chat_options::SessionChatTerminalDetection,
) {
    let Some(agent) = agent.map(str::trim).filter(|agent| !agent.is_empty()) else {
        return;
    };
    let Some(pin) = crate::agent_model_pins::live_reading(detected) else {
        return;
    };
    let change = with_known(project_id, session_id, agent, &pin, |known| {
        known.read(pin.clone(), Instant::now())
    });
    if let Some(change) = change {
        record(
            state, project_id, session_id, agent, change, "session", false, false,
        );
    }
}

/// A pick that applied. Called before the pick is remembered as the session's last model.
pub(crate) fn picked(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    agent: &str,
    pin: &ModelPin,
    session_only: bool,
    default_kept: bool,
) {
    let change = with_known(project_id, session_id, agent, pin, |known| {
        if same(&known.agent, &known.pin, pin) {
            known.other = None;
            if pin.effort.is_some() {
                known.pin.effort = pin.effort.clone();
            }
            return None;
        }
        Some(known.move_to(pin.clone()))
    });
    if let Some(change) = change {
        let scope = if session_only { "session" } else { "default" };
        record(
            state,
            project_id,
            session_id,
            agent,
            change,
            scope,
            true,
            default_kept,
        );
    } else if default_kept {
        let notice = crate::session_chat_codex_picker::codex_default_kept_notice(
            pin.effort.as_deref().unwrap_or_default(),
        );
        record_status_note(state, project_id, session_id, notice);
    }
}

fn record_status_note(state: &AppState, project_id: &str, session_id: &str, notice: String) {
    let (state, project_id, session_id) = (
        state.clone(),
        project_id.to_string(),
        session_id.to_string(),
    );
    let Ok(runtime) = tokio::runtime::Handle::try_current() else {
        return;
    };
    runtime.spawn(async move {
        let stored = {
            let (state, project_id, session_id) =
                (state.clone(), project_id.clone(), session_id.clone());
            tokio::task::spawn_blocking(move || {
                let db = crate::storage::open_gxserver_database(&state.paths).ok()?;
                let session = crate::domain::DomainRepository::new(&db, &state.metadata.server_id)
                    .get_session(&project_id, &session_id)
                    .ok()
                    .flatten()?;
                let row =
                    crate::session_chat_local_command::prepare_status_note(&session, &notice)?;
                crate::session_chat_local_command::persist_session_chat_local_command(
                    &project_id,
                    &session_id,
                    &row,
                )
            })
            .await
        };
        if matches!(stored, Ok(Some(()))) {
            crate::session_chat_follower::request_session_chat_resnapshot(
                &state,
                &project_id,
                &session_id,
            );
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn record(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    agent: &str,
    change: Change,
    scope: &'static str,
    picked: bool,
    default_kept: bool,
) {
    let agent = crate::agent_model_pins::pin_family(agent).unwrap_or(agent);
    let name = |pin: &ModelPin| crate::agent_model_follow::model_label(agent, &pin.model);
    let mut details = json!({
        "fromName": name(&change.from),
        "toName": name(&change.to),
        "from": change.from.model,
        "fromEffort": change.from.effort,
        "to": change.to.model,
        "toEffort": change.to.effort,
        "scope": scope,
        "picked": picked,
    });
    if default_kept {
        details["defaultKept"] = json!(true);
    }
    let (state, project_id, session_id) = (
        state.clone(),
        project_id.to_string(),
        session_id.to_string(),
    );
    let Ok(runtime) = tokio::runtime::Handle::try_current() else {
        return;
    };
    runtime.spawn(async move {
        let stored = {
            let (state, project_id, session_id) =
                (state.clone(), project_id.clone(), session_id.clone());
            tokio::task::spawn_blocking(move || store(&state, &project_id, &session_id, details))
                .await
        };
        if !matches!(stored, Ok(Some(()))) {
            return;
        }
        // Claude writes its own row for a pick around the same moment. The first look gives it
        // time to land, so the line is not drawn twice; the second catches a late one.
        for wait in [1_500, 5_000] {
            tokio::time::sleep(Duration::from_millis(wait)).await;
            crate::session_chat_follower::request_session_chat_resnapshot(
                &state,
                &project_id,
                &session_id,
            );
        }
    });
}

/// BLOCKING. A chat with nothing said in it yet has no line: its model is still being chosen.
fn store(state: &AppState, project_id: &str, session_id: &str, details: Value) -> Option<()> {
    let db = crate::storage::open_gxserver_database(&state.paths).ok()?;
    let session = crate::domain::DomainRepository::new(&db, &state.metadata.server_id)
        .get_session(project_id, session_id)
        .ok()
        .flatten()?;
    let mut row = crate::session_chat_local_command::prepare_session_chat_local_command("/model")?;
    row.model_change = Some(details);
    crate::session_chat_local_command::anchor_session_chat_local_command(&mut row, &session);
    if row
        .anchor_message_id
        .as_deref()
        .unwrap_or_default()
        .is_empty()
    {
        return None;
    }
    crate::session_chat_local_command::persist_session_chat_local_command(
        project_id, session_id, &row,
    )
}

/// Where the agent's own row for `row` is in `messages`. `after` is when the change before it was.
fn own_row(
    messages: &[SessionChatMessage],
    row: &SessionChatLocalCommand,
    after: i64,
) -> Option<usize> {
    let details = row.model_change.as_ref()?;
    let (to, to_name) = (details["to"].as_str()?, details["toName"].as_str());
    let earliest = if details["picked"] == true {
        after.max(row.sent_at_ms - PICK_WINDOW_MS)
    } else {
        after
    };
    messages.iter().rposition(|message| {
        message
            .timestamp
            .is_some_and(|at| at > earliest && at <= row.sent_at_ms + PICK_WINDOW_MS)
            && message
                .custom_message
                .as_ref()
                .is_none_or(|custom| custom.custom_type != MODEL_CHANGE)
            && moved_to(message).is_some_and(|name| {
                same_model(&name, to) || to_name.is_some_and(|to| same_model(&name, to))
            })
    })
}

fn moved_to(message: &SessionChatMessage) -> Option<String> {
    let may = message.custom_message.is_some()
        || crate::session_chat_decode_claude::message_text(message)
            .trim_start()
            .starts_with("<local-command-stdout");
    if !may {
        return None;
    }
    let message = serde_json::to_value(message).ok()?;
    model_moved_to(&serde_json::from_value(message).ok()?)
}

/// Whether the page holds the agent's own row for this change, wherever the change is anchored.
pub(crate) fn has_own_row(messages: &[SessionChatMessage], row: &SessionChatLocalCommand) -> bool {
    own_row(messages, row, i64::MIN).is_some()
}

/// Gives the agent's own row the record of the change. False when it wrote none, and the change
/// needs a row of its own.
pub(crate) fn mark_own_row(
    messages: &mut [SessionChatMessage],
    row: &SessionChatLocalCommand,
    after: i64,
) -> bool {
    let Some(at) = own_row(messages, row, after) else {
        return false;
    };
    let change = row.model_change.clone().unwrap_or_default();
    match messages[at].custom_message.as_mut() {
        // Claude's own record of a refusal keeps its reason, and takes the levels.
        Some(custom) => {
            if let Some(details) = custom.details.as_mut() {
                for key in ["fromEffort", "toEffort", "scope"] {
                    details[key] = change[key].clone();
                }
            }
        }
        None => messages[at].custom_message = Some(custom_message(change)),
    }
    true
}

pub(crate) fn custom_message(change: Value) -> SessionChatCustomMessage {
    SessionChatCustomMessage {
        custom_type: MODEL_CHANGE.to_string(),
        details: Some(change),
    }
}
