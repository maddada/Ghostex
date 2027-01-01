//! `/api/readSentAgentMessages`: the text of messages a session's agent sent other agents, for the
//! cards in its chat whose command does not show it (gx-chat-core `transcript/sent_texts.rs`, where
//! the user's decision lives).
//!
//! The recipient's own transcript holds the text: every message between agents ends (or starts)
//! with the sender block Ghostex writes, so only rows whose block names the asking session are ever
//! read out. Which of them is one send is settled by the send's registered text (`needles`) when
//! its id is known, by the brief of the thread the call created, or by being the only such row of
//! the call's run. Anything less certain answers `missing`.
//!
//! CDXC:SessionChat 2026-12-23 WHY:
//! No text is stored for this: the recipient's transcript already has it, for messages sent before this existed too. A recipient on another computer is read through its `readSessionChat`, which every older Ghostex answers. Times on another computer come from its own clock, so its rows are matched by time only when both clocks agree.
//! SEE-ALSO: server/src/agent_message_deliveries.rs and server/src/session_chat_send_requests.rs (the registered texts), server/src/coordinators/brief.rs (the sender block and the thread brief).

use std::collections::BTreeMap;

use ghostex_gx_chat_core::session::appended_notes::{held_notes, without_added_notes};
use ghostex_gx_protocol::{ChatBlock, ChatMessage, ChatRole};
use rusqlite::{params, Connection, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Map, Value};

use super::coordinator_remote_runtime::remote_rpc_dated;
use crate::agent_message_deliveries::DELIVERY_WAITING;
use crate::coordinators::{
    find_own_agent_message_block, holds_message, normalize_delivery_text, AGENT_MESSAGE_OPENER,
    THREAD_BRIEF_OPENING,
};
use crate::server::{AppState, RoutedResponse};

pub const READ_SENT_AGENT_MESSAGES_ENDPOINT: &str = "/api/readSentAgentMessages";

const MAX_SENDS: usize = 32;
const PAGE_ROWS: usize = 200;
/// Pages read back to a send at most: a very old send in a very long chat is not worth more.
const LOCAL_PAGES: usize = 200;
const REMOTE_PAGES: usize = 15;
/// How far a row's time may sit outside its call's run.
const LOCAL_SLACK_MS: i64 = 2_000;
const REMOTE_SLACK_MS: i64 = 30_000;
/// Two computers' clocks further apart than this are not compared.
const REMOTE_CLOCK_MS: i64 = 20_000;
const HOUR_MS: i64 = 60 * 60 * 1000;
/// Waiting sends are registered for 14 days; past this a row of the run may be an older one's.
const REGISTERED_FOR_MS: i64 = 13 * 24 * HOUR_MS;
/// A send that just answered may have its row written a moment later.
const JUST_SENT_MS: i64 = 2 * 60 * 1000;

/// One send as the chat's card knows it.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Send {
    key: String,
    /// The recipient's `<computer>:<project>:<session>`.
    to: String,
    /// The send itself named the recipient; otherwise the chat found it by title.
    named: bool,
    /// `send`, `create` or `start`.
    kind: String,
    send_request_id: String,
    status: String,
    called_at: Option<i64>,
    answered_at: Option<i64>,
    /// How far in time the nearest other send to the same chat ran, 0 when they ran at once.
    nearest_ms: Option<i64>,
}

impl Send {
    fn run(&self) -> Option<(i64, i64)> {
        Some((self.called_at?, self.answered_at?))
    }

    /// Whether another send's message can sit in this one's run, which reaches `slack` past both of
    /// its ends: time alone cannot tell the two apart.
    fn contested(&self, slack: i64) -> bool {
        self.nearest_ms.is_some_and(|gap| gap <= 2 * slack)
    }

