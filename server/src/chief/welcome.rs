//! What Ask Ghostex AI's welcome card is drawn from (`coordinatorThreads.chiefWelcome` on its own
//! chat; packages/gx-chat-core/src/extras/chief_welcome.rs decides the card): whether the user has
//! a project, an agent signed in, an agent started and a phone paired, what is running and what
//! needs them, and which of the card's prompts they already sent to it.
//!
//! Chat frames carry it, so it is worked out at most every few seconds; the sign-in reads, which
//! run each agent's own status command, happen on a thread of their own every few minutes.

use std::collections::HashSet;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use rusqlite::{Connection, OptionalExtension};
use serde_json::{json, Value};

use crate::domain::DomainRepository;
use crate::paths::GxserverPaths;

/// How long one reading of the state is reused.
const FRESH_FOR: Duration = Duration::from_secs(5);
/// How long one reading of the agents' sign-in is reused.
const SIGN_IN_FRESH_FOR: Duration = Duration::from_secs(5 * 60);
/// The agents whose own login counts for "Sign in to Claude or Codex".
///
/// CDXC:AgentProviders 2026-11-27 DECISION: Antigravity is not read here. Its only sign-in read is
/// `agy models`, a call to Google on the user's account, and this card read it every 5 minutes
/// in the background (Fable review, finding 5). Ghostex runs agy outside a chat only when the user
/// asks (setup's sign-in, Check again).
const SIGN_IN_AGENTS: &[&str] = &["claude", "codex"];
/// The prompts of the card the user sent to Ask Ghostex AI, in gxserver's `metadata`.
const ASKED_KEY: &str = "chiefWelcomeAsked";

#[derive(Default)]
struct WelcomeCache {
    refreshed_at: Option<Instant>,
    value: Option<Value>,
    refreshing: bool,
}

fn reading() -> &'static Mutex<WelcomeCache> {
    static READING: OnceLock<Mutex<WelcomeCache>> = OnceLock::new();
    READING.get_or_init(Default::default)
}

/// The last sign-in reading: when it was taken (or started) and whether any agent was signed in.
fn sign_in_reading() -> &'static Mutex<Option<(Instant, bool)>> {
    static READING: OnceLock<Mutex<Option<(Instant, bool)>>> = OnceLock::new();
    READING.get_or_init(Default::default)
}

/// Whether an agent is signed in, as last read; starts a new read on its own thread once the last
/// one is older than [`SIGN_IN_FRESH_FOR`]. `false` until the first read ends.
fn signed_in_cli(home: std::path::PathBuf) -> bool {
    let mut guard = sign_in_reading()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let known = guard.map(|(_, signed_in)| signed_in).unwrap_or(false);
    if guard.is_some_and(|(at, _)| at.elapsed() < SIGN_IN_FRESH_FOR) {
        return known;
    }
    // Marked as read now so only one thread reads at a time; it keeps the last answer meanwhile.
    *guard = Some((Instant::now(), known));
    drop(guard);
    std::thread::spawn(move || {
        let signed_in = SIGN_IN_AGENTS
            .iter()
            .any(|agent| crate::agent_sign_in::read_signed_in(&home, agent) == Some(true));
        *sign_in_reading()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some((Instant::now(), signed_in));
    });
    known
}

fn has_saved_account(db: &Connection) -> bool {
    use crate::accounts::model::Provider;
    crate::accounts::store::read(db).is_ok_and(|registry| {
        registry
            .accounts
            .iter()
            .any(|account| matches!(account.provider, Provider::Claude | Provider::Codex))
    })
}

fn asked(db: &Connection) -> Vec<String> {
    db.query_row(
        "SELECT value FROM metadata WHERE key = ?1",
        [ASKED_KEY],
        |row| row.get::<_, String>(0),
    )
    .optional()
    .ok()
    .flatten()
    .and_then(|text| serde_json::from_str::<Vec<String>>(&text).ok())
    .unwrap_or_default()
}

