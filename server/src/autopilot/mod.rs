//! Autopilot: the "keep going no matter what" mode. gxserver keeps its choices (config.rs) and
//! its decision log (log.rs); the watcher that acts on stuck sessions is
//! server/src/server/autopilot_runtime.rs and its calls are server/src/server/autopilot_http.rs.

mod allowed_folders;
mod asked;
pub mod card;
mod config;
pub(crate) mod held;
mod log;
mod notes;
mod supervisor;
mod watch;

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};

use serde_json::{json, Map, Value};

pub use allowed_folders::{allowed_folder, MAX_ALLOWED_FOLDERS};
pub use asked::{asked_about, keep as keep_asked, settle as settle_asked, Asked};
pub use config::{
    allowed_folders_now, apply_patch, read_config, update_config, AutopilotConfig, FlaggedRemovals,
    GhCommands, HardLimits, Membership, Scope, SupervisorPick, Tier, ANSWER_WAITS, CHECKUP_MINUTES,
};
pub(crate) use log::used_before;
pub use log::{append as append_log, read_recent as read_log, summary, LogEntry, Outcome};
pub use notes::{ensure_notes, next_wake_number, notes_dir, write_wake};
pub use supervisor::{
    is_supervisor_project, is_supervisor_project_id, is_supervisor_session,
    is_supervisor_session_for_paths, is_supervisor_session_in_project, keeps_ghostex_title,
    never_asks, read_record as read_supervisor_record, starts_without_asking, supervisor_session,
    write_record as write_supervisor_record, LeftAtLimit, SupervisorRecord, NOBODY_READS_THIS_CHAT,
    SUPERVISOR_LAUNCH_KEY, SUPERVISOR_TITLE,
};
pub use watch::{note_check_cost, note_look, read_watch, Watched};

/// The choices as last read or written; the paths of this gxserver once the runtime started.
static PRESENTATION_GEN: AtomicU64 = AtomicU64::new(1);

/// Monotonic in-process generation bumped whenever Autopilot settings, supervisor record, or
/// per-session hands-off/left-for-user marks that feed presentation snapshots change.
pub(crate) fn presentation_generation() -> u64 {
    PRESENTATION_GEN.load(Ordering::Acquire)
}

pub(super) fn bump_presentation_generation() {
    PRESENTATION_GEN.fetch_add(1, Ordering::AcqRel);
}

#[cfg(not(test))]
pub fn current() -> AutopilotConfig {
    read_config(&crate::paths::get_gxserver_paths(None))
}

/// Tests keep to the choices this process wrote, else the defaults: the default paths are this
/// Mac's own gxserver, and its saved Autopilot (on, answering approvals) wrote every approval
/// row already read and sent no push, so the OMP wait and push delivery tests failed on it.
#[cfg(test)]
pub fn current() -> AutopilotConfig {
    config::cached_or_default()
}

/// The project a worktree project was made from, as its row says (`worktree.parentProjectId`).
pub fn main_project_of(project: &Value) -> Option<String> {
    project
        .pointer("/worktree/parentProjectId")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .map(str::to_string)
}

fn parents() -> &'static Mutex<HashMap<String, String>> {
    static PARENTS: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
    PARENTS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Remembers a worktree project's main project, for readers that hold only a session's ids.
pub fn remember_project(project: &Value) {
    let Some(project_id) = project.get("projectId").and_then(Value::as_str) else {
        return;
    };
    let mut parents = parents().lock().unwrap_or_else(PoisonError::into_inner);
    match main_project_of(project) {
        Some(main) => {
            parents.insert(project_id.to_string(), main);
        }
        None => {
            parents.remove(project_id);
        }
    }
}

pub fn remembered_main_project(project_id: &str) -> Option<String> {
    parents()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(project_id)
        .cloned()
}

/// `autopilot` on a project's presentation row: whether Autopilot covers it (and its worktrees),
/// sent only while the switch is on and the scope goes by project, so the sidebar's
/// Advanced > Autopilot row shows only then.
pub fn project_presentation(project: &Value) -> Option<bool> {
    remember_project(project);
    let config = current();
    if !config.enabled || config.scope == Scope::Sessions || main_project_of(project).is_some() {
        return None;
    }
    let project_id = project.get("projectId").and_then(Value::as_str)?;
    Some(config.project_in(project_id, None))
}