    fn waits(&self) -> bool {
        matches!(
            self.status.as_str(),
            "queued" | "pending" | "accepted" | "held"
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Answer {
    Text(String),
    Waiting,
    Offline,
    /// Asked again shortly: the row may not be written yet.
    Later,
    Missing,
}

impl Answer {
    fn json(&self) -> Value {
        match self {
            Answer::Text(text) => json!({ "text": text }),
            Answer::Waiting => json!({ "state": "waiting" }),
            Answer::Offline => json!({ "state": "offline" }),
            Answer::Later => json!({ "state": "later" }),
            Answer::Missing => json!({ "state": "missing" }),
        }
    }
}

/// A user row of the recipient's chat.
#[derive(Clone, Debug)]
struct Row {
    at: Option<i64>,
    /// The texts in it the asking session sent, without the sender block.
    from_sender: Vec<String>,
}

/// The recipient's user rows, oldest first, back to the oldest send asked about.
#[derive(Default)]
struct Rows {
    rows: Vec<Row>,
    /// The read got to the chat's first row.
    whole: bool,
    /// The recipient is on another computer.
    remote: bool,
    /// Its clock agrees with this computer's.
    comparable: bool,
}

/// A send the delivery watch registered: its recipient, text and time.
#[derive(Clone, Debug)]
struct Registered {
    id: String,
    recipient: (String, String),
    needles: Vec<String>,
    sent_at: i64,
    waiting: bool,
}

/// `text` as the message `sender` sent in it, without what Ghostex put around it.
fn sent_by(sender: &str, text: &str) -> Option<String> {
    let (start, end, _) = find_own_agent_message_block(text, sender)?;
    let body = text[start..end].trim();
    // Several messages typed as one row: which part is whose is not certain.
    let several = body.contains(&format!("\n{AGENT_MESSAGE_OPENER}\nAgent: "))
        || body.starts_with(&format!("{AGENT_MESSAGE_OPENER}\nAgent: "));
    (!body.is_empty() && !several).then(|| body.to_string())
}

fn row_of(message: &ChatMessage, sender: &str) -> Option<Row> {
    if message.role != ChatRole::User {
        return None;
    }
    let text = message
        .blocks
        .iter()
        .filter_map(|block| match block {
            ChatBlock::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n");
    let from_sender = std::iter::once(without_added_notes(&text))
        .chain(held_notes(&text))
        .filter_map(|text| sent_by(sender, text.trim()))
        .collect();
    Some(Row {
        at: message.timestamp,
        from_sender,
    })
}

/// One page of a chat, as [`read_back`] takes it.
struct Page {
    /// Its user messages, oldest first.
    messages: Vec<ChatMessage>,
    /// The time of its oldest row.
    oldest: Option<i64>,
    /// Where the next older page starts.
    older: Option<u64>,
}

/// Reads a chat back to `since`, newest page first, through `page(before)`.
fn read_back(
    sender: &str,
    since: i64,
    pages: usize,
    mut page: impl FnMut(Option<u64>) -> Option<Page>,
) -> Option<Rows> {
    let mut read = Rows::default();
    let mut before = None;
    for _ in 0..pages {
        let Page {
            messages,
            oldest,
            older,
        } = page(before)?;
        let reached = oldest.is_some_and(|at| at < since);
        let mut rows: Vec<Row> = messages
            .iter()
            .filter_map(|message| row_of(message, sender))
            .collect();
        rows.append(&mut read.rows);
        read.rows = rows;
        read.whole = older.is_none();
        if reached || read.whole || older == before {
            return Some(read);
        }
        before = older;
    }
    Some(read)
}

fn local_rows(
    state: &AppState,
    sender: &str,
    project_id: &str,
    session_id: &str,
    since: i64,
) -> Option<Rows> {
    let (agent, path) =
        crate::session_chat_read::session_transcript(state, project_id, session_id)?;
    let mut read = read_back(sender, since, LOCAL_PAGES, |before| {
        let page = crate::session_chat_fork_stitch::read_session_chat_tail_page_stitched(
            agent, &path, PAGE_ROWS, before,
        )
        .ok()?;
        let crate::session_chat::SessionChatTailPage::Page {
            messages,
            has_more,
            before_offset,
            ..
        } = page.page
        else {
            return Some(Page {
                messages: Vec::new(),
                oldest: None,
                older: None,
            });
        };
        Some(Page {
            oldest: messages.iter().find_map(|row| row.timestamp),
            messages: messages
                .iter()
                .filter(|row| row.role == crate::session_chat::SessionChatRole::User)
                .filter_map(|row| serde_json::to_value(row).ok())
                .filter_map(|row| serde_json::from_value(row).ok())
                .collect(),
            older: has_more.then_some(before_offset),
        })
    })?;
    read.comparable = true;
    Some(read)
}

/// The rows of a chat on another computer; `None` when that computer does not answer.
fn remote_rows(
    server_id: &str,
    sender: &str,
    project_id: &str,
    session_id: &str,
    since: i64,
) -> Option<Rows> {
    let computer = crate::connected_computers::find(server_id)
        .filter(|computer| computer.agent_access && computer.waiting.is_none())?;
    let mut comparable = true;
    let mut read = read_back(sender, since, REMOTE_PAGES, |before| {
        let mut params = json!({
            "projectId": project_id,
            "sessionId": session_id,
            "limit": PAGE_ROWS,
            "omitPictures": true,
        });
        // The first page is the verbatim tail, older ones are verbatim by themselves.
        match before {
            Some(before) => params["beforeOffset"] = json!(before),
            None => params["historyMode"] = json!("detail"),
        }
        let (result, clock) = remote_rpc_dated(&computer, "/api/readSessionChat", params)?;
        comparable &= clock.is_some_and(|clock| (clock - now_ms()).abs() <= REMOTE_CLOCK_MS);
        let messages: Vec<ChatMessage> = result["messages"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|row| serde_json::from_value(row.clone()).ok())
            .collect();
        Some(Page {
            oldest: messages.iter().find_map(|row| row.timestamp),
            messages,
            older: (result["hasMore"] == true)
                .then(|| result["beforeOffset"].as_u64())
                .flatten(),
        })
    })?;
    read.remote = true;
    read.comparable = comparable;
    Some(read)
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn iso_ms(text: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(text)
        .ok()
        .map(|at| at.timestamp_millis())
}

/// Every send of `sender` the delivery watch registered.
fn registered_sends(db: &Connection, sender: (&str, &str)) -> Vec<Registered> {
    let Ok(mut statement) = db.prepare(
        "SELECT sendRequestId, projectId, sessionId, needles, sentAtMs, state \
         FROM agent_message_deliveries WHERE senderProjectId = ?1 AND senderSessionId = ?2",
    ) else {
        return Vec::new();
    };
    statement
        .query_map(params![sender.0, sender.1], |row| {
            Ok(Registered {
                id: row.get(0)?,
                recipient: (row.get(1)?, row.get(2)?),
                needles: serde_json::from_str(&row.get::<_, String>(3)?).unwrap_or_default(),
                sent_at: row.get(4)?,
                waiting: row.get::<_, String>(5)? == DELIVERY_WAITING,
            })
        })
        .map(|rows| rows.filter_map(Result::ok).collect())
        .unwrap_or_default()
}

/// The text a send's id was claimed for on this computer, and when.
fn ledger_needles(
    db: &Connection,
    recipient: (&str, &str),
    send_request_id: &str,
) -> Option<(Vec<String>, i64)> {
    db.query_row(
        "SELECT needles, createdAtMs FROM session_chat_send_requests \
         WHERE projectId = ?1 AND sessionId = ?2 AND sendRequestId = ?3",
        params![recipient.0, recipient.1, send_request_id],
        |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?)),
    )
    .optional()
    .ok()
    .flatten()
    .map(|(needles, at)| (serde_json::from_str(&needles).unwrap_or_default(), at))
    .filter(|(needles, _): &(Vec<String>, i64)| !needles.is_empty())
}

/// The threads `coordinator` started inside a call's run, as references.
fn threads_started(
    db: &Connection,
    server_id: &str,
    coordinator: (&str, &str),
    run: (i64, i64),
) -> Vec<String> {
    let inside = |created: &str| {
        iso_ms(created)
            .is_some_and(|at| at >= run.0 - LOCAL_SLACK_MS && at <= run.1 + LOCAL_SLACK_MS)
    };
    let mut threads = Vec::new();
    for (sql, remote) in [
        (
            "SELECT '', projectId, sessionId, createdAt FROM coordinator_threads \
             WHERE coordinatorProjectId = ?1 AND coordinatorSessionId = ?2",
            false,
        ),
        (
            "SELECT serverId, projectId, sessionId, createdAt FROM coordinator_remote_threads \
             WHERE coordinatorProjectId = ?1 AND coordinatorSessionId = ?2",
            true,
        ),
    ] {
        let Ok(mut statement) = db.prepare(sql) else {
            continue;
        };
        let rows = statement.query_map(params![coordinator.0, coordinator.1], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
            ))
        });
        for (server, project, session, created) in rows.into_iter().flatten().flatten() {
            if inside(&created) {
                let server = if remote { server.as_str() } else { server_id };
                threads.push(format!("{server}:{project}:{session}"));
            }
        }
    }
    threads
}

/// The one text among `texts`; `None` when there is none or they differ.
fn one_text<'t>(texts: impl IntoIterator<Item = &'t String>) -> Option<&'t String> {
    let mut texts = texts.into_iter();
    let first = texts.next()?;
    texts.all(|text| text == first).then_some(first)
}

