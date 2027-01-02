//! `ghostex coordinator note` from a thread a coordinator on another computer started: the thread's
//! computer sends the note to the coordinator's computer, which delivers it to the coordinator.
//!
//! CDXC:Coordinators 2026-12-01 FIX:
//! GitHub #965: a thread started with `start-thread --computer` answered `coordinator note` with
//! "This session is not a coordinator's thread": the link lives only on the coordinator's computer
//! (`coordinator_remote_threads`), and the thread's computer keeps just the coordinator the create
//! named (`remoteCoordinatorThreadOf`, coordinators/launch_env.rs). Now the thread's gxserver, which
//! has already checked that the caller is that session (a session may only send its own note),
//! passes the note to that coordinator's computer itself, with the token that computer gave it, as a
//! GBot chat's brief goes home (gbots/computer/home.rs). The coordinator's computer takes it only
//! from a connected computer (`Principal::Peer`, its server id from its token, never from the
//! request) and only for a session it recorded as a thread one of its coordinators started on that
//! very computer, and delivers it to that coordinator alone, as a local thread's note. So a
//! connected computer can send notes only as its own sessions that are such threads: it cannot
//! reach this computer's own threads, another computer's threads, or any other session. An agent
//! here cannot relay one either (connected_computers/relay.rs `relay_forwards`). It works when the
//! thread's computer can reach the coordinator's (connected both ways); otherwise the thread is told
//! to send it later or as a message of its own.
//!
//! A worker's own message (`coordinator tell`, coordinators/worker_words.rs) goes the same way, but
//! is not handed back when the coordinator's computer is out of reach or can't take it now: it waits
//! here (`keep_unsent_word`) and goes out once that computer takes it, for up to a day. Only a
//! final no ends that (`not_taken`).
//! SEE-ALSO: server/coordinator_runtime/thread_note_http.rs (`handle_send_coordinator_thread_note_http`),
//! connected_computers/scope.rs.

use super::*;
use crate::coordinators::{self, MessageSender, SessionKey};

/// On the thread's computer: the coordinator (its global ref on the computer that started it) of a
/// session that a coordinator on another computer started here, and that no coordinator here keeps
/// as its thread.
fn remote_coordinator_of(state: &AppState, project_id: &str, session_id: &str) -> Option<String> {
    let db = open_gxserver_database(&state.paths).ok()?;
    if coordinators::read_thread(&db, project_id, session_id)
        .ok()?
        .is_some()
    {
        return None;
    }
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let session = repository.get_session(project_id, session_id).ok()??;
    coordinators::remote_coordinator_of_session(&session)
}

/// How a note is meant: its wake, and the kind and wait of a worker's own message
/// (coordinators/worker_words.rs).
#[derive(Clone, Copy)]
pub(super) struct NoteWord {
    pub(super) wake: bool,
    pub(super) kind: Option<coordinators::WordKind>,
    pub(super) wait_ms: Option<i64>,
}

/// On the thread's computer: sends the note of such a thread to its coordinator's computer and
/// answers that computer's answer. `None` for every other session, whose note is handled here.
pub(super) async fn forward_to_remote_coordinator(
    state: &Arc<AppState>,
    project_id: &str,
    session_id: &str,
    note: &str,
    word: NoteWord,
) -> Option<std::result::Result<Value, DomainStateError>> {
    let state = state.clone();
    let (project_id, session_id, note) = (
        project_id.to_string(),
        session_id.to_string(),
        note.to_string(),
    );
    tokio::task::spawn_blocking(move || {
        remote_coordinator_of(&state, &project_id, &session_id)?;
        let mut body = json!({ "projectId": project_id, "sessionId": session_id, "note": note });
        if word.wake {
            body["wake"] = json!(true);
        }
        if let Some(kind) = word.kind {
            body["kind"] = json!(kind.as_str());
        }
        if let Some(wait_ms) = word.wait_ms {
            body["waitMs"] = json!(wait_ms);
        }
        if word.kind.is_some() {
            // The same send at every try, so one that did arrive is never written twice.
            body["sendId"] = json!(Uuid::new_v4().to_string());
        }
        let answer = send_to_its_computer(&state, &project_id, &session_id, &body)?;
        if word.kind.is_none() {
            return Some(answer);
        }
        Some(match Sent::of(answer) {
            Sent::Taken(answer) => Ok(answer),
            Sent::Refused(error) => Err(error),
            Sent::Waits(_) => keep_unsent_word(&state, body).map(
                |()| json!({ "ok": true, "note": note, "queued": true, "waitsForComputer": true }),
            ),
        })
    })
    .await
    .ok()
    .flatten()
}

