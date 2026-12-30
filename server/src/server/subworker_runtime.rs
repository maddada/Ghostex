//! Watches the subworkers (server/src/agents/subworker_links/): keeps each one's state for the sidebar,
//! passes a subworker's question to its worker, marks its finished turn seen once its worker's chat
//! was read, moves a subworker up when its worker closes first, and
//! closes a finished one once its worker is done.

use super::*;

use std::collections::{BTreeMap, HashMap, HashSet};

use crate::agents::subworker_links::{
    asked_to_close, backfill_subworker_links, coordinator_above, finished_before,
    list_subworker_links, mark_chats_opened_by_agents, move_subworker, opener_seen_ms,
    remove_subworker_link, set_subworker_reported_prompt, set_subworker_state, subworker_state,
    take_seen_there, SubworkerLink, SUBWORKER_SESSIONS_ENDPOINT,
};
use crate::coordinators::{
    agent_message, report_body, waiting_prompt, MessageSender, SessionKey, ThreadReport,
    ThreadState,
};
use crate::ids::create_global_session_ref;
use crate::presentation::effective_lifecycle_state;

const TICK: Duration = Duration::from_secs(4);
const REMOTE_TICK: Duration = Duration::from_secs(8);
/// A subworker must stay out of work this long, and its worker done this long, before it closes.
const CLOSE_AFTER_MS: i64 = 30_000;
/// A failed close or a subworker kept for its changes is looked at again after this.
const RETRY_MS: i64 = 5 * 60_000;

type SubworkerKey = (String, String, String);

#[derive(Default)]
struct Memory {
    /// Since when a subworker is finished while its worker is done.
    closable_since: HashMap<SubworkerKey, i64>,
    retry_at: HashMap<SubworkerKey, i64>,
}

struct Question {
    link: SubworkerLink,
    prompt_key: String,
    text: String,
}

fn subworker_key(link: &SubworkerLink) -> SubworkerKey {
    (
        link.server_id.clone(),
        link.project_id.clone(),
        link.session_id.clone(),
    )
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

pub(crate) fn start_subworker_runtime(state: Arc<AppState>) {
    for remote in [false, true] {
        let state = state.clone();
        let memory = Arc::new(Mutex::new(Memory::default()));
        let mut shutdown = state.shutdown_tx.subscribe();
        tokio::spawn(async move {
            if !remote {
                let state = state.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    if let Ok(db) = open_gxserver_database(&state.paths) {
                        let repository =
                            DomainRepository::new(&db, state.metadata.server_id.as_str());
                        backfill_subworker_links(&db, &repository);
                        mark_chats_opened_by_agents(&db, &repository);
                    }
                })
                .await;
            }
            let mut clock = crate::ticks::steady_interval(if remote { REMOTE_TICK } else { TICK });
            loop {
                tokio::select! {
                    _ = shutdown.recv() => break,
                    _ = clock.tick() => {}
                }
                let (ticking, memory) = (state.clone(), memory.clone());
                let questions = tokio::task::spawn_blocking(move || {
                    let mut memory = memory
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    if remote {
                        tick_remote(&ticking, &mut memory)
                    } else {
                        tick_local(&ticking, &mut memory)
                    }
                })
                .await
                .unwrap_or_default();
                for question in questions {
                    pass_question(&state, question).await;
                }
            }
        });
    }
}

/// Tells the worker its subworker waits on an answer, once per question.
async fn pass_question(state: &AppState, question: Question) {
    let sent = coordinator_runtime::send_to_coordinator(
        state,
        &question.link.opener_key(),
        &question.text,
        &Uuid::new_v4().to_string(),
    )
    .await;
    if sent.is_ok() {
        let paths = state.paths.clone();
        let link = question.link;
        let prompt_key = question.prompt_key;
        let _ = tokio::task::spawn_blocking(move || {
            if let Ok(db) = open_gxserver_database(&paths) {
                let _ = set_subworker_reported_prompt(&db, &link, &prompt_key);
            }
        })
        .await;
    }
}

fn question_for(
    link: &SubworkerLink,
    server_id: &str,
    title: &str,
    key: &str,
    summary: &str,
) -> Question {
    let global_ref = create_global_session_ref(
        if link.is_remote() {
            &link.server_id
        } else {
            server_id
        },
        &link.project_id,
        &link.session_id,
    );
    let sender = MessageSender {
        session_id: link.session_id.clone(),
        global_ref: global_ref.clone(),
        title: title.to_string(),
        ..Default::default()
    };
    Question {
        link: link.clone(),
        prompt_key: key.to_string(),
        text: agent_message(
            &sender,
            &report_body(&ThreadReport::Waiting { prompt: summary }, &global_ref),
        ),
    }
}