/// Which of the recipient's rows is `send`. `registered` is what the watch knows of this sender's
/// sends to this recipient, `ledger` the text claimed for the send's own id.
fn pick(
    send: &Send,
    rows: &Rows,
    registered: &[Registered],
    ledger: Option<(Vec<String>, i64)>,
    now: i64,
) -> Answer {
    let Some((called, answered)) = send.run() else {
        return Answer::Missing;
    };
    let slack = if rows.remote {
        REMOTE_SLACK_MS
    } else {
        LOCAL_SLACK_MS
    };
    let age = now - answered;
    let absent = |waiting: bool| {
        if waiting
            || (send.waits() && age < 24 * HOUR_MS)
            || (send.kind != "send" && send.status != "delivered" && age < HOUR_MS)
        {
            Answer::Waiting
        } else if age < JUST_SENT_MS {
            Answer::Later
        } else {
            Answer::Missing
        }
    };

    if send.kind == "start" {
        // The thread's brief: the task, then the rules Ghostex adds under it.
        return rows
            .rows
            .iter()
            .flat_map(|row| &row.from_sender)
            .find_map(|body| {
                let (task, _) = body.rsplit_once(THREAD_BRIEF_OPENING)?;
                Some(task.trim().to_string())
            })
            .filter(|task| !task.is_empty())
            .map_or_else(|| absent(false), Answer::Text);
    }
    if send.kind == "create" {
        // The task is the new chat's first message.
        let first = rows.rows.first().filter(|_| rows.whole);
        return match first.map(|row| row.from_sender.as_slice()) {
            Some([task]) => Answer::Text(task.clone()),
            Some(_) => Answer::Missing,
            None => absent(false),
        };
    }

    let own = registered
        .iter()
        .find(|known| !send.send_request_id.is_empty() && known.id == send.send_request_id);
    let in_run = |at: i64| at >= called - slack && at <= answered + slack;
    // A send left waiting whose id was not printed: the one the watch took from this run.
    let own = own.or_else(|| {
        if !send.send_request_id.is_empty()
            || send.status == "delivered"
            || send.contested(LOCAL_SLACK_MS)
        {
            return None;
        }
        // Registered on this computer, so by this computer's clock.
        let mut taken = registered.iter().filter(|known| {
            known.sent_at >= called - LOCAL_SLACK_MS && known.sent_at <= answered + LOCAL_SLACK_MS
        });
        taken.next().filter(|_| taken.next().is_none())
    });
    let text = own
        .map(|known| (known.needles.clone(), known.sent_at))
        .or(ledger);
    if let Some((needles, since)) = text {
        // The clock of another computer may be off; its rows are matched by their text alone.
        let since = if rows.remote { i64::MIN } else { since - 5_000 };
        let matching: Vec<&String> = rows
            .rows
            .iter()
            .filter(|row| row.at.is_none_or(|at| at >= since))
            .flat_map(|row| &row.from_sender)
            .filter(|body| holds_message(&normalize_delivery_text(body), &needles))
            .collect();
        return match one_text(matching.iter().copied()) {
            Some(text) => Answer::Text(text.clone()),
            None if matching.is_empty() => absent(own.is_some_and(|known| known.waiting)),
            None => Answer::Missing,
        };
    }

    // By time: the message arrived before its send answered.
    let timed = send.status == "delivered" || (send.status.is_empty() && age < REGISTERED_FOR_MS);
    if !timed || send.contested(slack) || !rows.comparable {
        return absent(false);
    }
    let of_another_send = |body: &str| {
        let body = normalize_delivery_text(body);
        registered
            .iter()
            .any(|known| holds_message(&body, &known.needles))
    };
    let arrived: Vec<&String> = rows
        .rows
        .iter()
        .filter(|row| row.at.is_some_and(in_run))
        .flat_map(|row| &row.from_sender)
        // The brief of a thread this call also started.
        .filter(|body| !body.contains(THREAD_BRIEF_OPENING) && !of_another_send(body))
        .collect();
    match arrived[..] {
        [only] => Answer::Text(only.clone()),
        [] => absent(false),
        _ => Answer::Missing,
    }
}

