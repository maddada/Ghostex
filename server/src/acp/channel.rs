//! `gxserver`'s side of the ACP host channel over `/api/agentChatChannel`.
//!
//! Every ACP host running inside a `zmx` session registers as `agent = "acp:<family>"`
//! on the shared long-poll channel (`pi_chat_channel.rs`). Across `gxserver` reloads,
//! `acp-host` stays alive inside `zmx`, reconnects automatically, and resumes answering
//! commands without dropping the agent turn or pending approval requests.

pub(crate) mod plan_exit;

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, LazyLock, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};

use crate::{
    domain::{DomainRepository, DomainStateError},
    logging::{DiagnosticLogScenario, GxserverLogInput, GxserverLogger, LogLevel},
    pi_chat_channel::{ChannelError, ChannelInfo},
    server::AppState,
    session_chat_send::SessionChatSendTarget,
    storage::open_gxserver_database,
};

static LOGGER: OnceLock<GxserverLogger> = OnceLock::new();

pub(crate) fn log(level: LogLevel, event: &str, details: Value) {
    let logger = LOGGER.get_or_init(|| GxserverLogger::new(crate::paths::get_gxserver_paths(None)));
    let entry = GxserverLogInput {
        level,
        event: event.to_string(),
        server_id: None,
        request_id: None,
        client: None,
        duration_ms: None,
        error: None,
        details: Some(details),
    };
    let _ = match level {
        LogLevel::Info => logger.log_routine(DiagnosticLogScenario::AgentActivity, entry),
        _ => logger.log(entry),
    };
}

/// The host channel secret itself, in the environment of a session an older gxserver started.
pub(crate) const ACP_CHANNEL_SECRET_ENV: &str = "GHOSTEX_ACP_CHANNEL_SECRET";
/// Names the one-shot file a starting `ghostex acp-host` takes the secret from.
pub(crate) const ACP_CHANNEL_SECRET_FILE_ENV: &str = "GHOSTEX_ACP_CHANNEL_SECRET_FILE";

/// The ACP host channel secret of the session that holds `session_token`, made from it and
/// gxserver's own auth token. The host takes it from a one-shot file and keeps it from its agent,
/// so the agent cannot poll or ack its own `/api/agentChatChannel` with the session token it
/// shares.
///
/// CDXC:Security 2026-12-29 WHY:
/// It was made from the auth token and the session's ids, none of which ever change, so a secret that got out stayed good for as long as the session existed, however often that was started again. Made from the session's token it is renewed with it: when the terminal really starts again with nothing of it running (security/session_tokens.rs). It stays the same across gxserver restarts, which a host outlives, and nothing more has to be stored.
pub(crate) fn channel_secret_for_token(auth_token: &str, session_token: &str) -> Option<String> {
    channel_secret(b"ghostex-acp-channel-v2\0", auth_token, &[session_token])
}

/// The secret of a host that an older gxserver started.
fn older_channel_secret(auth_token: &str, project_id: &str, session_id: &str) -> Option<String> {
    channel_secret(
        b"ghostex-acp-channel-v1\0",
        auth_token,
        &[project_id, session_id],
    )
}

fn channel_secret(version: &[u8], auth_token: &str, parts: &[&str]) -> Option<String> {
    let key = auth_token.trim();
    if key.is_empty() || parts.iter().any(|part| part.is_empty()) {
        return None;
    }
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(version);
    hasher.update(key.as_bytes());
    for part in parts {
        hasher.update(b"\0");
        hasher.update(part.as_bytes());
    }
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{byte:02x}");
    }
    Some(format!("gxacp_{hex}"))
}

/// Constant-time verification of the ACP host channel secret for `(project_id, session_id)`. The
/// older secret counts only until the session gets its first token from this gxserver or a newer
/// one; until then the host that holds it may still be running.
pub(crate) fn verify_channel_secret(
    auth_token: &str,
    session_tokens: &crate::security::SessionTokens,
    project_id: &str,
    session_id: &str,
    provided: Option<&str>,
) -> bool {
    use subtle::ConstantTimeEq as _;
    let Some(provided) = provided.map(str::trim).filter(|s| !s.is_empty()) else {
        return false;
    };
    let Some(held) = session_tokens.held(project_id, session_id) else {
        return false;
    };
    let is = |expected: Option<String>| {
        expected.is_some_and(|expected| {
            expected.len() == provided.len()
                && bool::from(expected.as_bytes().ct_eq(provided.as_bytes()))
        })
    };
    is(channel_secret_for_token(auth_token, &held.token))
        || (!held.channel_secret_from_token
            && is(older_channel_secret(auth_token, project_id, session_id)))
}

const ACP_SECRETS_DIR_NAME: &str = "acp-secrets";
const ACCOUNT_SWITCH_DIR_NAME: &str = "account-switch";

/// Atomically create a private (`0600` on Unix, under a `0700` directory inside `paths.auth_dir`,
/// which is already in `gxserver_private_paths()`) one-shot file holding the session's ACP host
/// channel secret, with a random UUID filename so concurrent switches never collide and no TOCTOU
/// world-readable window ever exists. `ghostex acp-host` reads and unlinks it immediately on startup
/// (named by `--channel-secret-file` when it is typed into a running shell, by
/// [`ACP_CHANNEL_SECRET_FILE_ENV`] when its terminal starts), and `sweep_stale_channel_secret_files`
/// clears any crash leftovers at daemon startup. `None` for a session without a token of its own:
/// its host speaks with the token file, which needs no secret.
pub(crate) fn write_one_shot_channel_secret_file(
    auth_dir: &std::path::Path,
    auth_token: &str,
    session_token: Option<&str>,
    project_id: &str,
    session_id: &str,
) -> Result<Option<std::path::PathBuf>, std::io::Error> {
    let Some(secret) = session_token.and_then(|token| channel_secret_for_token(auth_token, token))
    else {
        return Ok(None);
    };
    let dir = auth_dir.join(ACP_SECRETS_DIR_NAME);
    std::fs::create_dir_all(&dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
    }
    let path = dir.join(format!(
        "{project_id}-{session_id}-{}.secret",
        uuid::Uuid::new_v4()
    ));
    let mut opts = std::fs::OpenOptions::new();
    opts.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        opts.mode(0o600);
    }
    use std::io::Write as _;
    let mut file = opts.open(&path)?;
    crate::platform::owner_only::restrict_file(&path);
    file.write_all(secret.as_bytes())?;
    file.flush()?;
    Ok(Some(path))
}

/// Removes the files an earlier start of this session wrote and no host read. Only once nothing of
/// the session runs: its token has been renewed then, so what is in them opens nothing any more.
fn remove_unread_channel_secret_files(
    auth_dir: &std::path::Path,
    project_id: &str,
    session_id: &str,
) {
    let ours = format!("{project_id}-{session_id}-");
    let files = std::fs::read_dir(auth_dir.join(ACP_SECRETS_DIR_NAME));
    for entry in files.into_iter().flatten().flatten() {
        if entry.file_name().to_string_lossy().starts_with(&ours) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// The one-shot secret file for the host of a session whose terminal starts now, once
/// `security::session_token_file_for_launch` gave the session its token.
pub(crate) fn secret_file_for_launch(
    auth_token_file: &str,
    project_id: &str,
    session_id: &str,
    nothing_runs: bool,
) -> Option<std::path::PathBuf> {
    let token = crate::security::token_of_session(project_id, session_id)?;
    let auth_token_file = std::path::Path::new(auth_token_file);
    let auth_dir = auth_token_file.parent()?;
    if nothing_runs {
        remove_unread_channel_secret_files(auth_dir, project_id, session_id);
    }
    let written = std::fs::read_to_string(auth_token_file).and_then(|auth_token| {
        write_one_shot_channel_secret_file(
            auth_dir,
            &auth_token,
            Some(&token),
            project_id,
            session_id,
        )
    });
    written.unwrap_or_else(|error| {
        eprintln!("[gxserver] a Native host starts without its channel secret: {error}");
        None
    })
}

/// Read a one-shot channel secret file and unlink it immediately before any child process spawns.
pub(crate) fn read_and_remove_channel_secret_file(path: &std::path::Path) -> Option<String> {
    let content = std::fs::read_to_string(path).ok();
    let _ = std::fs::remove_file(path);
    content
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// How long a starting terminal has to reach its host before a gxserver restart takes the host's
/// secret file away: the shell runs the user's own startup files first.
const UNREAD_SECRET_FILE_KEPT: Duration = Duration::from_secs(60 * 60);

/// Remove any leftover one-shot secret files or account-switch scripts after a crash or restart.
pub(crate) fn sweep_stale_channel_secret_files(paths: &crate::paths::GxserverPaths) {
    let dirs = [
        (
            paths.auth_dir.join(ACP_SECRETS_DIR_NAME),
            UNREAD_SECRET_FILE_KEPT,
        ),
        (paths.root_dir.join(ACP_SECRETS_DIR_NAME), Duration::ZERO),
        (paths.root_dir.join(ACCOUNT_SWITCH_DIR_NAME), Duration::ZERO),
    ];
    for (dir, kept) in dirs {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let young = entry
                .metadata()
                .and_then(|meta| meta.modified())
                .is_ok_and(|made| made.elapsed().is_ok_and(|age| age < kept));
            if path.is_file() && !young {
                let _ = std::fs::remove_file(path);
            }
        }
    }
}

/// True when the stored session in SQLite is an ACP (Non-CLI) session; fails closed (`true`)
/// if SQLite cannot be read so an ACP session cannot bypass the channel-secret gate on DB error.
pub(crate) fn session_is_acp_in_db(state: &AppState, project_id: &str, session_id: &str) -> bool {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return true;
    };
    let repo = DomainRepository::new(&db, state.metadata.server_id.as_str());
    match repo.get_session(project_id, session_id) {
        Ok(Some(session)) => super::session_is_acp(&session),
        Ok(None) => false,
        Err(_) => true,
    }
}

/// True when this session has an active ACP host channel open with `capability`.
pub(crate) fn live(project_id: &str, session_id: &str, capability: &str) -> Option<ChannelInfo> {
    crate::pi_chat_channel::live(project_id, session_id)
        .filter(|channel| channel.agent.starts_with("acp:") && channel.supports(capability))
}

/// Run one ACP host command off the async runtime.
pub(crate) async fn request(
    project_id: &str,
    session_id: &str,
    kind: &'static str,
    params: Value,
    timeout: Duration,
) -> Result<Value, ChannelError> {
    request_while(project_id, session_id, kind, params, timeout, None).await
}

#[crate::one_copy]
async fn request_while(
    project_id: &str,
    session_id: &str,
    kind: &'static str,
    params: Value,
    timeout: Duration,
    wanted: Option<crate::pi_chat_channel::StillWanted>,
) -> Result<Value, ChannelError> {
    let (project, session) = (project_id.to_string(), session_id.to_string());
    tokio::task::spawn_blocking(move || {
        crate::pi_chat_channel::request_while(&project, &session, kind, params, timeout, wanted)
    })
    .await
    .unwrap_or(Err(ChannelError::NoAnswer))
}

const SESSION_TITLE_CACHE_TTL: Duration = Duration::from_secs(2);
/// Short TTL for steady-state `acp::channel::channel_state` polls. Every ACP state, turn,
/// question, approval, option, mode, or lifecycle transition eagerly calls
/// [`invalidate_channel_state`] so real status changes are visible with 0 ms extra delay while
/// steady-state background loops share one probe and coalesce concurrent misses via single-flight.
/// Chosen at 1.5s so the 1,850ms post-action redetect probe in `SESSION_CHAT_OPTION_REDETECT_DELAYS_MS`
/// still refreshes past the TTL.
const CHANNEL_STATE_CACHE_TTL: Duration = Duration::from_millis(1_500);
const CHANNEL_STATE_CACHE_CAPACITY: usize = 512;

static SESSION_TITLE_CACHE: LazyLock<Mutex<HashMap<(String, String), (Instant, Option<String>)>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

struct CachedChannelState {
    fetched_at: Instant,
    value: Value,
}

struct InFlightStateProbe {
    done: Mutex<Option<Option<Value>>>,
    cvar: Condvar,
}

impl InFlightStateProbe {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            done: Mutex::new(None),
            cvar: Condvar::new(),
        })
    }

    fn complete(&self, result: Option<Value>) {
        let mut done = self.done.lock().unwrap_or_else(|p| p.into_inner());
        if done.is_none() {
            *done = Some(result);
            self.cvar.notify_all();
        }
    }

    fn wait(&self) -> Option<Value> {
        let mut done = self.done.lock().unwrap_or_else(|p| p.into_inner());
        while done.is_none() {
            done = self.cvar.wait(done).unwrap_or_else(|p| p.into_inner());
        }
        done.clone().flatten()
    }
}

static CHANNEL_STATE_GENERATION: AtomicU64 = AtomicU64::new(1);

fn next_channel_state_generation() -> u64 {
    CHANNEL_STATE_GENERATION.fetch_add(1, Ordering::Relaxed)
}

struct ChannelStateSlot {
    /// Monotonically incremented from a global counter on every creation, invalidation, or fresh
    /// probe so an older in-flight probe started before a status transition (even across cache
    /// pruning and re-insertion) can neither populate the cache nor serve post-transition callers.
    generation: u64,
    cached: Option<CachedChannelState>,
    in_flight: Option<Arc<InFlightStateProbe>>,
}

impl Default for ChannelStateSlot {
    fn default() -> Self {
        Self {
            generation: next_channel_state_generation(),
            cached: None,
            in_flight: None,
        }
    }
}

static CHANNEL_STATE_CACHE: LazyLock<Mutex<HashMap<(String, String), ChannelStateSlot>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn lock_state_cache() -> std::sync::MutexGuard<'static, HashMap<(String, String), ChannelStateSlot>>
{
    CHANNEL_STATE_CACHE
        .lock()
        .unwrap_or_else(|p| p.into_inner())
}

fn prune_channel_state_cache(cache: &mut HashMap<(String, String), ChannelStateSlot>) {
    if cache.len() < CHANNEL_STATE_CACHE_CAPACITY {
        return;
    }
    cache.retain(|_, slot| {
        slot.in_flight.is_some()
            || slot
                .cached
                .as_ref()
                .is_some_and(|entry| entry.fetched_at.elapsed() < CHANNEL_STATE_CACHE_TTL)
    });
    if cache.len() >= CHANNEL_STATE_CACHE_CAPACITY {
        if let Some(oldest_key) = cache
            .iter()
            .filter(|(_, slot)| slot.in_flight.is_none())
            .min_by_key(|(_, slot)| slot.cached.as_ref().map(|entry| entry.fetched_at))
            .map(|(key, _)| key.clone())
        {
            cache.remove(&oldest_key);
        }
    }
}

/// Immediately invalidate any cached or in-flight `channel_state` snapshot for
/// `(project_id, session_id)` so the next caller probes fresh host state with 0 ms extra delay.
pub(crate) fn invalidate_channel_state(project_id: &str, session_id: &str) {
    let mut cache = lock_state_cache();
    if let Some(slot) = cache.get_mut(&(project_id.to_string(), session_id.to_string())) {
        slot.generation = next_channel_state_generation();
        slot.cached = None;
        slot.in_flight = None;
    }
}

struct StateProbeGuard {
    key: (String, String),
    probe: Arc<InFlightStateProbe>,
    completed: bool,
}