/// The error that says the coordinator's computer did not take the call now, as
/// `gbots::call_computer` says it too.
const OUT_OF_REACH: &str = "computerNotConnected";

/// On the coordinator's computer: the answer to a worker's message it did not take. An error's code
/// is lost on the way, so this names whether the message should wait and be sent again.
pub(super) fn not_taken(error: &DomainStateError) -> Value {
    let final_no = matches!(
        error.code,
        "notFound" | "badRequest" | "targetRetired" | "forbidden"
    );
    json!({ "delivered": false, "retry": !final_no, "message": error.message })
}

/// What became of a worker's message on its way to the coordinator's computer.
enum Sent {
    Taken(Value),
    /// Not taken now, for this reason: it waits here and goes out again.
    Waits(String),
    /// A final no.
    Refused(DomainStateError),
}

impl Sent {
    fn of(answer: std::result::Result<Value, DomainStateError>) -> Self {
        match answer {
            Ok(answer) if answer["delivered"] != false => Self::Taken(answer),
            Ok(answer) => {
                let message = answer["message"].as_str().unwrap_or_default().to_string();
                if answer["retry"] == true {
                    Self::Waits(message)
                } else {
                    Self::Refused(DomainStateError::bad_request(message))
                }
            }
            Err(error) if error.code == "forbidden" => Self::Refused(error),
            Err(error) => Self::Waits(error.message),
        }
    }
}

/// BLOCKING. `None` when the session has no coordinator on another computer any more.
fn send_to_its_computer(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    body: &Value,
) -> Option<std::result::Result<Value, DomainStateError>> {
    let coordinator_ref = remote_coordinator_of(state, project_id, session_id)?;
    let server_id = coordinator_ref.split(':').next().unwrap_or_default();
    let Some(computer) = crate::connected_computers::find(server_id)
        .filter(|computer| computer.agent_access && computer.waiting.is_none())
    else {
        return Some(Err(DomainStateError {
            code: OUT_OF_REACH,
            message: "Your coordinator is on another computer that this one can't reach now, so the note was not sent. Send it again later, or use `ghostex coordinator tell`: its message waits until that computer is back.".to_string(),
        }));
    };
    Some(crate::gbots::call_computer(
        &computer,
        coordinators::THREAD_NOTE_ENDPOINT,
        body.clone(),
    ))
}

/// Workers' messages waiting here for their coordinator's computer, oldest first.
const UNSENT_KEY: &str = "coordinators.unsentWorkerWords.v1";
const MAX_UNSENT: usize = 100;
const UNSENT_FOR_MS: i64 = 24 * 60 * 60_000;
static UNSENT: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn read_unsent(db: &rusqlite::Connection) -> Vec<Value> {
    db.query_row(
        "SELECT value FROM metadata WHERE key = ?1",
        [UNSENT_KEY],
        |row| row.get::<_, String>(0),
    )
    .ok()
    .and_then(|text| serde_json::from_str(&text).ok())
    .unwrap_or_default()
}

fn write_unsent(
    db: &rusqlite::Connection,
    unsent: &[Value],
) -> std::result::Result<(), DomainStateError> {
    db.execute(
        "INSERT INTO metadata (key, value, updatedAt) VALUES (?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updatedAt = excluded.updatedAt",
        rusqlite::params![
            UNSENT_KEY,
            json!(unsent).to_string(),
            coordinators::now_iso()
        ],
    )
    .map(|_| ())
    .map_err(|error| DomainStateError {
        code: "internalError",
        message: format!("The message could not be kept: {error}"),
    })
}