/// The recipient of a send, when it is certain enough to look in its chat.
fn recipient_of(
    state: &AppState,
    db: &Connection,
    sender: (&str, &str),
    send: &Send,
) -> Option<String> {
    let server_id = state.metadata.server_id.as_str();
    if send.named || (send.kind == "send" && !send.to.is_empty()) {
        return Some(send.to.clone());
    }
    let run = send.run()?;
    if send.kind == "start" {
        let started = threads_started(db, server_id, sender, run);
        let known = started
            .iter()
            .find(|thread| thread.eq_ignore_ascii_case(&send.to));
        return match (known, &started[..]) {
            (Some(thread), _) => Some(thread.clone()),
            (None, [only]) if !send.contested(LOCAL_SLACK_MS) => Some(only.clone()),
            _ => None,
        };
    }
    // `create`, found by its title: only a chat made inside the run is the one it created.
    let to = ghostex_gx_protocol::parse_global_session_ref(&send.to)?;
    let session = crate::domain::DomainRepository::new(db, server_id)
        .get_session(to.project_id, to.session_id)
        .ok()??;
    iso_ms(session["createdAt"].as_str()?)
        .filter(|at| *at >= run.0 - LOCAL_SLACK_MS && *at <= run.1 + LOCAL_SLACK_MS)
        .map(|_| send.to.clone())
}