impl Drop for StateProbeGuard {
    fn drop(&mut self) {
        if self.completed {
            return;
        }
        {
            let mut cache = lock_state_cache();
            if let Some(slot) = cache.get_mut(&self.key) {
                if slot
                    .in_flight
                    .as_ref()
                    .is_some_and(|active| Arc::ptr_eq(active, &self.probe))
                {
                    slot.in_flight = None;
                }
            }
        }
        self.probe.complete(None);
    }
}

fn extract_state_session_title(state: &Value) -> Option<String> {
    state
        .get("sessionTitle")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|title| !title.is_empty())
        .map(str::to_string)
}

fn record_session_title(project_id: &str, session_id: &str, state: &Value) -> Option<String> {
    let title = extract_state_session_title(state);
    if let Ok(mut cache) = SESSION_TITLE_CACHE.lock() {
        if cache.len() >= 512 {
            cache.clear();
        }
        cache.insert(
            (project_id.to_string(), session_id.to_string()),
            (Instant::now(), title.clone()),
        );
    }
    title
}

fn channel_state_with_options(
    project_id: &str,
    session_id: &str,
    bypass_cache: bool,
    timeout: Duration,
) -> Option<Value> {
    if live(project_id, session_id, "state").is_none() {
        invalidate_channel_state(project_id, session_id);
        return None;
    }
    let key = (project_id.to_string(), session_id.to_string());
    let (my_generation, probe) = {
        let mut cache = lock_state_cache();
        if !bypass_cache {
            if let Some(slot) = cache.get(&key) {
                if let Some(entry) = slot.cached.as_ref() {
                    if entry.fetched_at.elapsed() < CHANNEL_STATE_CACHE_TTL {
                        return Some(entry.value.clone());
                    }
                }
                if let Some(active) = slot.in_flight.as_ref() {
                    let active = Arc::clone(active);
                    drop(cache);
                    return active.wait();
                }
            }
        }
        if !cache.contains_key(&key) {
            prune_channel_state_cache(&mut cache);
        }
        let slot = cache.entry(key.clone()).or_default();
        if bypass_cache {
            slot.generation = next_channel_state_generation();
            slot.cached = None;
        }
        let probe = InFlightStateProbe::new();
        slot.in_flight = Some(Arc::clone(&probe));
        (slot.generation, probe)
    };

    let mut guard = StateProbeGuard {
        key: key.clone(),
        probe: Arc::clone(&probe),
        completed: false,
    };
    let result =
        crate::pi_chat_channel::request(project_id, session_id, "state", json!({}), timeout).ok();
    if let Some(ref state) = result {
        let _ = record_session_title(project_id, session_id, state);
    }
    {
        let mut cache = lock_state_cache();
        if let Some(slot) = cache.get_mut(&key) {
            if slot
                .in_flight
                .as_ref()
                .is_some_and(|active| Arc::ptr_eq(active, &probe))
            {
                slot.in_flight = None;
            }
            if slot.generation == my_generation {
                if let Some(ref state) = result {
                    slot.cached = Some(CachedChannelState {
                        fetched_at: Instant::now(),
                        value: state.clone(),
                    });
                }
            }
        }
    }
    probe.complete(result.clone());
    guard.completed = true;
    result
}

/// Blocking state probe used by `session_chat_options::detection` and background status loops.
/// Served from a short-TTL cache with single-flight coalescing; eagerly invalidated on every ACP
/// status, turn, approval, question, option, mode, and lifecycle change.
pub(crate) fn channel_state(project_id: &str, session_id: &str) -> Option<Value> {
    channel_state_with_options(project_id, session_id, false, Duration::from_secs(3))
}

/// Blocking state probe that bypasses any cached snapshot and queries the live host directly,
/// writing the fresh result back into the cache for subsequent callers. Used on security-critical
/// approval checks, lost-report reconciliation, and account-switch verification.
pub(crate) fn channel_state_fresh(project_id: &str, session_id: &str) -> Option<Value> {
    channel_state_with_options(project_id, session_id, true, Duration::from_secs(3))
}

/// Read the latest `sessionTitle` reported by a live Native host, probing `state` at most once
/// every `SESSION_TITLE_CACHE_TTL`. Safe to call outside SQLite write transactions to warm the
/// cache before `reconcile_agent_metadata_title`.
pub(crate) fn session_title(project_id: &str, session_id: &str) -> Option<String> {
    if live(project_id, session_id, "state").is_none() {
        if let Ok(mut cache) = SESSION_TITLE_CACHE.lock() {
            cache.remove(&(project_id.to_string(), session_id.to_string()));
        }
        return None;
    }
    if let Ok(cache) = SESSION_TITLE_CACHE.lock() {
        if let Some((fetched_at, title)) =
            cache.get(&(project_id.to_string(), session_id.to_string()))
        {
            if fetched_at.elapsed() < SESSION_TITLE_CACHE_TTL {
                return title.clone();
            }
        }
    }
    let Some(state) = channel_state(project_id, session_id) else {
        // A host that did not answer is not asked again until the cache lifetime passes, keeping
        // the title it last reported: every hook and title event of a busy Native session calls
        // here, and each unanswered probe waits the full pickup timeout.
        let mut cache = SESSION_TITLE_CACHE.lock().ok()?;
        let entry = cache
            .entry((project_id.to_string(), session_id.to_string()))
            .or_insert((Instant::now(), None));
        entry.0 = Instant::now();
        return entry.1.clone();
    };
    extract_state_session_title(&state)
}

/// Non-blocking cache lookup for a live Native host's latest `sessionTitle` (used inside SQLite
/// transactions after `session_title` has warmed the cache).
pub(crate) fn cached_session_title(project_id: &str, session_id: &str) -> Option<String> {
    live(project_id, session_id, "state")?;
    SESSION_TITLE_CACHE.lock().ok().and_then(|cache| {
        cache
            .get(&(project_id.to_string(), session_id.to_string()))
            .and_then(|(_, title)| title.clone())
    })
}

/// Send a user prompt (text + optional image file paths) to an ACP session.
#[crate::one_copy]
pub(crate) async fn send(
    paths: &crate::paths::GxserverPaths,
    target: &SessionChatSendTarget,
    text: &str,
    image_paths: &[String],
    interrupt: bool,
) -> Result<Value, DomainStateError> {
    send_while(paths, target, text, image_paths, interrupt, None).await
}

/// [`send`] for a message Ghostex sends by itself: `wanted` is asked right before it goes to the
/// agent, so a Stop pressed meanwhile keeps it from going out.
pub(crate) async fn send_while(
    paths: &crate::paths::GxserverPaths,
    target: &SessionChatSendTarget,
    text: &str,
    image_paths: &[String],
    interrupt: bool,
    wanted: Option<crate::pi_chat_channel::StillWanted>,
) -> Result<Value, DomainStateError> {
    let validated_images = super::validate_acp_image_paths(paths, image_paths)?;
    if live(&target.project_id, &target.session_id, "send").is_none() {
        return Err(DomainStateError {
            code: crate::session_chat_send_wake::SESSION_CHAT_SESSION_STARTING,
            message: "Sends when the agent has started.".to_string(),
        });
    }
    // Whatever goes out now is newer than the message a sign-in would send again.
    crate::session_chat_agent_sign_in::forget_sent(&target.project_id, &target.session_id);
    let params = json!({
        "text": text,
        "images": validated_images,
        "interrupt": interrupt,
    });
    // Quick Compact may first move the chat onto its summary, which restarts the agent as
    // an interrupt can.
    let timeout = if interrupt || super::driver_claude::background_compaction_enabled() {
        Duration::from_secs(45)
    } else {
        Duration::from_secs(20)
    };
    // CDXC:Notifications 2026-12-05 in agents/command_turns.rs: marked before the command goes
    // out, because its turn can end before the host's answer is read.
    let marked = crate::agents::command_turns::mark_native_send(paths, target, text, interrupt);
    let answer = request_while(
        &target.project_id,
        &target.session_id,
        "send",
        params,
        timeout,
        wanted,
    )
    .await;
    let started_no_turn = match &answer {
        Ok(result) => result.get("midTurn").and_then(Value::as_bool) == Some(true),
        // The host may have taken it, so its turn may still run.
        Err(ChannelError::NoAnswer) => false,
        Err(_) => true,
    };
    if marked && started_no_turn {
        crate::agents::command_turns::unmark_native_send(paths, target);
    }
    match answer {
        Ok(result) => Ok(result),
        Err(ChannelError::Unavailable("no longer wanted" | "withdrawn")) => {
            Err(crate::accounts::continuation::not_ready_error())
        }
        Err(ChannelError::Unavailable(_)) => Err(DomainStateError {
            code: crate::session_chat_send_wake::SESSION_CHAT_SESSION_STARTING,
            message: "The agent is reconnecting. Your message will be retried automatically."
                .to_string(),
        }),
        Err(ChannelError::Failed(message)) if message == "ACP_AGENT_RESTARTING" => {
            Err(DomainStateError {
                code: crate::session_chat_send_wake::SESSION_CHAT_SESSION_STARTING,
                message: "The Native agent is restarting after an interrupt. Your message is queued and will send as soon as it is ready.".to_string(),
            })
        }
        Err(ChannelError::Failed(message)) if message == "ACP_AGENT_BUSY" => Err(DomainStateError {
            code: crate::session_chat_send_wake::SESSION_CHAT_AGENT_BUSY,
            message: "The agent is currently replying. Your message is queued and delivers when the current reply ends.".to_string(),
        }),
        Err(ChannelError::Failed(message)) if message == "ACP_AGENT_WAITING_INPUT" => {
            Err(DomainStateError {
                code: crate::session_chat_send::SESSION_CHAT_PROMPT_WAITING_CODE,
                message: "The agent is waiting for your answer. Your message is queued and delivers once you answer.".to_string(),
            })
        }
        Err(ChannelError::Failed(message)) => Err(DomainStateError {
            code: "invalidState",
            message,
        }),
        Err(ChannelError::Unsupported(message)) => Err(DomainStateError {
            code: "invalidParams",
            message,
        }),
        Err(ChannelError::NoAnswer) => Err(DomainStateError {
            code: "deliveryUnconfirmed",
            message: "The Native agent took the message but did not confirm delivery. Check the chat before sending again.".to_string(),
        }),
    }
}

/// Steer a running Non-CLI turn (for example delivering an async question answer to Codex via
/// `turn/steer`), falling back to `send(..., interrupt: true)` if the host does not advertise
/// `"steer"`.
#[crate::one_copy]
pub(crate) async fn steer(
    paths: &crate::paths::GxserverPaths,
    target: &SessionChatSendTarget,
    text: &str,
) -> Result<Value, DomainStateError> {
    if live(&target.project_id, &target.session_id, "steer").is_none() {
        return send(paths, target, text, &[], true).await;
    }
    match request(
        &target.project_id,
        &target.session_id,
        "steer",
        json!({ "text": text }),
        Duration::from_secs(20),
    )
    .await
    {
        Ok(result) => Ok(result),
        Err(ChannelError::Unsupported(_)) => send(paths, target, text, &[], true).await,
        Err(ChannelError::Unavailable(_)) => Err(DomainStateError {
            code: crate::session_chat_send_wake::SESSION_CHAT_SESSION_STARTING,
            message: "The agent is reconnecting. Your answer will be retried automatically."
                .to_string(),
        }),
        Err(ChannelError::Failed(message)) if message == "ACP_AGENT_RESTARTING" => {
            Err(DomainStateError {
                code: crate::session_chat_send_wake::SESSION_CHAT_SESSION_STARTING,
                message: "The Native agent is restarting after an interrupt. Your answer will be retried automatically.".to_string(),
            })
        }
        Err(ChannelError::Failed(message)) => Err(DomainStateError {
            code: "invalidState",
            message,
        }),
        Err(ChannelError::NoAnswer) => Err(DomainStateError {
            code: "deliveryUnconfirmed",
            message: "The Native agent took the answer but did not confirm delivery.".to_string(),
        }),
    }
}

