use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock, Weak};

use super::*;

/// Cached SQLite `sessions` row for one follower's `state_reader`, keyed by
/// `domain::sessions_write_generation()`.
///
/// CDXC:SessionChat 2026-12-25 WHY:
/// Every subscribed follower reconciles once per second; with dozens of open chats, borrowing a
/// pooled SQLite connection inside `blocking_section` every tick overflowed
/// `POOLED_CONNECTIONS_MAX_IDLE`, opened 100+ `state.db` FDs, and burned half a core. Caching
/// the last SQLite row per `sessions_write_generation()` skips both SQLite and `blocking_section`
/// on idle ticks while still recomputing `session_chat_hook_working` in memory every tick so
/// wall-clock title-spinner TTL expiry and in-memory connector/media waiting cards never stall.
pub(crate) struct CachedLiveSession {
    write_gen: u64,
    session: Option<Value>,
    prompt: Option<crate::session_chat::SessionChatInteractivePrompt>,
    /// When a waiting approval's reason was worked out ([`Self::holds`]).
    reason_read_at: Option<std::time::Instant>,
    agent_session_id: Option<String>,
    agent_session_path: Option<String>,
    native: bool,
}

const REASON_READ_EVERY: std::time::Duration = std::time::Duration::from_secs(3);

impl CachedLiveSession {
    fn from_session(
        paths: &crate::paths::GxserverPaths,
        write_gen: u64,
        session: Option<Value>,
    ) -> Self {
        let prompt = session
            .as_ref()
            .and_then(crate::agents::session_chat_prompt_setting)
            .as_deref()
            .and_then(crate::session_chat::parse_stored_session_chat_prompt)
            .zip(session.as_ref())
            .map(|(prompt, session)| crate::stop_asking::with_why(paths, session, prompt));
        let agent_session_id = session
            .as_ref()
            .and_then(|session| read_runtime_text(session, "agentSessionId"));
        let agent_session_path = session
            .as_ref()
            .and_then(|session| read_runtime_text(session, "agentSessionPath"));
        let native = session.as_ref().is_some_and(crate::acp::session_is_acp);
        let reason_read_at = (native
            && matches!(
                prompt,
                Some(crate::session_chat::SessionChatInteractivePrompt::Approval { .. })
            ))
        .then(std::time::Instant::now);
        Self {
            write_gen,
            session,
            prompt,
            reason_read_at,
            agent_session_id,
            agent_session_path,
            native,
        }
    }

    /// Whether this still is the row at `write_gen`. While an approval waits it is read again every
    /// few seconds: its reason line also follows Settings and the agent's host, which write no row
    /// (stop_asking/why.rs).
    fn holds(&self, write_gen: u64) -> bool {
        self.write_gen == write_gen
            && self
                .reason_read_at
                .is_none_or(|at| at.elapsed() < REASON_READ_EVERY)
    }

    fn to_live_state(&self) -> crate::session_chat::SessionChatLiveState {
        crate::session_chat::SessionChatLiveState {
            prompt: self.prompt.clone(),
            // Recomputed in memory on every read so wall-clock spinner TTL expiry and in-memory
            // connector/media waiting cards take effect immediately without touching SQLite.
            working: self.session.as_ref().is_some_and(session_chat_hook_working),
            agent_session_id: self.agent_session_id.clone(),
            agent_session_path: self.agent_session_path.clone(),
            native: self.native,
        }
    }
}

pub(crate) type LiveStateCache = Arc<Mutex<Option<CachedLiveSession>>>;

fn live_state_caches() -> &'static Mutex<HashMap<usize, Weak<Mutex<Option<CachedLiveSession>>>>> {
    static CACHES: OnceLock<Mutex<HashMap<usize, Weak<Mutex<Option<CachedLiveSession>>>>>> =
        OnceLock::new();
    CACHES.get_or_init(Default::default)
}

struct LiveStateCacheDropGuard {
    key: Arc<AtomicUsize>,
}

impl Drop for LiveStateCacheDropGuard {
    fn drop(&mut self) {
        let key = self.key.load(Ordering::Acquire);
        if key != 0 {
            if let Ok(mut map) = live_state_caches().lock() {
                map.remove(&key);
            }
        }
    }
}

/// Returns the generation-gated cache for a DB-backed `state_reader` built by this registry, or
/// `None` for custom/test readers that read outside SQLite.
pub(crate) fn lookup_live_state_cache(
    reader: &crate::session_chat::SessionChatStateReader,
) -> Option<LiveStateCache> {
    let key = Arc::as_ptr(reader) as *const () as usize;
    let map = live_state_caches().lock().ok()?;
    map.get(&key)?.upgrade()
}

/// Non-blocking fast path: returns the cached live state when no `sessions` writer is active and
/// `sessions_write_generation()` has not advanced since the last successful SQLite read, still
/// evaluating non-DB / TTL signals.
pub(crate) fn try_read_cached_live_state(
    cache: &LiveStateCache,
) -> Option<crate::session_chat::SessionChatLiveState> {
    if crate::domain::sessions_active_writers() != 0 {
        return None;
    }
    let current_gen = crate::domain::sessions_write_generation();
    let guard = cache.lock().ok()?;
    let cached = guard.as_ref().filter(|entry| entry.holds(current_gen))?;
    Some(cached.to_live_state())
}

// ---------------------------------------------------------------------------
// Interactive prompts (upstream chat spec §8.1-§8.3): question/approval cards
// ---------------------------------------------------------------------------

