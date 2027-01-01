//! Why an Antigravity turn failed: the row that closes it in the chat, and, on a Native chat whose
//! last turn failed, the card that says what to do (Google asking the user to verify their account, a
//! usage limit, or any other error).
//!
//! CDXC:AgentProviders 2026-11-29 DECISION:
//! User, on the agent GUI comparison page (W1264, item 6): show "the Google account-verification link on a failed turn". On the mockup page (Q5523, Q5524) the user picked the notice card above the chat box, with a button the user presses once they are back: "tell the user what to do after they finish from the browser please.. and button isn't try again should be called something else when they come back from browser that indicates". So the card says to come back and press the button, the button is "I've verified, continue", and it sends "Continue" as the user's next message; nothing is sent until it is pressed.
//!
//! CDXC:AgentProviders 2026-11-29 WHY:
//! agy reports a failed model call as an ordinary reply and ends the turn normally, so nothing in the ACP stream says the turn failed or why. Its session database does: `conversations/<id>.db` (SQLite, one row per step in `steps`) ends that turn with an error step (`step_type` 17, `CORTEX_STEP_TYPE_ERROR_MESSAGE`) whose payload starts with the error text, and for a Google account that must be verified that text holds Google's own error body:
//!
//! ```text
//! {"error": {"code": 403, "status": "PERMISSION_DENIED", "details": [{
//!   "@type": "type.googleapis.com/google.rpc.ErrorInfo",
//!   "domain": "cloudcode-pa.googleapis.com", "reason": "VALIDATION_REQUIRED",
//!   "metadata": {"validation_url": "https://accounts.google.com/…"}}]}}
//! ```
//!
//! (the step type, the payload's layout and the error's shape are the ones the open source agent GUI the user compared Ghostex with reads; no failed turn was recorded here, since the user allowed no real agy run for it). The notice is read from the database's last step each time, never remembered: the next turn's first step ends it, also across a restart. The database is opened read-only and never written; a database in write-ahead-log mode without its `-shm` file is read only when it has no `-wal` either (as immutable), because a read-only open would otherwise create the `-shm` beside agy's file (CDXC:Deps 2026-11-21 in session_chat_status_line.rs).
//!
//! CDXC:AgentProviders 2026-12-24 WHY:
//! GitHub #2146: a usage limit ends a turn the same way, and agy's plain step log
//! (`transcript_full.jsonl`), which the chat is read from, never gets the error step. So a Native chat
//! that ran out showed no limit card and stayed on "Thinking" for good, with nothing after the user's
//! message to end the turn. The error steps are read here for both: the mirror writes each as the
//! turn's closing row (session_chat_antigravity_mirror.rs), and `usage_limit` makes the card a
//! Terminal chat gets from the same words on its screen. Read from agy 1.6.3's own database: the
//! payload's field 24.3 holds a title (1) and the error (2), and the step's `metadata` starts with the
//! time it was written. agy prints the title, or the error when the title is only "Agent execution
//! terminated due to error." Those words are raw output, so the closing row says what happened in
//! plain ones and the card keeps agy's under Details.
//!
//! CDXC:Security 2026-11-29 WHY:
//! The link comes out of a file an agent's process wrote, and the card tells the user to open it to verify their Google account, so only an `https` link on `accounts.google.com` is shown, the host Google's own error names and the one the sign-in code takes (agent_sign_in.rs). Any other link is left out and the card only says what happened. The first build took every google.com subdomain; the delta review of PR #885 showed that lets through pages anyone can publish (Google Sites, Apps Script, Forms) and redirects (`www.google.com/url?q=…`).
//!
//! CDXC:Security 2026-11-30 WHY:
//! "I've verified, continue" puts the word "Continue" into the chat as the user's own message, so only the user may press it: the delta review of PR #885 sent it with one session's token for another chat, which read a bare "Continue" without the "Message from another agent" block every agent's message gets (session_chat_send/sender_mark.rs). The answer route takes it only from one of the user's own devices (session_chat_send/answer_http.rs), and `answer_continue` sends only while this card is showing on a Native Antigravity chat.
//! SEE-ALSO: server/src/session_chat_options/detection.rs (`acp_terminal_notice` shows them), server/src/session_chat_antigravity_mirror.rs (`antigravity_app_data_dir`).

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