/// Whether a running session holds open questions, the way its sidebar row counts them
/// (`pendingQuestionCount`, presentation/session_projection.rs).
fn waits_on_questions(session: &Value) -> bool {
    crate::session_chat_async_questions::pending_question_count(session)
        + crate::session_chat_open_questions::open_question_count(session)
        + crate::session_needs_you::open_count(session)
        > 0
}

/// The state, read fresh.
fn read(paths: &GxserverPaths) -> Option<Value> {
    let db = crate::storage::open_gxserver_database(paths).ok()?;
    // Only read here: the server id is used for what a repository writes.
    let repository = DomainRepository::new(&db, "");
    let record = super::read_record(&db);
    let projects = repository.list_projects().ok()?;
    let own_projects = projects
        .iter()
        .filter(|project| {
            !super::is_home_project(project)
                && !super::is_help_home_project(project)
                && !crate::autopilot::is_supervisor_project(project)
        })
        .count();
    let sessions = repository.list_sessions(None).ok()?;
    let now = crate::coordinators::now_iso();
    let theirs = |session: &&Value| {
        let key = (
            session["projectId"]
                .as_str()
                .unwrap_or_default()
                .to_string(),
            session["sessionId"]
                .as_str()
                .unwrap_or_default()
                .to_string(),
        );
        !record.as_ref().is_some_and(|record| record.owns(&key))
    };
    let agents: Vec<&Value> = sessions
        .iter()
        .filter(theirs)
        .filter(|session| session["kind"] == "agent")
        .collect();
    // CDXC:Chief 2026-11-22 WHY: the status line counts what the sidebar shows. It read every
    // session gxserver ever kept by the activity each one last stored, so closed sessions in
    // Previous Sessions that ended mid-turn or unread counted as running or needing the user (43
    // running and 89 needing the user on a computer whose sidebar showed 5 and 1). Now only open
    // sessions (running or asleep) count: running is a live agent working on its turn (background
    // work after the turn is not), and needs you is a row with the sidebar's needs-you dot (an
    // approval, a question or an unread turn, `SessionRow::needs_you` in gx-core).
    use crate::presentation::session_attributes::{
        effective_lifecycle_state, is_active, presentation_activity, working_only_in_background,
    };
    let mut running_projects = HashSet::new();
    let mut running = 0;
    let mut needs_you = 0;
    for session in agents.iter().filter(|session| is_active(session)) {
        let live = effective_lifecycle_state(session) == "running";
        let activity = presentation_activity(session, &now);
        if live && activity == "working" && !working_only_in_background(session, &now) {
            running += 1;
            running_projects.insert(session["projectId"].as_str().unwrap_or_default());
        }
        if !crate::autopilot::never_asks(session)
            && (crate::session_approval::session_awaits_approval(session, &now)
                || crate::session_approval::session_awaits_answer(session)
                || (live && waits_on_questions(session))
                || activity == "attention")
        {
            needs_you += 1;
        }
    }
    let prompted = agents
        .iter()
        .any(|session| crate::agents::agent_recorded_a_prompt(session));
    let signed_in = prompted || has_saved_account(&db) || signed_in_cli(paths.home_dir.clone());
    let phone = crate::remote_access::paired_devices::list_paired_devices_json(&db)
        .ok()
        .and_then(|devices| devices.as_array().map(|devices| !devices.is_empty()))
        .unwrap_or(false);
    Some(json!({
        "projects": own_projects,
        "signedIn": signed_in,
        // A draft (New session, nothing sent yet) has not been started.
        "agentStarted": agents
            .iter()
            .any(|session| !crate::agents::session_is_draft(session)),
        "phone": phone,
        "running": running,
        "runningProjects": running_projects.len(),
        "needsYou": needs_you,
        "asked": asked(&db),
    }))
}