/// The messages of the worker `key` that still wait here, as `{ at, body }`, oldest first. They go
/// along when it follows its coordinator there (coordinator_move/crew_leaving.rs): that computer
/// doesn't know it by its address here any more.
pub(crate) fn unsent_words_of(db: &rusqlite::Connection, key: &SessionKey) -> Vec<Value> {
    let mut unsent = read_unsent(db);
    unsent.retain(|entry| {
        entry["body"]["projectId"] == key.0.as_str() && entry["body"]["sessionId"] == key.1.as_str()
    });
    unsent
}

fn keep_unsent_word(state: &AppState, body: Value) -> std::result::Result<(), DomainStateError> {
    let _changing = UNSENT.lock().unwrap_or_else(|error| error.into_inner());
    let db = open_gxserver_database(&state.paths).map_err(|error| DomainStateError {
        code: "internalError",
        message: format!("SQLite gxserver state error: {error}"),
    })?;
    let mut unsent = read_unsent(&db);
    if unsent.len() >= MAX_UNSENT {
        return Err(DomainStateError {
            code: "tooManyNotes",
            message: "Your coordinator can't be reached now and many messages wait for it already, so this one was not kept. Try again later.".to_string(),
        });
    }
    unsent.push(json!({ "at": super::coordinator_runtime::now_ms(), "body": body }));
    write_unsent(&db, &unsent)
}

/// BLOCKING. Sends the messages that wait for their coordinator's computer; one it refuses for good,
/// or that is a day old, is dropped with a line in the log.
pub(super) fn send_unsent_words(state: &AppState) {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return;
    };
    let waiting = read_unsent(&db);
    if waiting.is_empty() {
        return;
    }
    let now = super::coordinator_runtime::now_ms();
    // The ones of a worker on its way go along with it (`unsent_words_of`).
    let Ok(on_their_way) = crate::coordinator_move::on_their_way(&db) else {
        return;
    };
    let mut away: HashSet<String> = on_their_way.into_iter().map(|key| key.1).collect();
    let mut gone: Vec<Value> = Vec::new();
    for entry in waiting {
        let body = &entry["body"];
        let (project_id, session_id) = (
            body["projectId"].as_str().unwrap_or_default(),
            body["sessionId"].as_str().unwrap_or_default(),
        );
        // One that could not go keeps the later ones of its worker behind it, in order.
        if away.contains(session_id) {
            continue;
        }
        let day_over = now - entry["at"].as_i64().unwrap_or(0) >= UNSENT_FOR_MS;
        let mut body = body.clone();
        body["late"] = json!(true);
        let body = &body;
        let dropped = match send_to_its_computer(state, project_id, session_id, body).map(Sent::of)
        {
            Some(Sent::Taken(_)) => None,
            Some(Sent::Waits(_)) if !day_over => {
                away.insert(session_id.to_string());
                continue;
            }
            Some(Sent::Waits(reason)) => Some(reason),
            Some(Sent::Refused(error)) => Some(error.message),
            None => Some("The session has no coordinator on another computer any more.".into()),
        };
        gone.push(body["sendId"].clone());
        if let Some(reason) = dropped {
            let _ = state.logger.log(GxserverLogInput {
                level: LogLevel::Warn,
                event: "coordinatorWorkerWordDropped".to_string(),
                server_id: Some(state.metadata.server_id.clone()),
                request_id: None,
                client: None,
                duration_ms: None,
                error: None,
                details: Some(json!({
                    "threadProjectId": project_id,
                    "threadSessionId": session_id,
                    "kind": body["kind"],
                    "reason": reason,
                })),
            });
        }
    }
    if gone.is_empty() {
        return;
    }
    let _changing = UNSENT.lock().unwrap_or_else(|error| error.into_inner());
    let mut unsent = read_unsent(&db);
    unsent.retain(|entry| !gone.contains(&entry["body"]["sendId"]));
    let _ = write_unsent(&db, &unsent);
}