fn abort_error_means_already_stopped(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    [
        "no active turn",
        "no turn in progress",
        "no turn running",
        "turn is not running",
        "turn not running",
        "already finished",
        "already completed",
        "already ended",
        "already cancelled",
        "already canceled",
        "already interrupted",
        "already stopped",
        "nothing to cancel",
        "nothing to interrupt",
        "nothing to stop",
        "turn not found",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

/// Cancel an active turn on an ACP session (`session/cancel`).
pub(crate) async fn abort(project_id: &str, session_id: &str) -> Result<(), DomainStateError> {
    if live(project_id, session_id, "abort").is_none() {
        return Err(DomainStateError {
            code: "dependencyUnavailable",
            message: "The agent is not connected.".to_string(),
        });
    }
    match request(
        project_id,
        session_id,
        "abort",
        json!({}),
        Duration::from_secs(10),
    )
    .await
    {
        Ok(_) => Ok(()),
        Err(ChannelError::Failed(ref msg)) if abort_error_means_already_stopped(msg) => Ok(()),
        Err(error) => Err(DomainStateError {
            code: "sessionInputFailed",
            message: format!("Could not stop the Native turn: {error}"),
        }),
    }
}

/// Stop one (`task_id = Some`) or all (`task_id = None`) running background shells on an active
/// Native OpenCode session.
pub(crate) async fn stop_opencode_background(
    project_id: &str,
    session_id: &str,
    task_id: Option<&str>,
) -> Result<Value, String> {
    if live(project_id, session_id, "stop_background").is_none() {
        return Err("The OpenCode session isn't running.".to_string());
    }
    request(
        project_id,
        session_id,
        "stop_background",
        json!({ "taskId": task_id }),
        Duration::from_secs(10),
    )
    .await
    .map_err(|error| error.to_string())
}

/// Answer a pending ACP `session/request_permission` request.
pub(crate) async fn answer_permission(
    project_id: &str,
    session_id: &str,
    decision: &str,
    option_id: Option<&str>,
    tool_use_id: Option<&str>,
    declined_by: Option<&str>,
    approved_plan: Option<&AppState>,
) -> Result<Value, DomainStateError> {
    if live(project_id, session_id, "approve").is_none() {
        return Err(DomainStateError {
            code: "dependencyUnavailable",
            message: "The agent is not connected to receive this approval.".to_string(),
        });
    }
    let mut _level_guard = None;
    let restore_skip = if let Some(state) = approved_plan {
        _level_guard = Some(approval_lock(project_id, session_id).lock_owned().await);
        let (state, project, session) =
            (state.clone(), project_id.to_owned(), session_id.to_owned());
        tokio::task::spawn_blocking(move || plan_exit::restore(&state, &project, &session))
            .await
            .ok()
            .flatten()
            == Some(true)
    } else {
        false
    };
    request(
        project_id,
        session_id,
        "approve",
        json!({
            "decision": decision,
            "optionId": option_id,
            "toolUseId": tool_use_id,
            "declinedBy": declined_by,
            "restoreSkipAfterPlan": restore_skip,
        }),
        Duration::from_secs(15),
    )
    .await
    .map_err(|error| DomainStateError {
        code: "invalidState",
        message: format!("Could not answer the Native approval: {error}"),
    })
}

/// Answer a pending interactive question prompt on an ACP/Non-CLI session.
#[crate::one_copy]
pub(crate) async fn answer_question(
    project_id: &str,
    session_id: &str,
    selections: &[Value],
    tool_use_id: Option<&str>,
) -> Result<Value, DomainStateError> {
    if live(project_id, session_id, "answer_question").is_none() {
        return Err(DomainStateError {
            code: "dependencyUnavailable",
            message: "The agent is not connected to receive this answer.".to_string(),
        });
    }
    request(
        project_id,
        session_id,
        "answer_question",
        json!({
            "selections": selections,
            "toolUseId": tool_use_id,
        }),
        Duration::from_secs(15),
    )
    .await
    .map_err(|error| match error {
        ChannelError::Failed(msg) if msg == "NO_PENDING_QUESTION" => DomainStateError {
            code: "noPendingQuestion",
            message: "The agent isn't waiting for an answer any more.".to_string(),
        },
        other => DomainStateError {
            code: "invalidState",
            message: other.to_string(),
        },
    })
}

/// Shows the open safety check card at another stage (model_switch_question/handover.rs).
pub(crate) async fn stage_question(
    project_id: &str,
    session_id: &str,
    tool_use_id: &str,
    stage: crate::model_switch_question::Stage,
) -> Result<(), DomainStateError> {
    request(
        project_id,
        session_id,
        "stage_question",
        json!({ "toolUseId": tool_use_id, "stage": stage.name() }),
        Duration::from_secs(15),
    )
    .await
    .map(|_| ())
    .map_err(|error| DomainStateError {
        code: "invalidState",
        message: format!("Could not update the safety check card: {error}"),
    })
}

/// Change model/effort on a live ACP session, for the agent `family` the pick was made for.
///
/// CDXC:Drafts 2026-11-30 WHY: A new chat switched to another agent keeps the old agent's Native host connected for about 0.3 s after `switchDraftAgent` answers, and a model picked for the new agent reached that old host and was counted as applied (a Cursor model set on Claude, and saved as Cursor's default). A pick whose family is not the connected host's waits as if no host were connected, so it stays pending until the right host is up.
#[crate::one_copy]
pub(crate) async fn set_model(
    project_id: &str,
    session_id: &str,
    family: &str,
    model: &str,
    effort: &str,
) -> Result<Value, DomainStateError> {
    let host_family = live(project_id, session_id, "model")
        .map(|channel| crate::acp::acp_family_from_channel_agent(&channel.agent));
    let wrong_host = match (&host_family, crate::acp::canonical_native_family(family)) {
        (Some(Some(host)), Some(picked)) => host != picked,
        _ => false,
    };
    if host_family.is_none() || wrong_host {
        return Err(DomainStateError {
            code: "dependencyUnavailable",
            message: "The agent is not connected yet.".to_string(),
        });
    }
    request(
        project_id,
        session_id,
        "model",
        json!({
            "model": model,
            "effort": effort,
        }),
        Duration::from_secs(15),
    )
    .await
    .map_err(|error| {
        crate::session_chat_model_selection_errors::domain_error_from_channel(
            error,
            "The Native host is not connected yet.",
            "The agent did not answer the model change in time.",
        )
    })
}

/// The person closed one of the Native host's own notices (`agentNote`): the host stops listing
/// it, so the next one shows (driver_codex_notices.rs). A host that does not know the command (an
/// earlier Ghostex's, or another agent's) keeps its list, and the card stays closed in that client.
pub(crate) async fn dismiss_notice(project_id: &str, session_id: &str, detected_at: &str) {
    if live(project_id, session_id, "dismiss_notice").is_none() {
        return;
    }
    let _ = request(
        project_id,
        session_id,
        "dismiss_notice",
        json!({ "detectedAt": detected_at }),
        Duration::from_secs(10),
    )
    .await;
}

/// Why a live Native Codex chat cannot take Plan mode or Fast mode: its host was started by an
/// earlier Ghostex, keeps running through an update and does not know `turn_options`. The chat
/// gets both once it is restarted. `None` for a host that knows it, and for a chat with no live
/// host (the one that starts next knows it). Checked before a pick is queued as well, so such a
/// chat is told at once instead of holding its messages behind a pick that can never apply.
pub(crate) fn codex_turn_options_refusal(
    project_id: &str,
    session_id: &str,
) -> Option<DomainStateError> {
    (live(project_id, session_id, "state").is_some()
        && live(project_id, session_id, "turn_options").is_none())
    .then(|| DomainStateError {
        code: "invalidParams",
        message: "Restart this chat to use Plan mode and Fast mode. It was started before Ghostex was updated.".to_string(),
    })
}

/// Set Plan mode and Fast mode on a live Native Codex chat (`turn_options`): its host sends them
/// with every turn from then on (driver_codex_turn_options.rs). `None` leaves one as it is.
pub(crate) async fn set_codex_turn_options(
    project_id: &str,
    session_id: &str,
    plan_mode: Option<bool>,
    fast_mode: Option<bool>,
) -> Result<Value, DomainStateError> {
    if live(project_id, session_id, "state").is_none() {
        return Err(DomainStateError {
            code: "dependencyUnavailable",
            message: "The agent is not connected yet.".to_string(),
        });
    }
    if let Some(error) = codex_turn_options_refusal(project_id, session_id) {
        return Err(error);
    }
    let mut params = Map::new();
    if let Some(plan) = plan_mode {
        params.insert("planMode".to_string(), json!(plan));
    }
    if let Some(fast) = fast_mode {
        params.insert("fastMode".to_string(), json!(fast));
    }
    request(
        project_id,
        session_id,
        "turn_options",
        Value::Object(params),
        Duration::from_secs(15),
    )
    .await
    .map_err(|error| {
        crate::session_chat_model_selection_errors::domain_error_from_channel(
            error,
            "The Native host is not connected yet.",
            "The agent did not answer the option change in time.",
        )
    })
}

/// Puts a live Native Kiro session on another Kiro agent (its `mode` config option).
pub(crate) async fn set_agent(
    project_id: &str,
    session_id: &str,
    agent: &str,
) -> Result<Value, DomainStateError> {
    if live(project_id, session_id, "model").is_none() {
        return Err(DomainStateError {
            code: "dependencyUnavailable",
            message: "The agent is not connected yet.".to_string(),
        });
    }
    request(
        project_id,
        session_id,
        "model",
        json!({ "model": "", "effort": "", "agent": agent }),
        Duration::from_secs(15),
    )
    .await
    .map_err(|error| {
        crate::session_chat_model_selection_errors::domain_error_from_channel(
            error,
            "The Native host is not connected yet.",
            "The agent did not answer the Kiro agent switch in time.",
        )
    })
}

/// Persist the remembered ACP approval level on the session's `runtimeSettings` in `state.db`,
/// with `picked` recording whether the user chose it (`acpApprovalLevelPicked`).
#[crate::one_copy]
pub(crate) async fn persist_approval_level(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    level: super::AcpApprovalLevel,
    picked: bool,
) -> Result<(), DomainStateError> {
    let paths = state.paths.clone();
    let server_id = state.metadata.server_id.clone();
    let pid = project_id.to_string();
    let sid = session_id.to_string();
    let value = level.as_str().to_string();
    tokio::task::spawn_blocking(move || {
        let db = open_gxserver_database(&paths).map_err(|error| DomainStateError {
            code: "internalError",
            message: format!("SQLite gxserver state error: {error}"),
        })?;
        let repository = DomainRepository::new(&db, server_id.as_str());
        let session = repository
            .get_session(&pid, &sid)?
            .ok_or_else(|| DomainStateError {
                code: "notFound",
                message: "The session no longer exists.".to_string(),
            })?;
        let mut runtime_settings = session
            .get("runtimeSettings")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        runtime_settings.insert(
            super::SESSION_ACP_APPROVAL_LEVEL_KEY.to_string(),
            json!(value),
        );
        if picked {
            runtime_settings.insert(
                super::approval::SESSION_ACP_APPROVAL_LEVEL_PICKED_KEY.to_string(),
                json!(true),
            );
            // The later pick counts, also over an earlier "Restart in Full permissions".
            if level == super::AcpApprovalLevel::Ask {
                runtime_settings.remove(crate::session_chat_mode_restart::START_IN_BYPASS_KEY);
            }
        } else {
            runtime_settings.remove(super::approval::SESSION_ACP_APPROVAL_LEVEL_PICKED_KEY);
        }
        let mut update = Map::new();
        update.insert("projectId".to_string(), json!(pid));
        update.insert("sessionId".to_string(), json!(sid));
        update.insert(
            "runtimeSettings".to_string(),
            Value::Object(runtime_settings),
        );
        repository.update_session(&update).map(|_| ())
    })
    .await
    .map_err(|error| DomainStateError {
        code: "internalError",
        message: format!("Could not save Native approval level: {error}"),
    })??;
    invalidate_channel_state(project_id, session_id);
    Ok(())
}

/// [`super::approval::follow_again`] on the saved chat, when it runs in Terminal.
pub(crate) async fn let_terminal_follow_again(
    state: &AppState,
    project_id: &str,
    session_id: &str,
) -> Result<(), DomainStateError> {
    let paths = state.paths.clone();
    let server_id = state.metadata.server_id.clone();
    let pid = project_id.to_string();
    let sid = session_id.to_string();
    tokio::task::spawn_blocking(move || {
        let db = open_gxserver_database(&paths).map_err(|error| DomainStateError {
            code: "internalError",
            message: format!("SQLite gxserver state error: {error}"),
        })?;
        let repository = DomainRepository::new(&db, server_id.as_str());
        let Some(session) = repository.get_session(&pid, &sid)? else {
            return Ok(());
        };
        if super::session_is_acp(&session) {
            return Ok(());
        }
        let settings = |key: &str| session.get(key).and_then(Value::as_object);
        let mut runtime_settings = settings("runtimeSettings").cloned().unwrap_or_default();
        if !super::approval::follow_again(&mut runtime_settings, settings("launchSettings")) {
            return Ok(());
        }
        let mut update = Map::new();
        update.insert("projectId".to_string(), json!(pid));
        update.insert("sessionId".to_string(), json!(sid));
        update.insert(
            "runtimeSettings".to_string(),
            Value::Object(runtime_settings),
        );
        repository.update_session(&update).map(|_| ())
    })
    .await
    .map_err(|error| DomainStateError {
        code: "internalError",
        message: format!("Could not save the chat's approval level: {error}"),
    })?
}

/// Read the session's current ACP approval level (live channel first, then persisted SQLite value,
/// failing closed to `Ask` when unknown).
#[crate::one_copy]
pub(crate) async fn current_approval_level(
    state: &AppState,
    project_id: &str,
    session_id: &str,
) -> super::AcpApprovalLevel {
    if live(project_id, session_id, "state").is_some() {
        let (pid, sid) = (project_id.to_string(), session_id.to_string());
        if let Some(level) = tokio::task::spawn_blocking(move || {
            channel_state_with_options(&pid, &sid, true, Duration::from_secs(5))
        })
        .await
        .ok()
        .flatten()
        .and_then(|snap| {
            snap.get("approvalLevel")
                .or_else(|| snap.get("mode"))
                .and_then(Value::as_str)
                .and_then(super::AcpApprovalLevel::parse)
        }) {
            return level;
        }
    }
    let paths = state.paths.clone();
    let server_id = state.metadata.server_id.clone();
    let pid = project_id.to_string();
    let sid = session_id.to_string();
    tokio::task::spawn_blocking(move || {
        let db = open_gxserver_database(&paths).ok()?;
        let repo = DomainRepository::new(&db, server_id.as_str());
        let session = repo.get_session(&pid, &sid).ok().flatten()?;
        super::approval::stored_session_approval_level(&session)
    })
    .await
    .ok()
    .flatten()
    .unwrap_or_default()
}

/// What a caller that may not raise a session's approval level hears.
pub(crate) const RAISE_REFUSED: &str =
    "Only your own devices can raise a session's approval level.";

/// Refuse a raise of an ACP session's approval level with `raise_refusal`, which is `None` for a
/// caller that may (`connected_computers::user_acted::raise_refusal`).
pub(crate) async fn check_approval_level_change_allowed(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    target: super::AcpApprovalLevel,
    raise_refusal: Option<&str>,
) -> Result<(), DomainStateError> {
    let Some(refusal) = raise_refusal else {
        return Ok(());
    };
    let current = current_approval_level(state, project_id, session_id).await;
    if super::AcpApprovalLevel::may_transition_without_owner(current, target) {
        return Ok(());
    }
    Err(DomainStateError {
        code: "forbidden",
        message: refusal.to_string(),
    })
}

static APPROVAL_LOCKS: LazyLock<Mutex<HashMap<(String, String), Arc<tokio::sync::Mutex<()>>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Per-session lock serializing Terminal <-> Native switches (`switch_to_cli`,
/// `execute_switch_to_acp`) with chat message sends (`session_chat_queue_runtime::send`) so a
/// switch never cuts a send mid-delivery and a send arriving during a switch sees the updated
/// transport once the cycle completes.
static SESSION_SWITCH_LOCKS: LazyLock<
    Mutex<HashMap<(String, String), Arc<tokio::sync::Mutex<()>>>>,
> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// Sessions currently executing a Terminal <-> Native transition (`execute_switch_to_acp` or
/// `switch_to_cli`). Read by the chat queue scheduler so it holds queued sends (such as coordinator
/// thread reports) without racing a duplicate wake against the switch cycle.
static ACTIVE_SWITCHES: LazyLock<Mutex<HashSet<(String, String)>>> =
    LazyLock::new(|| Mutex::new(HashSet::new()));

pub(crate) fn is_switching(project_id: &str, session_id: &str) -> bool {
    ACTIVE_SWITCHES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .contains(&(project_id.to_string(), session_id.to_string()))
}

/// Reconcile a session's stored `runtimeSettings` (`nonCliMode`/`acpMode`/`acpFamily`) with an
/// authenticated live `acp-host` channel when they diverge (e.g. an older session that woke into
/// `acp-host` before wake persisted `nonCliMode: true`). Skips when a Terminal <-> Native switch
/// is in flight so it never races `switch_to_cli` or `execute_switch_to_acp`.
pub(crate) async fn reconcile_live_host_mode(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    channel_agent: &str,
    source: &'static str,
) -> bool {
    if is_switching(project_id, session_id) {
        return false;
    }
    let switch_lock = session_switch_lock(project_id, session_id);
    let Ok(_guard) = switch_lock.try_lock() else {
        return false;
    };
    reconcile_live_host_mode_inner(state, project_id, session_id, channel_agent, source).await
}

/// Variant of [`reconcile_live_host_mode`] for callers that already hold `session_switch_lock`.
pub(crate) async fn reconcile_live_host_mode_locked(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    channel_agent: &str,
    source: &'static str,
) -> bool {
    if is_switching(project_id, session_id) {
        return false;
    }
    reconcile_live_host_mode_inner(state, project_id, session_id, channel_agent, source).await
}

async fn reconcile_live_host_mode_inner(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    channel_agent: &str,
    source: &'static str,
) -> bool {
    let state_for_db = state.clone();
    let pid = project_id.to_string();
    let sid = session_id.to_string();
    let channel_agent = channel_agent.to_string();
    let updated = tokio::task::spawn_blocking(move || {
        let db = open_gxserver_database(&state_for_db.paths).ok()?;
        let repository = DomainRepository::new(&db, state_for_db.metadata.server_id.as_str());
        let session = repository.get_session(&pid, &sid).ok().flatten()?;
        if super::session_is_acp(&session) {
            return None;
        }
        let family = super::acp_family_from_channel_agent(&channel_agent)
            .or_else(|| super::resolve_native_family_for_session(&session))
            .filter(|fam| super::supports_acp(fam))?;
        let mut runtime_settings = session
            .get("runtimeSettings")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        if !super::apply_acp_runtime_settings(&mut runtime_settings, &family, None) {
            return None;
        }
        let mut update = Map::new();
        update.insert("projectId".to_string(), json!(pid));
        update.insert("sessionId".to_string(), json!(sid));
        update.insert(
            "runtimeSettings".to_string(),
            Value::Object(runtime_settings),
        );
        let updated_session = repository.update_session(&update).ok()?;
        let _ = crate::server::presentation_delta::schedule_presentation_session_delta(
            &state_for_db,
            &db,
            &repository,
            &pid,
            &sid,
        );
        Some((updated_session, family))
    })
    .await
    .ok()
    .flatten();

    let Some((updated_session, family)) = updated else {
        return false;
    };
    invalidate_channel_state(project_id, session_id);
    super::pending_switch::cancel(project_id, session_id);
    state.event_hub.broadcast(json!({
        "type": "sessionUpdated",
        "projectId": project_id,
        "session": updated_session,
    }));
    crate::session_chat_queue_runtime::broadcast_session_chat_queue_state(
        state, project_id, session_id,
    );
    log(
        LogLevel::Info,
        "acp.reconciledLiveHostMode",
        json!({
            "projectId": project_id,
            "sessionId": session_id,
            "family": family,
            "source": source,
        }),
    );
    true
}

/// Reconcile stale `working`/prompt activity in SQLite against a live `acp-host` when its channel
/// opens or reconnects (e.g. after a `gxserver` restart during which the host's `Stop` hook was
/// missed, including older `acp-host` processes already running in `zmx`). If the host reports
/// itself idle with no pending permission/question while SQLite still holds the queue on stale
/// `working` or non-deliverable `attention`, settle it to `idle` and kick the queue immediately.
pub(crate) fn reconcile_live_host_activity(
    state: AppState,
    project_id: String,
    session_id: String,
    channel_agent: String,
) {
    tokio::spawn(async move {
        // Give `acp-host` a brief moment to return to its poll loop and emit any fresh
        // `activity.sync()` first.
        tokio::time::sleep(Duration::from_millis(150)).await;
        if live(&project_id, &session_id, "state").is_none() {
            return;
        }
        let (probe_pid, probe_sid) = (project_id.clone(), session_id.clone());
        let Some(snap) = tokio::task::spawn_blocking(move || {
            channel_state_with_options(&probe_pid, &probe_sid, true, Duration::from_secs(5))
        })
        .await
        .ok()
        .flatten() else {
            return;
        };
        let detected_family = snap
            .get("family")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| super::acp_family_from_channel_agent(&channel_agent));
        if let Ok(mut cache) = state.session_chat_option_cache.lock() {
            cache.remove(&crate::server::session_observer_key(
                &project_id,
                &session_id,
            ));
        }
        crate::session_chat_options::schedule_session_chat_option_redetect(
            &state,
            &project_id,
            &session_id,
            detected_family.as_deref(),
        );
        let host_working = snap.get("working").and_then(Value::as_bool).unwrap_or(true);
        let pending_count = snap
            .get("pendingPermissionCount")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let has_pending_prompt = snap
            .get("pendingPermission")
            .is_some_and(|value| !value.is_null());
        if host_working || pending_count > 0 || has_pending_prompt {
            super::card_check::check(&state, &project_id, &session_id).await;
            return;
        }
        let family = snap
            .get("family")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| super::acp_family_from_channel_agent(&channel_agent));
        let native_session_id = snap
            .get("nativeSessionId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let transcript_path = snap
            .get("transcriptPath")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let state_for_db = state.clone();
        let pid = project_id.clone();
        let sid = session_id.clone();
        let reconciled = tokio::task::spawn_blocking(move || {
            let db = open_gxserver_database(&state_for_db.paths).ok()?;
            let repository = DomainRepository::new(&db, state_for_db.metadata.server_id.as_str());
            let session = repository.get_session(&pid, &sid).ok().flatten()?;
            let now_iso = crate::presentation::now_iso();
            let current_activity = crate::presentation::presentation_activity(&session, &now_iso);
            let has_stale_prompt = crate::agents::session_chat_prompt_setting(&session).is_some();
            let deliverable =
                crate::session_chat_queue_runtime::session_chat_queue_activity_is_deliverable(
                    &session, &now_iso,
                );
            if current_activity != "working" && !has_stale_prompt && deliverable {
                return None;
            }
            let agent_name = family
                .or_else(|| super::resolve_native_family_for_session(&session))
                .unwrap_or_else(|| "antigravity".to_string());
            let lifecycle = crate::agents::LifecycleParams {
                project_id: pid.clone(),
                session_id: sid.clone(),
            };
            let mut params = Map::new();
            params.insert("projectId".to_string(), json!(pid));
            params.insert("sessionId".to_string(), json!(sid));
            params.insert("agentName".to_string(), json!(agent_name));
            params.insert("eventName".to_string(), json!("SessionStart"));
            params.insert("status".to_string(), json!("idle"));
            params.insert(
                "timestamp".to_string(),
                json!(chrono::Utc::now().timestamp_millis()),
            );
            if let Some(agent_sid) = native_session_id {
                params.insert("agentSessionId".to_string(), json!(agent_sid));
            }
            if let Some(path) = transcript_path {
                params.insert("agentSessionPath".to_string(), json!(path));
            }
            let result = crate::agents::ingest_agent_hook_event(
                &repository,
                &lifecycle,
                &params,
                &state_for_db.paths.home_dir,
            )
            .ok()?;
            let _ = crate::server::presentation_delta::schedule_presentation_session_delta(
                &state_for_db,
                &db,
                &repository,
                &pid,
                &sid,
            );
            Some((current_activity, has_stale_prompt, result))
        })
        .await
        .ok()
        .flatten();
        if let Some((previous_activity, had_stale_prompt, _)) = reconciled {
            crate::session_chat_queue_runtime::kick_session_chat_queue();
            log(
                LogLevel::Info,
                "acp.reconciledLiveHostActivity",
                json!({
                    "projectId": project_id,
                    "sessionId": session_id,
                    "previousActivity": previous_activity,
                    "hadStalePrompt": had_stale_prompt,
                }),
            );
        }
    });
}

struct ActiveSwitchGuard {
    key: (String, String),
    // Dropped after `Drop::drop` below, so clients hear the switch ended once the chat queue may
    // run again.
    _published: super::host_mode_switching::HostModeSwitchFlag,
}

impl ActiveSwitchGuard {
    /// Marks the switch for the chat queue and publishes it to clients before it returns, so
    /// they hear of it before the switch's sleep ends the session's terminal.
    async fn enter(state: &AppState, project_id: &str, session_id: &str) -> Self {
        let published =
            super::host_mode_switching::HostModeSwitchFlag::raise(state, project_id, session_id)
                .await;
        let key = (project_id.to_string(), session_id.to_string());
        ACTIVE_SWITCHES
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(key.clone());
        Self {
            key,
            _published: published,
        }
    }
}

impl Drop for ActiveSwitchGuard {
    fn drop(&mut self) {
        ACTIVE_SWITCHES
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&self.key);
        crate::session_chat_queue_runtime::kick_session_chat_queue();
    }
}

pub(crate) fn session_switch_lock(
    project_id: &str,
    session_id: &str,
) -> Arc<tokio::sync::Mutex<()>> {
    let mut map = SESSION_SWITCH_LOCKS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    // Drop locks nobody holds or waits on so the map stays bounded across the daemon's lifetime.
    if map.len() > 256 {
        map.retain(|_, lock| Arc::strong_count(lock) > 1);
    }
    map.entry((project_id.to_string(), session_id.to_string()))
        .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
        .clone()
}

fn approval_lock(project_id: &str, session_id: &str) -> Arc<tokio::sync::Mutex<()>> {
    let mut map = APPROVAL_LOCKS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    map.entry((project_id.to_string(), session_id.to_string()))
        .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
        .clone()
}

/// Change the approval level on an ACP session, persisting it BEFORE pushing to `acp-host` (so no
/// channel-open read can see a stale level), serialized per session, and rolling back on a hard
/// failure from `acp-host`.
///
/// - When `acp-host` is starting or reconnecting, keeps the desired level persisted so channel
///   registration pushes it once and returns retryable `dependencyUnavailable`.
/// - When `acp-host` refuses the transition (e.g. leaving native `Auto` failed), rolls back SQLite
///   and returns `UNSUPPORTED_SELECTION_CODE` so the durable selection queue fails visibly once.
pub(crate) async fn set_approval_level(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    raw_mode: &str,
    is_user_device: bool,
) -> Result<Value, DomainStateError> {
    let level = super::AcpApprovalLevel::parse(raw_mode).ok_or_else(|| DomainStateError {
        code: "invalidParams",
        message: format!("Unsupported approval level: {raw_mode}"),
    })?;
    let lock = approval_lock(project_id, session_id);
    let _guard = lock.lock().await;
    crate::stop_asking::level_was_picked(project_id, session_id);
    let raise_refusal = (!is_user_device).then_some(RAISE_REFUSED);
    set_approval_level_locked(state, project_id, session_id, level, raise_refusal).await
}

/// Turns on Skip permissions for one chat after the user allowed one request on its card
/// (server/src/stop_asking/). Other requests that already wait keep their cards. The caller has
/// checked that the user's own device asked. `None` when `still_wanted` says no once the chat's
/// turn to change its level came: the user picked a level meanwhile. `follows`: the computer went
/// to Skip permissions and this chat only follows it, so no level is saved as the chat's own pick.
pub(crate) async fn skip_permissions_from_card<Wanted: std::future::Future<Output = bool>>(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    follows: bool,
    still_wanted: impl Fn() -> Wanted,
) -> Option<Result<Value, DomainStateError>> {
    let lock = approval_lock(project_id, session_id);
    let _guard = lock.lock().await;
    if !still_wanted().await {
        return None;
    }
    // Before the host learns the level: from then on its cards could be answered for the user.
    if let Err(error) = crate::stop_asking::mark_before_raise(state, project_id, session_id).await {
        return Some(Err(DomainStateError {
            code: "internalError",
            message: format!("The requests that wait could not be kept for you: {error}"),
        }));
    }
    let level = super::AcpApprovalLevel::FullAccess;
    let raised = FROM_ONE_CARD
        .scope(
            FromCard { follows },
            set_approval_level_locked(state, project_id, session_id, level, None),
        )
        .await;
    crate::stop_asking::settle_after_raise(state, project_id, session_id);
    Some(raised)
}

/// What [`skip_permissions_from_card`] says about the change it makes.
#[derive(Clone, Copy)]
struct FromCard {
    follows: bool,
}

tokio::task_local! {
    /// Set while [`skip_permissions_from_card`] changes a level. A spawned task doesn't see it.
    static FROM_ONE_CARD: FromCard;
}

async fn set_approval_level_locked(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    level: super::AcpApprovalLevel,
    raise_refusal: Option<&str>,
) -> Result<Value, DomainStateError> {
    check_approval_level_change_allowed(state, project_id, session_id, level, raise_refusal)
        .await?;

    let (previous_level, previous_picked) = {
        let paths = state.paths.clone();
        let server_id = state.metadata.server_id.clone();
        let pid = project_id.to_string();
        let sid = session_id.to_string();
        tokio::task::spawn_blocking(move || {
            let db = open_gxserver_database(&paths).ok()?;
            let repo = DomainRepository::new(&db, server_id.as_str());
            let session = repo.get_session(&pid, &sid).ok().flatten()?;
            Some((
                super::approval::stored_session_approval_level(&session).unwrap_or_default(),
                session
                    .pointer(&format!(
                        "/runtimeSettings/{}",
                        super::approval::SESSION_ACP_APPROVAL_LEVEL_PICKED_KEY
                    ))
                    .and_then(Value::as_bool)
                    == Some(true),
            ))
        })
        .await
        .ok()
        .flatten()
        .unwrap_or_default()
    };

    // Persist BEFORE pushing to `acp-host` so channel open/reconnect can never read a stale level.
    // Only the user's own pick fixes a level for the chat. Anyone else's is what it runs on now,
    // except Ask, and leaves a mark the user's pick set. A chat that follows the computer keeps no
    // pick of its own (`saved_level_counts`).
    let follows = FROM_ONE_CARD.try_with(|card| card.follows).unwrap_or(false);
    let picked = !follows
        && (raise_refusal.is_none() || level == super::AcpApprovalLevel::Ask || previous_picked);
    persist_approval_level(state, project_id, session_id, level, picked).await?;

    if live(project_id, session_id, "mode").is_some() {
        match request(
            project_id,
            session_id,
            "mode",
            // From one request's card, the others that wait keep theirs.
            json!({
                "mode": level.as_str(),
                "keepWaiting": FROM_ONE_CARD.try_with(|_| ()).is_ok(),
            }),
            // Strictly above `ACP_RPC_TIMEOUT` (30s) in `acp/host/` so slow `session/set_mode`
            // answers are not prematurely dropped as `NoAnswer`.
            Duration::from_secs(35),
        )
        .await
        {
            Ok(result) => return Ok(result),
            Err(ChannelError::Unavailable(_) | ChannelError::NoAnswer) => {
                // Mark the live channel dirty so `acp-host`'s very next poll receives
                // `desiredApprovalLevel` once even if its `instance` did not change.
                crate::pi_chat_channel::mark_approval_sync_needed(project_id, session_id);
                return Err(DomainStateError {
                    code: "dependencyUnavailable",
                    message: "The agent is busy or reconnecting. Your approval level was saved and will apply as soon as it is ready.".to_string(),
                });
            }
            Err(error) => {
                // Only roll SQLite back on an upgrade failure. Never roll a failed downgrade back
                // up to a stronger previous level, so a subsequent wake/restart cannot resurrect
                // the stronger approval policy.
                if !super::AcpApprovalLevel::may_transition_without_owner(previous_level, level) {
                    let _ = persist_approval_level(
                        state,
                        project_id,
                        session_id,
                        previous_level,
                        previous_picked,
                    )
                    .await;
                }
                return Err(DomainStateError {
                    code: crate::session_chat_codex_picker::UNSUPPORTED_SELECTION_CODE,
                    message: format!("Native approval level change failed: {error}"),
                });
            }
        }
    }

    // No open live channel: desired level is already persisted; mark any channel entry dirty just
    // in case it just finished a poll, and only return Ok if confirmed inactive.
    crate::pi_chat_channel::mark_approval_sync_needed(project_id, session_id);
    let paths = state.paths.clone();
    let server_id = state.metadata.server_id.clone();
    let pid = project_id.to_string();
    let sid = session_id.to_string();
    let confirmed_inactive = tokio::task::spawn_blocking(move || {
        let db = open_gxserver_database(&paths).ok()?;
        let repo = DomainRepository::new(&db, server_id.as_str());
        let session = repo.get_session(&pid, &sid).ok().flatten()?;
        let lifecycle = crate::presentation::effective_lifecycle_state(&session);
        let inactive_state = matches!(lifecycle.as_str(), "stopped" | "sleeping")
            || crate::agents::session_is_draft(&session);
        Some(inactive_state && zmx_session_confirmed_missing(&session))
    })
    .await
    .ok()
    .flatten()
    .unwrap_or(false);

    if confirmed_inactive {
        return Ok(json!({
            "mode": level.as_str(),
            "modeLabel": level.label(),
            "approvalLevel": level.as_str(),
        }));
    }

    Err(DomainStateError {
        code: "dependencyUnavailable",
        message: "The agent is starting or reconnecting. Your approval level was saved and will apply as soon as it is ready.".to_string(),
    })
}

/// Cycle to the next ACP approval level (`ask` -> `auto-edits` -> `auto` -> `full-access`).
pub(crate) async fn cycle_mode(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    raise_refusal: Option<&str>,
) -> Result<Value, DomainStateError> {
    let lock = approval_lock(project_id, session_id);
    let _guard = lock.lock().await;
    crate::stop_asking::level_was_picked(project_id, session_id);
    let current = current_approval_level(state, project_id, session_id).await;
    let next = current.next_in_cycle();
    set_approval_level_locked(state, project_id, session_id, next, raise_refusal).await
}

/// Probe whether the session's `zmx`/`wmx` provider is confirmed missing on disk.
/// Returns `true` only when the probe explicitly confirms the session does not exist (`exit_code == 1`).
fn zmx_session_confirmed_missing(session: &Value) -> bool {
    let Ok(zmx_name) = crate::zmx::provider_zmx_session_name(session) else {
        return false;
    };
    let Ok(zmx) = crate::zmx::require_zmx() else {
        return false;
    };
    crate::zmx::run_zmx_probe_script(
        crate::zmx::build_zmx_exists_command(&zmx_name, &zmx.executable_path),
        crate::zmx::ZmxCommandOptions {
            timeout_ms: Some(1_500),
            ..crate::zmx::ZmxCommandOptions::default()
        },
    )
    .map(|result| result.exit_code == 1)
    .unwrap_or(false)
}

/// [`super::approval::chat_names_ask`] by what is saved right now, for a switch that already holds
/// the session's lock: a level picked while it waited counts. An unreadable row counts as naming it.
async fn chat_names_ask_now(state: &AppState, project_id: &str, session_id: &str) -> bool {
    let paths = state.paths.clone();
    let server_id = state.metadata.server_id.clone();
    let (project_id, session_id) = (project_id.to_string(), session_id.to_string());
    tokio::task::spawn_blocking(move || {
        let db = open_gxserver_database(&paths).ok()?;
        DomainRepository::new(&db, server_id.as_str())
            .get_session(&project_id, &session_id)
            .ok()
            .flatten()
    })
    .await
    .ok()
    .flatten()
    .is_none_or(|session| super::approval::chat_names_ask(&session))
}

/// Switch a running ACP session in-place into its interactive CLI terminal inside the same `zmx` PTY.
/// Cancels any active turn if `interrupt` is true, shuts down the ACP stdio server, execs the CLI
/// with `--conversation <id>`, and marks `runtimeSettings.acpMode = false` in `state.db`.
pub(crate) async fn switch_to_cli(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    interrupt: bool,
    telemetry_source: &'static str,
    telemetry_client: &'static str,
) -> Result<Value, DomainStateError> {
    let paths = state.paths.clone();
    let server_id = state.metadata.server_id.clone();
    let pid = project_id.to_string();
    let sid = session_id.to_string();
    let hub_refusal = tokio::task::spawn_blocking(move || {
        let db = open_gxserver_database(&paths).map_err(|error| DomainStateError {
            code: "internalError",
            message: format!("SQLite gxserver state error: {error}"),
        })?;
        let repository = DomainRepository::new(&db, server_id.as_str());
        let session = repository
            .get_session(&pid, &sid)?
            .ok_or_else(|| DomainStateError {
                code: "notFound",
                message: "The session no longer exists.".to_string(),
            })?;
        // A chat that lives in Antigravity's private profile stays Native, asleep or running:
        // the interactive agy cannot open it (acp/antigravity_profile.rs `terminal_refusal`).
        if let Some(reason) = super::antigravity_profile::terminal_refusal(&session) {
            return Ok((Some(reason.to_string()), None));
        }
        // CDXC:ChatImport 2026-12-05: an imported chat whose history is gone is presented as a
        // Native chat so it opens on its chat (the user's pick "chat first"), which makes the
        // phone offer Switch to Terminal-based on it. It has no agent to switch until its first
        // message hands it over (chat_import/continued.rs), so the switch says so.
        if crate::chat_import::is_read_only_import(&session) {
            return Ok((
                Some(
                    "This imported chat continues here once you send it a message in its chat. Its terminal opens after that."
                        .to_string(),
                ),
                None,
            ));
        }
        Ok::<_, DomainStateError>((
            crate::accounts::test_server_home::session_start_refusal(&paths, &session),
            native_chat_state_for_telemetry(&pid, &sid, &session),
        ))
    })
    .await
    .map_err(|error| DomainStateError {
        code: "internalError",
        message: format!("Could not inspect Native session state: {error}"),
    })??;
    let (hub_refusal, telemetry_chat_state) = hub_refusal;
    if let Some(reason) = hub_refusal {
        return Err(DomainStateError::bad_request(reason));
    }
    if let Some(channel) = crate::pi_chat_channel::live(project_id, session_id)
        .filter(|channel| channel.agent.starts_with("acp:") && !channel.supports("switch_to_cli"))
    {
        /*
        CDXC:SessionChat 2026-12-17 WHY:
        A running Native host that does not offer the switch (an agent that runs only in Chat View, or a host started by an older Ghostex that is still running) used to fall through to the offline path and answer "The Native host is starting or reconnecting" while the chat worked fine (#1744). Say what is true instead, before the switching flag goes up, so no client shows a switch that never happened.
        */
        let family = channel.agent.trim_start_matches("acp:");
        let message = if super::family_options::supports_terminal_switch(family) {
            "This chat started before Ghostex was updated, so it can't switch to Terminal yet. Restart the chat, then try again.".to_string()
        } else {
            "This agent runs only in Chat View.".to_string()
        };
        return Err(DomainStateError::bad_request(message));
    }
    super::pending_switch::cancel(project_id, session_id);
    let _switch_guard = session_switch_lock(project_id, session_id)
        .lock_owned()
        .await;
    let _active_switch = ActiveSwitchGuard::enter(state, project_id, session_id).await;
    let (native_session_id, switched_live, switched_model, switched_effort, restart) = if live(
        project_id,
        session_id,
        "switch_to_cli",
    )
    .is_some()
    {
        let chat_asks = chat_names_ask_now(state, project_id, session_id).await;
        let reply = request(
            project_id,
            session_id,
            "switch_to_cli",
            json!({ "interrupt": interrupt, "chatAsks": chat_asks }),
            Duration::from_secs(15),
        )
        .await
        .map_err(|error| DomainStateError {
            code: "sessionInputFailed",
            message: format!("Could not switch Native session to Terminal: {error}"),
        })?;
        let native_id = reply
            .get("nativeSessionId")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let model = reply
            .get("model")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|m| {
                !m.is_empty()
                    && !ghostex_gx_chat_core::menus::catalog::is_placeholder_model_value(m)
            })
            .map(str::to_string);
        let effort = reply
            .get("effort")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|e| !e.is_empty())
            .map(str::to_string);
        (native_id, true, model, effort, false)
    } else {
        // Refuse an offline flip while `acp-host` may still be starting or reconnecting inside the
        // live PTY; only allow flipping `acpMode = false` when the session is already non-ACP or
        // confirmed stopped/sleeping/draft with no live zmx provider.
        let paths = state.paths.clone();
        let server_id = state.metadata.server_id.clone();
        let pid = project_id.to_string();
        let sid = session_id.to_string();
        let precheck = tokio::task::spawn_blocking(move || {
            let db = open_gxserver_database(&paths).map_err(|error| DomainStateError {
                code: "internalError",
                message: format!("SQLite gxserver state error: {error}"),
            })?;
            let repository = DomainRepository::new(&db, server_id.as_str());
            let session = repository
                .get_session(&pid, &sid)?
                .ok_or_else(|| DomainStateError {
                    code: "notFound",
                    message: "The session no longer exists.".to_string(),
                })?;
            if !super::session_is_acp(&session) {
                let existing_native = session
                    .pointer("/runtimeSettings/agentSessionId")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                return Ok((true, existing_native, false));
            }
            let lifecycle = crate::presentation::effective_lifecycle_state(&session);
            let inactive_state = matches!(lifecycle.as_str(), "stopped" | "sleeping")
                || crate::agents::session_is_draft(&session);
            if inactive_state && zmx_session_confirmed_missing(&session) {
                let existing_native = session
                    .pointer("/runtimeSettings/agentSessionId")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                return Ok((false, existing_native, false));
            }
            if !inactive_state && native_host_is_gone(&pid, &sid, &session) {
                if !super::session_acp_family(&session)
                    .is_some_and(|family| super::family_options::supports_terminal_switch(&family))
                {
                    return Err(DomainStateError::bad_request(
                        "This agent runs only in Chat View.",
                    ));
                }
                let existing_native = session
                    .pointer("/runtimeSettings/agentSessionId")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    // A Claude that never started has no conversation id. With one, the restart
                    // builds the usual Terminal-based start (agents/resume_plan.rs), which opens
                    // an unwritten conversation fresh, with the chat's own flags.
                    .or_else(|| {
                        (super::session_acp_family(&session).as_deref() == Some("claude"))
                            .then(|| uuid::Uuid::new_v4().to_string())
                    });
                return Ok((false, existing_native, true));
            }
            Err(DomainStateError {
                code: "dependencyUnavailable",
                message: "The Native host is starting or reconnecting. Wait a moment and try switching to Terminal again.".to_string(),
            })
        })
        .await
        .map_err(|error| DomainStateError {
            code: "internalError",
            message: format!("Could not inspect Native session state: {error}"),
        })??;
        let (already_switched, existing_native, restart) = precheck;
        if already_switched {
            return Ok(json!({
                "switched": true,
                "switchedLive": false,
                "nativeSessionId": existing_native,
            }));
        }
        (existing_native, false, None, None, restart)
    };

    // Persist `acpMode = false` and carry the Native session's live model/effort over so
    // Terminal detection, the model pill, and later resumes stay on the exact same model.
    let paths = state.paths.clone();
    let server_id = state.metadata.server_id.clone();
    let pid = project_id.to_string();
    let sid = session_id.to_string();
    let native_for_db = native_session_id.clone();
    let model_for_db = switched_model.clone();
    let effort_for_db = switched_effort.clone();
    let updated_session = tokio::task::spawn_blocking(move || {
        let db = open_gxserver_database(&paths).map_err(|error| DomainStateError {
            code: "internalError",
            message: format!("SQLite gxserver state error: {error}"),
        })?;
        let repository = DomainRepository::new(&db, server_id.as_str());
        let session = repository
            .get_session(&pid, &sid)?
            .ok_or_else(|| DomainStateError {
                code: "notFound",
                message: "The session no longer exists.".to_string(),
            })?;
        let mut runtime_settings = session
            .get("runtimeSettings")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        runtime_settings.insert(super::SESSION_NON_CLI_ACTIVE_KEY.to_string(), json!(false));
        runtime_settings.insert(super::SESSION_ACP_ACTIVE_KEY.to_string(), json!(false));
        let family = runtime_settings
            .get(super::SESSION_ACP_FAMILY_KEY)
            .and_then(Value::as_str)
            .map(str::to_string);
        if let Some(native_id) = native_for_db.as_deref() {
            runtime_settings.insert("agentSessionId".to_string(), json!(native_id));
            if family.as_deref() == Some("opencode") {
                // Terminal-based OpenCode reads through its shared service mirror, not the
                // stopped Native host's `acp-opencode-mirror` file.
                runtime_settings.remove("agentSessionPath");
            } else if let Some(family) = family.as_deref() {
                if let Some(transcript) =
                    super::spec::transcript_path_for_session(family, native_id)
                {
                    runtime_settings.insert(
                        "agentSessionPath".to_string(),
                        json!(transcript.to_string_lossy().to_string()),
                    );
                }
            }
        }
        if let (Some(fam), Some(model)) = (family.as_deref(), model_for_db.as_deref()) {
            let effort = effort_for_db.as_deref().map(str::to_string);
            let label = crate::agent_model_catalog::resolve_acp_model(fam, Some(model), None, None)
                .map(|(_, l, _)| l);
            let pin = crate::agent_model_pins::ModelPin {
                model: model.to_string(),
                effort: effort.clone(),
                model_label: label,
                effort_label: effort
                    .as_deref()
                    .map(crate::agent_model_catalog::effort_display_label),
            };
            crate::agent_model_pins::record_session_choice(&pid, &sid, fam, pin);
            let mut pin_json = Map::new();
            pin_json.insert("origin".to_string(), json!("session"));
            pin_json.insert("model".to_string(), json!(model));
            if let Some(eff) = effort.as_deref() {
                pin_json.insert("effort".to_string(), json!(eff));
            }
            runtime_settings.insert(
                crate::agent_model_pins::SESSION_PIN_KEY.to_string(),
                Value::Object(pin_json),
            );
            // OpenCode's terminal app takes no model option (its conversation keeps the model).
            if fam != "hermes" && fam != "opencode" {
                if let Some(existing_cmd) = runtime_settings
                    .get("agentCommand")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                {
                    if let Ok(updated_cmd) = crate::agents::with_agent_model_options(
                        &existing_cmd,
                        fam,
                        Some(model),
                        effort.as_deref(),
                    ) {
                        runtime_settings.insert("agentCommand".to_string(), json!(updated_cmd));
                    }
                }
            }
        }
        let mut update = Map::new();
        update.insert("projectId".to_string(), json!(pid));
        update.insert("sessionId".to_string(), json!(sid));
        update.insert(
            "runtimeSettings".to_string(),
            Value::Object(runtime_settings),
        );
        repository.update_session(&update)
    })
    .await
    .map_err(|error| DomainStateError {
        code: "internalError",
        message: format!("Could not persist Native-to-Terminal transition: {error}"),
    })??;

    // Broadcast updated session and queue state so desktop/web/phone drop the ACP flag right away.
    state.event_hub.broadcast(json!({
        "type": "sessionUpdated",
        "projectId": project_id,
        "session": updated_session,
    }));
    crate::session_chat_queue_runtime::broadcast_session_chat_queue_state(
        state, project_id, session_id,
    );

    if restart {
        restart_in_terminal(state, project_id, session_id).await?;
    }

    if let Some(family) = updated_session
        .pointer("/runtimeSettings/acpFamily")
        .and_then(Value::as_str)
        .and_then(super::canonical_native_family)
        .or_else(|| {
            super::resolve_native_family_for_session(&updated_session)
                .as_deref()
                .and_then(super::canonical_native_family)
        })
    {
        crate::telemetry::session_mode_switched(
            family,
            "native_to_terminal",
            telemetry_source,
            telemetry_client,
            telemetry_chat_state,
        );
    }

    log(
        LogLevel::Info,
        "acp.switchedToCli",
        json!({
            "projectId": project_id,
            "sessionId": session_id,
            "nativeSessionId": native_session_id,
            "switchedLive": switched_live,
        }),
    );

    Ok(json!({
        "switched": true,
        "switchedLive": switched_live,
        "nativeSessionId": native_session_id,
    }))
}