use chrono::{DateTime, SecondsFormat, Utc};
use rusqlite::{Connection, OpenFlags};
use serde_json::Value;

use crate::accounts::history_antigravity::{field_bytes, field_varint};
use crate::lru_map::LruMap;
use crate::session_chat_antigravity_mirror::{
    antigravity_app_data_dir_for, is_safe_antigravity_session_id,
};
use crate::session_chat_notice::{
    SessionChatTerminalNotice, SessionChatTerminalNoticeAction,
    SessionChatTerminalNoticeActionKind, SessionChatTerminalNoticeSeverity,
    SessionChatTerminalNoticeSource, SESSION_CHAT_NOTICE_AGENT_ERROR,
    SESSION_CHAT_NOTICE_USAGE_LIMIT,
};
use crate::session_chat_status_line::{immutable_uri, side_file};

/// The notice's kind. Clients draw a kind they do not know from its severity and text.
pub(crate) const VERIFICATION_NOTICE_KIND: &str = "accountVerification";

/// The "I've verified, continue" button's id, answered as `restartAgent` like every notice button
/// gxserver runs itself (session_chat_agent_restart.rs).
pub(crate) const ACTION_CONTINUE: &str = "continueAfterVerification";
/// What that button sends as the user's next message.
const CONTINUE_MESSAGE: &str = "Continue";

/// `CORTEX_STEP_TYPE_ERROR_MESSAGE` in agy's step log.
const ERROR_STEP_TYPE: i64 = 17;
/// An error step holds its words and a stack trace; anything larger is not one.
const MAX_ERROR_PAYLOAD_BYTES: i64 = 1024 * 1024;
/// Where a step's payload holds its error, and what is in it.
const ERROR_FIELD: [u32; 2] = [24, 3];
const ERROR_TITLE_FIELD: u32 = 1;
const ERROR_TEXT_FIELD: u32 = 2;
/// The title agy gives an error it has no better words for; it prints the error's own text then.
const GENERIC_ERROR_TITLE: &str = "Agent execution terminated due to error.";
const MAX_URL_CHARS: usize = 2048;
const MAX_CACHED: usize = 256;

/// What a conversation's database looked like when it was read: detection and the mirror ask about
/// once a second while a chat is open.
#[derive(Clone, PartialEq)]
pub(crate) struct Stamp {
    database: (u64, Option<SystemTime>),
    log: Option<(u64, Option<SystemTime>)>,
}

/// Google asked for the account to be verified; the link is `Some` when it gave a usable one.
#[derive(Clone)]
struct Verification {
    url: Option<String>,
}

/// A turn agy ended with an error.
#[derive(Clone, PartialEq)]
pub(crate) struct StepError {
    pub(crate) step_index: u64,
    /// What agy prints for it.
    text: String,
    /// The error itself, when `text` is only its title.
    full_text: String,
    pub(crate) at: DateTime<Utc>,
}

/// The reason a conversation's last turn failed.
#[derive(Clone)]
enum FailedTurn {
    Verification(Verification),
    Error(SessionChatTerminalNotice),
}

static LAST_READ: Mutex<Option<LruMap<PathBuf, (Stamp, Option<FailedTurn>)>>> = Mutex::new(None);

fn file_stamp(path: &Path) -> Option<(u64, Option<SystemTime>)> {
    let meta = std::fs::metadata(path).ok()?;
    meta.is_file().then(|| (meta.len(), meta.modified().ok()))
}

fn database_path(conversation_id: &str) -> Option<PathBuf> {
    is_safe_antigravity_session_id(conversation_id).then(|| {
        antigravity_app_data_dir_for(conversation_id)
            .join("conversations")
            .join(format!("{conversation_id}.db"))
    })
}

fn stamp(database: &Path) -> Option<Stamp> {
    Some(Stamp {
        database: file_stamp(database)?,
        log: file_stamp(&side_file(database, "-wal")),
    })
}

/// The stamp of a conversation's database, or `None` when it has none.
pub(crate) fn database_stamp(conversation_id: &str) -> Option<Stamp> {
    stamp(&database_path(conversation_id)?)
}

/// The database, read-only.
fn open_database(database: &Path) -> Option<Connection> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let connection = if side_file(database, "-shm").exists() {
        Connection::open_with_flags(database, flags).ok()?
    } else if side_file(database, "-wal").exists() {
        return None;
    } else {
        Connection::open_with_flags(immutable_uri(database)?, flags | OpenFlags::SQLITE_OPEN_URI)
            .ok()?
    };
    let _ = connection.busy_timeout(Duration::from_millis(100));
    Some(connection)
}

