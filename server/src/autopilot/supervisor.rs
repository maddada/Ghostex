//! Which session is Autopilot's supervisor and which project is its "Autopilot" project, for the
//! readers that hold only a project row or a session's ids (the sidebar presentation, the chat
//! frame, the title rules). The judge (server/src/server/autopilot_judge.rs) starts the supervisor
//! and writes its record here.
//!
//! CDXC:Autopilot 2026-11-24 DECISION:
//! User: "move those to be in main hub instead please". Autopilot's system project (`autopilotSupervisorProject` on its presentation row, by its folder or supervisor record) is never drawn as a normal project in the sidebar (even with Show hidden on); while Main Hub is on, every connected computer's Autopilot supervisor session is lifted into Main Hub's Autopilot section (with its computer badge for remote computers). While Main Hub is turned off, the system project stays hidden from the projects list and the supervisor stays reachable from Settings > Autopilot ("Open supervisor"), the chat Autopilot pill ("Open supervisor"), and notifications. Supersedes the 2026-11-18 `hide_once` rule that kept Autopilot as a hidden project group.
//! SEE-ALSO: packages/gx-core/src/sidebar_view/chief.rs (`lift_into_home`), packages/gx-core/src/sidebar_view/merged.rs, packages/gx-core/src/sidebar_view/assemble.rs, packages/gx-chat-core/src/extras/autopilot.rs (the pill's row), apps/desktop/src/app/window/settings_modal/tabs/autopilot.rs (Settings' button).

use std::path::PathBuf;
use std::sync::{Mutex, OnceLock, PoisonError};

use serde_json::Value;

use crate::paths::GxserverPaths;

const SUPERVISOR_FILE: &str = "autopilot-supervisor.json";
/// The supervisor's session title. Ghostex's own, so the agent's auto-title never replaces it
/// (`keeps_ghostex_title`).
pub const SUPERVISOR_TITLE: &str = "Autopilot supervisor";

/// The create mark (`runtimeSettings`) that starts the supervisor's agent without asking, whatever
/// its own approvals setting says. gxserver's judge alone sends it: a create from anything but
/// the user's own devices has it removed (`acp::approval::guard_create_session_params`), and the
/// launch reads it once and drops it (agents/launch_plan.rs).
///
/// CDXC:Autopilot 2026-11-26 WHY:
/// Issue #765 lets the supervisor run on any agent. It acts only through `ghostex autopilot decide` and Autopilot leaves its own cards alone (autopilot_runtime.rs `candidate`), so an agent that stopped to ask before each command would sit there unseen. Its first start runs with "run without asking" (`acceptAllMode: enabled`, which a native chat reads as Full access) and this mark makes a Terminal-based launch honour it over the agent's own setting; its later starts read gxserver's record (`starts_without_asking`).
pub const SUPERVISOR_LAUNCH_KEY: &str = "autopilotSupervisorLaunch";

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SupervisorRecord {
    pub project_id: String,
    pub session_id: String,
    pub agent: String,
    /// The model it started on; empty in a record from before any model could be picked.
    #[serde(default)]
    pub model: String,
    /// When it last moved from one agent or model to another (Unix ms); 0 when it never did.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub moved_at_ms: i64,
    /// The agent and model it left because they were at their usage limit, while it runs on a
    /// stand-in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub left_at_limit: Option<LeftAtLimit>,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LeftAtLimit {
    pub agent: String,
    #[serde(default)]
    pub model: String,
}

fn is_zero(value: &i64) -> bool {
    *value == 0
}

impl SupervisorRecord {
    pub fn model(&self) -> Option<&str> {
        Some(self.model.as_str()).filter(|model| !model.is_empty())
    }
}

/// Whether this session is Autopilot's supervisor, which every start runs without asking.
pub fn starts_without_asking(session: &Value) -> bool {
    let text = |key: &str| session.get(key).and_then(Value::as_str);
    let (Some(project_id), Some(session_id)) = (text("projectId"), text("sessionId")) else {
        return false;
    };
    supervisor_session().is_some_and(|(p, s)| p == project_id && s == session_id)
}

