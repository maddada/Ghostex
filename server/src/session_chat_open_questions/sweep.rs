//! The pass over every session every few seconds.

use super::*;

/// How often running sessions are brought up to date.
const SWEEP_INTERVAL: Duration = Duration::from_secs(10);

/// Brings every running session's record up to date every few seconds, without notifying.
/// Sessions whose transcript `(identity, size, mtime)`, relevant runtime settings, queued answers,
/// and page records have not changed skip re-reading and re-settling.
pub(crate) fn spawn_open_questions_task(state: &Arc<AppState>) -> tokio::task::JoinHandle<()> {
    let state = state.clone();
    let mut shutdown = state.shutdown_tx.subscribe();
    tokio::spawn(async move {
        loop {
            let sweep_state = state.clone();
            let _ = crate::server::blocking_background(move || sweep(&sweep_state)).await;
            tokio::select! {
                _ = shutdown.recv() => break,
                _ = tokio::time::sleep(SWEEP_INTERVAL) => {}
            }
        }
    })
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct SweepSkipKey {
    updated_at: String,
    runtime_hash: u64,
    pub(super) transcript: Option<(PathBuf, TranscriptFileVersion)>,
    pub(super) page_records_gen: u64,
    has_queued: bool,
    coordinator_revisions: Option<(i64, u64)>,
}

fn hash_json_value(value: &Value, hasher: &mut impl std::hash::Hasher) {
    use std::hash::Hash;
    match value {
        Value::Null => 0u8.hash(hasher),
        Value::Bool(flag) => {
            1u8.hash(hasher);
            flag.hash(hasher);
        }
        Value::Number(num) => {
            2u8.hash(hasher);
            if let Some(i) = num.as_i64() {
                0u8.hash(hasher);
                i.hash(hasher);
            } else if let Some(u) = num.as_u64() {
                1u8.hash(hasher);
                u.hash(hasher);
            } else if let Some(f) = num.as_f64() {
                2u8.hash(hasher);
                f.to_bits().hash(hasher);
            }
        }
        Value::String(text) => {
            3u8.hash(hasher);
            text.hash(hasher);
        }
        Value::Array(items) => {
            4u8.hash(hasher);
            items.len().hash(hasher);
            for item in items {
                hash_json_value(item, hasher);
            }
        }
        Value::Object(map) => {
            5u8.hash(hasher);
            map.len().hash(hasher);
            for (k, v) in map {
                k.hash(hasher);
                hash_json_value(v, hasher);
            }
        }
    }
}

fn sweep_runtime_hash(session: &Value) -> u64 {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};
    let mut hasher = DefaultHasher::new();
    let Some(runtime) = session.get("runtimeSettings").and_then(Value::as_object) else {
        return 0;
    };
    for key in [
        RUNTIME_KEY,
        LATER_KEY,
        LATER_UNTIL_KEY,
        REMINDED_KEY,
        REMOVED_KEY,
        OPENED_KEY,
        READ_PINGS_KEY,
        LINKED_KEY,
        PUBLISHED_KEY,
        WITHDRAWN_TAGS_KEY,
        "sessionChatAnswersSent",
        "agentSessionId",
        "agentSessionPath",
    ] {
        key.hash(&mut hasher);
        if let Some(val) = runtime.get(key) {
            1u8.hash(&mut hasher);
            hash_json_value(val, &mut hasher);
        } else {
            0u8.hash(&mut hasher);
        }
    }
    hasher.finish()
}

fn sweep_skip_cache() -> &'static Mutex<HashMap<String, SweepSkipKey>> {
    static CACHE: OnceLock<Mutex<HashMap<String, SweepSkipKey>>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

/// Whether `session` has a wall-clock sweep timer that can flip its open-questions state without
/// any database or transcript write: an active snooze in `LATER_UNTIL_KEY`, or an unpasted
/// `PUBLISHED_KEY` Live page that is still inside its idle/working grace window.
fn session_has_pending_sweep_timers(
    state: &AppState,
    db: &rusqlite::Connection,
    session: &Value,
    project_id: &str,
    session_id: &str,
    is_coordinator: bool,
) -> bool {
    let has_snooze = session
        .pointer(&format!("/runtimeSettings/{LATER_UNTIL_KEY}"))
        .and_then(Value::as_object)
        .is_some_and(|map| {
            map.values()
                .any(|at| !at.as_i64().is_some_and(snooze::is_indefinite))
        });
    if has_snooze {
        return true;
    }
    let Some(published) = session
        .pointer(&format!("/runtimeSettings/{PUBLISHED_KEY}"))
        .and_then(Value::as_array)
        .filter(|arr| !arr.is_empty())
    else {
        return false;
    };
    // V2 coordinators surface all published pages immediately (`direct_surface = true`), so their
    // published pages never wait on an unpasted grace timer.
    if is_coordinator
        && crate::coordinators::is_coordinator_v2(
            db,
            &(project_id.to_string(), session_id.to_string()),
        )
    {
        return false;
    }
    let working = crate::session_chat_follower::session_chat_hook_working(session);
    let now = now_ms();
    published.iter().filter_map(Value::as_str).any(|id| {
        match crate::visual_pages::read_published_page_summary(
            &state.paths.root_dir,
            id,
            project_id,
            session_id,
        ) {
            crate::visual_pages::PublishedPageSummaryRead::Found(summary) => {
                !summary.retired
                    && !summary.answered
                    && !summary.immediate_surface
                    && summary.from_thread.is_none()
                    && !is_agent_task_page(&summary.title)
                    && !unpasted_past_grace(summary.created_ms, working, false, now)
            }
            crate::visual_pages::PublishedPageSummaryRead::NotApplicable => false,
            crate::visual_pages::PublishedPageSummaryRead::ReadFailed => true,
        }
    })
}