/// Where a subworker's opener stands.
struct Opener {
    /// Its row is there and running or asleep.
    open: bool,
    /// Its work is over: it was marked done, or it closed.
    done: bool,
}

/// A read that fails leaves the opener open and not done: nothing closes or moves on a guess.
fn opener_of(
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    key: &SessionKey,
) -> Opener {
    const UNKNOWN: Opener = Opener {
        open: true,
        done: false,
    };
    let session = match repository.get_session(&key.0, &key.1) {
        Err(_) => return UNKNOWN,
        Ok(session) => session.filter(|session| !is_closed(session)),
    };
    let Some(session) = session else {
        return Opener {
            open: false,
            done: true,
        };
    };
    if !is_open(&session) {
        return UNKNOWN;
    }
    let (Ok(thread), Ok(coordinator)) = (
        crate::coordinators::read_thread(db, &key.0, &key.1),
        crate::coordinators::read_coordinator(db, &key.0, &key.1),
    ) else {
        return UNKNOWN;
    };
    // Marked done, and not picked up again since.
    let resolved = thread.is_some_and(|thread| thread.is_resolved())
        && !matches!(
            subworker_state(&session, &crate::presentation::now_iso()),
            ThreadState::Working | ThreadState::Waiting
        );
    Opener {
        open: true,
        // A coordinator opens no subworkers of its own: one under it moved up when its worker closed,
        // so its own end is the end.
        done: resolved || coordinator.is_some(),
    }
}

/// Closed for certain, not merely unreadable.
fn is_closed(session: &Value) -> bool {
    effective_lifecycle_state(session) == "stopped"
}

fn is_open(session: &Value) -> bool {
    matches!(
        effective_lifecycle_state(session).as_str(),
        "running" | "sleeping"
    )
}

fn publish(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    keys: &[SessionKey],
) {
    for (project_id, session_id) in keys {
        let _ = schedule_presentation_session_delta(state, db, repository, project_id, session_id);
    }
}

/// A subworker whose worker closed while it still works moves up to the worker's coordinator.
/// Returns the opener it has now.
fn move_up(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    link: &SubworkerLink,
    opener: &Opener,
) -> SessionKey {
    let key = link.opener_key();
    if opener.open {
        return key;
    }
    let Some(coordinator) = coordinator_above(db, &key)
        .filter(|coordinator| *coordinator != key)
        .filter(|coordinator| opener_of(db, repository, coordinator).open)
    else {
        return key;
    };
    if move_subworker(db, link, &coordinator).is_err() {
        return key;
    }
    publish(
        state,
        db,
        repository,
        &[link.key(), key, coordinator.clone()],
    );
    coordinator
}

impl Memory {
    /// Whether the subworker has been closable long enough, and no retry is pending.
    fn may_close(&mut self, key: &SubworkerKey, closable: bool) -> bool {
        if !closable {
            self.closable_since.remove(key);
            return false;
        }
        let now = now_ms();
        let since = *self.closable_since.entry(key.clone()).or_insert(now);
        now - since >= CLOSE_AFTER_MS && self.retry_at.get(key).is_none_or(|at| now >= *at)
    }
}

fn is_finished(state: &str) -> bool {
    matches!(state, "finished" | "sleeping")
}