/*
CDXC:SessionChat 2026-07-31:
Session Chat follower registry. Lifecycle mirrors zmx_title_observers (synced
from schedule_presentation_session_delta, boot sync, shutdown stop-all) with
one addition: followers are refcounted by /api/events `subscribeSessionChat`
clients, so a task only tails a transcript while somebody is watching AND the
session is running. Frames go out as plain hub broadcasts tagged with
projectId/sessionId (clients filter); they deliberately do NOT take
lock_presentation_event_sequence because chat epoch/seq is decoupled from the
presentation revision stream.
*/

pub(crate) fn session_chat_agent_for_session(session: &Value) -> Option<String> {
    let agent_id = normalize_agent_name(first_prompt_agent_name(session).as_deref());
    if let Some(agent) = crate::session_chat::session_chat_transcript_agent_id(agent_id.as_deref())
    {
        return Some(agent.to_string());
    }

    let agent_icon = session
        .get("launchSettings")
        .and_then(Value::as_object)
        .and_then(|settings| settings.get("icon"))
        .and_then(Value::as_str);
    crate::session_chat::session_chat_transcript_agent_id(agent_icon)
        .or_else(|| ghostex_gx_protocol::session_chat_icon_family(agent_icon?))
        .map(str::to_string)
}

/// CDXC:SessionChat 2026-10-01 DECISION:
/// User: "In the chat view we show Pi when I pick OMP, which is wrong." OMP writes Pi's transcript format and is decoded as Pi, but the chat's `agent` names the CLI the session runs, so every client labels it OMP and offers OMP's model picker. Transcript readers fold `omp` back to Pi.
pub(crate) fn session_chat_display_agent_for_session(session: &Value) -> Option<String> {
    let Some(agent) = session_chat_agent_for_session(session) else {
        // A Claude cloud session has no transcript here, but its chat greets it by name and takes
        // its first message (CDXC:ClaudeCloud in packages/gx-core/src/claude_cloud.rs).
        return session
            .pointer("/runtimeSettings/claudeCloud")
            .is_some_and(Value::is_object)
            .then(|| crate::claude_cloud::CLAUDE_CLOUD_AGENT_ID.to_string());
    };
    Some(acp_agent_for_mirror(
        session,
        omp_agent_for_pi_transcript(session, agent),
    ))
}

/// Kiro, fx and every saved local ACP command share the host's `acp` mirror format, so the chat is
/// told the session's own agent (`kiro`, `fx`, `acp-<id>`) for its name, logo and model picker.
fn acp_agent_for_mirror(session: &Value, agent: String) -> String {
    if agent != "acp" {
        return agent;
    }
    // A Settings "Any ACP agent" is stored as `custom-…`; its Native host runs it as `acp-<id>`.
    crate::session_chat_composer::session_chat_composer_agent_id(session)
        .filter(|id| ghostex_gx_protocol::session_chat_transcript_family(id) == Some("acp"))
        .or_else(|| {
            session
                .pointer("/runtimeSettings/acpFamily")
                .and_then(Value::as_str)
                .filter(|family| {
                    ghostex_gx_protocol::session_chat_transcript_family(family) == Some("acp")
                })
                .map(str::to_string)
        })
        .unwrap_or(agent)
}

/// CDXC:AgentScreenDetection 2026-10-28 WHY:
/// OMP writes Pi's transcript format, so an OMP session's transcript agent is `pi`, but its terminal shows OMP's screen. Readers of that screen need `omp`: the chat's agent above, the `terminalKey` answer path, the check that an answer targets the prompt its card showed (`verify_answer_targets_shown_prompt`), and the post-answer and post-key detection bursts. Reading OMP's blocking screens with Pi's rules clears the card while OMP still waits.
pub(crate) fn omp_agent_for_pi_transcript(session: &Value, agent: String) -> String {
    if agent == "pi"
        && crate::session_chat_composer::session_chat_composer_agent_id(session).as_deref()
            == Some("omp")
    {
        return "omp".to_string();
    }
    agent
}

pub(crate) fn session_chat_identity_fingerprint(session: &Value) -> String {
    format!(
        "{}|{}|{}",
        session_chat_agent_for_session(session).unwrap_or_default(),
        read_runtime_text(session, "agentSessionId").unwrap_or_default(),
        read_runtime_text(session, "agentSessionPath").unwrap_or_default(),
    )
}

/// CDXC:SessionChat 2026-11-05 WHY:
/// Issue #418: OpenCode 2 runs a conversation in its background service, not in the terminal, so
/// its chat keeps reading and sending (session_chat_opencode/conversation.rs) while the terminal
/// sleeps or has exited. Its chat is followed whenever it has a conversation, except for a
/// session that was closed.
pub(crate) fn is_session_chat_followable_session(session: &Value) -> bool {
    // CDXC:ChatImport 2026-12-05 WHY: an imported chat whose agent history is gone has no agent
    // until its first message hands it over (server/src/chat_import/continued.rs), so there is no
    // screen to follow until then.
    if crate::chat_import::is_read_only_import(session) {
        return false;
    }
    match read_session_text(session, "lifecycleState").as_deref() {
        Some("running") => true,
        Some("stopped") => false,
        _ => {
            session_chat_agent_for_session(session).as_deref() == Some("opencode")
                && read_runtime_text(session, "agentSessionId").is_some()
        }
    }
}