fn read_texts(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    sends: Vec<Send>,
) -> Map<String, Value> {
    let server_id = state.metadata.server_id.as_str();
    let sender = format!("{server_id}:{project_id}:{session_id}");
    let mut answers = Map::new();
    let Ok(db) = crate::storage::open_gxserver_database(&state.paths) else {
        return answers;
    };
    let registered = registered_sends(&db, (project_id, session_id));
    let mut by_chat: BTreeMap<String, Vec<Send>> = BTreeMap::new();
    for send in sends {
        match recipient_of(state, &db, (project_id, session_id), &send) {
            Some(chat) => by_chat.entry(chat).or_default().push(send),
            None => {
                answers.insert(send.key, Answer::Missing.json());
            }
        }
    }
    let now = now_ms();
    for (chat, sends) in by_chat {
        let Some(to) = ghostex_gx_protocol::parse_global_session_ref(&chat) else {
            for send in sends {
                answers.insert(send.key, Answer::Missing.json());
            }
            continue;
        };
        let (project, session) = (to.project_id, to.session_id);
        let local = to.server_id.eq_ignore_ascii_case(server_id);
        let since = sends.iter().filter_map(|send| send.called_at).min();
        let since = since.unwrap_or(now) - REMOTE_SLACK_MS;
        let rows = if local {
            local_rows(state, &sender, project, session, since).or(Some(Rows::default()))
        } else {
            remote_rows(to.server_id, &sender, project, session, since)
        };
        let known: Vec<Registered> = registered
            .iter()
            .filter(|known| known.recipient.0 == project && known.recipient.1 == session)
            .cloned()
            .collect();
        for send in sends {
            let answer = match &rows {
                Some(rows) => {
                    let ledger = (local && !send.send_request_id.is_empty())
                        .then(|| ledger_needles(&db, (project, session), &send.send_request_id))
                        .flatten();
                    pick(&send, rows, &known, ledger, now)
                }
                None => Answer::Offline,
            };
            answers.insert(send.key, answer.json());
        }
    }
    answers
}

