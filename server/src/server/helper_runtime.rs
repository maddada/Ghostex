//! Watches the helpers (server/src/agents/helper_links/): keeps each one's state for the sidebar,
//! passes a helper's question to its worker, moves a helper up when its worker closes first, and
//! closes a finished one once its worker is done.

use super::*;

use std::collections::{BTreeMap, HashMap, HashSet};

use crate::agents::helper_links::{
    asked_to_close, backfill_helper_links, coordinator_above, helper_state, list_helper_links,
    move_helper, remove_helper_link, set_helper_reported_prompt, set_helper_state, HelperLink,
    HELPER_SESSIONS_ENDPOINT,
};
use crate::coordinators::{
    agent_message, report_body, waiting_prompt, MessageSender, SessionKey, ThreadReport,
    ThreadState,
};
use crate::ids::create_global_session_ref;
use crate::presentation::effective_lifecycle_state;
use crate::session_git_status::{run_git_probe_command, run_git_probe_command_with_status};

const TICK: Duration = Duration::from_secs(4);
const REMOTE_TICK: Duration = Duration::from_secs(8);
/// A helper must stay out of work this long, and its worker done this long, before it closes.
const CLOSE_AFTER_MS: i64 = 30_000;
/// A failed close or a helper kept for its changes is looked at again after this.
const RETRY_MS: i64 = 5 * 60_000;

type HelperKey = (String, String, String);

#[derive(Default)]
struct Memory {
    /// Since when a helper is finished while its worker is done.
    closable_since: HashMap<HelperKey, i64>,
    retry_at: HashMap<HelperKey, i64>,
}

struct Question {
    link: HelperLink,
    prompt_key: String,
    text: String,
}