/*
CDXC:SessionChat 2026-08-01:
The chat channel's own working truth. Agent hooks are the only source that knows
a turn started before the transcript flushes its first row, so every chat surface
(gpui, web, mobile) reads it here instead of each host wiring its own session
activity prop — desktop had none at all, so its Working marker and Stop button
were dead.

CDXC:SessionStatus 2026-09-04 DECISION:
User: the chat view's working strip and the sidebar's working spinner must
derive from the same source so they always match and never desync. The chat
used to read the raw stored activity while the sidebar read the presentation's
projection (a stale title-derived working closed out, a detected compaction
counted as working), so the two drifted. Both now read `presentation_activity`,
and the stale-activity timer re-syncs the follower through the presentation
delta, so the flip lands in the chat at the same moment it lands in the sidebar.
*/
/*
CDXC:SessionStatus 2026-11-22 WHY:
A turn that ended with a background shell still running (Claude's Stop with
`background_tasks`, Antigravity's Stop awaiting background work) keeps
`agentActivity` working with `backgroundOnlySince` so completion notifications
wait and Auto Sleep does not sleep the session (CDXC:Coordinators 2026-11-13 in
session_status/model.rs). Returning `working = true` to the chat made an idle
thread show "Thinking…" and Stop (observed in Arch Chungus S1u:P2alb:G5a3u after
`/compact` finished while a background rebuild shell ran), and made mid-turn
send guards treat an idle prompt as busy. Compaction and active subagents are
not background-only (`working_only_in_background` returns false for them), so
they keep the chat working, while background shells stay visible through the
`shells-running` terminal activity and Background pill.
*/
pub(crate) fn session_chat_hook_working(session: &Value) -> bool {
    let generated_at = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    crate::presentation::presentation_activity(session, &generated_at) == "working"
        && !crate::presentation::working_only_in_background(session, &generated_at)
}