/// `{projectId, sessionId, sends: [{key, to, named, kind, sendRequestId, status, calledAt,
/// answeredAt, nearestMs}]}` answers `{messages: {<key>: {text} | {state}}}`, where `state` is
/// `waiting`, `offline`, `later` or `missing`.
pub(super) async fn handle_read_sent_agent_messages_http(
    state: std::sync::Arc<AppState>,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let params = &body["params"];
    let id = |key: &str| params[key].as_str().unwrap_or_default().trim().to_string();
    let (project_id, session_id) = (id("projectId"), id("sessionId"));
    let sends: Vec<Send> = params["sends"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|send| serde_json::from_value(send.clone()).ok())
        .filter(|send: &Send| !send.key.is_empty())
        .take(MAX_SENDS)
        .collect();
    if project_id.is_empty() || session_id.is_empty() || sends.is_empty() {
        return super::domain_error_response(
            endpoint_path,
            request_id,
            crate::domain::DomainStateError {
                code: "invalidParams",
                message: "readSentAgentMessages requires projectId, sessionId and sends."
                    .to_string(),
            },
        );
    }
    let read =
        tokio::task::spawn_blocking(move || read_texts(&state, &project_id, &session_id, sends))
            .await;
    match read {
        Ok(messages) => super::routed_json(
            Some(endpoint_path),
            axum::http::StatusCode::OK,
            crate::protocol::rpc_success(request_id, json!({ "messages": messages })),
        ),
        Err(_) => super::domain_error_response(
            endpoint_path,
            request_id,
            crate::domain::DomainStateError {
                code: "internalError",
                message: "Could not read the messages this chat sent.".to_string(),
            },
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ME: &str = "S1u:P2alb:G6vgz";
    const CALLED: i64 = 1_798_022_600_000;
    const ANSWERED: i64 = CALLED + 60_000;
    const NOW: i64 = ANSWERED + 5 * HOUR_MS;

    fn block(from: &str) -> String {
        format!(
            "Message from another agent\nAgent: Claude\nSession: PM\nSession ID: G6vgz\nAgent ID: claude\nAgent Session ID: a-1\nReply to: {from}"
        )
    }

    fn row(at: i64, from: &str, body: &str) -> Row {
        let message: ChatMessage = serde_json::from_value(json!({
            "id": format!("u{at}"), "role": "user", "timestamp": at, "source": "transcript",
            "blocks": [{ "type": "text", "text": format!("{body}\n\n{}", block(from)) }],
        }))
        .unwrap();
        row_of(&message, ME).unwrap()
    }

    fn chat(rows: Vec<Row>) -> Rows {
        Rows {
            rows,
            whole: true,
            remote: false,
            comparable: true,
        }
    }

    fn send(kind: &str, status: &str) -> Send {
        Send {
            key: "c1#0".into(),
            to: "S1u:P2alb:Gpage".into(),
            named: true,
            kind: kind.into(),
            status: status.into(),
            called_at: Some(CALLED),
            answered_at: Some(ANSWERED),
            ..Send::default()
        }
    }

    fn known(id: &str, body: &str, sent_at: i64, waiting: bool) -> Registered {
        Registered {
            id: id.into(),
            recipient: ("P2alb".into(), "Gpage".into()),
            needles: crate::coordinators::delivery_needles(body),
            sent_at,
            waiting,
        }
    }

    fn text(answer: &str) -> Answer {
        Answer::Text(answer.into())
    }

    /// The moment the user asked about: `coordinator start-thread` with a brief joined from two
    /// files. The card gets the task, as a card whose command shows it does, not the rules under it.
    #[test]
    fn a_started_threads_card_gets_its_task() {
        let custom = crate::coordinators::thread_brief(
            &crate::coordinators::BriefContext {
                goal: "You are a thread started by a Ghostex coordinator.",
                instructions: "",
                worktree: false,
            },
            "W900\n\n---\nShow which computers are free.\n\nShared rules.",
        );
        let rows = chat(vec![
            row(CALLED + 20_000, ME, &custom),
            row(CALLED + 40_000, ME, "One more thing."),
        ]);
        assert_eq!(
            pick(&send("start", "delivered"), &rows, &[], None, NOW),
            text("W900\n\n---\nShow which computers are free.\n\nShared rules.")
        );
        // A pending thread has no brief yet.
        assert_eq!(
            pick(&send("start", "pending"), &chat(vec![]), &[], None, NOW),
            Answer::Waiting
        );
    }

    /// `agents create --task`: the new chat's first message, only when this session sent it.
    #[test]
    fn a_created_agents_card_gets_its_first_message() {
        let mine = chat(vec![row(CALLED + 5_000, ME, "Look into it.")]);
        assert_eq!(
            pick(&send("create", "delivered"), &mine, &[], None, NOW),
            text("Look into it.")
        );
        let others = chat(vec![
            row(CALLED + 5_000, "S1u:P2alb:Gother", "Not mine."),
            row(CALLED + 9_000, ME, "Later."),
        ]);
        assert_eq!(
            pick(&send("create", "delivered"), &others, &[], None, NOW),
            Answer::Missing
        );
    }

    /// Without an id, only the one row of the call's run counts, never a guess between two.
    #[test]
    fn a_send_without_its_id_is_found_by_its_run_or_not_at_all() {
        let one = chat(vec![
            row(CALLED - 60_000, ME, "Earlier."),
            row(CALLED + 5_000, ME, "This one."),
            row(CALLED + 6_000, "S1u:P2alb:Gother", "Somebody else's."),
            row(ANSWERED + 60_000, ME, "Later."),
        ]);
        let delivered = send("send", "delivered");
        assert_eq!(pick(&delivered, &one, &[], None, NOW), text("This one."));
        let beside = |gap: i64| Send {
            nearest_ms: Some(gap),
            ..delivered.clone()
        };
        assert_eq!(pick(&beside(0), &one, &[], None, NOW), Answer::Missing);
        // Sent right after another one, whose message may be the one that is there.
        assert_eq!(pick(&beside(3_000), &one, &[], None, NOW), Answer::Missing);
        assert_eq!(
            pick(&beside(9_000), &one, &[], None, NOW),
            text("This one.")
        );

        let two = chat(vec![
            row(CALLED + 5_000, ME, "First."),
            row(CALLED + 9_000, ME, "Second."),
        ]);
        assert_eq!(pick(&delivered, &two, &[], None, NOW), Answer::Missing);
        // One of the two is a queued send from before that landed in this run.
        let earlier = [known("q", "First.", CALLED - 90_000, false)];
        assert_eq!(pick(&delivered, &two, &earlier, None, NOW), text("Second."));
        // Another computer whose clock is off is not matched by time.
        let skewed = Rows {
            remote: true,
            comparable: false,
            ..one
        };
        assert_eq!(pick(&delivered, &skewed, &[], None, NOW), Answer::Missing);
    }

    /// A send that waited is found by the text the watch registered, wherever it landed.
    #[test]
    fn a_send_that_waited_is_found_by_its_registered_text() {
        let rows = chat(vec![
            row(CALLED + 5_000, ME, "Something else."),
            row(ANSWERED + HOUR_MS, ME, "Go on with the plan."),
        ]);
        let registered = [known(
            "id-1",
            "Go on with the plan.",
            CALLED + 30_000,
            false,
        )];
        let by_id = Send {
            send_request_id: "id-1".into(),
            ..send("send", "delivered")
        };
        assert_eq!(
            pick(&by_id, &rows, &registered, None, NOW),
            text("Go on with the plan.")
        );
        // Its id was not printed.
        assert_eq!(
            pick(&send("send", "queued"), &rows, &registered, None, NOW),
            text("Go on with the plan.")
        );
        let waiting = [known("id-1", "Not there yet.", CALLED + 30_000, true)];
        assert_eq!(pick(&by_id, &rows, &waiting, None, NOW), Answer::Waiting);
        // Two messages that begin and end alike but differ are not told apart.
        let long = |middle: &str| format!("{}{middle}{}", "a ".repeat(90), "z ".repeat(50));
        let alike = chat(vec![
            row(CALLED + 31_000, ME, &long("one")),
            row(CALLED + 90_000, ME, &long("two")),
        ]);
        let registered = [known("id-1", &long("one"), CALLED + 30_000, false)];
        assert_eq!(
            pick(&by_id, &alike, &registered, None, NOW),
            Answer::Missing
        );
    }

    /// Only the asking session's own messages are ever read out, and a row that holds several
    /// messages is not cut apart by guess.
    #[test]
    fn only_the_senders_own_messages_are_read() {
        assert!(row(CALLED, "S1u:P2alb:Gother", "Secret plan.")
            .from_sender
            .is_empty());
        let merged = format!("One.\n\n{}\n\nTwo.\n\n{}", block(ME), block(ME));
        assert_eq!(sent_by(ME, &merged), None);
        assert_eq!(sent_by(ME, "The user wrote this."), None);
        // A command message carries the block first.
        assert_eq!(
            sent_by(ME, &format!("{}\n\n/compact now", block(ME))).as_deref(),
            Some("/compact now")
        );
    }
}