/// Whether this Native session has no `acp-host` running and none on its way.
fn native_host_is_gone(project_id: &str, session_id: &str, session: &Value) -> bool {
    let Ok(zmx_name) = crate::zmx::provider_zmx_session_name(session) else {
        return false;
    };
    super::startup_error::host_is_gone(
        super::host_process_running(&zmx_name),
        super::startup_error::get(project_id, session_id).is_some(),
        super::startup_error::launched_ago(project_id, session_id),
    )
}

/// Starts a session just marked Terminal-based again, now that no Native host is there to hand its
/// terminal over; marks it Native again when that fails.
///
/// CDXC:AgentProviders 2026-12-22 WHY:
/// A Native chat whose agent never started or quit has no host to ask, so its switch was refused with "The Native host is starting or reconnecting" however long the user waited, also from the failed start's own Terminal view button. Nothing is running there to interrupt, so the terminal starts again with the agent's own CLI.
async fn restart_in_terminal(
    state: &AppState,
    project_id: &str,
    session_id: &str,
) -> Result<(), DomainStateError> {
    let Err(failure) =
        crate::session_chat_queue_runtime::cycle_session_explained(state, project_id, session_id)
            .await
    else {
        return Ok(());
    };
    let paths = state.paths.clone();
    let server_id = state.metadata.server_id.clone();
    let (pid, sid) = (project_id.to_string(), session_id.to_string());
    let restored = tokio::task::spawn_blocking(move || {
        let db = open_gxserver_database(&paths).ok()?;
        let repository = DomainRepository::new(&db, server_id.as_str());
        let session = repository.get_session(&pid, &sid).ok().flatten()?;
        let mut runtime_settings = session.get("runtimeSettings")?.as_object()?.clone();
        runtime_settings.insert(super::SESSION_NON_CLI_ACTIVE_KEY.to_string(), json!(true));
        runtime_settings.insert(super::SESSION_ACP_ACTIVE_KEY.to_string(), json!(true));
        let mut update = Map::new();
        update.insert("projectId".to_string(), json!(pid));
        update.insert("sessionId".to_string(), json!(sid));
        update.insert(
            "runtimeSettings".to_string(),
            Value::Object(runtime_settings),
        );
        repository.update_session(&update).ok()
    })
    .await
    .ok()
    .flatten();
    log(
        LogLevel::Warn,
        "acp.switchToCliRestartFailed",
        json!({
            "projectId": project_id,
            "sessionId": session_id,
            "markedNativeAgain": restored.is_some(),
            "failure": failure.to_string(),
        }),
    );
    super::pending_switch::broadcast_state(state, project_id, session_id).await;
    Err(DomainStateError {
        code: "sessionInputFailed",
        message: format!("Could not switch to Terminal-based: {failure}"),
    })
}