fn tick_local(state: &AppState, memory: &mut Memory) -> Vec<Question> {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return Vec::new();
    };
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let now = crate::presentation::now_iso();
    let mut questions = Vec::new();
    let mut known: HashSet<SubworkerKey> = HashSet::new();
    for link in list_subworker_links(&db)
        .into_iter()
        .filter(|link| !link.is_remote())
    {
        let key = link.key();
        let Ok(session) = repository.get_session(&key.0, &key.1) else {
            known.insert(subworker_key(&link));
            continue;
        };
        let adopted = crate::coordinators::read_thread(&db, &key.0, &key.1)
            .ok()
            .flatten()
            .is_some()
            || crate::coordinators::read_coordinator(&db, &key.0, &key.1)
                .ok()
                .flatten()
                .is_some()
            || crate::agents::lead_links::read_lead_link(&db, &key.0, &key.1)
                .ok()
                .flatten()
                .is_some();
        // It got a place of its own: a coordinator, its thread, or a lead's session.
        if adopted {
            let _ = remove_subworker_link(&db, "", &key.0, &key.1);
            publish(state, &db, &repository, &[key, link.opener_key()]);
            continue;
        }
        let Some(session) = session.filter(|session| !is_closed(session)) else {
            if link.state != "closed" {
                let _ = set_subworker_state(&db, &link, "closed", "");
                publish(state, &db, &repository, &[key, link.opener_key()]);
            }
            continue;
        };
        known.insert(subworker_key(&link));
        // Neither running, asleep nor closed: wait until it can be read.
        if !is_open(&session) {
            memory.may_close(&subworker_key(&link), false);
            continue;
        }
        let seen = subworker_state(&session, &now);
        if link.state != seen.as_str() {
            let title = session["title"].as_str().unwrap_or_default();
            let _ = set_subworker_state(&db, &link, seen.as_str(), title);
            publish(state, &db, &repository, &[key.clone(), link.opener_key()]);
        }
        let opener = opener_of(&db, &repository, &link.opener_key());
        let to = move_up(state, &db, &repository, &link, &opener);
        let link = SubworkerLink {
            opener_project_id: to.0,
            opener_session_id: to.1,
            ..link
        };
        if seen == ThreadState::Waiting {
            // A card only the user can answer is on the coordinator's row and in its chat.
            if let Some(prompt) = waiting_prompt(&session)
                .filter(|_| !crate::coordinators::thread_needs_user_approval(&session))
                .filter(|prompt| link.reported_prompt_key.as_deref() != Some(prompt.key.as_str()))
                .filter(|_| opener_of(&db, &repository, &link.opener_key()).open)
            {
                questions.push(question_for(
                    &link,
                    state.metadata.server_id.as_str(),
                    session["title"].as_str().unwrap_or_default(),
                    &prompt.key,
                    &prompt.summary,
                ));
            }
        }
        if crate::coordinators::is_finished_unseen(&session)
            && opener_read_ms(&repository, &link.opener_key())
                .is_some_and(|seen_ms| finished_before(&session, seen_ms))
        {
            crate::coordinators::mark_finished_turn_seen(state, &key);
        }
        let closable = opener.done && link.closed_at.is_none() && is_finished(seen.as_str());
        let memory_key = subworker_key(&link);
        if memory.may_close(&memory_key, closable) && !close_if_safe(state, &db, &repository, &link)
        {
            memory.retry_at.insert(memory_key, now_ms() + RETRY_MS);
        }
    }
    // Subworkers here whose opener on another computer was read.
    for (key, seen_ms) in take_seen_there() {
        if matches!(
            repository.get_session(&key.0, &key.1),
            Ok(Some(session)) if finished_before(&session, seen_ms)
        ) {
            crate::coordinators::mark_finished_turn_seen(state, &key);
        }
    }
    // Subworkers here of openers on other computers, once their computer asked.
    for key in asked_to_close() {
        let Some(session) = repository
            .get_session(&key.0, &key.1)
            .ok()
            .flatten()
            .filter(is_open)
        else {
            continue;
        };
        let memory_key = ("asked".to_string(), key.0.clone(), key.1.clone());
        known.insert(memory_key.clone());
        let closable = is_finished(subworker_state(&session, &now).as_str());
        let opener_ref = crate::agents::subworker_links::remote_opener_of(&session)
            .map(|opener| opener.reference)
            .unwrap_or_default();
        if memory.may_close(&memory_key, closable)
            && !close_session_if_safe(state, &db, &repository, &key, &opener_ref, None)
        {
            memory.retry_at.insert(memory_key, now_ms() + RETRY_MS);
        }
    }
    memory.closable_since.retain(|key, _| known.contains(key));
    memory.retry_at.retain(|key, _| known.contains(key));
    questions
}

/// When the user last saw everything in the opener's chat ([`opener_seen_ms`]).
fn opener_read_ms(repository: &DomainRepository<'_>, opener: &SessionKey) -> Option<i64> {
    opener_seen_ms(&repository.get_session(&opener.0, &opener.1).ok()??)
}

fn close_if_safe(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    link: &SubworkerLink,
) -> bool {
    let opener = link.opener_key();
    let folder = repository
        .get_session(&opener.0, &opener.1)
        .ok()
        .flatten()
        .and_then(|session| session["cwd"].as_str().map(str::to_string));
    let opener = create_global_session_ref(state.metadata.server_id.as_str(), &opener.0, &opener.1);
    close_session_if_safe(
        state,
        db,
        repository,
        &link.key(),
        &opener,
        folder.as_deref(),
    )
}

/// Closes a finished subworker as a session's own Close does, unless anything speaks for keeping it
/// (session_keep_open.rs). Whether it closed.
fn close_session_if_safe(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    key: &SessionKey,
    opener_ref: &str,
    shared_folder: Option<&str>,
) -> bool {
    super::session_keep_open::subworker_keep_open_reason(db, repository, key, shared_folder)
        .is_none()
        && super::session_keep_open::close_by_itself(state, key, "subworkerFinished", opener_ref)
}