/// Whether this is Autopilot's own chat, which nobody reads: nothing in it is ever an ask of the
/// user. Takes a stored session or its presentation row; an earlier supervisor of the same Autopilot
/// project counts too.
///
/// CDXC:Autopilot 2026-12-30 DECISION:
/// User, on a question the supervisor had put to them in its own chat: "how to make autopilot not ask me here? instead we should show it in the session/coordinator inbox never in the autopilot session / user never opens autopilot session that's how it should be". So a question form, question tool, to-do, Live page, secret request, approval or closing question there is no ask: no card in the Inbox, dot, badge, bell row, sound or push, on any client. What only the user can decide goes to the chat it is about (`ghostex autopilot decide … --ask`, server/src/server/autopilot_ask.rs). Supersedes, for the supervisor alone, "if it ever needs the user, that stays an ask" of the 2026-12-06 decision (server/src/worker_alerts.rs).
pub fn never_asks(session: &Value) -> bool {
    session
        .pointer(&format!("/runtimeSettings/{SUPERVISOR_LAUNCH_KEY}"))
        .and_then(Value::as_bool)
        == Some(true)
        || session
            .get("projectId")
            .and_then(Value::as_str)
            .is_some_and(is_supervisor_project_id)
}

/// What the supervisor hears when it tries to ask in its own chat, whatever it tried with.
pub const NOBODY_READS_THIS_CHAT: &str = "Not shown to anyone: nobody reads Autopilot's own chat. When only the user can decide something, hand it to the chat it is about: ghostex autopilot decide <project-id> <session-id> --ask \"<question>\" --choice \"<answer>\" --choice \"<answer>\" --recommended \"<answer>\". Otherwise decide it yourself, or leave the session as it is.";

/// Whether the project with this id is the one the supervisor runs in.
#[cfg(not(test))]
pub fn is_supervisor_project_id(project_id: &str) -> bool {
    // Asked for every row of a presentation, so it reads the kept record without copying it.
    let known = |record: &Option<SupervisorRecord>| {
        record
            .as_ref()
            .is_some_and(|record| record.project_id == project_id)
    };
    if let Some(record) = cache()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
    {
        return known(record);
    }
    known(&read_record(own_paths()))
}

/// Tests never read this computer's own supervisor.
#[cfg(test)]
pub fn is_supervisor_project_id(_project_id: &str) -> bool {
    false
}

/// The record as last read or written by this process (`None` inside: there is none).
fn cache() -> &'static Mutex<Option<Option<SupervisorRecord>>> {
    static CACHE: OnceLock<Mutex<Option<Option<SupervisorRecord>>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(None))
}

/// The supervisor's record. gxserver alone writes it, so it is read from disk once.
pub fn read_record(paths: &GxserverPaths) -> Option<SupervisorRecord> {
    let mut cached = cache().lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(record) = cached.as_ref() {
        return record.clone();
    }
    let record = std::fs::read_to_string(paths.app_state_dir.join(SUPERVISOR_FILE))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok());
    *cached = Some(record.clone());
    record
}

pub fn write_record(paths: &GxserverPaths, record: &SupervisorRecord) {
    let _ = std::fs::write(
        paths.app_state_dir.join(SUPERVISOR_FILE),
        serde_json::to_string_pretty(record).unwrap_or_default(),
    );
    let mut cached = cache().lock().unwrap_or_else(PoisonError::into_inner);
    *cached = Some(Some(record.clone()));
    super::bump_presentation_generation();
}

#[cfg(not(test))]
fn own_paths() -> &'static GxserverPaths {
    static PATHS: OnceLock<GxserverPaths> = OnceLock::new();
    PATHS.get_or_init(|| crate::paths::get_gxserver_paths(None))
}

/// The supervisor's session on this gxserver, when it has one.
#[cfg(not(test))]
pub fn supervisor_session() -> Option<(String, String)> {
    read_record(own_paths()).map(|record| (record.project_id, record.session_id))
}

/// Tests never read this computer's own supervisor.
#[cfg(test)]
pub fn supervisor_session() -> Option<(String, String)> {
    None
}

