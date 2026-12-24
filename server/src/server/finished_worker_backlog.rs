//! Once per gxserver: the finished workers that had piled up before they closed by themselves are let
//! into the same pass (CDXC:Coordinators 2026-12-24 DECISION in coordinators/finished_workers.rs).
//!
//! One its coordinator kept open on purpose is left out, where something says so: it was started as a
//! reusable thread, its title says to keep it, or the coordinator's own chat holds the `--keep-open`
//! that left it open. Marking a worker done never saved that anywhere before.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;

use serde_json::Value;

use super::AppState;
use crate::coordinators::{self, FinishedWorker, SessionKey};
use crate::domain::DomainRepository;

/// BLOCKING. `None` when something could not be read or saved, and the next pass tries again.
/// `since`: when the pass first ran.
pub(super) fn mark_old_workers(
    state: &AppState,
    db: &rusqlite::Connection,
    since: &str,
) -> Option<()> {
    if coordinators::old_finished_workers_marked(db).ok()? {
        return Some(());
    }
    let repository = DomainRepository::new(db, state.metadata.server_id.as_str());
    let mut by_coordinator: HashMap<SessionKey, Vec<FinishedWorker>> = HashMap::new();
    for worker in coordinators::list_old_finished_workers(db, since).ok()? {
        let session = repository.get_session(&worker.key.1, &worker.key.2);
        if matches!(&session, Ok(Some(session)) if !says_keep(session)) {
            by_coordinator
                .entry(worker.coordinator.clone())
                .or_default()
                .push(worker);
        }
    }
    let mut old = Vec::new();
    for (coordinator, workers) in by_coordinator {
        // A chat that cannot be read may say any of them was kept.
        if let Some(kept) = kept_open_in_chat(state, &repository, &coordinator, &workers) {
            old.extend(
                workers
                    .into_iter()
                    .filter(|worker| !kept.contains(&worker.session_key())),
            );
        }
    }
    coordinators::mark_old_finished_workers(db, &old).ok()
}

/// Whether the thread itself says it is meant to stay (`is_reusable_thread` in
/// coordinator_runtime.rs also guesses from words in the brief, which many ordinary briefs use).
fn says_keep(session: &Value) -> bool {
    let title = coordinators::session_title_of(session).to_ascii_lowercase();
    session
        .pointer("/runtimeSettings/reusableThread")
        .and_then(Value::as_bool)
        == Some(true)
        || ["reusable", "keep open", "keep-open"]
            .iter()
            .any(|words| title.contains(words))
}

/// The threads the coordinator's chat says it marked done and left open. `None` when a chat that
/// is there could not be read.
fn kept_open_in_chat(
    state: &AppState,
    repository: &DomainRepository<'_>,
    coordinator: &SessionKey,
    workers: &[FinishedWorker],
) -> Option<HashSet<SessionKey>> {
    let mut kept = HashSet::new();
    for chat in coordinator_chats(state, repository, coordinator)? {
        let mut lines = BufReader::new(File::open(&chat).ok()?);
        let mut line = Vec::new();
        while lines.read_until(b'\n', &mut line).ok()? > 0 {
            let text = String::from_utf8_lossy(&line);
            // The command, or its answer ("Marked … done; its session stays open…"). By the thread's
            // own id, since commands may leave out the rest of its reference.
            if text.contains("--keep-open") || text.contains("its session stays open") {
                kept.extend(
                    workers
                        .iter()
                        .filter(|worker| text.contains(&worker.key.2))
                        .map(FinishedWorker::session_key),
                );
            }
            line.clear();
        }
    }
    Some(kept)
}

/// The coordinator's chat now and the ones it had before a clear. Empty when it is gone or its
/// agent keeps none: nothing says that it kept a thread open.
fn coordinator_chats(
    state: &AppState,
    repository: &DomainRepository<'_>,
    coordinator: &SessionKey,
) -> Option<HashSet<PathBuf>> {
    let Some(session) = repository
        .get_session(&coordinator.0, &coordinator.1)
        .ok()?
    else {
        return Some(HashSet::new());
    };
    let agent = crate::session_chat::resolve_session_chat_transcript_agent(
        crate::session_chat_follower::session_chat_agent_for_session(&session).as_deref(),
    );
    let Some(agent) = agent else {
        return Some(HashSet::new());
    };
    let current =
        crate::session_chat_read::session_transcript(state, &coordinator.0, &coordinator.1)
            .map(|(_, path)| path);
    let earlier = session
        .pointer("/runtimeSettings/previousAgentSessionIds")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter_map(Value::as_str)
        .filter_map(|id| {
            crate::session_chat::resolve_session_chat_transcript_path(agent, Some(id), None)
        });
    Some(earlier.chain(current).collect())
}