/// What a Native chat is doing as it is switched to Terminal, for `session_mode.switched`'s
/// `chat_state` (`telemetry::taxonomy::SESSION_MODE_CHAT_STATES`), read before the switch changes
/// anything. `None` when it is not a Native chat or it is asleep, stopped or a draft.
fn native_chat_state_for_telemetry(
    project_id: &str,
    session_id: &str,
    session: &Value,
) -> Option<&'static str> {
    if !super::session_is_acp(session) || crate::agents::session_is_draft(session) {
        return None;
    }
    if super::startup_error::get(project_id, session_id).is_some() {
        return Some("start_failed");
    }
    if crate::presentation::effective_lifecycle_state(session) != "running" {
        return None;
    }
    let host_open = crate::pi_chat_channel::live(project_id, session_id)
        .is_some_and(|channel| channel.agent.starts_with("acp:"));
    if !host_open {
        return Some("starting");
    }
    let now = chrono::Utc::now().to_rfc3339();
    match crate::session_lifecycle::session_activity(session, &now).as_str() {
        "working" => Some("working"),
        _ => Some("ready"),
    }
}

/// Origin of a Terminal -> Native switch attempt so `execute_switch_to_acp` enforces the exact
/// eligibility rules under the per-session lock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SwitchOrigin {
    /// User explicitly clicked "Switch to Native" on this one session.
    Single,
    /// Queued switch firing once a busy session becomes safe (`pending_switch.rs`).
    Queued,
    /// First-launch bulk switch (`switch_eligible_sessions_to_acp`): live running non-draft
    /// sessions without an explicit Terminal override or coordinator-thread role.
    Bulk,
    /// Agents in the terminal are hidden and the chat is idle (`leave_terminal.rs`): running or
    /// sleeping, explicit Terminal choices, coordinators and threads included.
    LeavingTerminal,
}

