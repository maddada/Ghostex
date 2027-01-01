//! `/api/storageRemove`: folders the user marked on the map (through the scanner, under disktree's
//! refusal rules and gxserver's own), and Ghostex space items (deleted by gxserver itself, scanner
//! or not).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ghostex_gx_protocol::storage_component::{
    PathSize, RefusedPath, RemovalMode, RemoveRequest, RemoveResult, STORAGE_PROTOCOL_VERSION,
};

use super::space::{Candidate, Removal};
use crate::server::worktree_ops::canonical_worktree_path_key;
use crate::server::AppState;

/// Deletes a real folder (never through a link).
fn delete_folder(path: &Path) -> Result<(), String> {
    let meta = path
        .symlink_metadata()
        .map_err(|error| format!("it could not be read: {error}"))?;
    if !meta.is_dir() {
        return Err("it is not a folder".to_string());
    }
    std::fs::remove_dir_all(path).map_err(|error| format!("it could not be deleted: {error}"))
}

/// Logs where an idle worktree's unsaved work was kept, so it can be found again.
fn log_kept_work(state: &AppState, path: &str, kept_ref: Option<String>) {
    let Some(kept_ref) = kept_ref else {
        return;
    };
    let _ = state.logger.log_record(crate::logging::GxserverLogInput {
        level: crate::logging::LogLevel::Info,
        event: "storageWorktreeWorkKept".to_string(),
        server_id: Some(state.metadata.server_id.clone()),
        request_id: None,
        client: None,
        duration_ms: None,
        error: None,
        details: Some(serde_json::json!({ "worktree": path, "keptRef": kept_ref })),
    });
}

/// Removes `candidates` (each already found removable): worktrees by their rules, the rest deleted.
/// Answers what went, with the sizes the list measured, and the freed space (the volume's change
/// when nothing was measured).
pub(super) async fn remove_candidates(
    state: &Arc<AppState>,
    candidates: Vec<Candidate>,
    sized: bool,
) -> RemoveResult {
    let free_before = super::volume::home_free_bytes();
    let worktree_days = super::settings::days(state, super::settings::WORKTREE_IDLE_DAYS);
    let mut result = RemoveResult::default();
    let mut pages_bytes = 0;
    let mut only_pages = true;
    for mut candidate in candidates {
        only_pages &= matches!(candidate.removal, Removal::LivePages { .. });
        let path = candidate.item.path.clone();
        let outcome = match &candidate.removal {
            Removal::Worktree => super::worktrees::remove(state, &path, worktree_days)
                .await
                .map(|removed| log_kept_work(state, &path, removed.kept_ref)),
            Removal::Folder => {
                let folder = PathBuf::from(&path);
                tokio::task::spawn_blocking(move || delete_folder(&folder))
                    .await
                    .unwrap_or_else(|_| Err("deleting it stopped".to_string()))
            }
            Removal::TestServer { home } => {
                let (folder, home) = (PathBuf::from(&path), home.clone());
                tokio::task::spawn_blocking(move || {
                    if let Some(home) = home {
                        delete_folder(&home)?;
                    }
                    delete_folder(&folder)
                })
                .await
                .unwrap_or_else(|_| Err("deleting it stopped".to_string()))
            }
            Removal::LivePages { project_id } => {
                let (pages_state, project_id) = (state.clone(), project_id.clone());
                tokio::task::spawn_blocking(move || {
                    crate::visual_pages::space::delete_project_pages(&pages_state, &project_id)
                })
                .await
                .unwrap_or_else(|_| Err("deleting them stopped".to_string()))
                .map(|deleted| {
                    pages_bytes += deleted.bytes;
                    candidate.item.bytes = deleted.bytes;
                })
            }
        };
        match outcome {
            Ok(()) => result.removed.push(PathSize {
                path,
                bytes: candidate.item.bytes,
                modified_ms: candidate.item.last_used_ms,
            }),
            Err(reason) => result.failed.push(RefusedPath { path, reason }),
        }
    }
    let measured: u64 = result.removed.iter().map(|removed| removed.bytes).sum();
    // What pages took is known without the scanner.
    result.freed_bytes = if sized || only_pages {
        measured as i64
    } else {
        (super::volume::home_free_bytes() as i64 - free_before as i64).max(pages_bytes as i64)
    };
    super::space::forget();
    result
}