pub(crate) fn sync_session_chat_follower_for_session(
    state: &AppState,
    session: &Value,
    _reason: &str,
) {
    let Some(project_id) = read_session_text(session, "projectId") else {
        return;
    };
    let Some(session_id) = read_session_text(session, "sessionId") else {
        return;
    };
    let key = session_observer_key(&project_id, &session_id);
    let Ok(mut followers) = state.session_chat_followers.lock() else {
        return;
    };
    let Some(entry) = followers.get_mut(&key) else {
        return; // Nobody subscribed — nothing to follow.
    };
    if !entry.wanted() {
        entry.abort_tasks();
        return;
    }
    if !is_session_chat_followable_session(session) {
        if let Some(task) = entry.task.take() {
            task.abort();
        }
        // If a subscribed session transitioned `running -> sleeping` before its live follower
        // emitted `seq == 1`, establish a sleeping generation right away so subsequent state
        // frames are not dropped waiting for a resubscribe.
        let needs_sleeping_snapshot = entry.stream.current().1 == 0
            && entry
                .snapshot_task
                .as_ref()
                .is_none_or(|task| task.is_finished());
        drop(followers);
        if needs_sleeping_snapshot {
            spawn_sleeping_session_chat_snapshot(state, &project_id, &session_id);
        }
        return;
    }
    let fingerprint = session_chat_identity_fingerprint(session);
    /*
    CDXC:AgentScreenDetection 2026-08-24:
    `is_finished()` alone only catches a task that RETURNED. A task wedged in an
    inline await (a blocking read against a daemon that never answers, a path
    resolution on a stalled filesystem) stays "unfinished" forever, so this
    healed nothing while chat sat frozen. The task's heartbeat closes that gap:
    running but no reconcile progress within the wedge deadline is dead too, and
    respawning starts a fresh generation + snapshot, so subscribed clients
    recover on the next frame.
    */
    let task_running = entry.task.as_ref().is_some_and(|task| !task.is_finished());
    let wedged = task_running
        && entry
            .heartbeat
            .is_wedged(crate::session_chat::SESSION_CHAT_FOLLOWER_WEDGE_DEADLINE);
    if wedged {
        log_session_chat_follower_wedged(state, &project_id, &session_id);
    }
    let task_alive = task_running && !wedged;
    if task_alive && entry.fingerprint == fingerprint {
        return;
    }
    // GitHub #410: a session update made on a plain thread has no runtime to spawn on, and `tokio::spawn` would panic while the caller holds its locks; the follower is left as it is and the next update on a runtime thread respawns it.
    let Ok(runtime) = tokio::runtime::Handle::try_current() else {
        return;
    };
    entry.abort_tasks();
    entry.fingerprint = fingerprint;
    // Authoritative snapshot/replaced frames re-read the CURRENT stored
    // interactive prompt so a card pending across subscribe/rotation is
    // never dropped by a stale copy. Gated by `domain::sessions_write_generation()`
    // so idle 1s reconcile ticks never open SQLite or hold pooled connections.
    let state_reader: crate::session_chat::SessionChatStateReader = {
        let paths = state.paths.clone();
        let server_id = state.metadata.server_id.clone();
        let project_id = project_id.clone();
        let session_id = session_id.clone();
        let cache: LiveStateCache = Arc::new(Mutex::new(None));
        let cache_for_reader = Arc::clone(&cache);
        let drop_key = Arc::new(AtomicUsize::new(0));
        let drop_guard = LiveStateCacheDropGuard {
            key: Arc::clone(&drop_key),
        };
        let reader: crate::session_chat::SessionChatStateReader = Arc::new(move || {
            let _guard = &drop_guard;
            // Capture active-writer count BEFORE `sessions_write_generation()` so any uncommitted
            // WAL writer bypasses both cache hits and cache admission.
            let active_before = crate::domain::sessions_active_writers();
            let read_gen = crate::domain::sessions_write_generation();
            if active_before == 0 {
                if let Ok(guard) = cache_for_reader.lock() {
                    if let Some(cached) = guard.as_ref().filter(|entry| entry.holds(read_gen)) {
                        return cached.to_live_state();
                    }
                }
            }
            let fetched = open_gxserver_database(&paths).ok().and_then(|db| {
                let repository = DomainRepository::new(&db, server_id.as_str());
                repository.get_session(&project_id, &session_id).ok()
            });
            match fetched {
                Some(session) => {
                    let entry = CachedLiveSession::from_session(&paths, read_gen, session);
                    let live = entry.to_live_state();
                    if active_before == 0
                        && crate::domain::sessions_active_writers() == 0
                        && crate::domain::sessions_write_generation() == read_gen
                    {
                        if let Ok(mut guard) = cache_for_reader.lock() {
                            *guard = Some(entry);
                        }
                    }
                    live
                }
                // Do not cache transient SQLite open/query errors so the next tick retries; keep
                // returning the last known live state if one was cached earlier.
                None => cache_for_reader
                    .lock()
                    .ok()
                    .and_then(|guard| guard.as_ref().map(CachedLiveSession::to_live_state))
                    .unwrap_or_default(),
            }
        });
        let key = Arc::as_ptr(&reader) as *const () as usize;
        drop_key.store(key, Ordering::Release);
        if let Ok(mut map) = live_state_caches().lock() {
            map.insert(key, Arc::downgrade(&cache));
        }
        reader
    };
    let agent = session_chat_display_agent_for_session(session);
    let terminal_agent = crate::session_chat_composer::session_chat_composer_agent_id(session)
        .or_else(|| agent.clone());
    // Detection source for snapshot/replaced frames (cached) and the follower's
    // ~30s probe (refresh). Both run through the shared 5s-TTL cache.
    // CDXC:AgentScreenDetection 2026-08-19: the reader also answers with
    // the session's terminal notice, watchdog-first, so the follower never
    // learns about the watchdog store.
    let options_reader: crate::session_chat_options::SessionChatOptionsReader = {
        let detector = SessionChatOptionDetector::new(state);
        let paths = state.paths.clone();
        let server_id = state.metadata.server_id.clone();
        let project_id = project_id.clone();
        let session_id = session_id.clone();
        let terminal_agent = terminal_agent.clone();
        Arc::new(move |mode| {
            let mut detection = match mode {
                crate::session_chat_options::SessionChatOptionsReadMode::Cached => {
                    detector.cached(&project_id, &session_id)
                }
                crate::session_chat_options::SessionChatOptionsReadMode::Refresh => detector
                    .detect_blocking(&project_id, &session_id, terminal_agent.as_deref(), true),
            };
            detection.notice = crate::session_chat_notice::resolve_session_chat_terminal_notice(
                &project_id,
                &session_id,
                detection.notice,
            );
            // OMP's terminal card for a bash hook card answered in the terminal that no screen
            // reading has shown yet (CDXC:SessionChat 2026-11-26 in session_chat_notice/classify.rs).
            // The stored card is read only for an OMP session that shows no notice.
            if detection.notice.is_none()
                && crate::session_chat_options::session_chat_option_agent(terminal_agent.as_deref())
                    == Some(crate::session_chat_options::SessionChatOptionAgent::Omp)
            {
                let stored = open_gxserver_database(&paths).ok().and_then(|db| {
                    let repository = DomainRepository::new(&db, server_id.as_str());
                    let session = repository.get_session(&project_id, &session_id).ok()??;
                    crate::agents::session_chat_prompt_setting(&session)
                });
                detection.notice = crate::session_chat_notice::with_omp_hook_terminal_notice(
                    terminal_agent.as_deref(),
                    stored.as_deref(),
                    None,
                );
            }
            detection
        })
    };
    /*
    CDXC:SessionIdentity 2026-08-02:
    Registry access the follower needs to re-bind a session whose Claude
    conversation was continued in a new transcript (compaction / background-job
    resume, where no agent hook ever reports the new id): the ids other sessions
    already own, a compare-and-set identity write through the passive path, and
    a log sink. All three run on the follower's blocking pool.
    */
    let successor_hooks = {
        let bound_paths = state.paths.clone();
        let bound_server_id = state.metadata.server_id.clone();
        let bound_project_id = project_id.clone();
        let bound_session_id = session_id.clone();
        let adopt_paths = state.paths.clone();
        let adopt_server_id = state.metadata.server_id.clone();
        let adopt_project_id = project_id.clone();
        let adopt_session_id = session_id.clone();
        let logger = state.logger.clone();
        let log_server_id = state.metadata.server_id.clone();
        let log_project_id = project_id.clone();
        let log_session_id = session_id.clone();
        let child_paths = state.paths.clone();
        let child_server_id = state.metadata.server_id.clone();
        let child_project_id = project_id.clone();
        let child_session_id = session_id.clone();
        let context_paths = state.paths.clone();
        let context_server_id = state.metadata.server_id.clone();
        let context_project_id = project_id.clone();
        let context_session_id = session_id.clone();
        let probe_state = state.clone();
        let probe_project_id = project_id.clone();
        let probe_session_id = session_id.clone();
        crate::session_chat::SessionChatSuccessorHooks {
            probe_live_identity: Arc::new(move || {
                let _ = crate::server::sync_title_signaled_zmx_process_identity(
                    &probe_state,
                    &probe_project_id,
                    &probe_session_id,
                );
            }),
            unbound_agent_chat: Arc::new(move || {
                let db = open_gxserver_database(&context_paths).ok()?;
                let repository = DomainRepository::new(&db, context_server_id.as_str());
                let session = repository
                    .get_session(&context_project_id, &context_session_id)
                    .ok()??;
                if session.get("agentId").and_then(Value::as_str) == Some("command-code") {
                    // Its own running Command Code process is the evidence discovery starts from.
                    let zmx_name = session.get("zmxName")?.as_str()?.to_string();
                    let process_id = crate::zmx::read_cached_zmx_session_process_identities(
                        std::slice::from_ref(&zmx_name),
                        &context_paths.home_dir,
                    )
                    .ok()?
                    .get(&zmx_name)
                    .filter(|identity| identity.agent_id.as_deref() == Some("command-code"))?
                    .process_id?;
                    return crate::session_chat_commandcode::discover_commandcode_session_for_session(
                        &repository,
                        &session,
                        process_id,
                    );
                }
                let sessions = repository.list_presentation_sessions().ok()?;
                if session.get("agentId").and_then(Value::as_str) == Some("dsh") {
                    return crate::session_chat_dsh::discover_dsh_session_for_session(
                        &repository,
                        &session,
                        &sessions,
                    );
                }
                crate::session_chat_freebuff::discover_freebuff_chat_for_session(
                    &repository,
                    &session,
                    &sessions,
                )
            }),
            pending_fork_child_since_ms: Arc::new(move |scanned_agent_session_id| {
                let read = || -> Option<i64> {
                    let db = open_gxserver_database(&child_paths).ok()?;
                    let repository = DomainRepository::new(&db, child_server_id.as_str());
                    // Forks are created in the parent's project, so the
                    // project list is the whole candidate set. Stopped rows
                    // never pass `is_active_identity_owner` below, so they are
                    // not read at all.
                    let sessions = repository
                        .list_sessions_excluding_stopped(Some(&child_project_id))
                        .ok()?;
                    sessions
                        .iter()
                        .filter(|candidate| {
                            read_session_text(candidate, "sessionId").as_deref()
                                != Some(child_session_id.as_str())
                        })
                        .filter(|candidate| {
                            let forked_from = read_runtime_text(candidate, "forkedFromSessionId")
                                .or_else(|| {
                                    candidate
                                        .get("launchSettings")
                                        .and_then(Value::as_object)
                                        .and_then(|settings| settings.get("forkedFromSessionId"))
                                        .and_then(Value::as_str)
                                        .map(str::to_string)
                                });
                            forked_from.as_deref() == Some(child_session_id.as_str())
                        })
                        .filter(|candidate| crate::agents::is_active_identity_owner(candidate))
                        .filter(|candidate| {
                            let claimed = read_runtime_text(candidate, "agentSessionId");
                            claimed.is_none()
                                || claimed.as_deref() == Some(scanned_agent_session_id)
                        })
                        .filter_map(|candidate| {
                            read_session_text(candidate, "createdAt")
                                .and_then(|value| crate::session_status::parse_iso_ms(&value))
                        })
                        .min()
                };
                read()
            }),
            bound_agent_session_ids: Arc::new(move || {
                let read = || -> Option<Vec<String>> {
                    let db = open_gxserver_database(&bound_paths).ok()?;
                    let repository = DomainRepository::new(&db, bound_server_id.as_str());
                    /*
                    CDXC:SessionIdentity 2026-10-23 WHY:
                    Every idle follower runs this every 30 seconds, and reading
                    the whole registry here (10,000+ stopped rows, each with
                    its JSON columns parsed) was the largest CPU and memory
                    cost of an idle gxserver: concurrent scans after a start
                    held several copies of the registry at once. Stopped rows
                    never pass `is_active_identity_owner`, so they are left
                    out of the query instead of filtered after hydration.
                    */
                    let sessions = repository.list_sessions_excluding_stopped(None).ok()?;
                    Some(
                        sessions
                            .iter()
                            .filter(|candidate| {
                                read_session_text(candidate, "projectId").as_deref()
                                    != Some(bound_project_id.as_str())
                                    || read_session_text(candidate, "sessionId").as_deref()
                                        != Some(bound_session_id.as_str())
                            })
                            /*
                            CDXC:SessionIdentity 2026-08-02:
                            ONLY sessions that could actually be tailing the id.
                            The registry keeps every session ever created (3487
                            stopped rows on the machine this was debugged on),
                            and stopped rows still carry the agentSessionIds of
                            conversations that have since been continued — the
                            first cut excluded those too, which silently blocked
                            every real adoption.
                            */
                            .filter(|candidate| crate::agents::is_active_identity_owner(candidate))
                            .filter_map(|candidate| read_runtime_text(candidate, "agentSessionId"))
                            .collect(),
                    )
                };
                read().unwrap_or_default()
            }),
            adopt_identity: Arc::new(move |adoption| {
                let write = || -> Option<bool> {
                    let db = open_gxserver_database(&adopt_paths).ok()?;
                    let repository = DomainRepository::new(&db, adopt_server_id.as_str());
                    crate::agents::apply_transcript_successor_session_identity(
                        &repository,
                        &adopt_project_id,
                        &adopt_session_id,
                        adoption.previous_agent_session_id.as_deref(),
                        &adoption.agent_session_id,
                        &adoption.agent_session_path,
                    )
                    .ok()
                };
                write().unwrap_or(false)
            }),
            log: Arc::new(move |notice| {
                let (level, event, details) = match notice {
                    crate::session_chat::SessionChatSuccessorNotice::Adopted(adoption) => (
                        // Warn, not Info: the persisted gxserver log keeps only
                        // warn/error unless Debugging Mode is on, and a session
                        // whose stored identity had drifted off its live
                        // conversation is exactly what a support bundle needs.
                        LogLevel::Warn,
                        "sessionChatSuccessorTranscriptAdopted",
                        json!({
                            "agentSessionId": adoption.agent_session_id,
                            "agentSessionPath": adoption.agent_session_path,
                            "hops": adoption.hops,
                            "lineage": adoption.lineage,
                            "predecessorTranscriptSessionId":
                                adoption.predecessor_transcript_session_id,
                            "previousAgentSessionId": adoption.previous_agent_session_id,
                        }),
                    ),
                    crate::session_chat::SessionChatSuccessorNotice::AdoptionRejected {
                        agent_session_id,
                        reason,
                    } => (
                        LogLevel::Warn,
                        "sessionChatSuccessorTranscriptRejected",
                        json!({ "agentSessionId": agent_session_id, "reason": reason }),
                    ),
                    crate::session_chat::SessionChatSuccessorNotice::Ambiguous {
                        predecessor_session_id,
                        candidate_session_ids,
                    } => (
                        LogLevel::Warn,
                        "sessionChatSuccessorTranscriptAmbiguous",
                        json!({
                            "candidateAgentSessionIds": candidate_session_ids,
                            "predecessorAgentSessionId": predecessor_session_id,
                        }),
                    ),
                    crate::session_chat::SessionChatSuccessorNotice::OwnedByAnotherSession {
                        predecessor_session_id,
                        candidate_session_ids,
                    } => (
                        LogLevel::Warn,
                        "sessionChatSuccessorTranscriptOwned",
                        json!({
                            "candidateAgentSessionIds": candidate_session_ids,
                            "predecessorAgentSessionId": predecessor_session_id,
                        }),
                    ),
                };
                let mut details = details;
                if let Some(object) = details.as_object_mut() {
                    object.insert("projectId".to_string(), json!(log_project_id));
                    object.insert("sessionId".to_string(), json!(log_session_id));
                }
                let _ = logger.log(GxserverLogInput {
                    level,
                    event: event.to_string(),
                    server_id: Some(log_server_id.clone()),
                    request_id: None,
                    client: None,
                    duration_ms: None,
                    error: None,
                    details: Some(details),
                });
            }),
        }
    };
    /*
    CDXC:SessionChat 2026-08-21:
    Snapshot / replaced / state frames carry the session's prompt queue and
    synced draft, so a client that subscribes mid-session sees the same rows the
    device that queued them sees. Read lazily inside the frame builders, never
    on the reconcile tick.
    */
    let queue_reader: crate::session_chat::SessionChatQueueReader = {
        let paths = state.paths.clone();
        let project_id = project_id.clone();
        let session_id = session_id.clone();
        Arc::new(move || {
            crate::session_chat_queue::read_session_chat_frame_snapshot(
                &paths,
                &project_id,
                &session_id,
            )
        })
    };
    let notice_publisher = crate::session_chat_options::session_chat_terminal_notice_publisher(
        state,
        &project_id,
        &session_id,
    );
    // CDXC:AgentScreenDetection 2026-09-03 WHY: only Claude and Cursor have a
    // statusline payload to watch; a cheap stat per tick, no capture until it changes.
    let hook_state_directory =
        crate::session_chat_options::session_chat_hook_state_directory(&state.paths);
    let options_change_watch =
        match crate::session_chat_options::session_chat_option_agent(terminal_agent.as_deref()) {
            Some(crate::session_chat_options::SessionChatOptionAgent::Claude) => Some(
                crate::session_chat_options::claude_statusline_change_watch(hook_state_directory),
            ),
            Some(crate::session_chat_options::SessionChatOptionAgent::Cursor) => {
                Some(crate::session_chat_options::cursor_statusline_change_watch(
                    hook_state_directory,
                    project_id.clone(),
                    session_id.clone(),
                ))
            }
            _ => None,
        };
    // Only an agent whose screen the probe can read is worth looking at.
    let screen_change_watch =
        (crate::session_chat_options::session_chat_option_agent(terminal_agent.as_deref())
            .is_some()
            || crate::session_chat_composer::has_session_chat_composer_signature(
                terminal_agent.as_deref(),
            ))
        .then(|| crate::zmx::provider_zmx_session_name(session).ok())
        .flatten()
        .and_then(crate::session_chat_screen_watch::session_chat_screen_change_watch);
    let config = crate::session_chat::SessionChatFollowerConfig {
        project_id,
        session_id,
        agent,
        agent_session_id: read_runtime_text(session, "agentSessionId"),
        agent_session_path: read_runtime_text(session, "agentSessionPath"),
        limit: entry.limit,
        protocol_version: GXSERVER_PROTOCOL_VERSION,
        server_id: state.metadata.server_id.clone(),
        state_reader: Some(state_reader),
        options_reader: Some(options_reader),
        options_change_watch,
        screen_change_watch,
        queue_reader: Some(queue_reader),
        successor_hooks: Some(successor_hooks),
        notice_publisher: Some(notice_publisher),
        tuning: crate::session_chat::SessionChatFollowerTuning::default(),
    };
    let event_hub = state.event_hub.clone();
    let emit: crate::session_chat::SessionChatFrameEmitter =
        Arc::new(move |event| event_hub.broadcast(event));
    // CDXC:AgentScreenDetection 2026-08-24: a fresh heartbeat per task, so
    // the aborted one's last stamp can never be read as the new task's progress.
    let heartbeat = Arc::new(crate::session_chat::SessionChatFollowerHeartbeat::new());
    entry.heartbeat = heartbeat.clone();
    entry.task = Some(
        runtime.spawn(crate::session_chat::run_session_chat_follower(
            config,
            entry.stream.clone(),
            entry.resnapshot.clone(),
            heartbeat,
            emit,
        )),
    );
}