/// Result of checking whether a running Terminal session can safely sleep and wake in Native mode
/// right now without cutting a turn, tool call, approval wait, queued prompt, or background work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SwitchSafety {
    Safe,
    Busy(SwitchWait, &'static str),
    CannotResume(&'static str),
}

/// What a queued Terminal -> Native switch waits on, published to clients as
/// `switchToNativeWait` (`session_chat_queue.rs`) so the pill strip chip's tooltip names it
/// (packages/gx-chat-core/src/extras/native_switch.rs words it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SwitchWait {
    /// The agent is replying (working, hooks, compacting, a transcript gate).
    Reply,
    /// Queued chat messages or live background shells, monitors or jobs.
    Background,
    /// An approval, question or connector card waits on the user mid-turn.
    Answer,
}

impl SwitchWait {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Reply => "reply",
            Self::Background => "background",
            Self::Answer => "answer",
        }
    }
}

/// Whether `session` is an AgentBox, detected external, Claude Cloud, or Teleport session that
/// cannot run inside Ghostex's local `acp-host` wrapper (`resume_plan.rs` bypasses `acp-host` for
/// these, so flipping `nonCliMode` would leave them unusable).
fn session_ineligible_reason(session: &Value) -> Option<&'static str> {
    elsewhere_reason(session).or_else(|| {
        (session
            .pointer("/runtimeSettings/externalSession")
            .and_then(Value::as_bool)
            == Some(true))
        .then_some("Native mode is not available for externally attached chats.")
    })
}

/// Whether `session`'s agent runs in a box or in Claude's cloud, not in its terminal here.
pub(crate) fn runs_elsewhere(session: &Value) -> bool {
    elsewhere_reason(session).is_some()
}

fn elsewhere_reason(session: &Value) -> Option<&'static str> {
    if crate::agentbox::is_agentbox_session(session) {
        return Some("Native mode is not available for chats running in a box.");
    }
    if session
        .pointer("/runtimeSettings/claudeCloud")
        .is_some_and(Value::is_object)
        || session
            .pointer(&format!(
                "/runtimeSettings/{}",
                crate::claude_cloud::TELEPORT_RUNTIME_KEY
            ))
            .and_then(Value::as_str)
            .is_some_and(crate::claude_cloud::is_cloud_session_id)
    {
        return Some("Native mode is not available for cloud or teleported chats.");
    }
    None
}

/// Whether a session is structurally eligible to switch from Terminal to Native mode (advertised
/// via `nativeModeSwitchCapable` in `readSessionChat`).
pub(crate) fn session_is_switch_eligible(session: &Value) -> bool {
    session_ineligible_reason(session).is_none()
}

/// Resolve the Native-capable agent family for `session`, rejecting unsupported agents as well as
/// AgentBox, detected external, cloud, and teleported sessions.
pub(crate) fn session_native_switch_family(session: &Value) -> Result<String, DomainStateError> {
    if let Some(reason) = session_ineligible_reason(session) {
        return Err(DomainStateError::bad_request(reason));
    }
    let family =
        super::resolve_native_family_for_session(session).ok_or_else(|| DomainStateError {
            code: "invalidParams",
            message: "This agent does not support Native mode.".to_string(),
        })?;
    if !super::supports_acp(&family) {
        return Err(DomainStateError {
            code: "invalidParams",
            message: format!("Native mode is not supported for {family}."),
        });
    }
    Ok(family)
}

/// The Native approval level matching the permission mode a live Terminal session runs in right
/// now, for a Terminal -> Native switch to start the Native host in it. `None` (Manual, Plan, Ask
/// for approval, or nothing detected) leaves the session at its usual starting level.
///
/// CDXC:AgentProviders 2026-11-25 WHY:
/// GitHub #746: a Terminal-based Claude chat keeps the mode picked with Shift+Tab or the chat box
/// (Auto, Accept edits, Bypass) for as long as its terminal runs, so users without Accept all were
/// rarely asked. The 12.0 "Turn on Native mode" bulk switch carried the running model and effort
/// over but not that mode, so every switched chat restarted in Manual and asked before each edit
/// and command. The mode is read from the same transcript and launch evidence as the model
/// (Claude's `permissionMode`, Codex's `/permissions` profile) and only fills a session that has
/// no remembered level, on a switch the user's own device asked for.
pub(super) fn terminal_approval_level(
    family: &str,
    selection: &crate::session_chat_options::SessionChatDetectedSelection,
) -> Option<super::AcpApprovalLevel> {
    let value = |choice: Option<&crate::session_chat_options::SessionChatDetectedChoice>| {
        choice.map(|c| c.value.trim().to_string())
    };
    match family {
        "claude" => match value(selection.mode.as_ref())?.as_str() {
            "accept-edits" => Some(super::AcpApprovalLevel::AutoEdits),
            "auto" => Some(super::AcpApprovalLevel::Auto),
            "bypass" => Some(super::AcpApprovalLevel::FullAccess),
            _ => None,
        },
        "codex" => match value(selection.permissions.as_ref())?.as_str() {
            "approve-for-me" => Some(super::AcpApprovalLevel::Auto),
            "full-access" => Some(super::AcpApprovalLevel::FullAccess),
            _ => None,
        },
        "grok" => match value(selection.mode.as_ref())?.as_str() {
            "auto-review" => Some(super::AcpApprovalLevel::Auto),
            "always-approve" => Some(super::AcpApprovalLevel::FullAccess),
            _ => None,
        },
        _ => None,
    }
}

/// True when the user explicitly placed this session in Terminal mode (`switch_to_cli` writes
/// `nonCliMode: false, acpMode: false`). Bulk switch always respects this choice.
pub(crate) fn session_explicitly_terminal(session: &Value) -> bool {
    session
        .pointer(&format!(
            "/runtimeSettings/{}",
            super::SESSION_NON_CLI_ACTIVE_KEY
        ))
        .and_then(Value::as_bool)
        == Some(false)
        || session
            .pointer(&format!(
                "/runtimeSettings/{}",
                super::SESSION_ACP_ACTIVE_KEY
            ))
            .and_then(Value::as_bool)
            == Some(false)
}

/// Check whether a running Terminal session is safe to sleep and wake in Native mode right now.
///
/// Busy = working OR attention mid-turn (connector card, approval, question, or any non-turnComplete
/// attention) OR `agent_is_busy` (hooks, compacting, pending question, transcript gate) OR pending
/// chat queue rows OR live in-process background shells/monitors (`background_work_a_restart_would_end`).
/// A coordinator's active threads run in their own sessions and their reports queue, so they never
/// block switching a coordinator between turns. Also requires `can_start_on_its_conversation` so
/// cycling never discards an unwritten or uncaptured history.
#[crate::one_copy]
pub(crate) async fn check_session_safe_to_switch_now(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    session: &Value,
) -> SwitchSafety {
    if crate::presentation::effective_lifecycle_state(session) != "running" {
        return SwitchSafety::Safe;
    }
    let now = crate::presentation::now_iso();
    let activity = crate::presentation::presentation_activity(session, &now);
    if activity == "working" {
        return SwitchSafety::Busy(SwitchWait::Reply, "the agent is currently replying");
    }
    if activity == "attention" {
        let waiting_connector = crate::connectors::waiting_connector_card(session).is_some();
        let turn_complete = crate::session_status::is_turn_complete_attention(
            session.pointer("/runtimeSettings/agentActivity"),
        );
        if waiting_connector || !turn_complete {
            return SwitchSafety::Busy(
                SwitchWait::Answer,
                "the agent is waiting for your approval or answer",
            );
        }
    }
    if crate::session_chat_queue_runtime::agent_is_busy(session).await {
        return SwitchSafety::Busy(SwitchWait::Reply, "the agent is currently replying");
    }
    let state_for_db = state.clone();
    let pid = project_id.to_string();
    let sid = session_id.to_string();
    let (has_pending_queue, send_target) = tokio::task::spawn_blocking(move || {
        let has_pending = open_gxserver_database(&state_for_db.paths).is_ok_and(|db| {
            crate::session_chat_queue::session_has_pending_session_chat_queue(&db, &pid, &sid)
        });
        let target = if has_pending {
            None
        } else {
            let mut params = Map::new();
            params.insert("projectId".to_string(), json!(pid));
            params.insert("sessionId".to_string(), json!(sid));
            crate::session_chat_send::resolve_session_chat_send_target(
                &state_for_db,
                &params,
                "switchSessionCliToAcp",
            )
            .ok()
        };
        (has_pending, target)
    })
    .await
    .unwrap_or((true, None));
    if has_pending_queue {
        return SwitchSafety::Busy(
            SwitchWait::Background,
            "queued messages are waiting to send",
        );
    }
    if let Some(target) = send_target {
        if let Some(reason) =
            crate::session_chat_queue_runtime::background_work_a_restart_would_end(state, &target)
                .await
        {
            return SwitchSafety::Busy(SwitchWait::Background, reason);
        }
    }
    if !crate::session_chat_queue_runtime::can_start_on_its_conversation(state, session).await {
        return SwitchSafety::CannotResume(
            "Send a message first so this chat has history to continue in Native mode.",
        );
    }
    SwitchSafety::Safe
}

/// Switch a Terminal session whose agent supports Native mode into Native (`acp-host`).
///
/// CDXC:AgentProviders 2026-11-24 DECISION:
/// User (Q4771): never cycle a running session mid-reply. When the session is busy (working,
/// attention mid-turn, pending queue, or live background work), queue the switch and run it
/// automatically once safe, reporting `{ queued: true }` so clients show a cancelable pending
/// state in the pill strip.
pub(crate) async fn switch_to_acp(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    caller_is_user_device: bool,
    telemetry_source: &'static str,
    telemetry_client: &'static str,
) -> Result<Value, DomainStateError> {
    let paths = state.paths.clone();
    let server_id = state.metadata.server_id.clone();
    let pid = project_id.to_string();
    let sid = session_id.to_string();
    let (session, family, already_acp, hub_refusal) = tokio::task::spawn_blocking(move || {
        let db = open_gxserver_database(&paths).map_err(|error| DomainStateError {
            code: "internalError",
            message: format!("SQLite gxserver state error: {error}"),
        })?;
        let repository = DomainRepository::new(&db, server_id.as_str());
        let session = repository
            .get_session(&pid, &sid)?
            .ok_or_else(|| DomainStateError {
                code: "notFound",
                message: "The session no longer exists.".to_string(),
            })?;
        let family = session_native_switch_family(&session)?;
        let already_acp = super::session_is_acp(&session);
        let hub_refusal = (!already_acp)
            .then(|| crate::accounts::test_server_home::session_start_refusal(&paths, &session))
            .flatten();
        Ok::<_, DomainStateError>((session, family, already_acp, hub_refusal))
    })
    .await
    .map_err(|error| DomainStateError {
        code: "internalError",
        message: format!("Could not inspect session for Native mode: {error}"),
    })??;

    if already_acp {
        super::pending_switch::cancel(project_id, session_id);
        return Ok(json!({
            "switched": true,
            "queued": false,
            "restarted": false,
            "family": family,
        }));
    }
    // The switch sleeps the Terminal agent and wakes it in Native, and that wake is refused On a
    // hub that holds a Google login (agents/resume_plan.rs), which would leave a working chat
    // stopped on the refusal. So it is refused here, as `switch_to_cli` refuses the other way.
    if let Some(reason) = hub_refusal {
        return Err(DomainStateError::bad_request(reason));
    }

    if super::pending_switch::is_in_flight(project_id, session_id) {
        return Ok(json!({
            "switched": false,
            "queued": true,
            "inFlight": true,
            "restarted": false,
            "family": family,
            "wait": super::pending_switch::wait(project_id, session_id).map(SwitchWait::as_str),
        }));
    }

    match check_session_safe_to_switch_now(state, project_id, session_id, &session).await {
        SwitchSafety::Busy(wait, reason) => {
            super::pending_switch::queue(
                project_id,
                session_id,
                wait,
                caller_is_user_device,
                telemetry_source,
                telemetry_client,
            );
            super::pending_switch::broadcast_state(state, project_id, session_id).await;
            log(
                LogLevel::Info,
                "acp.switchToAcpQueued",
                json!({
                    "projectId": project_id,
                    "sessionId": session_id,
                    "family": family,
                    "reason": reason,
                }),
            );
            return Ok(json!({
                "switched": false,
                "queued": true,
                "restarted": false,
                "family": family,
                "reason": reason,
                "wait": wait.as_str(),
            }));
        }
        SwitchSafety::CannotResume(reason) => {
            return Err(DomainStateError::bad_request(reason));
        }
        SwitchSafety::Safe => {}
    }

    super::pending_switch::cancel(project_id, session_id);
    match execute_switch_to_acp(
        state,
        project_id,
        session_id,
        caller_is_user_device,
        SwitchOrigin::Single,
        telemetry_source,
        telemetry_client,
    )
    .await
    {
        Ok(result) => Ok(result),
        Err(error) if error.code == "sessionBusy" => {
            // Session became busy while waiting for the per-session lock: queue safely instead of failing.
            super::pending_switch::queue(
                project_id,
                session_id,
                SwitchWait::Reply,
                caller_is_user_device,
                telemetry_source,
                telemetry_client,
            );
            super::pending_switch::broadcast_state(state, project_id, session_id).await;
            Ok(json!({
                "switched": false,
                "queued": true,
                "restarted": false,
                "family": family,
                "reason": error.message,
                "wait": SwitchWait::Reply.as_str(),
            }))
        }
        Err(error) => Err(error),
    }
}

