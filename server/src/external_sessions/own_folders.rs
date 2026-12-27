//! CDXC:Projects 2026-12-10 DECISION:
//! User (Settings dropdowns page, "model-picker-scratch" question): stop adding Ghostex's own scratch folders as projects and remove the ones already made.
//! The model list read (agent_model_pickers.rs) starts Claude and Cursor in `<cache>/model-picker-scratch`, Claude saves a conversation there, and the outside-conversation import made a project for that folder, which then showed in the sidebar and Settings > Projects. Throwaway test servers left the same folder name under `/tmp/gxts-*/cache/` in the user's real Claude history, so the folder name counts wherever it is.

use crate::{
    domain::{DomainRepository, DomainStateError},
    paths::GxserverPaths,
};
use serde_json::Value;
use std::path::Path;

/// The folder agent_model_pickers.rs runs the agents' /model pickers in.
pub(crate) const MODEL_PICKER_SCRATCH: &str = "model-picker-scratch";

pub(crate) fn is_scratch_folder(path: &Path) -> bool {
    path.file_name().and_then(|name| name.to_str()) == Some(MODEL_PICKER_SCRATCH)
}

/// A folder that belongs to Ghostex itself (its scratch folder, its cache or state folders), where
/// an outside conversation never makes a new project.
pub(crate) fn is_ghostex_own_folder(cwd: &str, paths: &GxserverPaths) -> bool {
    let path = Path::new(cwd);
    is_scratch_folder(path)
        || [
            &paths.app_cache_dir,
            &paths.app_state_dir,
            &paths.runtime_dir,
        ]
        .iter()
        .any(|own| !own.as_os_str().is_empty() && path.starts_with(own))
}

/// Removes at gxserver start the scratch-folder projects the import made before: only a project at
/// a `model-picker-scratch` folder whose sessions are all imported outside conversations that are
/// not running, so nothing the user started there is touched.
pub(crate) fn remove_scratch_projects_at_startup(paths: &GxserverPaths, server_id: &str) {
    let Ok(db) = crate::storage::open_gxserver_database(paths) else {
        return;
    };
    let _ = remove_scratch_projects(&DomainRepository::new(&db, server_id));
}

fn remove_scratch_projects(
    repository: &DomainRepository<'_>,
) -> Result<Vec<String>, DomainStateError> {
    let mut removed = Vec::new();
    for project in repository.list_projects_without_session_history()? {
        let (Some(project_id), Some(path)) = (
            project.get("projectId").and_then(Value::as_str),
            project.get("path").and_then(Value::as_str),
        ) else {
            continue;
        };
        if !is_scratch_folder(Path::new(path)) {
            continue;
        }
        let sessions = repository.list_sessions(Some(project_id))?;
        let only_imports = sessions.iter().all(|session| {
            session
                .pointer("/runtimeSettings/externalSession")
                .and_then(Value::as_bool)
                == Some(true)
                && session.get("lifecycleState").and_then(Value::as_str) != Some("running")
        });
        if only_imports {
            repository.remove_project(project_id)?;
            removed.push(project_id.to_string());
        }
    }
    Ok(removed)
}