/// The notes folder as written and as the file system resolves it.
#[cfg(not(test))]
fn notes_dirs() -> &'static (PathBuf, Option<PathBuf>) {
    static DIRS: OnceLock<(PathBuf, Option<PathBuf>)> = OnceLock::new();
    DIRS.get_or_init(|| {
        let dir = super::notes_dir(own_paths());
        let canonical = std::fs::canonicalize(&dir).ok();
        (dir, canonical)
    })
}

#[cfg(test)]
fn notes_dirs() -> &'static (PathBuf, Option<PathBuf>) {
    static DIRS: OnceLock<(PathBuf, Option<PathBuf>)> = OnceLock::new();
    DIRS.get_or_init(|| (PathBuf::from("/nonexistent/ghostex-autopilot-test"), None))
}

fn folder_key(path: &str) -> String {
    let trimmed = path.trim().trim_end_matches(['/', '\\']);
    let trimmed = if trimmed.is_empty() {
        path.trim()
    } else {
        trimmed
    };
    if cfg!(windows) {
        trimmed.replace('\\', "/").to_lowercase()
    } else {
        trimmed.to_string()
    }
}

/// Whether this project row is the Autopilot project: the one whose folder holds the supervisor's
/// notes (or the one the record names).
pub fn is_supervisor_project(project: &Value) -> bool {
    if project
        .get("autopilotSupervisorProject")
        .and_then(Value::as_bool)
        == Some(true)
    {
        return true;
    }
    let (dir, canonical) = notes_dirs();
    if let Some(path) = project.get("path").and_then(Value::as_str) {
        let key = folder_key(path);
        if key == folder_key(&dir.to_string_lossy())
            || canonical
                .as_ref()
                .is_some_and(|resolved| key == folder_key(&resolved.to_string_lossy()))
        {
            return true;
        }
    }
    project
        .get("projectId")
        .and_then(Value::as_str)
        .zip(supervisor_session())
        .is_some_and(|(project_id, (supervisor_project, _))| project_id == supervisor_project)
}

/// [`is_supervisor_project`] resolved against `paths` (also handles isolated `--data-dir` servers
/// and tests without reading the host's own state).
pub fn is_supervisor_project_for_paths(paths: &GxserverPaths, project: &Value) -> bool {
    if project
        .get("autopilotSupervisorProject")
        .and_then(Value::as_bool)
        == Some(true)
    {
        return true;
    }
    #[cfg(not(test))]
    if paths.app_state_dir == own_paths().app_state_dir {
        return is_supervisor_project(project);
    }
    let dir = super::notes_dir(paths);
    let canonical = std::fs::canonicalize(&dir).ok();
    if let Some(path) = project.get("path").and_then(Value::as_str) {
        let key = folder_key(path);
        if key == folder_key(&dir.to_string_lossy())
            || canonical
                .as_ref()
                .is_some_and(|resolved| key == folder_key(&resolved.to_string_lossy()))
        {
            return true;
        }
    }
    let record = read_record_for_paths(paths);
    project
        .get("projectId")
        .and_then(Value::as_str)
        .zip(record)
        .is_some_and(|(project_id, record)| project_id == record.project_id)
}

/// Reads the supervisor record for `paths` without touching the host's cache when `paths` points
/// at an isolated state directory (or in tests).
fn read_record_for_paths(paths: &GxserverPaths) -> Option<SupervisorRecord> {
    #[cfg(not(test))]
    if paths.app_state_dir == own_paths().app_state_dir {
        return read_record(paths);
    }
    std::fs::read_to_string(paths.app_state_dir.join(SUPERVISOR_FILE))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
}