/// Bulk-switch every safe, live Terminal session (Antigravity, Claude Code, Codex) across projects
/// on this computer to Native mode (`Q4773`/`Q4774`).
///
/// Only switches live running non-draft sessions without an explicit Terminal override
/// (`nonCliMode: false`) and not running as a coordinator worker thread. Re-checks busy/background
/// work/resumability under each session's lock right before sleeping, runs bounded in parallel,
/// and never blocks past the RPC soft wait window.
pub(crate) async fn switch_eligible_sessions_to_acp(
    state: &AppState,
    caller_is_user_device: bool,
    telemetry_source: &'static str,
    telemetry_client: &'static str,
) -> Result<Value, DomainStateError> {
    const MAX_CONCURRENT_SWITCHES: usize = 6;
    const SOFT_WAIT: Duration = Duration::from_secs(25);

    let paths = state.paths.clone();
    let server_id = state.metadata.server_id.clone();
    let scan = tokio::task::spawn_blocking(move || {
        let db = open_gxserver_database(&paths).map_err(|error| DomainStateError {
            code: "internalError",
            message: format!("SQLite gxserver state error: {error}"),
        })?;
        let repository = DomainRepository::new(&db, server_id.as_str());
        let sessions = repository.list_sessions_excluding_stopped(None)?;
        let mut candidates: Vec<(String, String)> = Vec::new();
        let mut skipped_threads: usize = 0;
        let mut skipped_explicit_terminal: usize = 0;
        let mut skipped_sleeping: usize = 0;
        let mut skipped_unsupported: usize = 0;

        for session in sessions {
            let Some(project_id) = session.get("projectId").and_then(Value::as_str) else {
                continue;
            };
            let Some(session_id) = session.get("sessionId").and_then(Value::as_str) else {
                continue;
            };
            if super::session_is_acp(&session) {
                continue;
            }
            if session_native_switch_family(&session).is_err() {
                skipped_unsupported += 1;
                continue;
            }
            if session_explicitly_terminal(&session) {
                skipped_explicit_terminal += 1;
                continue;
            }
            let running = crate::presentation::effective_lifecycle_state(&session) == "running";
            let is_draft = crate::agents::session_is_draft(&session);
            if !running || is_draft {
                skipped_sleeping += 1;
                continue;
            }
            if crate::coordinators::read_thread(&db, project_id, session_id)
                .ok()
                .flatten()
                .is_some()
            {
                skipped_threads += 1;
                continue;
            }
            candidates.push((project_id.to_string(), session_id.to_string()));
        }

        Ok::<_, DomainStateError>((
            candidates,
            skipped_threads,
            skipped_explicit_terminal,
            skipped_sleeping,
            skipped_unsupported,
        ))
    })
    .await
    .map_err(|error| DomainStateError {
        code: "internalError",
        message: format!("Could not scan sessions for Native mode: {error}"),
    })??;

    let (
        candidates,
        skipped_threads_initial,
        skipped_explicit_terminal_initial,
        skipped_sleeping_initial,
        skipped_unsupported_initial,
    ) = scan;
    let total_eligible = candidates.len();

    let (done_tx, done_rx) = tokio::sync::oneshot::channel::<Value>();
    let state_bg = state.clone();
    tokio::spawn(async move {
        let semaphore = Arc::new(tokio::sync::Semaphore::new(MAX_CONCURRENT_SWITCHES));
        let mut join_set = tokio::task::JoinSet::new();
        for (project_id, session_id) in candidates {
            let sem = semaphore.clone();
            let state_task = state_bg.clone();
            join_set.spawn(async move {
                let Ok(_permit) = sem.acquire_owned().await else {
                    return ("failed", project_id, session_id, None::<String>);
                };
                if super::pending_switch::is_in_flight(&project_id, &session_id) {
                    return ("busy", project_id, session_id, None);
                }
                super::pending_switch::cancel(&project_id, &session_id);
                match execute_switch_to_acp(
                    &state_task,
                    &project_id,
                    &session_id,
                    caller_is_user_device,
                    SwitchOrigin::Bulk,
                    telemetry_source,
                    telemetry_client,
                )
                .await
                {
                    Ok(_) => ("switched", project_id, session_id, None),
                    Err(error) => {
                        let bucket = match error.code {
                            "sessionBusy" => "busy",
                            "coordinatorThread" => "thread",
                            "explicitTerminal" => "explicitTerminal",
                            "sessionNotRunning" => "sleeping",
                            "cannotResume" => "cannotResume",
                            "invalidParams" | "badRequest" => "unsupported",
                            _ => "failed",
                        };
                        (bucket, project_id, session_id, Some(error.message))
                    }
                }
            });
        }

        let mut switched: usize = 0;
        let mut skipped_busy: usize = 0;
        let mut skipped_threads: usize = skipped_threads_initial;
        let mut skipped_explicit_terminal: usize = skipped_explicit_terminal_initial;
        let mut skipped_sleeping: usize = skipped_sleeping_initial;
        let mut skipped_unsupported: usize = skipped_unsupported_initial;
        let mut skipped_cannot_resume: usize = 0;
        let mut failed: usize = 0;

        while let Some(joined) = join_set.join_next().await {
            match joined {
                Ok(("switched", _, _, _)) => switched += 1,
                Ok(("busy", _, _, _)) => skipped_busy += 1,
                Ok(("thread", _, _, _)) => skipped_threads += 1,
                Ok(("explicitTerminal", _, _, _)) => skipped_explicit_terminal += 1,
                Ok(("sleeping", _, _, _)) => skipped_sleeping += 1,
                Ok(("unsupported", _, _, _)) => skipped_unsupported += 1,
                Ok(("cannotResume", pid, sid, msg)) => {
                    skipped_cannot_resume += 1;
                    log(
                        LogLevel::Info,
                        "acp.bulkSwitchToAcpSkippedCannotResume",
                        json!({
                            "projectId": pid,
                            "sessionId": sid,
                            "message": msg,
                        }),
                    );
                }
                Ok((_, pid, sid, msg)) => {
                    failed += 1;
                    log(
                        LogLevel::Warn,
                        "acp.bulkSwitchToAcpFailed",
                        json!({
                            "projectId": pid,
                            "sessionId": sid,
                            "message": msg,
                        }),
                    );
                }
                Err(_) => failed += 1,
            }
        }

        let deferred = skipped_busy + skipped_threads + skipped_cannot_resume + failed;
        let summary = json!({
            "completed": true,
            "inProgress": false,
            "totalEligible": total_eligible,
            "switched": switched,
            "skippedBusy": skipped_busy,
            "skippedWorking": skipped_busy,
            "skippedThreads": skipped_threads,
            "skippedCannotResume": skipped_cannot_resume,
            "skippedExplicitTerminal": skipped_explicit_terminal,
            "skippedSleeping": skipped_sleeping,
            "skippedUnsupported": skipped_unsupported,
            "failed": failed,
            "deferred": deferred,
        });
        log(
            LogLevel::Info,
            "acp.switchEligibleSessionsToAcp",
            summary.clone(),
        );
        let _ = done_tx.send(summary);
    });

    match tokio::time::timeout(SOFT_WAIT, done_rx).await {
        Ok(Ok(summary)) => Ok(summary),
        _ => Ok(json!({
            "completed": false,
            "inProgress": true,
            "totalEligible": total_eligible,
            "switched": 0,
            "skippedBusy": 0,
            "skippedWorking": 0,
            "skippedThreads": skipped_threads_initial,
            "skippedCannotResume": 0,
            "skippedExplicitTerminal": skipped_explicit_terminal_initial,
            "skippedSleeping": skipped_sleeping_initial,
            "skippedUnsupported": skipped_unsupported_initial,
            "failed": 0,
            "deferred": skipped_threads_initial,
        })),
    }
}

/// Cancel a queued Terminal-to-Native switch before the turn finishes (`Q4771`).
pub(crate) async fn cancel_switch_to_acp(
    state: &AppState,
    project_id: &str,
    session_id: &str,
) -> Result<Value, DomainStateError> {
    let cancelled = super::pending_switch::cancel(project_id, session_id);
    super::pending_switch::broadcast_state(state, project_id, session_id).await;
    log(
        LogLevel::Info,
        "acp.switchToAcpCancelled",
        json!({
            "projectId": project_id,
            "sessionId": session_id,
            "cancelled": cancelled,
        }),
    );
    Ok(json!({
        "cancelled": cancelled,
        "queued": false,
    }))
}

#[derive(Clone, Debug)]
struct PriorSwitchFields {
    non_cli: Option<Value>,
    acp_mode: Option<Value>,
    acp_family: Option<Value>,
    approval_level: Option<Value>,
    approval_level_kept: Option<Value>,
    model_pin: Option<Value>,
}