fn spawn_welcome_refresh(
    paths: GxserverPaths,
    republish: Option<(Arc<crate::server::AppState>, String, String)>,
) {
    let work = move || {
        let next = read(&paths);
        let changed = {
            let mut guard = reading()
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let changed = next.is_some() && guard.value != next;
            if let Some(value) = next {
                guard.value = Some(value);
                guard.refreshed_at = Some(Instant::now());
            }
            guard.refreshing = false;
            changed
        };
        if changed {
            if let Some((state, project_id, session_id)) = republish {
                crate::server::republish_session_chat(&state, &project_id, &session_id);
            }
        }
    };
    if let Ok(handle) = tokio::runtime::Handle::try_current() {
        handle.spawn_blocking(work);
    } else {
        let _ = std::thread::Builder::new()
            .name("gxserver-chief-welcome".into())
            .spawn(work);
    }
}

/// Non-blocking cache read for chat stream frame builders (`insert_coordinator_threads`): returns
/// the last reading immediately and refreshes off-lock when older than [`FRESH_FOR`].
pub(crate) fn welcome_state_cached(
    paths: &GxserverPaths,
    republish: Option<(Arc<crate::server::AppState>, String, String)>,
) -> Option<Value> {
    let (cached, should_refresh) = {
        let mut guard = reading()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let stale = !guard.refreshing
            && guard
                .refreshed_at
                .is_none_or(|at| at.elapsed() >= FRESH_FOR);
        if stale {
            guard.refreshing = true;
        }
        (guard.value.clone(), stale)
    };
    if should_refresh {
        spawn_welcome_refresh(paths.clone(), republish);
    }
    cached
}

/// The state for Ask Ghostex AI's welcome card, at most [`FRESH_FOR`] old. Warms a cold cache once
/// synchronously (for initial HTTP chat reads outside the emit lock), then uses SWR.
pub(crate) fn welcome_state(paths: &GxserverPaths) -> Option<Value> {
    let (cold, cached, should_refresh) = {
        let mut guard = reading()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if guard.refreshed_at.is_some() {
            let stale = !guard.refreshing
                && guard
                    .refreshed_at
                    .is_some_and(|at| at.elapsed() >= FRESH_FOR);
            if stale {
                guard.refreshing = true;
            }
            (false, guard.value.clone(), stale)
        } else if guard.refreshing {
            (false, guard.value.clone(), false)
        } else {
            guard.refreshing = true;
            (true, None, false)
        }
    };
    if cold {
        let value = read(paths);
        let mut guard = reading()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(ref value) = value {
            guard.value = Some(value.clone());
            guard.refreshed_at = Some(Instant::now());
        }
        guard.refreshing = false;
        return value;
    }
    if should_refresh {
        spawn_welcome_refresh(paths.clone(), None);
    }
    cached
}

/// A message the user sent to session `project_id`/`session_id`: when that is one of Ask Ghostex
/// AI's chats and the text is one of its welcome card's prompts, the card stops offering it.
pub(crate) fn remember_asked(
    paths: &GxserverPaths,
    project_id: &str,
    session_id: &str,
    text: &str,
) {
    let text = text.trim();
    if !ghostex_gx_chat_core::extras::chief_welcome::is_welcome_prompt(text) {
        return;
    }
    let Ok(db) = crate::storage::open_gxserver_database(paths) else {
        return;
    };
    let key = (project_id.to_string(), session_id.to_string());
    if !super::read_record(&db).is_some_and(|record| record.owns(&key)) {
        return;
    }
    let mut asked = asked(&db);
    if asked.iter().any(|known| known == text) {
        return;
    }
    asked.push(text.to_string());
    let _ = db.execute(
        "INSERT INTO metadata (key, value, updatedAt) VALUES (?1, ?2, ?3) \
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updatedAt = excluded.updatedAt",
        rusqlite::params![
            ASKED_KEY,
            serde_json::to_string(&asked).unwrap_or_default(),
            crate::coordinators::now_iso()
        ],
    );
    *reading()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = WelcomeCache::default();
}