fn log_session_chat_follower_wedged(state: &AppState, project_id: &str, session_id: &str) {
    let _ = state.logger.log(GxserverLogInput {
        level: LogLevel::Warn,
        event: "sessionChatFollowerWedged".to_string(),
        server_id: Some(state.metadata.server_id.clone()),
        request_id: None,
        client: None,
        duration_ms: None,
        error: None,
        details: Some(json!({
            "projectId": project_id,
            "sessionId": session_id,
        })),
    });
}

pub(crate) fn sync_session_chat_followers_for_all_sessions(state: &AppState, reason: &str) {
    let subscribed_keys: Vec<String> = {
        let Ok(followers) = state.session_chat_followers.lock() else {
            return;
        };
        followers
            .iter()
            .filter(|(_, entry)| entry.wanted())
            .map(|(key, _)| key.clone())
            .collect()
    };
    if subscribed_keys.is_empty() {
        return;
    }
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return;
    };
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    /*
    CDXC:StateSync 2026-09-01:
    Only the handful of SUBSCRIBED sessions matter here, so each one is looked
    up by its primary key instead of hydrating the whole registry to throw all
    but those rows away. A key that does not resolve to a row is exactly the
    "vanished" case the sweep already handled by not marking it seen.
    */
    let mut seen_keys: HashSet<String> = HashSet::new();
    for key in &subscribed_keys {
        let Some((project_id, session_id)) = key.split_once('/') else {
            continue;
        };
        match repository.get_session(project_id, session_id) {
            Ok(Some(session)) => {
                seen_keys.insert(key.clone());
                sync_session_chat_follower_for_session(state, &session, reason);
            }
            Ok(None) => {}
            /*
            CDXC:AgentScreenDetection 2026-08-24:
            Only `Ok(None)` means the session is gone. A read error is the
            database being busy, so the row counts as seen and its follower
            keeps running — the whole-list version could not tear anything
            down on a read error either.
            */
            Err(_) => {
                seen_keys.insert(key.clone());
            }
        }
    }
    // Subscribed sessions that vanished: stop their tasks and reset their stream so stale frames
    // cannot be resumed. The refcounted entry itself lives until subscribers leave.
    if let Ok(mut followers) = state.session_chat_followers.lock() {
        for key in subscribed_keys {
            if !seen_keys.contains(&key) {
                if let Some(entry) = followers.get_mut(&key) {
                    entry.abort_tasks();
                    entry.stream.reset();
                }
            }
        }
    }
}