/// Execute the Terminal-to-Native switch under the per-session switch lock: re-checks eligibility,
/// busy state, background work, and conversation resumability right before persisting `nonCliMode`
/// and cycling the provider. Rolls back exact prior fields, attempts a best-effort Terminal
/// re-wake if `/api/wakeSession` failed after `/api/sleepSession`, and always broadcasts
/// `sessionUpdated` so no client is left with stale state.
#[crate::one_copy]
pub(crate) async fn execute_switch_to_acp(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    caller_is_user_device: bool,
    origin: SwitchOrigin,
    telemetry_source: &'static str,
    telemetry_client: &'static str,
) -> Result<Value, DomainStateError> {
    let lock = session_switch_lock(project_id, session_id);
    // Bulk and queued switches must never stall behind a long-running Terminal send (e.g.
    // WaitOutBusyAgent or account switch): fail fast with `sessionBusy` so bulk moves on to
    // unrelated idle sessions and queued switches re-queue cleanly.
    let _switch_guard = match origin {
        SwitchOrigin::Bulk | SwitchOrigin::Queued | SwitchOrigin::LeavingTerminal => {
            lock.try_lock_owned().map_err(|_| DomainStateError {
                code: "sessionBusy",
                message: "Cannot switch right now: a message or switch is in progress.".to_string(),
            })?
        }
        SwitchOrigin::Single => lock.lock_owned().await,
    };
    let _active_switch = ActiveSwitchGuard::enter(state, project_id, session_id).await;

    // 1. Read fresh session state under the lock and validate structural eligibility.
    let paths = state.paths.clone();
    let server_id = state.metadata.server_id.clone();
    let pid = project_id.to_string();
    let sid = session_id.to_string();
    let (session, family, already_acp, is_thread, hub_refusal) =
        tokio::task::spawn_blocking(move || {
            let db = open_gxserver_database(&paths).map_err(|error| DomainStateError {
                code: "internalError",
                message: format!("SQLite gxserver state error: {error}"),
            })?;
            let repository = DomainRepository::new(&db, server_id.as_str());
            let session = repository
                .get_session(&pid, &sid)?
                .ok_or_else(|| DomainStateError {
                    code: "notFound",
                    message: "The session no longer exists.".to_string(),
                })?;
            let family = session_native_switch_family(&session)?;
            let already_acp = super::session_is_acp(&session);
            let is_thread = crate::coordinators::read_thread(&db, &pid, &sid)
                .ok()
                .flatten()
                .is_some();
            let hub_refusal = (!already_acp)
                .then(|| crate::accounts::test_server_home::session_start_refusal(&paths, &session))
                .flatten();
            Ok::<_, DomainStateError>((session, family, already_acp, is_thread, hub_refusal))
        })
        .await
        .map_err(|error| DomainStateError {
            code: "internalError",
            message: format!("Could not read session for Native mode: {error}"),
        })??;

    if already_acp {
        return Ok(json!({
            "switched": true,
            "queued": false,
            "restarted": false,
            "family": family,
        }));
    }
    // A queued or bulk switch reaches here without `switch_to_acp`'s own hub check.
    if let Some(reason) = hub_refusal {
        return Err(DomainStateError::bad_request(reason));
    }

    let lifecycle = crate::presentation::effective_lifecycle_state(&session);
    let was_running = lifecycle == "running";
    let is_draft = crate::agents::session_is_draft(&session);

    match origin {
        SwitchOrigin::Bulk => {
            if !was_running || is_draft {
                return Err(DomainStateError {
                    code: "sessionNotRunning",
                    message: "Only live running chats are switched in bulk.".to_string(),
                });
            }
            if session_explicitly_terminal(&session) {
                return Err(DomainStateError {
                    code: "explicitTerminal",
                    message: "Session was explicitly set to Terminal mode.".to_string(),
                });
            }
            if is_thread {
                return Err(DomainStateError {
                    code: "coordinatorThread",
                    message: "Coordinator worker threads switch when reloaded or created."
                        .to_string(),
                });
            }
        }
        SwitchOrigin::Queued => {
            if !was_running || is_draft {
                return Err(DomainStateError {
                    code: "sessionNotRunning",
                    message: "Session is no longer running.".to_string(),
                });
            }
        }
        SwitchOrigin::LeavingTerminal => {
            if is_draft || !(was_running || lifecycle == "sleeping") {
                return Err(DomainStateError {
                    code: "sessionNotRunning",
                    message: "The chat is neither running nor asleep.".to_string(),
                });
            }
        }
        SwitchOrigin::Single => {}
    }

    // 2. Final safety re-check right before writing `nonCliMode` and sleeping the provider.
    if was_running {
        match check_session_safe_to_switch_now(state, project_id, session_id, &session).await {
            SwitchSafety::Safe => {}
            SwitchSafety::Busy(_, reason) => {
                return Err(DomainStateError {
                    code: "sessionBusy",
                    message: format!("Cannot switch right now: {reason}."),
                });
            }
            SwitchSafety::CannotResume(reason) => {
                return Err(DomainStateError {
                    code: "cannotResume",
                    message: reason.to_string(),
                });
            }
        }
    }

    let leaving_terminal = origin == SwitchOrigin::LeavingTerminal;
    let moved_line = if leaving_terminal {
        super::leave_terminal::prepare(state, &session, was_running).await?
    } else {
        None
    };

    // 2b. Snapshot the live Terminal session's model and effort right before sleeping it so a
    //     Terminal -> Native switch carries the exact running model, effort, and Claude 1M context
    //     over to the Native host (including changes made via `/model` inside the terminal).
    //     The terminal's current permission mode rides along too (`terminal_approval_level`).
    let (detected_terminal_choice, detected_terminal_level): (
        Option<(String, Option<String>, Option<u64>)>,
        Option<super::AcpApprovalLevel>,
    ) = if was_running {
        let detector = crate::session_chat_options::SessionChatOptionDetector::new(state);
        let pid_det = project_id.to_string();
        let sid_det = session_id.to_string();
        let fam_det = family.clone();
        tokio::task::spawn_blocking(move || {
            let detected = detector.detect_blocking(&pid_det, &sid_det, Some(&fam_det), true);
            let Some(selection) = detected.options.as_ref().map(|opts| &opts.selection) else {
                return (None, None);
            };
            let level = if leaving_terminal {
                super::leave_terminal::terminal_level(&fam_det, selection)
            } else {
                terminal_approval_level(&fam_det, selection)
            };
            let model = selection
                .model
                .as_ref()
                .map(|m| m.value.trim().to_string())
                .filter(|m| {
                    !m.is_empty()
                        && !ghostex_gx_chat_core::menus::catalog::is_placeholder_model_value(m)
                });
            let effort = selection
                .effort
                .as_ref()
                .map(|e| e.value.trim().to_string())
                .filter(|e| !e.is_empty());
            let window_size = selection.context_usage.as_ref().and_then(|u| u.window_size);
            (model.map(|m| (m, effort, window_size)), level)
        })
        .await
        .unwrap_or((None, None))
    } else {
        (None, None)
    };

    // 3. Persist Native runtimeSettings while capturing exact prior values for clean rollback.
    let paths = state.paths.clone();
    let server_id = state.metadata.server_id.clone();
    let pid = project_id.to_string();
    let sid = session_id.to_string();
    let family_for_db = family.clone();
    let prior = tokio::task::spawn_blocking(move || {
        let db = open_gxserver_database(&paths).map_err(|error| DomainStateError {
            code: "internalError",
            message: format!("SQLite gxserver state error: {error}"),
        })?;
        let repository = DomainRepository::new(&db, server_id.as_str());
        let session = repository
            .get_session(&pid, &sid)?
            .ok_or_else(|| DomainStateError {
                code: "notFound",
                message: "The session no longer exists.".to_string(),
            })?;
        if leaving_terminal
            && !was_running
            && crate::presentation::effective_lifecycle_state(&session) != "sleeping"
        {
            return Err(DomainStateError {
                code: "sessionBusy",
                message: "The chat woke up while it was being moved.".to_string(),
            });
        }
        let mut runtime_settings = session
            .get("runtimeSettings")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let prior = PriorSwitchFields {
            non_cli: runtime_settings
                .get(super::SESSION_NON_CLI_ACTIVE_KEY)
                .cloned(),
            acp_mode: runtime_settings.get(super::SESSION_ACP_ACTIVE_KEY).cloned(),
            acp_family: runtime_settings.get(super::SESSION_ACP_FAMILY_KEY).cloned(),
            approval_level: runtime_settings
                .get(super::SESSION_ACP_APPROVAL_LEVEL_KEY)
                .cloned(),
            approval_level_kept: runtime_settings
                .get(super::approval::SESSION_ACP_APPROVAL_LEVEL_KEPT_KEY)
                .cloned(),
            model_pin: runtime_settings
                .get(crate::agent_model_pins::SESSION_PIN_KEY)
                .cloned(),
        };
        if let Some((raw_model, detected_effort, window_size)) = detected_terminal_choice {
            let existing_pin_model = runtime_settings
                .get(crate::agent_model_pins::SESSION_PIN_KEY)
                .and_then(|v| v.get("model"))
                .and_then(Value::as_str);
            let existing_cmd_model = runtime_settings
                .get("agentCommand")
                .and_then(Value::as_str)
                .and_then(|cmd| {
                    super::spec::extract_safe_model_and_effort_from_command(&family_for_db, cmd).0
                });
            let existing_effort = runtime_settings
                .get(crate::agent_model_pins::SESSION_PIN_KEY)
                .and_then(|v| v.get("effort"))
                .and_then(Value::as_str)
                .map(str::to_string)
                .or_else(|| {
                    runtime_settings
                        .get("agentCommand")
                        .and_then(Value::as_str)
                        .and_then(|cmd| {
                            super::spec::extract_safe_model_and_effort_from_command(
                                &family_for_db,
                                cmd,
                            )
                            .1
                        })
                });
            let carried_model = if family_for_db == "claude" {
                let hint = existing_pin_model.or(existing_cmd_model.as_deref());
                crate::agent_model_catalog::preserve_claude_1m_context(
                    hint,
                    &raw_model,
                    window_size,
                )
            } else {
                raw_model
            };
            let carried_effort = detected_effort.or(existing_effort);
            let label = crate::agent_model_catalog::resolve_acp_model(
                &family_for_db,
                Some(&carried_model),
                None,
                None,
            )
            .map(|(_, l, _)| l);
            let pin = crate::agent_model_pins::ModelPin {
                model: carried_model.clone(),
                effort: carried_effort.clone(),
                model_label: label,
                effort_label: carried_effort
                    .as_deref()
                    .map(crate::agent_model_catalog::effort_display_label),
            };
            crate::agent_model_pins::record_session_choice(&pid, &sid, &family_for_db, pin);
            let mut pin_json = Map::new();
            pin_json.insert("origin".to_string(), json!("session"));
            pin_json.insert("model".to_string(), json!(carried_model));
            if let Some(eff) = carried_effort.as_deref() {
                pin_json.insert("effort".to_string(), json!(eff));
            }
            runtime_settings.insert(
                crate::agent_model_pins::SESSION_PIN_KEY.to_string(),
                Value::Object(pin_json),
            );
        }
        let force_ask = crate::coordinators::is_read_only_thread(Some(&runtime_settings))
            || crate::agents::is_gbot_api_chat(Some(&runtime_settings));
        let has_stored_level = runtime_settings
            .get(super::SESSION_ACP_APPROVAL_LEVEL_KEY)
            .and_then(Value::as_str)
            .and_then(super::AcpApprovalLevel::parse)
            .is_some();
        let kept_level = if !leaving_terminal {
            detected_terminal_level.filter(|_| !has_stored_level)
        } else if was_running && !force_ask {
            let project = repository.get_project(&pid)?.unwrap_or(Value::Null);
            let settings = crate::agents::read_agent_settings(&db)
                .unwrap_or_else(|_| crate::agents::normalize_agent_settings(None));
            super::leave_terminal::level_to_keep(
                &project,
                &session,
                &settings,
                &family_for_db,
                detected_terminal_level,
            )
        } else {
            None
        };
        // Both levels below are kept at later starts instead of following the level settings
        // (CDXC:NativeApprovals 2026-12-18 in `approval.rs` `saved_level_counts`).
        if force_ask || (!caller_is_user_device && !has_stored_level) {
            runtime_settings.insert(
                super::SESSION_ACP_APPROVAL_LEVEL_KEY.to_string(),
                json!(super::AcpApprovalLevel::Ask.as_str()),
            );
            runtime_settings.insert(
                super::approval::SESSION_ACP_APPROVAL_LEVEL_KEPT_KEY.to_string(),
                json!(true),
            );
        } else if let Some(level) = kept_level {
            runtime_settings.insert(
                super::SESSION_ACP_APPROVAL_LEVEL_KEY.to_string(),
                json!(level.as_str()),
            );
            runtime_settings.insert(
                super::approval::SESSION_ACP_APPROVAL_LEVEL_KEPT_KEY.to_string(),
                json!(true),
            );
        }
        runtime_settings.insert(super::SESSION_NON_CLI_ACTIVE_KEY.to_string(), json!(true));
        runtime_settings.insert(super::SESSION_ACP_ACTIVE_KEY.to_string(), json!(true));
        runtime_settings.insert(
            super::SESSION_ACP_FAMILY_KEY.to_string(),
            json!(family_for_db),
        );
        let mut update = Map::new();
        update.insert("projectId".to_string(), json!(pid));
        update.insert("sessionId".to_string(), json!(sid));
        update.insert(
            "runtimeSettings".to_string(),
            Value::Object(runtime_settings),
        );
        repository.update_session(&update)?;
        Ok::<_, DomainStateError>(prior)
    })
    .await
    .map_err(|error| DomainStateError {
        code: "internalError",
        message: format!("Could not update session for Native mode: {error}"),
    })??;

    // 4. Cycle running provider. If wake fails after sleep, restore exact prior fields, attempt
    //    a best-effort Terminal re-wake so the session is not left dead, and broadcast state.
    if was_running {
        if let Err(failure) = crate::session_chat_queue_runtime::cycle_session_explained(
            state, project_id, session_id,
        )
        .await
        {
            let wake_failed = failure.step == "the session could not be started again";
            let prior_after_wake = prior.clone();
            let paths = state.paths.clone();
            let server_id = state.metadata.server_id.clone();
            let pid = project_id.to_string();
            let sid = session_id.to_string();
            let _ = tokio::task::spawn_blocking(move || {
                if let Ok(db) = open_gxserver_database(&paths) {
                    let repo = DomainRepository::new(&db, server_id.as_str());
                    if let Ok(Some(session)) = repo.get_session(&pid, &sid) {
                        let mut rs = session
                            .get("runtimeSettings")
                            .and_then(Value::as_object)
                            .cloned()
                            .unwrap_or_default();
                        let restore =
                            |map: &mut Map<String, Value>, key: &str, prev: Option<Value>| {
                                if let Some(value) = prev {
                                    map.insert(key.to_string(), value);
                                } else {
                                    map.remove(key);
                                }
                            };
                        // If we are about to re-wake as Terminal while global `agentSessionMode`
                        // may already be `"non-cli"`, pin `nonCliMode = false` for the rollback
                        // wake, then restore the exact prior fields once wake returns so the
                        // session is not permanently pinned as explicit Terminal.
                        if wake_failed {
                            rs.insert(super::SESSION_NON_CLI_ACTIVE_KEY.to_string(), json!(false));
                            rs.insert(super::SESSION_ACP_ACTIVE_KEY.to_string(), json!(false));
                        } else {
                            restore(&mut rs, super::SESSION_NON_CLI_ACTIVE_KEY, prior.non_cli);
                            restore(&mut rs, super::SESSION_ACP_ACTIVE_KEY, prior.acp_mode);
                        }
                        restore(&mut rs, super::SESSION_ACP_FAMILY_KEY, prior.acp_family);
                        restore(
                            &mut rs,
                            super::SESSION_ACP_APPROVAL_LEVEL_KEY,
                            prior.approval_level,
                        );
                        restore(
                            &mut rs,
                            super::approval::SESSION_ACP_APPROVAL_LEVEL_KEPT_KEY,
                            prior.approval_level_kept,
                        );
                        restore(
                            &mut rs,
                            crate::agent_model_pins::SESSION_PIN_KEY,
                            prior.model_pin,
                        );
                        let mut update = Map::new();
                        update.insert("projectId".to_string(), json!(pid));
                        update.insert("sessionId".to_string(), json!(sid));
                        update.insert("runtimeSettings".to_string(), Value::Object(rs));
                        let _ = repo.update_session(&update);
                    }
                }
            })
            .await;

            if wake_failed {
                let rewoke = crate::session_chat_queue_runtime::wake_session_best_effort(
                    state, project_id, session_id,
                )
                .await;
                let paths = state.paths.clone();
                let server_id = state.metadata.server_id.clone();
                let pid = project_id.to_string();
                let sid = session_id.to_string();
                let _ = tokio::task::spawn_blocking(move || {
                    if let Ok(db) = open_gxserver_database(&paths) {
                        let repo = DomainRepository::new(&db, server_id.as_str());
                        if let Ok(Some(session)) = repo.get_session(&pid, &sid) {
                            let mut rs = session
                                .get("runtimeSettings")
                                .and_then(Value::as_object)
                                .cloned()
                                .unwrap_or_default();
                            let restore =
                                |map: &mut Map<String, Value>, key: &str, prev: Option<Value>| {
                                    if let Some(value) = prev {
                                        map.insert(key.to_string(), value);
                                    } else {
                                        map.remove(key);
                                    }
                                };
                            restore(
                                &mut rs,
                                super::SESSION_NON_CLI_ACTIVE_KEY,
                                prior_after_wake.non_cli,
                            );
                            restore(
                                &mut rs,
                                super::SESSION_ACP_ACTIVE_KEY,
                                prior_after_wake.acp_mode,
                            );
                            let mut update = Map::new();
                            update.insert("projectId".to_string(), json!(pid));
                            update.insert("sessionId".to_string(), json!(sid));
                            update.insert("runtimeSettings".to_string(), Value::Object(rs));
                            let _ = repo.update_session(&update);
                        }
                    }
                })
                .await;
                log(
                    LogLevel::Warn,
                    "acp.switchToAcpRollbackWake",
                    json!({
                        "projectId": project_id,
                        "sessionId": session_id,
                        "rewokeInTerminal": rewoke,
                        "failure": failure.to_string(),
                    }),
                );
            }
            super::pending_switch::broadcast_state(state, project_id, session_id).await;
            return Err(DomainStateError {
                code: "sessionInputFailed",
                message: format!("Could not switch to Native mode: {failure}"),
            });
        }
    }

    if let Some(line) = moved_line {
        super::leave_terminal::write_line(state, project_id, session_id, line).await;
    }
    super::pending_switch::broadcast_state(state, project_id, session_id).await;

    if let Some(canonical) = super::canonical_native_family(&family) {
        crate::telemetry::session_mode_switched(
            canonical,
            "terminal_to_native",
            telemetry_source,
            telemetry_client,
            None,
        );
    }

    log(
        LogLevel::Info,
        "acp.switchedToAcp",
        json!({
            "projectId": project_id,
            "sessionId": session_id,
            "family": family,
            "restarted": was_running,
        }),
    );

    Ok(json!({
        "switched": true,
        "queued": false,
        "restarted": was_running,
        "family": family,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_start_removes_only_its_own_sessions_unread_secret_files() {
        let auth_dir = tempfile::tempdir().unwrap();
        let write = |session| {
            write_one_shot_channel_secret_file(
                auth_dir.path(),
                "main",
                Some("gxs_a"),
                "P1",
                session,
            )
            .unwrap()
            .unwrap()
        };
        let unread = [write("G1"), write("G1")];
        let other = write("G10");
        remove_unread_channel_secret_files(auth_dir.path(), "P1", "G1");
        assert!(unread.iter().all(|file| !file.exists()));
        assert!(other.exists());
    }
}