/// Ghostex space items named by path: each must be listed and removable now.
pub(super) async fn remove_space_items(state: &Arc<AppState>, paths: &[String]) -> RemoveResult {
    let collect_state = state.clone();
    // Only what was named is looked up: Live pages without the scanner, folders without the pages.
    let (pages, folders) = paths.iter().fold((false, false), |(pages, folders), path| {
        let page = super::space::is_live_pages(path);
        (pages || page, folders || !page)
    });
    let mut groups: Vec<String> = Vec::new();
    if folders {
        groups.extend(super::space::GROUPS.iter().map(|group| group.to_string()));
    }
    if pages {
        groups.push(super::space::LIVE_PAGES.to_string());
    }
    let (candidates, sized) = tokio::task::spawn_blocking(move || {
        let mut items = super::space::collect(&collect_state, &groups);
        let sized = super::space::measure(&collect_state, &mut items);
        (items, sized)
    })
    .await
    .unwrap_or_default();
    let by_path: HashMap<String, Candidate> = candidates
        .into_iter()
        .map(|candidate| (canonical_worktree_path_key(&candidate.item.path), candidate))
        .collect();
    let mut chosen = Vec::new();
    let mut refused = Vec::new();
    for path in paths {
        match by_path.get(&canonical_worktree_path_key(path)) {
            Some(candidate) if candidate.item.removable => chosen.push(candidate.clone()),
            Some(candidate) => refused.push(RefusedPath {
                path: path.clone(),
                reason: candidate.item.detail.clone(),
            }),
            None => refused.push(RefusedPath {
                path: path.clone(),
                reason: "it is not something Ghostex left behind".to_string(),
            }),
        }
    }
    let mut result = remove_candidates(state, chosen, sized).await;
    result.refused.extend(refused);
    result
}

/// Why gxserver keeps a folder the map marked, beyond the scanner's own rules: Ghostex's own data,
/// a project's folder, or a folder a chat works in.
fn guarded(state: &AppState, path: &str) -> Option<String> {
    let key = PathBuf::from(canonical_worktree_path_key(path));
    let holds = |other: &Path| {
        PathBuf::from(canonical_worktree_path_key(&other.display().to_string())).starts_with(&key)
    };
    for own in [
        &state.paths.root_dir,
        &state.paths.app_state_dir,
        &state.paths.app_data_dir,
    ] {
        if holds(own) {
            return Some("it holds Ghostex's own data".to_string());
        }
    }
    let Ok(db) = crate::storage::open_gxserver_database(&state.paths) else {
        return Some("Ghostex could not check what uses it".to_string());
    };
    let repository = crate::domain::DomainRepository::new(&db, state.metadata.server_id.as_str());
    for project in repository.list_projects().unwrap_or_default() {
        if let Some(project_path) = project.get("path").and_then(serde_json::Value::as_str) {
            if holds(Path::new(project_path)) {
                return Some("it holds a Ghostex project".to_string());
            }
        }
    }
    for session in repository
        .list_sessions_excluding_stopped(None)
        .unwrap_or_default()
    {
        if session
            .get("lifecycleState")
            .and_then(serde_json::Value::as_str)
            == Some("sleeping")
        {
            continue;
        }
        if let Some(cwd) = crate::session_git_status::effective_session_git_cwd(&session, None) {
            if holds(Path::new(&cwd)) {
                return Some("a chat is working in it".to_string());
            }
        }
    }
    None
}

/// Folders marked on the map under `root`, through the scanner with the request's mode.
pub(super) async fn remove_marked(
    state: &Arc<AppState>,
    root: String,
    paths: Vec<String>,
    mode: RemovalMode,
) -> Result<RemoveResult, String> {
    if super::install::installed().is_none() {
        return Err("Storage isn't installed on this computer.".to_string());
    }
    let remove_state = state.clone();
    let result = tokio::task::spawn_blocking(move || {
        let mut refused = Vec::new();
        let mut allowed = Vec::new();
        for path in paths {
            match guarded(&remove_state, &path) {
                Some(reason) => refused.push(RefusedPath { path, reason }),
                None => allowed.push(path),
            }
        }
        let mut result = if allowed.is_empty() {
            RemoveResult::default()
        } else {
            super::helper::remove(RemoveRequest {
                protocol: STORAGE_PROTOCOL_VERSION,
                root,
                paths: allowed,
                mode: mode.clone(),
            })?
        };
        result.refused.extend(refused);
        // The scanner reports the volume's change, which a copy-on-write filesystem (btrfs, APFS)
        // shows only later; a permanent removal counts at least what it measured before deleting.
        if mode == RemovalMode::Permanent {
            let outermost: u64 = result
                .removed
                .iter()
                .filter(|gone| {
                    !result.removed.iter().any(|other| {
                        other.path != gone.path && Path::new(&gone.path).starts_with(&other.path)
                    })
                })
                .map(|gone| gone.bytes)
                .sum();
            result.freed_bytes = result
                .freed_bytes
                .max(i64::try_from(outermost).unwrap_or(i64::MAX));
        }
        Ok::<_, String>(result)
    })
    .await
    .unwrap_or_else(|_| Err("Removing stopped.".to_string()))?;
    super::space::forget();
    Ok(result)
}