fn step_error(step_index: u64, payload: &[u8], metadata: &[u8]) -> Option<StepError> {
    let error = field_bytes(payload, &ERROR_FIELD)?;
    let text = |field: u32| {
        field_bytes(error, &[field])
            .map(|bytes| String::from_utf8_lossy(bytes).trim().to_string())
            .filter(|text| !text.is_empty())
    };
    let title = text(ERROR_TITLE_FIELD);
    let full_text = text(ERROR_TEXT_FIELD)
        .or_else(|| title.clone())
        .unwrap_or_default();
    let shown = title
        .filter(|title| title != GENERIC_ERROR_TITLE)
        .unwrap_or_else(|| full_text.clone());
    if shown.is_empty() {
        return None;
    }
    let written = field_bytes(metadata, &[1])?;
    let at = DateTime::from_timestamp(
        i64::try_from(field_varint(written, 1)?).ok()?,
        u32::try_from(field_varint(written, 2).unwrap_or(0)).ok()?,
    )?;
    Some(StepError {
        step_index,
        text: shown,
        full_text,
        at,
    })
}

/// The conversation's error steps, oldest first; `None` when its database cannot be read now.
pub(crate) fn step_errors(conversation_id: &str) -> Option<Vec<StepError>> {
    let connection = open_database(&database_path(conversation_id)?)?;
    let mut statement = connection
        .prepare(
            "SELECT idx, step_payload, metadata FROM steps \
             WHERE step_type = ?1 AND length(step_payload) <= ?2 ORDER BY idx",
        )
        .ok()?;
    let rows = statement
        .query_map([ERROR_STEP_TYPE, MAX_ERROR_PAYLOAD_BYTES], |row| {
            Ok((
                row.get::<_, u32>(0)?,
                row.get::<_, Vec<u8>>(1)?,
                row.get::<_, Option<Vec<u8>>>(2)?,
            ))
        })
        .ok()?
        .collect::<rusqlite::Result<Vec<_>>>()
        .ok()?;
    Some(
        rows.into_iter()
            .filter_map(|(idx, payload, metadata)| {
                step_error(u64::from(idx), &payload, &metadata.unwrap_or_default())
            })
            .collect(),
    )
}

/// The conversation's last step when that step is an error: its payload and metadata.
fn last_error_step(database: &Path) -> Option<(u32, Vec<u8>, Vec<u8>)> {
    let (step_index, step_type, payload, metadata) = open_database(database)?
        .query_row(
            "SELECT idx, step_type, \
                    CASE WHEN step_type = ?1 AND length(step_payload) <= ?2 THEN step_payload END, \
                    CASE WHEN step_type = ?1 THEN metadata END \
             FROM steps ORDER BY idx DESC LIMIT 1",
            [ERROR_STEP_TYPE, MAX_ERROR_PAYLOAD_BYTES],
            |row| {
                Ok((
                    row.get::<_, u32>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, Option<Vec<u8>>>(2)?,
                    row.get::<_, Option<Vec<u8>>>(3)?,
                ))
            },
        )
        .ok()?;
    (step_type == ERROR_STEP_TYPE).then(|| {
        (
            step_index,
            payload.unwrap_or_default(),
            metadata.unwrap_or_default(),
        )
    })
}

/// The usage-limit card for an error agy itself wrote about one: the card its words get when a
/// Terminal chat reads them off the screen, dated when the limit was hit, which is what its reset
/// countdown runs from.
fn usage_limit(error: &StepError) -> Option<SessionChatTerminalNotice> {
    [&error.text, &error.full_text]
        .into_iter()
        .find_map(|text| {
            // agy prints every error of its own behind this sign.
            let mut notice = crate::session_chat_notice::classify_session_chat_terminal_notice(
                Some("antigravity"),
                &format!("\u{26a0} {text}"),
            )
            .filter(|notice| notice.kind == SESSION_CHAT_NOTICE_USAGE_LIMIT)?;
            notice.source = SessionChatTerminalNoticeSource::Watchdog;
            notice.screen_tail = None;
            Some(notice.with_recorded_at(error.at.to_rfc3339_opts(SecondsFormat::Millis, true)))
        })
}

