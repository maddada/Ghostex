//! The No project project and how a create names it.
//!
//! CDXC:Projects 2026-11-27 DECISION:
//! User (Q5260 C, Q5261 B, reversing the Oct 23 "no more chats" removal on purpose): every chat without a project lives in one "No project" project, one more project in the list, sorted and moved like the rest, and its chats start in the home folder (~, with the secret folders kept out, as Main Hub's chats did). Main Hub keeps Ask Ghostex AI, Autopilot, terminals and coordinators.
//! CDXC:Projects 2026-11-27 WHY:
//! A project is keyed by its folder and Main Hub is "the project at ~" (chief/home.rs), so a second project at ~ would make every lookup by folder ambiguous. No project is a Ghostex-made project at its own empty folder in gxserver's state (`<state>/no-project`), found by that folder like Autopilot's (autopilot/supervisor.rs), and a session created in it without a folder of its own starts in the home folder (domain/repository/session.rs), where the secret-folder guard applies as it does for every launch at ~ (agents/home_secret_folders.rs). The user may rename it; it is still found by its folder.
//! SEE-ALSO: server/src/presentation/session_projection.rs (`isNoProject`), ghostex_cli/sessions/mobile_summary.rs (the phone), packages/gx-core/src/sidebar_view/ (the sidebar), apps/mobile/app (the phone's New Chat).

use std::path::PathBuf;
use std::sync::OnceLock;

use rusqlite::Connection;
use serde_json::{json, Map, Value};

use crate::domain::{DomainRepository, DomainStateError};
use crate::paths::GxserverPaths;
use crate::server::{schedule_presentation_project_delta, AppState};

/// The name the project is created with.
pub(crate) const NO_PROJECT_NAME: &str = ghostex_gx_core::NO_PROJECT_NAME;

/// What a create may pass as `projectId` (or `noProject: true`) to start in No project without
/// knowing its id: `ghostex create-agent --no-project`, a coordinator's `start-thread
/// --no-project`, the phone's New Chat. Not a gxserver project id (those are `P` and four
/// characters, ids.rs), so it can never name a real project.
pub(crate) const NO_PROJECT_ALIAS: &str = "no-project";

/// The project's folder: empty, made by Ghostex, never a repository.
pub(crate) fn no_project_folder(paths: &GxserverPaths) -> PathBuf {
    paths.app_state_dir.join("no-project")
}

fn folder_key(path: &str) -> String {
    let trimmed = path.trim().trim_end_matches(['/', '\\']);
    if cfg!(windows) {
        trimmed.replace('\\', "/").to_lowercase()
    } else {
        trimmed.to_string()
    }
}

/// The No project folder of the gxserver at `paths`: as written, where it was before the profile
/// moved to the platform folders, and as the file system resolves it.
fn folder_keys_at(paths: &GxserverPaths) -> Vec<String> {
    let folder = no_project_folder(paths);
    let mut keys = vec![folder_key(&folder.to_string_lossy())];
    if let Some(previous) =
        ghostex_paths::home_layout::previous_state_path(&paths.home_dir, &paths.app_state_dir)
    {
        keys.push(folder_key(&previous.join("no-project").to_string_lossy()));
    }
    if let Ok(real) = std::fs::canonicalize(&folder) {
        let real = folder_key(&real.to_string_lossy());
        if !keys.contains(&real) {
            keys.push(real);
        }
    }
    keys
}

/// This gxserver's No project folder, in every form a project may have it stored.
#[cfg(not(test))]
fn folder_keys() -> &'static Vec<String> {
    static KEYS: OnceLock<Vec<String>> = OnceLock::new();
    KEYS.get_or_init(|| folder_keys_at(&crate::paths::get_gxserver_paths(None)))
}

#[cfg(test)]
fn folder_keys() -> &'static Vec<String> {
    static KEYS: OnceLock<Vec<String>> = OnceLock::new();
    KEYS.get_or_init(|| vec!["/nonexistent/ghostex-no-project-test".to_string()])
}

/// Whether `path` is the No project folder of the gxserver at `paths`.
pub(crate) fn is_no_project_path(paths: &GxserverPaths, path: &str) -> bool {
    folder_keys_at(paths).contains(&folder_key(path))
}

/// Whether `project` is the No project project.
pub(crate) fn is_no_project_project(project: &Value) -> bool {
    project
        .get("path")
        .and_then(Value::as_str)
        .is_some_and(|path| folder_keys().contains(&folder_key(path)))
}

/// The No project project: the one already registered at its folder, or a new one added there.
pub(crate) fn ensure_no_project_project(
    state: &AppState,
    db: &Connection,
    repository: &DomainRepository<'_>,
) -> Result<Value, DomainStateError> {
    if let Some(project) = repository
        .list_projects()?
        .into_iter()
        .find(is_no_project_project)
    {
        return Ok(project);
    }
    let folder = no_project_folder(&state.paths);
    std::fs::create_dir_all(&folder).map_err(|error| {
        DomainStateError::corrupt_state(format!(
            "Could not make the No project folder {}: {error}",
            folder.display()
        ))
    })?;
    let mut params = Map::new();
    params.insert("path".into(), json!(folder.to_string_lossy().to_string()));
    params.insert("name".into(), json!(NO_PROJECT_NAME));
    let project = repository.add_project_path(&params)?;
    let project_id = project
        .get("projectId")
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| DomainStateError::corrupt_state("Missing projectId."))?;
    let project = crate::workspaces::place_added_project(repository, db, project, &params)?;
    schedule_presentation_project_delta(state, db, repository, &project_id, "projectAdded")?;
    Ok(project)
}