/// Whether `session` is Autopilot's supervisor on `paths`: carries its launch mark, is named by
/// `autopilot-supervisor.json`, or belongs to the Autopilot system project.
pub fn is_supervisor_session_for_paths(
    paths: &GxserverPaths,
    repository: &crate::domain::DomainRepository<'_>,
    session: &Value,
) -> bool {
    if session
        .pointer(&format!("/runtimeSettings/{SUPERVISOR_LAUNCH_KEY}"))
        .and_then(Value::as_bool)
        == Some(true)
    {
        return true;
    }
    let text = |key: &str| session.get(key).and_then(Value::as_str);
    let (Some(project_id), Some(session_id)) = (text("projectId"), text("sessionId")) else {
        return false;
    };
    if read_record_for_paths(paths)
        .is_some_and(|record| record.project_id == project_id && record.session_id == session_id)
    {
        return true;
    }
    repository
        .get_project_without_session_history(project_id)
        .ok()
        .flatten()
        .is_some_and(|project| is_supervisor_project_for_paths(paths, &project))
}

/// [`is_supervisor_session_for_paths`] resolved against this gxserver's own paths (in tests, never
/// reads the host computer's own `autopilot-supervisor.json`).
pub fn is_supervisor_session(
    repository: &crate::domain::DomainRepository<'_>,
    session: &Value,
) -> bool {
    #[cfg(not(test))]
    {
        is_supervisor_session_for_paths(own_paths(), repository, session)
    }
    #[cfg(test)]
    {
        if session
            .pointer(&format!("/runtimeSettings/{SUPERVISOR_LAUNCH_KEY}"))
            .and_then(Value::as_bool)
            == Some(true)
        {
            return true;
        }
        let Some(project_id) = session.get("projectId").and_then(Value::as_str) else {
            return false;
        };
        repository
            .get_project_without_session_history(project_id)
            .ok()
            .flatten()
            .is_some_and(|project| is_supervisor_project(&project))
    }
}

/// Whether `session` is Autopilot's supervisor when the caller already knows whether its project
/// is the Autopilot system project (for presentation snapshots and deltas without extra DB reads).
pub fn is_supervisor_session_in_project(in_supervisor_project: bool, session: &Value) -> bool {
    in_supervisor_project
        || session
            .pointer(&format!("/runtimeSettings/{SUPERVISOR_LAUNCH_KEY}"))
            .and_then(Value::as_bool)
            == Some(true)
        || keeps_ghostex_title(session)
}

/// True for the supervisor's session: its title is Ghostex's, never the agent's own auto-title.
///
/// CDXC:Autopilot 2026-11-18 WHY:
/// Claude named the supervisor "Ghostex Autopilot wake 1" from its first message, so the "Autopilot supervisor" it was created with was lost. Like a coordinator's given title (`keeps_its_given_title`), the agent's terminal title and metadata title no longer replace it; a rename the user asks for still applies.
pub fn keeps_ghostex_title(session: &Value) -> bool {
    let text = |key: &str| session.get(key).and_then(Value::as_str);
    let (Some(project_id), Some(session_id)) = (text("projectId"), text("sessionId")) else {
        return false;
    };
    supervisor_session().is_some_and(|(p, s)| p == project_id && s == session_id)
}

#[cfg(test)]
mod never_asks_tests {
    use super::*;
    use serde_json::json;

    /// A to-do, an open form and a waiting question tool: in any chat the user is asked, in the
    /// supervisor's nobody is. The question tool still counts as open for what sends messages, which
    /// must not type into it.
    #[test]
    fn nothing_in_the_supervisors_chat_is_an_ask() {
        let session = |supervisor: bool| {
            let mut session = json!({
                "projectId": "P1",
                "sessionId": "G1",
                "lifecycleState": "running",
                "runtimeSettings": {
                    "sessionNeedsYou": { "open": [{ "tag": "Q1", "title": "Keep it?" }] },
                    "sessionChatOpenQuestions": { "ids": ["f1"], "count": 1 },
                },
            });
            if supervisor {
                session["runtimeSettings"][SUPERVISOR_LAUNCH_KEY] = json!(true);
            }
            session
        };
        let asks = |session: &Value| {
            (
                never_asks(session),
                crate::session_needs_you::has_any(session),
                crate::session_chat_open_questions::open_question_count(session) > 0,
            )
        };
        assert_eq!(asks(&session(false)), (false, true, true));
        assert_eq!(asks(&session(true)), (true, false, false));
    }
}