impl StepError {
    pub(crate) fn is_usage_limit(&self) -> bool {
        usage_limit(self).is_some()
    }

    /// What the chat says where the turn ended.
    pub(crate) fn closing_text(&self) -> &'static str {
        if self.is_usage_limit() {
            "Antigravity stopped at its usage limit."
        } else {
            "Antigravity stopped before it could answer."
        }
    }
}

/// The card for an error with no card of its own: the one every Native chat shows for a failed
/// request (`acp_terminal_notice`), with agy's words under Details.
fn other_error(error: &StepError) -> SessionChatTerminalNotice {
    SessionChatTerminalNotice::new(
        SESSION_CHAT_NOTICE_AGENT_ERROR,
        SessionChatTerminalNoticeSeverity::Error,
        SessionChatTerminalNoticeSource::Watchdog,
        "Antigravity could not finish",
    )
    .with_detail("The last request failed. Try sending again, or pick a different model.")
    .with_details(Some(error.full_text.clone()))
    .with_input_blocking(false)
    .with_recorded_at(error.at.to_rfc3339_opts(SecondsFormat::Millis, true))
}

/// The JSON object that starts at `start` (a `{`), by its braces, strings skipped.
fn balanced_object(text: &str, start: usize) -> Option<&str> {
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    for (offset, byte) in text.as_bytes()[start..].iter().enumerate() {
        if in_string {
            match byte {
                _ if escaped => escaped = false,
                b'\\' => escaped = true,
                b'"' => in_string = false,
                _ => {}
            }
            continue;
        }
        match byte {
            b'"' => in_string = true,
            b'{' => depth += 1,
            b'}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return text.get(start..=start + offset);
                }
            }
            _ => {}
        }
    }
    None
}

/// Google's account pages: the only host a "Verify account" link may name.
const VERIFY_HOST: &str = "accounts.google.com";