pub(crate) fn stop_session_chat_follower(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    _reason: &str,
) {
    if let Ok(mut followers) = state.session_chat_followers.lock() {
        if let Some(entry) = followers.get_mut(&session_observer_key(project_id, session_id)) {
            entry.abort_tasks();
            entry.stream.reset();
        }
    }
    // A killed/slept session's statusline is gone; a stale detection must not
    // outlive it.
    forget_session_chat_options(state, project_id, session_id);
}

pub(crate) fn stop_all_session_chat_followers(state: &AppState) {
    if let Ok(mut followers) = state.session_chat_followers.lock() {
        for (_, mut entry) in followers.drain() {
            entry.abort_tasks();
        }
    }
    if let Ok(mut cache) = state.session_chat_option_cache.lock() {
        cache.clear();
    }
}

/// Asks a live follower to answer its subscribers with a fresh authoritative
/// snapshot (new generation), exactly as a new subscriber would. For a subscribed sleeping session
/// with no running follower, spawns a fresh one-shot sleeping snapshot. No-op when nobody is
/// subscribed.
///
/// CDXC:SessionChat 2026-09-02: the rewind driver calls this after
/// recording a pending rewind, so every open chat view drops the rewound rows
/// at once instead of waiting for the next transcript append.
pub(crate) fn request_session_chat_resnapshot(
    state: &AppState,
    project_id: &str,
    session_id: &str,
) {
    let sleeping_wanted = {
        let Ok(followers) = state.session_chat_followers.lock() else {
            return;
        };
        let Some(entry) = followers.get(&session_observer_key(project_id, session_id)) else {
            return;
        };
        if entry.task.as_ref().is_some_and(|task| !task.is_finished()) {
            entry.resnapshot.notify_one();
            return;
        }
        entry.wanted()
    };
    if sleeping_wanted {
        spawn_sleeping_session_chat_snapshot(state, project_id, session_id);
    }
}