fn transcript_version_for_session(session: &Value) -> Option<(PathBuf, TranscriptFileVersion)> {
    let agent =
        resolve_session_chat_transcript_agent(session_chat_agent_for_session(session).as_deref())?;
    let path = resolve_session_chat_transcript_path(
        agent,
        read_runtime_text(session, "agentSessionId").as_deref(),
        read_runtime_text(session, "agentSessionPath").as_deref(),
    )?;
    let version = read_transcript_file_version(&path).ok()?;
    Some((path, version))
}

fn sweep(state: &AppState) {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return;
    };
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let sessions = repository.running_sessions().unwrap_or_default();
    let queued_sessions: HashSet<(String, String)> = db
        .prepare_cached("SELECT DISTINCT projectId, sessionId FROM session_chat_queued_prompts")
        .ok()
        .and_then(|mut stmt| {
            stmt.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .ok()
            .map(|rows| rows.flatten().collect())
        })
        .unwrap_or_default();
    let coordinator_keys: HashSet<(String, String)> = db
        .prepare_cached("SELECT projectId, sessionId FROM coordinators")
        .ok()
        .and_then(|mut stmt| {
            stmt.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .ok()
            .map(|rows| rows.flatten().collect())
        })
        .unwrap_or_default();
    let page_records_gen = crate::visual_pages::page_records_generation();
    let presentation_rev = if coordinator_keys.is_empty() {
        0
    } else {
        crate::presentation::read_presentation_revision(&db).unwrap_or(0)
    };
    let work_items_gen = if coordinator_keys.is_empty() {
        0
    } else {
        crate::coordinators::work_items_write_generation()
    };
    let mut active = HashSet::with_capacity(sessions.len());
    for session in sessions.iter() {
        let (Some(project_id), Some(session_id)) = (
            session.get("projectId").and_then(Value::as_str),
            session.get("sessionId").and_then(Value::as_str),
        ) else {
            continue;
        };
        let observer_key = crate::server::session_observer_key(project_id, session_id);
        active.insert(observer_key.clone());
        let pair = (project_id.to_string(), session_id.to_string());
        let is_coordinator = coordinator_keys.contains(&pair);
        let updated_at = session
            .get("updatedAt")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let transcript = transcript_version_for_session(session);
        let key = SweepSkipKey {
            updated_at,
            runtime_hash: sweep_runtime_hash(session),
            transcript,
            page_records_gen,
            has_queued: queued_sessions.contains(&pair),
            coordinator_revisions: is_coordinator.then_some((presentation_rev, work_items_gen)),
        };
        // Sessions with active snoozes or young unpasted published pages are omitted from
        // `sweep_skip_cache`, so a cache hit here proves no pending sweep timers existed and
        // avoids reading published page records from disk on steady-state sweeps.
        if sweep_skip_cache()
            .lock()
            .ok()
            .is_some_and(|cache| cache.get(&observer_key) == Some(&key))
        {
            continue;
        }
        let outcome = refresh_with_session(
            state,
            &db,
            &repository,
            session,
            project_id,
            session_id,
            None,
        );
        // Never insert into `sweep_skip_cache` when:
        // - `outcome.wrote_session`: mutating sweeps must not adopt a re-read row's runtime hash
        //   as evidence that concurrent input changes (e.g. `set_later`) were processed; the next
        //   sweep will confirm the settled steady state (`wrote_session == false`) and cache then.
        // - `outcome.retry_needed`: a session DB write (such as `write_record`) or published-page
        //   summary read failed transiently and must retry.
        // - `outcome.deferred_unpasted_page` or `session_has_pending_sweep_timers`: a grace or
        //   snooze timer must still wake a later sweep.
        if outcome.wrote_session
            || outcome.retry_needed
            || outcome.deferred_unpasted_page
            || session_has_pending_sweep_timers(
                state,
                &db,
                session,
                project_id,
                session_id,
                is_coordinator,
            )
        {
            if let Ok(mut cache) = sweep_skip_cache().lock() {
                cache.remove(&observer_key);
            }
        } else if let Ok(mut cache) = sweep_skip_cache().lock() {
            cache.insert(observer_key, key);
        }
    }
    if let Ok(mut cache) = sweep_skip_cache().lock() {
        cache.retain(|key, _| active.contains(key));
    }
    if let Ok(mut ledgers) = ledgers().lock() {
        ledgers.retain(|key, _| active.contains(key));
    }
}