/// An `https` link on [`VERIFY_HOST`], without spaces or control characters.
fn google_link(url: &str) -> Option<String> {
    let url = url.trim();
    if url.len() > MAX_URL_CHARS || url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    let rest = url.strip_prefix("https://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    // No user part and no port: the host is the whole authority.
    if authority.contains(['@', ':', '\\']) {
        return None;
    }
    let host = authority.to_ascii_lowercase();
    (host == VERIFY_HOST).then(|| url.to_string())
}

/// Whether `text` holds Google's "verify this account" error, and the link it gave.
fn verification_in(text: &str) -> Option<Verification> {
    let mut from = 0;
    while let Some(found) = text[from..].find("\"error\"") {
        let key = from + found;
        from = key + 1;
        let Some(open) = text[..key].trim_end().strip_suffix('{').map(str::len) else {
            continue;
        };
        let Some(body) = balanced_object(text, open)
            .and_then(|object| serde_json::from_str::<Value>(object).ok())
        else {
            continue;
        };
        let error = &body["error"];
        if error["code"].as_i64() != Some(403)
            || error["status"].as_str() != Some("PERMISSION_DENIED")
        {
            continue;
        }
        let info = error["details"].as_array().and_then(|details| {
            details.iter().find(|detail| {
                detail["@type"].as_str() == Some("type.googleapis.com/google.rpc.ErrorInfo")
                    && detail["domain"].as_str() == Some("cloudcode-pa.googleapis.com")
                    && detail["reason"].as_str() == Some("VALIDATION_REQUIRED")
            })
        });
        if let Some(info) = info {
            return Some(Verification {
                url: info["metadata"]["validation_url"]
                    .as_str()
                    .and_then(google_link),
            });
        }
    }
    None
}

fn failed_turn(conversation_id: &str) -> Option<FailedTurn> {
    let database = database_path(conversation_id)?;
    let stamp = stamp(&database)?;
    if let Ok(mut cache) = LAST_READ.lock() {
        if let Some((seen, failed)) = cache.as_mut().and_then(|cache| cache.get(&database)) {
            if *seen == stamp {
                return failed.clone();
            }
        }
    }
    let failed = last_error_step(&database).and_then(|(step_index, payload, metadata)| {
        if let Some(verification) = verification_in(&String::from_utf8_lossy(&payload)) {
            return Some(FailedTurn::Verification(verification));
        }
        step_error(u64::from(step_index), &payload, &metadata)
            .map(|error| usage_limit(&error).unwrap_or_else(|| other_error(&error)))
            .map(FailedTurn::Error)
    });
    if let Ok(mut cache) = LAST_READ.lock() {
        let cache = cache.get_or_insert_with(|| LruMap::new(MAX_CACHED));
        cache.insert(database, (stamp, failed.clone()));
    }
    failed
}

/// The card for the error a Native Antigravity session's conversation ended on, or `None` when it
/// did not end on one.
pub(crate) fn failed_turn_notice(session: &Value) -> Option<SessionChatTerminalNotice> {
    let conversation_id = session
        .pointer("/runtimeSettings/agentSessionId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty())?;
    Some(match failed_turn(conversation_id)? {
        FailedTurn::Verification(verification) => verification_notice(verification),
        FailedTurn::Error(notice) => notice,
    })
}

/// The card for Google's "verify this account" error.
fn verification_notice(verification: Verification) -> SessionChatTerminalNotice {
    let carry_on = SessionChatTerminalNoticeAction {
        id: ACTION_CONTINUE.to_string(),
        label: "I've verified, continue".to_string(),
        kind: SessionChatTerminalNoticeActionKind::RestartAgent,
        send: None,
    };
    let notice = SessionChatTerminalNotice::new(
        VERIFICATION_NOTICE_KIND,
        SessionChatTerminalNoticeSeverity::Warning,
        SessionChatTerminalNoticeSource::Watchdog,
        "Verify your Google account",
    );
    match verification.url {
        // The link is under Details too, for a client from before the Verify account button.
        Some(url) => notice
            .with_detail(
                "Google wants to confirm it's you before Antigravity can go on. Verify in your browser, then come back here and press I've verified, continue.",
            )
            .with_actions(vec![
                SessionChatTerminalNoticeAction::open_link("verifyAccount", "Verify account", &url),
                carry_on,
            ])
            .with_details(Some(url)),
        None => notice
            .with_detail(
                "Google wants to confirm it's you before Antigravity can go on. Verify your account with Google, then come back here and press I've verified, continue.",
            )
            .with_actions(vec![carry_on]),
    }
    .with_input_blocking(false)
}

/// Whether the card is showing for `session` now: a Native Antigravity chat whose conversation
/// ended on Google's "verify this account" error.
fn card_showing(session: &Value) -> bool {
    crate::acp::session_is_acp(session)
        && crate::acp::resolve_native_family_for_session(session).as_deref() == Some("antigravity")
        && failed_turn_notice(session).is_some_and(|notice| notice.kind == VERIFICATION_NOTICE_KIND)
}

/// "I've verified, continue": sends "Continue" as the user's next message, so Antigravity takes
/// the turn up where Google stopped it. Only while the card is showing for that chat (see the
/// module's Security note); the answer route lets only the user's own devices this far.
#[crate::one_copy]
pub(crate) async fn answer_continue(
    state: &crate::server::AppState,
    params: &serde_json::Map<String, Value>,
) -> Result<(), crate::domain::DomainStateError> {
    use crate::domain::DomainStateError;
    let text = |key: &str| {
        params
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .ok_or_else(|| DomainStateError::bad_request("Missing session."))
    };
    let (project_id, session_id) = (text("projectId")?, text("sessionId")?);
    let showing = {
        let state = state.clone();
        let (project_id, session_id) = (project_id.to_string(), session_id.to_string());
        tokio::task::spawn_blocking(move || {
            let db = crate::storage::open_gxserver_database(&state.paths)
                .map_err(|error| DomainStateError::bad_request(error.to_string()))?;
            let session = crate::domain::DomainRepository::new(&db, &state.metadata.server_id)
                .get_session(&project_id, &session_id)?
                .ok_or_else(|| DomainStateError::not_found("Session not found."))?;
            Ok::<bool, DomainStateError>(card_showing(&session))
        })
        .await
        .map_err(|error| DomainStateError::bad_request(error.to_string()))??
    };
    if !showing {
        return Err(DomainStateError::bad_request(
            "That card is no longer showing in this chat.",
        ));
    }
    crate::session_chat_queue_runtime::send_session_chat_message_internal(
        state,
        project_id,
        session_id,
        CONTINUE_MESSAGE,
        &[],
        crate::session_chat_queue_runtime::SessionChatMessageSource::Composer,
    )
    .await
    .map(|_| ())
}