/// `autopilot` on a chat frame: `{ on, covered, offline, card?, actions? }`. A coordinator's chat
/// draws the switch from `on`; every other chat draws its own pill while `on`, from `covered`;
/// `offline` while this computer is offline, when Autopilot waits (CDXC:OfflineHold in
/// network_status). `card` and `actions` are the waiting card's line and what Autopilot did in
/// the chat (card.rs); older chat cores ignore them.
pub fn insert_chat_autopilot(frame: &mut Map<String, Value>, project_id: &str, session_id: &str) {
    let config = current();
    frame.insert(
        "autopilot".to_string(),
        json!({
            "on": config.enabled,
            "covered": config.covers(
                project_id,
                remembered_main_project(project_id).as_deref(),
                session_id,
            ),
            "offline": crate::network_status::is_offline(),
        }),
    );
    if let Some(Value::Object(autopilot)) = frame.get_mut("autopilot") {
        card::insert(autopilot, project_id, session_id);
        // Autopilot's own chat: what looks like a question there is none (`never_asks`).
        if is_supervisor_project_id(project_id) {
            autopilot.insert("ownChat".to_string(), Value::Bool(true));
        }
    }
    // The pill's "Open supervisor" row, once there is a supervisor and this chat is not it.
    if let Some((supervisor_project, supervisor_session)) = supervisor_session() {
        if (supervisor_project.as_str(), supervisor_session.as_str()) != (project_id, session_id) {
            if let Some(Value::Object(autopilot)) = frame.get_mut("autopilot") {
                autopilot.insert(
                    "supervisor".to_string(),
                    json!({ "projectId": supervisor_project, "sessionId": supervisor_session }),
                );
            }
        }
    }
}

/// The line of a thread's waiting card for its card relayed to the coordinator's chat
/// (coordinators/relay.rs), `{ state, reason?, at?, goesOnAt?, leave }` as on the thread's own frame, while
/// Autopilot is on, covers the thread and this computer is online.
pub fn relayed_card_line(project_id: &str, session_id: &str) -> Option<Value> {
    let config = current();
    if !config.enabled
        || crate::network_status::is_offline()
        || !config.covers(
            project_id,
            remembered_main_project(project_id).as_deref(),
            session_id,
        )
    {
        return None;
    }
    card::line_of(project_id, session_id)
}

/// How long a session the user stopped by hand is left alone.
pub const HANDS_OFF_MS: i64 = 30 * 60_000;

fn hands_off() -> &'static Mutex<HashMap<(String, String), i64>> {
    static HANDS_OFF: OnceLock<Mutex<HashMap<(String, String), i64>>> = OnceLock::new();
    HANDS_OFF.get_or_init(|| Mutex::new(HashMap::new()))
}

/// A chat Stop or `ghostex interrupt-session-chat`: someone took the session back, so Autopilot
/// leaves it for `HANDS_OFF_MS`. Autopilot's own interrupts ride its send (`interrupt: true`) and
/// never come through here.
///
/// CDXC:Autopilot 2026-11-07 WHY:
/// A session the user stopped on purpose ends its turn mid-task, which is exactly what Autopilot carries on; without this it would start the agent again right after the user stopped it.
pub fn note_user_interrupt(project_id: &str, session_id: &str) {
    let key = (project_id.to_string(), session_id.to_string());
    let mut map = hands_off().lock().unwrap_or_else(PoisonError::into_inner);
    map.insert(key, chrono::Utc::now().timestamp_millis());
    bump_presentation_generation();
}

#[cfg(test)]
pub(crate) fn clear_user_interrupt_for_tests(project_id: &str, session_id: &str) {
    let mut map = hands_off().lock().unwrap_or_else(PoisonError::into_inner);
    if map
        .remove(&(project_id.to_string(), session_id.to_string()))
        .is_some()
    {
        bump_presentation_generation();
    }
}

/// Whether the user stopped this session by hand in the last `HANDS_OFF_MS`.
pub fn user_has_it(project_id: &str, session_id: &str, now: i64) -> bool {
    let mut map = hands_off().lock().unwrap_or_else(PoisonError::into_inner);
    let before = map.len();
    map.retain(|_, at| now - *at < HANDS_OFF_MS);
    if map.len() != before {
        bump_presentation_generation();
    }
    map.contains_key(&(project_id.to_string(), session_id.to_string()))
}

fn signals() -> &'static (Mutex<HashSet<(String, String)>>, tokio::sync::Notify) {
    static SIGNALS: OnceLock<(Mutex<HashSet<(String, String)>>, tokio::sync::Notify)> =
        OnceLock::new();
    SIGNALS.get_or_init(|| (Mutex::new(HashSet::new()), tokio::sync::Notify::new()))
}

/// An agent hook said a session's turn ended: the watcher looks at it soon, without waiting for
/// its sweep.
pub fn signal_turn_ended(project_id: &str, session_id: &str) {
    let (pending, notify) = signals();
    pending
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert((project_id.to_string(), session_id.to_string()));
    notify.notify_one();
}

