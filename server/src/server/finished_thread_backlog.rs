//! Once per gxserver: the threads that were already done before finished threads closed by
//! themselves get the same mark as new ones, so the same checks close them, a few per pass
//! (CDXC:Coordinators 2026-12-24 DECISION in coordinators/finished_by_itself.rs).
//!
//! A thread its coordinator kept open on purpose gets none, where something says so: it was started
//! as a reusable thread, its title says to keep it, or the coordinator's own chat holds the
//! `--keep-open` that left it open. Marking a thread done never saved that anywhere else.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::sync::Arc;

use serde_json::Value;

use super::AppState;
use crate::coordinators::{self, OpenDoneThread, SessionKey};
use crate::domain::DomainRepository;
use crate::storage::open_gxserver_database;

/// Whether the old threads have their marks now. `false` when something could not be saved or
/// read, and the next pass tries again.
pub(super) async fn mark_old_threads(state: &Arc<AppState>, started_at: &str) -> bool {
    let (state, started_at) = (state.clone(), started_at.to_string());
    tokio::task::spawn_blocking(move || mark(&state, &started_at).is_some())
        .await
        .unwrap_or(false)
}

/// BLOCKING.
fn mark(state: &AppState, started_at: &str) -> Option<()> {
    let db = open_gxserver_database(&state.paths).ok()?;
    if coordinators::old_finished_threads_marked(&db).ok()? {
        return Some(());
    }
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let mut by_coordinator: HashMap<SessionKey, Vec<OpenDoneThread>> = HashMap::new();
    for thread in coordinators::list_open_done_threads(&db, started_at).ok()? {
        let session = repository.get_session(&thread.key.0, &thread.key.1);
        if matches!(&session, Ok(Some(session)) if !says_keep(session)) {
            by_coordinator
                .entry(thread.coordinator.clone())
                .or_default()
                .push(thread);
        }
    }
    let mut old = Vec::new();
    for (coordinator, threads) in by_coordinator {
        // A chat that cannot be read may say any of them was kept.
        if let Some(kept) = kept_open_in_chat(state, &repository, &coordinator, &threads) {
            old.extend(
                threads
                    .into_iter()
                    .filter(|thread| !kept.contains(&thread.key)),
            );
        }
    }
    coordinators::mark_old_finished_threads(&db, &old).ok()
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
    threads: &[OpenDoneThread],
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
                    threads
                        .iter()
                        .filter(|thread| text.contains(&thread.key.1))
                        .map(|thread| thread.key.clone()),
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