/// On the coordinator's computer: the coordinator, sender, time and coordinator ref of a note the
/// connected computer `server_id` sent for its session `project_id`/`session_id`, when that session
/// is a thread a coordinator here started on that computer.
pub(super) fn prepare_peer_note(
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    server_id: &str,
    project_id: &str,
    session_id: &str,
) -> std::result::Result<(SessionKey, MessageSender, String, String), DomainStateError> {
    let key = (
        server_id.to_string(),
        project_id.to_string(),
        session_id.to_string(),
    );
    let thread = coordinators::read_remote_thread(db, &key)?.ok_or_else(|| {
        DomainStateError::not_found(
            "That session is not a thread of a coordinator on this computer, so its note was not sent.",
        )
    })?;
    if thread.resolved_at.is_some() {
        return Err(DomainStateError::bad_request(
            "This thread is already marked done, so its note was not sent.",
        ));
    }
    let mut coordinator_key = thread.coordinator_key();
    let coord_session = repository.get_session(&coordinator_key.0, &coordinator_key.1)?;
    let coord_retired_or_closed = coordinators::is_session_retired_owner(db, &coordinator_key)
        || coord_session.as_ref().is_none_or(|s| {
            !matches!(
                crate::presentation::effective_lifecycle_state(s).as_str(),
                "running" | "sleeping"
            )
        });
    if coord_retired_or_closed {
        if let Some(succ) = coordinators::resolve_verified_successor(
            db,
            repository,
            repository.server_id.as_str(),
            &coordinator_key,
        )
        .filter(|s| s.same_server)
        {
            coordinator_key = (succ.project_id, succ.session_id);
        } else if coord_session.is_none() {
            return Err(DomainStateError::not_found(
                "The coordinator session no longer exists.",
            ));
        } else {
            return Err(DomainStateError {
                code: "targetRetired",
                message: "The remote thread's coordinator is closed or retired with no active successor, so its note did not wake the closed copy.".to_string(),
            });
        }
    }
    let computer = crate::connected_computers::find(server_id)
        .map(|computer| computer.name)
        .unwrap_or_else(|| server_id.to_string());
    let title = if thread.title.trim().is_empty() {
        "(untitled)"
    } else {
        thread.title.trim()
    };
    // As the supervisor names a thread there in its reports (coordinator_remote_runtime.rs
    // `sender_for`); what the agent is, that computer did not say.
    let sender = MessageSender {
        agent_name: String::new(),
        title: format!("{title} (on {computer})"),
        session_id: thread.session_id.clone(),
        agent_id: String::new(),
        agent_session_id: String::new(),
        global_ref: thread.global_ref(),
    };
    let coordinator_ref = crate::ids::create_global_session_ref(
        repository.server_id.as_str(),
        &coordinator_key.0,
        &coordinator_key.1,
    );
    Ok((
        coordinator_key,
        sender,
        coordinators::now_iso(),
        coordinator_ref,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A busy coordinator's first refusal once dropped a message its worker was told is waiting.
    #[test]
    fn only_a_final_no_ends_a_waiting_message() {
        let refused = |code| {
            let error = DomainStateError {
                code,
                message: "no".into(),
            };
            matches!(Sent::of(Ok(not_taken(&error))), Sent::Refused(_))
        };
        assert!(refused("notFound") && refused("badRequest") && refused("targetRetired"));
        assert!(
            !refused("deliveryFailed") && !refused("tooManyNotes") && !refused("internalError")
        );
        let lost = |code| {
            Sent::of(Err(DomainStateError {
                code,
                message: "no".into(),
            }))
        };
        assert!(matches!(lost("remoteError"), Sent::Waits(_)));
        assert!(matches!(lost(OUT_OF_REACH), Sent::Waits(_)));
        assert!(matches!(lost("forbidden"), Sent::Refused(_)));
        assert!(matches!(
            Sent::of(Ok(json!({ "ok": true }))),
            Sent::Taken(_)
        ));
    }
}