/// The sessions signalled since the last call.
pub fn take_signalled() -> HashSet<(String, String)> {
    std::mem::take(&mut *signals().0.lock().unwrap_or_else(PoisonError::into_inner))
}

/// Waits for the next signal.
pub async fn signalled() {
    signals().1.notified().await;
}

fn nudges_due() -> &'static Mutex<HashSet<(String, String)>> {
    static DUE: OnceLock<Mutex<HashSet<(String, String)>>> = OnceLock::new();
    DUE.get_or_init(Default::default)
}

/// The sessions Autopilot will carry on once their idle round is over, as its last look left them.
pub fn set_nudges_due(sessions: HashSet<(String, String)>) {
    *nudges_due().lock().unwrap_or_else(PoisonError::into_inner) = sessions;
}

/// Whether Autopilot is waiting to carry this session on, so no automatic sleep takes it first.
///
/// CDXC:Autopilot 2026-12-23 DECISION:
/// User (Q2341): "Merge, then fix the Autopilot limit". A chat that ended its turn saying it waits on a background job is carried on after 10 minutes, and a sleeping chat only when its turn was cut off, so an Auto Sleep of 5 or 10 minutes slept it first and Autopilot then left it asleep for good. It stays awake until Autopilot has sent that message; an explicit Sleep still goes through.
/// SEE-ALSO: server/src/server/autopilot_runtime.rs (`decide`), server/src/zmx/endpoint.rs (the decline).
pub fn nudge_due(project_id: &str, session_id: &str) -> bool {
    nudges_due()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .contains(&(project_id.to_string(), session_id.to_string()))
}

fn left_for_user_marks() -> &'static Mutex<HashSet<(String, String)>> {
    static LEFT: OnceLock<Mutex<HashSet<(String, String)>>> = OnceLock::new();
    LEFT.get_or_init(|| Mutex::new(HashSet::new()))
}

/// Autopilot's rules gave up on a session (`Act::Park`): until it moves again, its red dot is the
/// user's and alerts (CDXC:Notifications 2026-11-08 in packages/gx-core/src/alert_rule.rs).
pub fn note_left_for_user(project_id: &str, session_id: &str) {
    let mut marks = left_for_user_marks()
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if marks.insert((project_id.to_string(), session_id.to_string())) {
        bump_presentation_generation();
    }
}

/// The session moved again (its stuck stretch ended): Autopilot heals its next one first.
pub fn clear_left_for_user(project_id: &str, session_id: &str) {
    let mut marks = left_for_user_marks()
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if marks.remove(&(project_id.to_string(), session_id.to_string())) {
        bump_presentation_generation();
    }
}

pub fn left_for_user(project_id: &str, session_id: &str) -> bool {
    left_for_user_marks()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .contains(&(project_id.to_string(), session_id.to_string()))
}

/// Whether Autopilot is healing this session's not-moving red dot, so it does not alert yet: the
/// switch covers it, its rules have not left it for the user, and the user did not take it back.
pub fn heals_stuck(project_id: &str, session_id: &str) -> bool {
    looks_after(project_id, session_id) && !left_for_user(project_id, session_id)
}

/// Whether the switch covers this session and the user did not take it back.
pub fn looks_after(project_id: &str, session_id: &str) -> bool {
    current().covers(
        project_id,
        remembered_main_project(project_id).as_deref(),
        session_id,
    ) && !user_has_it(
        project_id,
        session_id,
        chrono::Utc::now().timestamp_millis(),
    )
}

/// Whether Autopilot may answer some approval card of this session, whatever its level leaves to
/// the user. `main_project_id`: the project a worktree was made from.
pub fn may_answer_approvals(
    project_id: &str,
    main_project_id: Option<&str>,
    session_id: &str,
) -> bool {
    let config = current();
    config.answer_approvals && config.covers(project_id, main_project_id, session_id)
}

/// Whether Autopilot answers this session's approval cards itself: it covers the session, may
/// answer approvals, and on All but limits settles every one (approves it, or declines a hard
/// limit), where Safe steps leaves some for the user. A read-only thread's cards are settled too:
/// approved, kept in plan mode or declined (server/src/server/autopilot_answers.rs). Not while the
/// user took the session back.
pub fn answers_approvals(project_id: &str, session_id: &str) -> bool {
    let config = current();
    config.answer_approvals
        && config.tier == Tier::Everything
        && config.covers(
            project_id,
            remembered_main_project(project_id).as_deref(),
            session_id,
        )
        && !user_has_it(
            project_id,
            session_id,
            chrono::Utc::now().timestamp_millis(),
        )
}