fn tick_remote(state: &AppState, memory: &mut Memory) -> Vec<Question> {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return Vec::new();
    };
    let server_id = state.metadata.server_id.as_str();
    let repository = DomainRepository::new(&db, server_id);
    let mut by_computer: BTreeMap<String, Vec<SubworkerLink>> = BTreeMap::new();
    for link in list_subworker_links(&db)
        .into_iter()
        .filter(|link| link.is_remote() && link.closed_at.is_none())
    {
        by_computer
            .entry(link.server_id.clone())
            .or_default()
            .push(link);
    }
    let mut questions = Vec::new();
    let mut known: HashSet<SubworkerKey> = HashSet::new();
    for (computer_id, links) in by_computer {
        known.extend(links.iter().map(subworker_key));
        let Some(computer) =
            crate::connected_computers::find(&computer_id).filter(|computer| computer.agent_access)
        else {
            continue;
        };
        let (mut close, mut read) = (Vec::new(), Vec::new());
        for link in &links {
            let opener = opener_of(&db, &repository, &link.opener_key());
            move_up(state, &db, &repository, link, &opener);
            if let Some(seen_ms) = opener_read_ms(&repository, &link.opener_key()) {
                read.push(json!({
                    "projectId": link.project_id,
                    "sessionId": link.session_id,
                    "seenAtMs": seen_ms,
                }));
            }
            if memory.may_close(
                &subworker_key(link),
                opener.done && is_finished(link.state.as_str()),
            ) {
                close.push(json!({ "projectId": link.project_id, "sessionId": link.session_id }));
            }
        }
        // The opener each subworker was made under, which its session names even after a move.
        let openers: HashSet<String> = links
            .iter()
            .map(|link| {
                create_global_session_ref(
                    server_id,
                    &link.opener_project_id,
                    &link.opener_session_id,
                )
            })
            .collect();
        let Some(answer) = coordinator_remote_runtime::remote_rpc(
            &computer,
            SUBWORKER_SESSIONS_ENDPOINT,
            json!({
                "openers": openers,
                "subworkers": links.iter().map(|link| json!({ "projectId": link.project_id, "sessionId": link.session_id })).collect::<Vec<_>>(),
                "close": close,
                "seen": read,
            }),
        ) else {
            continue;
        };
        let rows = answer["subworkers"].as_array().cloned().unwrap_or_default();
        let text = |row: &Value, key: &str| row[key].as_str().unwrap_or_default().to_string();
        for link in &links {
            let row = rows.iter().find(|row| {
                text(row, "projectId") == link.project_id
                    && text(row, "sessionId") == link.session_id
            });
            let thread = subworker_key(link);
            let read = row.map(|row| crate::coordinators::with_own_key(&thread, row.clone()));
            crate::coordinators::remote_thread_read_arrived(state, &thread, read, false);
            let seen = row.map_or("closed".to_string(), |row| text(row, "state"));
            let title = row.map(|row| text(row, "title")).unwrap_or_default();
            if seen != link.state || (!title.is_empty() && title != link.title) {
                let _ = set_subworker_state(&db, link, &seen, &title);
                publish(state, &db, &repository, &[link.opener_key()]);
            }
            let Some(row) = row.filter(|_| seen == "waiting") else {
                continue;
            };
            let prompt = text(row, "promptKey");
            if !prompt.is_empty()
                && row["needsApproval"] != true
                && link.reported_prompt_key.as_deref() != Some(prompt.as_str())
                && opener_of(&db, &repository, &link.opener_key()).open
            {
                questions.push(question_for(
                    link,
                    server_id,
                    &title,
                    &prompt,
                    &text(row, "promptSummary"),
                ));
            }
        }
        // A subworker a subworker there opened sits beside it, under the same opener here.
        for row in &rows {
            let (subworker, opener) = (
                (text(row, "projectId"), text(row, "sessionId")),
                text(row, "opener"),
            );
            let mut parts = opener.split(':').skip(1).map(str::to_string);
            if links.iter().any(|link| link.key() == subworker) || !openers.contains(&opener) {
                continue;
            }
            if let (Some(project), Some(session)) = (parts.next(), parts.next()) {
                let opener = (project, session);
                if crate::agents::subworker_links::add_subworker_link(
                    &db,
                    &computer_id,
                    &subworker,
                    &opener,
                    &text(row, "title"),
                )
                .unwrap_or(false)
                {
                    publish(state, &db, &repository, &[opener]);
                }
            }
        }
    }
    memory.closable_since.retain(|key, _| known.contains(key));
    questions
}