/// Has an open chat's follower look for the rows a message that goes to the agent now will bring
/// (`ExpectedRows`). No-op when nobody follows the session.
pub(crate) fn expect_session_chat_rows(state: &AppState, project_id: &str, session_id: &str) {
    let Ok(followers) = state.session_chat_followers.lock() else {
        return;
    };
    if let Some(entry) = followers.get(&session_observer_key(project_id, session_id)) {
        entry.stream.expected().begin();
    }
}

pub(crate) fn subscribe_session_chat_follower(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    limit: usize,
    new_subscriber: bool,
) {
    {
        let Ok(mut followers) = state.session_chat_followers.lock() else {
            return;
        };
        let entry = followers
            .entry(session_observer_key(project_id, session_id))
            .or_insert_with(|| SessionChatFollowerEntry {
                subscribers: 0,
                fingerprint: String::new(),
                limit,
                task: None,
                snapshot_task: None,
                stream: Arc::new(crate::session_chat::SessionChatStream::new()),
                resnapshot: Arc::new(tokio::sync::Notify::new()),
                heartbeat: Arc::new(crate::session_chat::SessionChatFollowerHeartbeat::new()),
                linger_until_ms: 0,
            });
        if new_subscriber {
            entry.subscribers += 1;
            entry.linger_until_ms = 0;
        }
        /*
        The window only ever GROWS. Snapshot/replaced frames carry the
        follower's tail window, so a client that already displays 900 rows and
        re-subscribes (reconnect, second host on the same session) must not be
        answered with the 300-row default — that visibly shrinks the list.
        A running follower holds its limit in its spawn config, so a raise
        takes effect by dropping the task: the sync below respawns it, which
        starts a fresh generation and emits the wider snapshot.
        */
        let raised = limit > entry.limit;
        entry.limit = entry.limit.max(limit);
        let task_alive = entry.task.as_ref().is_some_and(|task| !task.is_finished());
        if raised && task_alive {
            if let Some(task) = entry.task.take() {
                task.abort();
            }
        } else if task_alive {
            // Every subscribe is answered with an authoritative snapshot: a
            // live follower re-reads the tail in a fresh generation.
            entry.resnapshot.notify_one();
        }
    }
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return;
    };
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    if let Ok(Some(session)) = repository.get_session(project_id, session_id) {
        if is_session_chat_followable_session(&session) {
            sync_session_chat_follower_for_session(state, &session, "session-chat-subscribe");
        } else {
            spawn_sleeping_session_chat_snapshot(state, project_id, session_id);
        }
    }
}