/// A create that names No project by its alias (`projectId: "no-project"` or `noProject: true`)
/// gets its real id, the project made first when it is missing. So does a create of a session in
/// the home project ([`is_home_create`]).
pub(crate) fn place_create_alias(
    state: &AppState,
    db: &Connection,
    repository: &DomainRepository<'_>,
    params: &mut Map<String, Value>,
    creator: Option<(&str, &str)>,
) -> Result<(), DomainStateError> {
    let flagged = params.remove("noProject").and_then(|value| value.as_bool()) == Some(true);
    let aliased = params
        .get("projectId")
        .and_then(Value::as_str)
        .is_some_and(|id| id.trim() == NO_PROJECT_ALIAS);
    if !flagged && !aliased && !is_home_create(db, repository, params, creator) {
        return Ok(());
    }
    let project = ensure_no_project_project(state, db, repository)?;
    let project_id = project
        .get("projectId")
        .cloned()
        .ok_or_else(|| DomainStateError::corrupt_state("Missing projectId."))?;
    params.insert("projectId".to_string(), project_id);
    params.remove("projectPath");
    Ok(())
}

/// Whether a create through `/api/createSession` or `/api/createAgentSession` targets the home
/// project (Main Hub, now Ghostex AI): a terminal, coordinator or chat started there.
///
/// CDXC:Projects 2026-11-27 DECISION:
/// User (Q5288 A): terminals and coordinators started at the home folder join No project, so the
/// Ghostex AI group holds only Ghostex's own agents (each computer's Ghostex AI, its Autopilot
/// supervisor, GBots). Ghostex AI's own chat, GBots and shown-command terminals are made by
/// gxserver itself (chief/session.rs, gbots/session.rs, shown_commands/terminal.rs) and never pass
/// here, so they stay; a GBot chat a client creates (`gbot`/`gbotHome` runtime settings), a
/// create into a session group of the home and a thread its home coordinator starts
/// (`creator`, CDXC:Projects 2026-11-29 in home_threads.rs) stay too.
fn is_home_create(
    db: &Connection,
    repository: &DomainRepository<'_>,
    params: &Map<String, Value>,
    creator: Option<(&str, &str)>,
) -> bool {
    if params.contains_key("sessionGroupProjectId") {
        return false;
    }
    if crate::agents::is_gbot_chat(params.get("runtimeSettings").and_then(Value::as_object)) {
        return false;
    }
    let Ok(project) = repository.resolve_create_session_project(params) else {
        return false;
    };
    crate::chief::is_home_project(&project)
        && !project
            .get("projectId")
            .and_then(Value::as_str)
            .is_some_and(|project_id| {
                super::home_threads::is_thread_of_home_coordinator(db, params, project_id, creator)
            })
}

/// The setting that names the folder No project chats start in (Settings > Projects > No project).
pub(crate) const NO_PROJECT_CHATS_FOLDER_SETTING: &str = "noProjectChatsFolder";

/// A create in No project without a folder of its own starts in the folder Settings names, else
/// the home folder. Set on the create itself (not only on the stored row) so the launch plan's
/// secret-folder guard sees ~ (agents/launch_plan.rs reads the create's `cwd` before the project's
/// folder).
///
/// CDXC:Projects 2026-12-15 DECISION:
/// GitHub #1610: a "No project chats start in" folder (`noProjectChatsFolder`, Settings > Projects on the desktop and Settings > Chat on the phone), so files a one-off chat writes land together in a folder the user picks instead of the home folder. Blank keeps the home folder. Applies to new chats only; a chat already started keeps its folder. A missing folder is made; when it can't be made the chat starts in the home folder and the log says why.
pub(crate) fn place_home_cwd(project: &Value, params: &mut Map<String, Value>) {
    let has_cwd = params
        .get("cwd")
        .and_then(Value::as_str)
        .is_some_and(|cwd| !cwd.trim().is_empty());
    if !has_cwd && is_no_project_project(project) {
        let configured = || {
            crate::shared_settings_file::read_shared_settings(&crate::paths::get_gxserver_paths(
                None,
            ))
            .and_then(|settings| {
                settings
                    .get(NO_PROJECT_CHATS_FOLDER_SETTING)
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
        };
        // A new lane's coordinator has a folder of its own.
        let folder = crate::flow_lanes::make_lane_folder(params)
            .unwrap_or_else(|| chats_folder(configured().as_deref()));
        params.insert(
            "cwd".to_string(),
            json!(folder.to_string_lossy().to_string()),
        );
    }
}

/// The folder a new No project chat starts in for the setting's value: the home folder while it
/// is blank, else the folder it names (`~` is the home folder), made when it is missing.
fn chats_folder(configured: Option<&str>) -> PathBuf {
    let home = crate::resume_lookup::home_dir();
    let configured = configured.map(str::trim).unwrap_or_default();
    if configured.is_empty() {
        return home;
    }
    let folder = crate::resume_lookup::expand_home(configured);
    if !folder.is_absolute() {
        eprintln!(
            "Ghostex started a No project chat in the home folder: the No project chats folder \"{configured}\" is not a full path."
        );
        return home;
    }
    match std::fs::create_dir_all(&folder) {
        Ok(()) => folder,
        Err(error) => {
            eprintln!(
                "Ghostex started a No project chat in the home folder: could not make the No project chats folder {}: {error}",
                folder.display()
            );
            home
        }
    }
}