fn helper_key(link: &HelperLink) -> HelperKey {
    (
        link.server_id.clone(),
        link.project_id.clone(),
        link.session_id.clone(),
    )
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

pub(crate) fn start_helper_runtime(state: Arc<AppState>) {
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
                        backfill_helper_links(&db, &repository);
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

/// Tells the worker its helper waits on an answer, once per question.
async fn pass_question(state: &AppState, question: Question) {
    let sent = coordinator_runtime::send_to_coordinator(
        state,
        &question.link.opener_key(),
        &question.text,
        &Uuid::new_v4().to_string(),
    )
    .await;
    if sent.is_ok() {
        if let Ok(db) = open_gxserver_database(&state.paths) {
            let _ = set_helper_reported_prompt(&db, &question.link, &question.prompt_key);
        }
    }
}

fn question_for(
    link: &HelperLink,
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

/// Where a helper's opener stands.
struct Opener {
    /// Its row is there and running or asleep.
    open: bool,
    /// Its work is over: it was marked done, or it closed.
    done: bool,
}

fn opener_of(
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    key: &SessionKey,
) -> Opener {
    let open = repository
        .get_session(&key.0, &key.1)
        .ok()
        .flatten()
        .is_some_and(|session| is_open(&session));
    let resolved = crate::coordinators::read_thread(db, &key.0, &key.1)
        .ok()
        .flatten()
        .is_some_and(|thread| thread.is_resolved());
    // A helper that moved up to its coordinator lost its worker, so its own end is the end.
    let coordinator = crate::coordinators::read_coordinator(db, &key.0, &key.1)
        .ok()
        .flatten()
        .is_some();
    Opener {
        open,
        done: !open || resolved || coordinator,
    }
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

/// A helper whose worker closed while it still works moves up to the worker's coordinator.
/// Returns the opener it has now.
fn move_up(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    link: &HelperLink,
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
    if move_helper(db, link, &coordinator).is_err() {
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
    /// Whether the helper has been closable long enough, and no retry is pending.
    fn may_close(&mut self, key: &HelperKey, closable: bool) -> bool {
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
    let mut known: HashSet<HelperKey> = HashSet::new();
    for link in list_helper_links(&db)
        .into_iter()
        .filter(|link| !link.is_remote())
    {
        let key = link.key();
        let session = repository.get_session(&key.0, &key.1).ok().flatten();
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
            let _ = remove_helper_link(&db, "", &key.0, &key.1);
            publish(state, &db, &repository, &[key, link.opener_key()]);
            continue;
        }
        let Some(session) = session.filter(is_open) else {
            if link.state != "closed" {
                let _ = set_helper_state(&db, &link, "closed", "");
                publish(state, &db, &repository, &[key, link.opener_key()]);
            }
            continue;
        };
        known.insert(helper_key(&link));
        let seen = helper_state(&session, &now);
        if link.state != seen.as_str() {
            let title = session["title"].as_str().unwrap_or_default();
            let _ = set_helper_state(&db, &link, seen.as_str(), title);
            publish(state, &db, &repository, &[key.clone(), link.opener_key()]);
        }
        let opener = opener_of(&db, &repository, &link.opener_key());
        let to = move_up(state, &db, &repository, &link, &opener);
        let link = HelperLink {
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
        let closable = opener.done && link.closed_at.is_none() && is_finished(seen.as_str());
        let memory_key = helper_key(&link);
        if memory.may_close(&memory_key, closable) && !close_if_safe(state, &db, &session, &link) {
            memory.retry_at.insert(memory_key, now_ms() + RETRY_MS);
        }
    }
    // Helpers here of openers on other computers, once their computer asked.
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
        let closable = is_finished(helper_state(&session, &now).as_str());
        let opener_ref = crate::agents::helper_links::remote_opener_of(&session)
            .map(|opener| opener.reference)
            .unwrap_or_default();
        if memory.may_close(&memory_key, closable)
            && !close_session_if_safe(state, &db, &session, &key, &opener_ref)
        {
            memory.retry_at.insert(memory_key, now_ms() + RETRY_MS);
        }
    }
    memory.closable_since.retain(|key, _| known.contains(key));
    memory.retry_at.retain(|key, _| known.contains(key));
    questions
}

fn close_if_safe(
    state: &AppState,
    db: &rusqlite::Connection,
    session: &Value,
    link: &HelperLink,
) -> bool {
    let opener = create_global_session_ref(
        state.metadata.server_id.as_str(),
        &link.opener_project_id,
        &link.opener_session_id,
    );
    close_session_if_safe(state, db, session, &link.key(), &opener)
}

/// Closes a finished helper as a session's own Close does, unless a message still waits for it or
/// its worktree holds changes that are not merged. Whether it closed.
fn close_session_if_safe(
    state: &AppState,
    db: &rusqlite::Connection,
    session: &Value,
    key: &SessionKey,
    opener_ref: &str,
) -> bool {
    let queued: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM session_chat_queued_prompts WHERE projectId = ?1 AND sessionId = ?2",
            [&key.0, &key.1],
            |row| row.get(0),
        )
        .unwrap_or(1);
    if queued > 0 || !worktree_is_merged(session) {
        return false;
    }
    let mut params = Map::new();
    for (name, value) in [
        ("action", "close"),
        ("projectId", key.0.as_str()),
        ("sessionId", key.1.as_str()),
        ("reason", "helperFinished"),
        ("closeSource", "server.helperFinished"),
        ("closedByRef", opener_ref),
    ] {
        params.insert(name.to_string(), json!(value));
    }
    dispatch_zmx_lifecycle_http_blocking(
        state,
        "/api/transitionSession".to_string(),
        Uuid::new_v4().to_string(),
        params,
    )
    .response
    .status()
    .is_success()
}

/// Whether the worktree made for the session holds nothing that is not on the default branch.
/// `true` for a session with no worktree of its own; `false` when git cannot say.
fn worktree_is_merged(session: &Value) -> bool {
    let Some(marker) = crate::worktree_sessions::read_worktree_session_marker(session) else {
        return true;
    };
    if !std::path::Path::new(&marker.path).is_dir() {
        return true;
    }
    run_git_probe_command(
        &marker.path,
        &["status", "--porcelain", "--untracked-files=all"],
    )
    .is_some_and(|status| status.trim().is_empty())
        && run_git_probe_command_with_status(
            &marker.path,
            &[
                "merge-base",
                "--is-ancestor",
                "HEAD",
                "refs/remotes/origin/HEAD",
            ],
        )
        .is_some_and(|(code, _)| code == 0)
}

fn tick_remote(state: &AppState, memory: &mut Memory) -> Vec<Question> {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return Vec::new();
    };
    let server_id = state.metadata.server_id.as_str();
    let repository = DomainRepository::new(&db, server_id);
    let mut by_computer: BTreeMap<String, Vec<HelperLink>> = BTreeMap::new();
    for link in list_helper_links(&db)
        .into_iter()
        .filter(|link| link.is_remote() && link.closed_at.is_none())
    {
        by_computer
            .entry(link.server_id.clone())
            .or_default()
            .push(link);
    }
    let mut questions = Vec::new();
    let mut known: HashSet<HelperKey> = HashSet::new();
    for (computer_id, links) in by_computer {
        known.extend(links.iter().map(helper_key));
        let Some(computer) =
            crate::connected_computers::find(&computer_id).filter(|computer| computer.agent_access)
        else {
            continue;
        };
        let mut close = Vec::new();
        for link in &links {
            let opener = opener_of(&db, &repository, &link.opener_key());
            move_up(state, &db, &repository, link, &opener);
            if memory.may_close(
                &helper_key(link),
                opener.done && is_finished(link.state.as_str()),
            ) {
                close.push(json!({ "projectId": link.project_id, "sessionId": link.session_id }));
            }
        }
        // The opener each helper was made under, which its session names even after a move.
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
            HELPER_SESSIONS_ENDPOINT,
            json!({
                "openers": openers,
                "helpers": links.iter().map(|link| json!({ "projectId": link.project_id, "sessionId": link.session_id })).collect::<Vec<_>>(),
                "close": close,
            }),
        ) else {
            continue;
        };
        let rows = answer["helpers"].as_array().cloned().unwrap_or_default();
        let text = |row: &Value, key: &str| row[key].as_str().unwrap_or_default().to_string();
        for link in &links {
            let row = rows.iter().find(|row| {
                text(row, "projectId") == link.project_id
                    && text(row, "sessionId") == link.session_id
            });
            let thread = helper_key(link);
            crate::coordinators::note_remote_thread_read(&thread, row.cloned());
            let seen = row.map_or("closed".to_string(), |row| text(row, "state"));
            let title = row.map(|row| text(row, "title")).unwrap_or_default();
            if seen != link.state || (!title.is_empty() && title != link.title) {
                let _ = set_helper_state(&db, link, &seen, &title);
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
        // A helper a helper there opened sits beside it, under the same opener here.
        for row in &rows {
            let (helper, opener) = (
                (text(row, "projectId"), text(row, "sessionId")),
                text(row, "opener"),
            );
            let mut parts = opener.split(':').skip(1).map(str::to_string);
            if links.iter().any(|link| link.key() == helper) || !openers.contains(&opener) {
                continue;
            }
            if let (Some(project), Some(session)) = (parts.next(), parts.next()) {
                let opener = (project, session);
                if crate::agents::helper_links::add_helper_link(
                    &db,
                    &computer_id,
                    &helper,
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
