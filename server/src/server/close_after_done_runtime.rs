//! Close After Done's clock: once a second, every armed session's countdown is advanced, the
//! sessions whose countdown started or stopped are published, and the ones whose countdown ran
//! out while they are still Done are closed through `/api/transitionSession`.
//!
//! SEE-ALSO: server/src/close_after_done.rs (the armed set, the rule and the fields).

use super::*;

use crate::close_after_done::{self, CountdownStep};

const TICK: Duration = Duration::from_secs(1);

fn wake_signal() -> &'static tokio::sync::Notify {
    static WAKE: std::sync::OnceLock<tokio::sync::Notify> = std::sync::OnceLock::new();
    WAKE.get_or_init(tokio::sync::Notify::new)
}

pub(crate) fn start_close_after_done_runtime(state: Arc<AppState>) {
    let mut shutdown = state.shutdown_tx.subscribe();
    tokio::spawn(async move {
        let wake = wake_signal();
        // Check once at startup for any persisted armed sessions, then sleep until armed instead
        // of waking every second to run a blocking SQLite query when nothing is armed.
        let mut has_armed = true;
        loop {
            if has_armed {
                let ticking = state.clone();
                has_armed = tokio::task::spawn_blocking(move || tick(&ticking))
                    .await
                    .unwrap_or(false);
            }
            if has_armed {
                tokio::select! {
                    _ = shutdown.recv() => break,
                    _ = wake.notified() => {}
                    _ = tokio::time::sleep(TICK) => {}
                }
            } else {
                tokio::select! {
                    _ = shutdown.recv() => break,
                    _ = wake.notified() => {
                        has_armed = true;
                    }
                }
            }
        }
    });
}

/// `/api/toggleCloseAfterDone`, publishing the session so every client shows the armed state.
pub(crate) fn toggle_close_after_done(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    params: &Map<String, Value>,
) -> std::result::Result<Value, DomainStateError> {
    let arm_refusal = (!crate::delayed_actions_feature::close_after_done_on(&state.paths))
        .then(crate::delayed_actions_feature::close_after_done_off_message);
    let result = close_after_done::toggle(db, repository, params, arm_refusal)?;
    if let (Some(project_id), Some(session_id)) = (
        result.get("projectId").and_then(Value::as_str),
        result.get("sessionId").and_then(Value::as_str),
    ) {
        schedule_presentation_session_delta(state, db, repository, project_id, session_id)?;
    }
    if result.get("armed").and_then(Value::as_bool) == Some(true) {
        wake_signal().notify_one();
    }
    Ok(result)
}

/// Returns `true` while at least one session remains armed so the clock keeps ticking only when needed.
fn tick(state: &AppState) -> bool {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return true;
    };
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let Ok(armed) = close_after_done::read_armed(&db) else {
        return true;
    };
    if armed.is_empty() {
        return false;
    }
    let now_ms = chrono::Utc::now().timestamp_millis();
    for key in armed {
        let (project_id, session_id) = (key.0.as_str(), key.1.as_str());
        let Ok(delta) = build_presentation_session_delta(&db, &repository, project_id, session_id)
        else {
            continue;
        };
        // A session that left the presentation (closed, removed) is no longer armed, and neither
        // is an orchestrator (CDXC:Sessions 2026-10-21 on `close_after_done::is_orchestrator`).
        if delta.get("type").and_then(Value::as_str) == Some("sessionRemoved")
            || close_after_done::is_orchestrator(&db, &key)
        {
            let _ = close_after_done::disarm(&db, &key);
            let _ = schedule_presentation_session_delta(
                state,
                &db,
                &repository,
                project_id,
                session_id,
            );
            continue;
        }
        let done = delta.get("session").is_some_and(close_after_done::is_done)
            && !waits_on_user(&repository, project_id, session_id);
        let mut step = close_after_done::step(&key, done, now_ms);
        if step == CountdownStep::Close
            && super::session_auto_sleep_sweep::screen_waits_for_approval(
                state, project_id, session_id,
            ) == Some(true)
        {
            step = close_after_done::step(&key, false, now_ms);
        }
        match step {
            CountdownStep::Unchanged => {}
            CountdownStep::Changed => {
                let _ = schedule_presentation_session_delta(
                    state,
                    &db,
                    &repository,
                    project_id,
                    session_id,
                );
            }
            CountdownStep::Close => {
                let _ = close_after_done::disarm(&db, &key);
                let mut params = Map::new();
                params.insert("action".into(), json!("close"));
                params.insert("projectId".into(), json!(project_id));
                params.insert("reason".into(), json!("closeAfterDone"));
                params.insert("closeSource".into(), json!("server.closeAfterDone"));
                params.insert("sessionId".into(), json!(session_id));
                let _ = dispatch_zmx_lifecycle_http_blocking(
                    state,
                    "/api/transitionSession".to_string(),
                    "close-after-done".to_string(),
                    params,
                );
                // A close the provider refused leaves the session in place and no longer armed;
                // clients must see the badge go either way.
                let _ = schedule_presentation_session_delta(
                    state,
                    &db,
                    &repository,
                    project_id,
                    session_id,
                );
            }
        }
    }
    true
}

/// Whether the session waits for the user, who must find it open (CDXC:Sessions 2026-12-24 in
/// close_after_done.rs). An unreadable session counts as waiting: the next tick reads it again.
fn waits_on_user(repository: &DomainRepository<'_>, project_id: &str, session_id: &str) -> bool {
    match repository.get_session(project_id, session_id) {
        Ok(Some(session)) => crate::session_approval::session_waits_on_user(
            &session,
            &crate::presentation::now_iso(),
        ),
        _ => true,
    }
}