/// Has the open views of a chat that nothing follows (a sleeping one) read it again. No-op while
/// a follower runs: its own frames say what changed.
///
/// CDXC:SessionChat 2026-12-31 WHY:
/// A sleeping chat has no follower task and state frames go out only while one runs, so a chat
/// open in the app never showed the card that its account had been removed until the app was
/// restarted. A frame of a new generation is one no client can fold, so each reads the chat anew
/// and gets the card, the queue and everything else a sleeping chat has.
pub(crate) fn reread_unfollowed_session_chat(state: &AppState, project_id: &str, session_id: &str) {
    let Ok(followers) = state.session_chat_followers.lock() else {
        return;
    };
    let Some(entry) = followers.get(&session_observer_key(project_id, session_id)) else {
        return;
    };
    if !entry.wanted() || entry.task.as_ref().is_some_and(|task| !task.is_finished()) {
        return;
    }
    let epoch = entry.stream.begin_generation();
    entry.stream.emit_sequenced(
        |seq| {
            crate::session_chat::build_session_chat_prompt_state_frame(
                project_id,
                session_id,
                epoch,
                seq,
                crate::session_chat::SessionChatStatus::Ready,
                None,
                None,
                GXSERVER_PROTOCOL_VERSION,
                state.metadata.server_id.as_str(),
                false,
                None,
                crate::session_chat::SessionChatScreenState::default(),
                None,
            )
        },
        |frame| state.event_hub.broadcast(frame),
    );
}

pub(crate) fn unsubscribe_session_chat_follower(
    state: &AppState,
    project_id: &str,
    session_id: &str,
) {
    let Ok(mut followers) = state.session_chat_followers.lock() else {
        return;
    };
    let key = session_observer_key(project_id, session_id);
    let Some(entry) = followers.get_mut(&key) else {
        return;
    };
    entry.subscribers = entry.subscribers.saturating_sub(1);
    if entry.subscribers == 0 {
        // Lingers so a client that comes back soon resumes instead of taking a new snapshot
        // (CDXC:SessionChat 2026-11-12 in session_chat_stream.rs); `end_lingering_follower` stops it.
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            entry.abort_tasks();
            followers.remove(&key);
            return;
        };
        entry.linger_until_ms = crate::session_chat::now_epoch_ms() + FOLLOWER_LINGER_MS;
        let followers_handle = state.session_chat_followers.clone();
        runtime.spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(
                FOLLOWER_LINGER_MS as u64 + 50,
            ))
            .await;
            end_lingering_follower(&followers_handle, &key);
        });
    }
}

/// How long a follower keeps running after its last subscriber left.
const FOLLOWER_LINGER_MS: i64 = 60_000;

fn end_lingering_follower(
    followers: &std::sync::Mutex<std::collections::HashMap<String, SessionChatFollowerEntry>>,
    key: &str,
) {
    let Ok(mut followers) = followers.lock() else {
        return;
    };
    let Some(entry) = followers.get_mut(key) else {
        return;
    };
    if entry.wanted() {
        return;
    }
    entry.abort_tasks();
    followers.remove(key);
}

/// A subscribe that brings a position of the follower's current generation: the frames it missed
/// go to this socket alone, with no new snapshot for the session's other clients. Works for both
/// running followers and sleeping/stopped entries whose stream holds an active generation
/// (`epoch != 0`). False when no active stream exists, the window would have to widen, or the
/// buffer cannot bridge the position; the caller then subscribes as before.
pub(crate) fn resume_session_chat_follower(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    limit: usize,
    new_subscriber: bool,
    position: Option<(i64, i64)>,
    announce: impl FnOnce(i64),
    send: impl FnMut(Value),
    register: impl FnOnce(),
) -> bool {
    let Ok(mut followers) = state.session_chat_followers.lock() else {
        return false;
    };
    let Some(entry) = followers.get_mut(&session_observer_key(project_id, session_id)) else {
        return false;
    };
    let task_alive = entry.task.as_ref().is_some_and(|task| !task.is_finished());
    let (epoch, seq) = entry.stream.current();
    let stream_active = epoch != 0 && seq > 0;
    if (!task_alive && !stream_active) || limit > entry.limit {
        return false;
    }
    let delivered = match position {
        Some((epoch, seq)) => entry.stream.resume(epoch, seq, announce, send, register),
        None => new_subscriber && entry.stream.join(send, register),
    };
    if !delivered {
        return false;
    }
    if new_subscriber {
        entry.subscribers += 1;
        entry.linger_until_ms = 0;
    }
    true
}
