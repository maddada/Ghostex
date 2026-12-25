use super::*;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::LazyLock;

/// Caps concurrent trailing metadata-title checks so bursts across many sessions cannot flood
/// Tokio's blocking pool or thrash SQLite's write lock.
const MAX_CONCURRENT_METADATA_TITLE_CHECKS: usize = 8;

type MetadataCheckKey = (String, String, String);

struct MetadataCheckState {
    token: u64,
    rerun_requested_at: Option<Instant>,
}

static METADATA_CHECKS: LazyLock<Mutex<HashMap<MetadataCheckKey, MetadataCheckState>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static NEXT_METADATA_CHECK_TOKEN: AtomicU64 = AtomicU64::new(1);
static METADATA_CHECK_SEMAPHORE: LazyLock<tokio::sync::Semaphore> =
    LazyLock::new(|| tokio::sync::Semaphore::new(MAX_CONCURRENT_METADATA_TITLE_CHECKS));

fn lock_metadata_checks(
) -> std::sync::MutexGuard<'static, HashMap<MetadataCheckKey, MetadataCheckState>> {
    METADATA_CHECKS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

struct MetadataCheckGuard {
    key: MetadataCheckKey,
    token: u64,
}

impl Drop for MetadataCheckGuard {
    fn drop(&mut self) {
        let mut checks = lock_metadata_checks();
        if checks
            .get(&self.key)
            .is_some_and(|state| state.token == self.token)
        {
            checks.remove(&self.key);
        }
    }
}

fn run_agent_title_metadata_check_blocking(
    state: &AppState,
    project_id: &str,
    session_id: &str,
) -> Option<ForkInitialRenameTarget> {
    let Ok(db) = open_gxserver_database_with_busy_timeout(&state.paths, Duration::from_secs(10))
    else {
        return None;
    };
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let Ok(changed) = reconcile_agent_metadata_title_for_session(
        &repository,
        project_id,
        session_id,
        &state.paths.home_dir,
        "metadata-mismatch",
    ) else {
        return None;
    };
    if changed {
        let _ =
            schedule_presentation_session_delta(state, &db, &repository, project_id, session_id);
    }
    repository
        .get_session(project_id, session_id)
        .ok()
        .flatten()
        .and_then(|session| fork_initial_rename_retry_target(&session))
}

pub(crate) fn schedule_agent_title_metadata_check(
    state: AppState,
    project_id: String,
    session_id: String,
) {
    /*
    CDXC:SessionTitles 2026-06-21-15:35:
    Agent CLI renames are accepted asynchronously after Ghostex submits `/rename`. Match TypeScript gxserver's three-second trailing metadata check so Rust promotes the agent's own session-metadata title (Codex `thread_name`, Claude `custom-title`) and broadcasts a presentation delta after the CLI writes it.

    CDXC:SessionTitles 2026-12-25 WHY:
    `reconcile_agent_metadata_title_for_session` performs synchronous SQLite I/O and, for Native
    chats, blocking channel IPC (`acp::channel::session_title` -> `pi_chat_channel::request_while`).
    Running it directly on a Tokio async worker self-deadlocked the host's `/api/agentChatChannel`
    poll task in that worker's LIFO slot and starved the I/O reactor for the full 3s
    `PICKUP_TIMEOUT` even with a healthy host. Run the blocking body via `spawn_blocking`, coalesce
    overlapping triggers per session, and cap concurrent checks.
    */
    let key = (
        state.metadata.server_id.clone(),
        project_id.clone(),
        session_id.clone(),
    );
    let token = {
        let mut checks = lock_metadata_checks();
        if let Some(existing) = checks.get_mut(&key) {
            existing.rerun_requested_at = Some(Instant::now());
            return;
        }
        let token = NEXT_METADATA_CHECK_TOKEN.fetch_add(1, Ordering::Relaxed);
        checks.insert(
            key.clone(),
            MetadataCheckState {
                token,
                rerun_requested_at: None,
            },
        );
        token
    };
    let guard = MetadataCheckGuard {
        key: key.clone(),
        token,
    };
    tokio::spawn(async move {
        let _guard = guard;
        let debounce = Duration::from_millis(GXSERVER_AGENT_TITLE_METADATA_DEBOUNCE_MS);
        let mut sleep_for = debounce;
        loop {
            if !sleep_for.is_zero() {
                tokio::time::sleep(sleep_for).await;
            }
            let Ok(permit) = METADATA_CHECK_SEMAPHORE.acquire().await else {
                return;
            };
            let pending_before_run = {
                let mut checks = lock_metadata_checks();
                match checks.get_mut(&key) {
                    Some(entry) if entry.token == token => entry.rerun_requested_at.take(),
                    _ => return,
                }
            };
            let run_state = state.clone();
            let run_project_id = project_id.clone();
            let run_session_id = session_id.clone();
            let fork_retry = tokio::task::spawn_blocking(move || {
                run_agent_title_metadata_check_blocking(
                    &run_state,
                    &run_project_id,
                    &run_session_id,
                )
            })
            .await
            .ok()
            .flatten();
            drop(permit);
            if let Some(target) = fork_retry {
                schedule_fork_initial_rename(state.clone(), target);
            }
            let next_event = {
                let mut checks = lock_metadata_checks();
                let Some(entry) = checks.get_mut(&key) else {
                    return;
                };
                if entry.token != token {
                    return;
                }
                match entry.rerun_requested_at.take().or(pending_before_run) {
                    Some(ts) => ts,
                    None => {
                        checks.remove(&key);
                        return;
                    }
                }
            };
            let target_time = next_event + debounce;
            sleep_for = target_time.saturating_duration_since(Instant::now());
        }
    });
}
